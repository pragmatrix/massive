use derive_more::From;
use massive_geometry::Transform;

use crate::{Id, Location, LocationTransition, Visual};

/// One structural change to a scene object, retyped into the receiving queue's change kind.
///
/// Handles send these into their task's change queue. The lifetime processor turns them into
/// [`RenderSceneChange`](crate::RenderSceneChange)s for the renderer (ADR 0040).
#[derive(Debug, From)]
pub enum SceneChange {
    Transform(Change<Transform>),
    Location(Change<Location>),
    Visual(Change<Visual>),
    /// An update of a location and its transform, with how the renderer shows it (ADR 0050).
    #[from(skip)]
    LocationTransition(LocationTransition),
}

/// A create, update, release, or discard of one object, keyed by its id.
///
/// A handle never sends a delete. Its drop releases the object, and the lifetime processor decides
/// when the object ends (ADR 0040).
#[derive(Debug)]
pub enum Change<T> {
    Create(Id<T>, T),
    Update(Id<T>, T),
    /// Releases a created object when its [`Handle`](crate::Handle) drops. The object ends once
    /// nothing refers to it, and the renderer gets its delete.
    Release(Id<T>),
    /// Releases the id of a [`ReservedId`](crate::ReservedId) dropped without ever being submitted.
    /// The renderer never received its object, so it gets no delete (ADR 0052).
    Discard(Id<T>),
}

#[cfg(test)]
mod tests {
    use massive_geometry::Transform;
    use static_assertions::assert_not_impl_any;

    use super::{Change, SceneChange};

    /// A change owns its render object and is consumed by value; cloning it would duplicate
    /// payloads, so the enum must not become `Clone` again for convenience.
    #[test]
    fn scene_change_is_not_clone() {
        assert_not_impl_any!(SceneChange: Clone);
    }

    /// The same holds for one object's change. `Transform` is the payload to probe: a derived
    /// `Clone` carries a `T: Clone` bound, which only this payload satisfies, so it is the
    /// instantiation that a re-introduced `Clone` would newly make compile.
    #[test]
    fn change_is_not_clone() {
        assert_not_impl_any!(Change<Transform>: Clone);
    }
}
