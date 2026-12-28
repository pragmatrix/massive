use std::collections::HashMap;
use std::sync::Arc;

use massive_applications::{Frame, task_context};
use massive_geometry::{Matrix4, Rect, Transform, Vector3};
use massive_renderer::SceneState;
use massive_scene::{
    Id, LifetimeProcessor, Location, LocationParent, LocationSpace, RenderChange,
    RenderObjectChange, RenderSceneChange, SceneChange, Visual,
};
use massive_shapes::Shape;

use crate::desktop_system::DesktopSystem;

/// The renderer's CPU-side scene, fed with the desktop's submissions, for tests that check where
/// the renderer shows a location while animations run (ADR 0050).
#[derive(Debug, Default)]
pub struct RenderedScene {
    lifetimes: LifetimeProcessor,
    state: SceneState,
    parents: HashMap<Id<Location>, LocationParent>,
    /// The width of the rectangle at each location that shows only one.
    rect_widths: HashMap<Id<Location>, f64>,
    /// The location and the rectangle of each visual that shows only a rectangle.
    rects: HashMap<Id<Visual>, (Id<Location>, Rect)>,
    /// The presented camera view of the latest submission.
    camera_view: Transform,
}

impl RenderedScene {
    /// Submit `frame` as the desktop does at the end of a frame, apply the submission as the
    /// window renderer does, and return the presented camera view.
    pub fn submit(&mut self, system: &mut DesktopSystem, frame: Frame) -> Transform {
        let animation_time = task_context::animation_time();
        let camera = system.present_camera();
        let (changes, _) = frame.submission::<SceneChange>().into_parts();
        let changes = self.lifetimes.resolve(changes.release());
        for change in &changes {
            self.record(change);
        }
        self.state.apply_changes(changes, animation_time);
        self.camera_view = camera.view_transform();
        self.camera_view
    }

    /// Returns the visual that shows each of `shapes`, compared by the allocation they share with
    /// it.
    ///
    /// It searches only the visuals that changed since the last call.
    pub fn visuals_showing<const N: usize>(&mut self, shapes: &[Arc<[Shape]>; N]) -> [Visual; N] {
        let changed: Vec<_> = self
            .state
            .take_changed_visuals()
            .filter_map(|(_, visual)| visual)
            .collect();
        shapes.each_ref().map(|shapes| {
            changed
                .iter()
                .find(|visual| Arc::ptr_eq(&visual.shapes, shapes))
                .map(|&visual| visual.clone())
                .expect("a changed visual shows the shapes")
        })
    }

    /// Returns the width of the background of the title bar whose text is at `text`.
    pub fn background_width(&self, text: Id<Location>) -> f64 {
        let LocationParent::Location(bar) = self.parents[&text] else {
            panic!("the text of a title bar is below the location of the bar");
        };
        self.rect_widths[&bar]
    }

    /// Returns where each rectangle is shown, and with which alpha.
    ///
    /// It resolves all locations of the submission, so call it instead of [`Self::screens`], not
    /// next to it.
    pub fn shown_rects(&mut self) -> HashMap<Id<Visual>, ShownRect> {
        self.state
            .resolve_locations(self.rects.values().map(|(location, _)| *location));
        let resolved = self.state.locations();
        let view = self.camera_view.to_matrix4();
        self.rects
            .iter()
            .map(|(visual, (location, rect))| {
                let matrix = *resolved.get_matrix(*location);
                let matrix = match resolved.get_space(*location) {
                    LocationSpace::World => view * matrix,
                    LocationSpace::Camera => matrix,
                };
                let corners = [
                    (rect.left, rect.top),
                    (rect.right, rect.top),
                    (rect.left, rect.bottom),
                ]
                .map(|(x, y)| matrix.transform_point3((x, y, 0.0).into()));
                let alpha = resolved.get_alpha(*location);
                (*visual, ShownRect { corners, alpha })
            })
            .collect()
    }

