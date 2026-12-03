use std::sync::Arc;

use massive_geometry::{Bounds, Transform};
use massive_shapes::Shape;

use crate::{Handle, Id};

/// The coordinate space root a location hierarchy starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationSpace {
    /// Pixel coordinates as expressed by the desktop model.
    World,
    /// Pixel coordinates relative to the camera, independent of the world camera transform.
    Camera,
}

/// The coordinate space root a location hierarchy starts in, or the parent location a hierarchy
/// continues from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationParent {
    /// The location is the root of a hierarchy in the given coordinate space.
    Root(LocationSpace),
    /// The location is a child of another location and inherits its space.
    Location(Id<Location>),
}

impl From<LocationSpace> for LocationParent {
    fn from(space: LocationSpace) -> Self {
        Self::Root(space)
    }
}

impl From<Id<Location>> for LocationParent {
    fn from(location: Id<Location>) -> Self {
        Self::Location(location)
    }
}

impl From<&Handle<Location>> for LocationParent {
    fn from(location: &Handle<Location>) -> Self {
        Self::Location(location.into())
    }
}

/// The final, resolved state of a location: composed transform, inherited alpha sanitized into
/// `[0, 1]`, and the space of its root.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedLocation {
    pub transform: Transform,
    pub alpha: f32,
    pub space: LocationSpace,
}

/// A visual represents a set of shapes that have a common position / location in the space.
///
/// The renderer receives the visual itself with every change, so it refers to its location by id
/// (ADR 0040).
#[derive(Debug, Clone, PartialEq)]
pub struct Visual {
    pub location: Id<Location>,
    /// Optional decal ordering value for this visual.
    ///
    /// If set, the renderer treats this visual as a decal and renders it in decal order using the
    /// decal pipeline configuration.
    ///
    /// Decals are drawn with depth testing but without z-buffer writes.
    ///
    /// Decal layers render after non-decal visuals in ascending order, so `decal_order = 0` is
    /// the first decal layer.
    pub decal_order: Option<usize>,

    /// An optional clip bounds in model space 2D only.
    pub clip_bounds: Option<Bounds>,

    /// DR: Clients should be able to use [`Visual`] directly as an abstract thing. Like for
    /// example a line which contains multiple Shapes (runs, quads, etc.). Therefore, `Vec<Shape>`
    /// and not just `Shape`.
    ///
    /// DI: Another idea is to add `Shape::Combined(Vec<Shape>)`, but this makes extraction per
    /// renderer a bit more complex. This would also point to sharing Shapes as handles, which
    /// could go in direction of layout?
    ///
    /// Arc is used here to make sharing shapes with the renderer really cheap.
    pub shapes: Arc<[Shape]>,
}

impl Visual {
    pub fn new(location: impl Into<Id<Location>>, shapes: impl Into<Arc<[Shape]>>) -> Self {
        Self {
            location: location.into(),
            decal_order: None,
            clip_bounds: None,
            shapes: shapes.into(),
        }
    }

    /// Marks this visual as a decal and assigns its decal layer order.
    ///
    /// Calling this opts the visual into decal rendering (including the decal pipeline depth
    /// bias). The numeric value only controls ordering among decal visuals where `0` is the first
    /// decal layer rendered after non-decal visuals; it does not change the bias magnitude.
    pub fn with_decal_order(self, decal_order: usize) -> Self {
        Self {
            decal_order: Some(decal_order),
            ..self
        }
    }

    /// Accepts an `Option`, so a visual that is clipped only sometimes is built in one chain.
    pub fn with_clip_bounds(self, clip_bounds: impl Into<Option<Bounds>>) -> Self {
        Self {
            clip_bounds: clip_bounds.into(),
            ..self
        }
    }
}

/// The setters of a submitted visual. Each one sends the update only when the field changes.
impl Handle<Visual> {
    pub fn set_shapes(&mut self, shapes: Arc<[Shape]>) {
        self.set_if_changed(|visual| &mut visual.shapes, shapes);
    }

    pub fn set_clip_bounds(&mut self, clip_bounds: Option<Bounds>) {
        self.set_if_changed(|visual| &mut visual.clip_bounds, clip_bounds);
    }
}

/// A location places what refers to it: its transform applies relative to its parent.
///
/// The renderer receives the location itself with every change, so it refers to its parent and
/// its transform by id (ADR 0040).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Location {
    pub parent: LocationParent,
    pub transform: Id<Transform>,
    /// The alpha as given to `with_alpha` or `set_alpha`. Read it through [`Self::alpha`], which
    /// sanitizes it.
    alpha: f32,
}

impl Location {
    pub fn new(parent: impl Into<LocationParent>, transform: impl Into<Id<Transform>>) -> Self {
        Self {
            parent: parent.into(),
            transform: transform.into(),
            alpha: 1.0,
        }
    }

    /// A root location in the given coordinate space.
    pub fn root(space: LocationSpace, transform: impl Into<Id<Transform>>) -> Self {
        Self::new(space, transform)
    }

    pub fn relative_to(mut self, parent: impl Into<LocationParent>) -> Self {
        self.parent = parent.into();
        self
    }

    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    /// Resolve the location from the value of its transform and, unless it is a root, from its
    /// resolved parent, which `resolve_parent` provides.
    ///
    /// This is the one rule for composing locations. A root's own transform and alpha are its
    /// resolved state, in its own space. A child composes its transform and alpha with its
    /// parent's and inherits the parent's space.
    pub fn resolve(
        &self,
        transform: Transform,
        resolve_parent: impl FnOnce(Id<Location>) -> ResolvedLocation,
    ) -> ResolvedLocation {
        // Each factor is sanitized before composition, because clamping only the product would
        // change its meaning.
        let alpha = self.alpha();
        match self.parent {
            LocationParent::Root(space) => ResolvedLocation {
                transform,
                alpha,
                space,
            },
            LocationParent::Location(parent) => {
                let parent = resolve_parent(parent);
                ResolvedLocation {
                    transform: parent.transform * transform,
                    alpha: parent.alpha * alpha,
                    space: parent.space,
                }
            }
        }
    }

    /// The location's alpha clamped into `[0, 1]`, with a non-finite value treated as opaque.
    ///
    /// `with_alpha` and `set_alpha` store the alpha as given, so this method sanitizes it on every
    /// read.
    pub fn alpha(&self) -> f32 {
        sanitize_alpha(self.alpha)
    }
}

/// The setters of a submitted location. Each one sends the update only when the field changes and
/// reports whether it changed.
impl Handle<Location> {
    pub fn set_parent(&mut self, parent: impl Into<LocationParent>) -> bool {
        self.set_if_changed(|location| &mut location.parent, parent.into())
    }

    pub fn set_alpha(&mut self, alpha: f32) -> bool {
        self.set_if_changed(|location| &mut location.alpha, alpha)
    }
}

/// Clamp an alpha into `[0, 1]`, treating a non-finite value as opaque.
fn sanitize_alpha(alpha: f32) -> f32 {
    if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Submit;
    use crate::current_queue::test_queue::with_test_queue;

    #[test]
    fn location_new_defaults_to_opaque_alpha() {
        with_test_queue(|| {
            let transform = Transform::IDENTITY.submit();
            let location = Location::root(LocationSpace::World, &transform);

            assert_eq!(location.alpha(), 1.0);
        });
    }

    #[test]
    fn location_alpha_reads_clamped() {
        with_test_queue(|| {
            let transform = Transform::IDENTITY.submit();
            let location = Location::root(LocationSpace::World, &transform).with_alpha(2.0);

            assert_eq!(location.alpha(), 1.0);
        });
    }
}
