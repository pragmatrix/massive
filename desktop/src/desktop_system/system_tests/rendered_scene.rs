use std::sync::Arc;

use massive_applications::{Frame, task_context};
use massive_geometry::{Matrix4, Transform};
use massive_renderer::SceneState;
use massive_scene::{Id, LifetimeProcessor, Location, LocationSpace, SceneChange, Visual};
use massive_shapes::Shape;

use crate::desktop_system::DesktopSystem;

/// The renderer's CPU-side scene, fed with the desktop's submissions, for tests that check where
/// the renderer shows a location while animations run (ADR 0050).
#[derive(Debug, Default)]
pub struct RenderedScene {
    lifetimes: LifetimeProcessor,
    state: SceneState,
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
}