    /// Returns the world matrix of `location`.
    pub fn world_matrix(&mut self, location: Id<Location>) -> Matrix4 {
        let [matrix] = self.world_matrices([location]);
        matrix
    }

    /// Returns the world matrix of each location.
    ///
    /// The scene resolves locations once per submission, so all locations a test needs from one
    /// submission go into one call.
    pub fn world_matrices<const N: usize>(&mut self, locations: [Id<Location>; N]) -> [Matrix4; N] {
        self.state.resolve_locations(locations.into_iter());
        let resolved = self.state.locations();
        locations.map(|location| {
            assert_eq!(
                resolved.get_space(location),
                LocationSpace::World,
                "the location resolves in camera space"
            );
            *resolved.get_matrix(location)
        })
    }

    /// Returns the alpha the renderer shows `location` with, its own multiplied by its ancestors'.
    pub fn alpha(&mut self, location: Id<Location>) -> f32 {
        self.state.resolve_locations([location].into_iter());
        self.state.locations().get_alpha(location)
    }

    /// Returns the matrix of each location in camera space.
    pub fn screens<const N: usize>(&mut self, locations: [Id<Location>; N]) -> [Matrix4; N] {
        self.state.resolve_locations(locations.into_iter());
        let resolved = self.state.locations();
        let view = self.camera_view.to_matrix4();
        locations.map(|location| {
            let matrix = *resolved.get_matrix(location);
            match resolved.get_space(location) {
                LocationSpace::World => view * matrix,
                LocationSpace::Camera => matrix,
            }
        })
    }

    /// Records what [`Self::background_width`] needs.
    fn record(&mut self, change: &RenderSceneChange) {
        let RenderSceneChange::Object(change) = change else {
            return;
        };
        match change {
            RenderObjectChange::Location(
                RenderChange::Create(id, location) | RenderChange::Update(id, location),
            ) => {
                self.parents.insert(*id, location.parent);
            }
            RenderObjectChange::Visual(
                RenderChange::Create(id, visual) | RenderChange::Update(id, visual),
            ) => {
                if let [Shape::Rect(rect)] = &*visual.shapes {
                    let width = rect.rect.size().width;
                    self.rect_widths.insert(visual.location, width);
                    self.rects.insert(*id, (visual.location, rect.rect));
                } else {
                    self.rects.remove(id);
                }
            }
            RenderObjectChange::Visual(RenderChange::Delete(id)) => {
                self.rects.remove(id);
            }
            RenderObjectChange::Transform(_)
            | RenderObjectChange::Location(RenderChange::Delete(_)) => {}
        }
    }
}

/// Where the renderer shows a rectangle.
#[derive(Debug, Clone, Copy)]
pub struct ShownRect {
    /// The top left, top right, and bottom left corner in camera space.
    pub corners: [Vector3; 3],
    pub alpha: f32,
}

impl ShownRect {
    /// The distance in pixels below which two places count as the same. An estimate: smaller ones
    /// can't be seen, and rounding in the animations stays far below it.
    const PIXEL_TOLERANCE: f64 = 0.1;
    /// The alpha below which a difference can't be seen: half a step of an 8-bit color channel.
    const ALPHA_TOLERANCE: f32 = 0.5 / 255.0;

    pub fn is_visible(&self) -> bool {
        self.alpha > Self::ALPHA_TOLERANCE
    }

    /// Returns whether no difference to `other` can be seen.
    pub fn looks_like(&self, other: &Self) -> bool {
        self.has_place_of(other) && (self.alpha - other.alpha).abs() < Self::ALPHA_TOLERANCE
    }

    /// Returns whether both cover the same place in the window.
    pub fn has_place_of(&self, other: &Self) -> bool {
        self.corners
            .iter()
            .zip(other.corners)
            .all(|(corner, other)| corner.distance(other) < Self::PIXEL_TOLERANCE)
    }
}
