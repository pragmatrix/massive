use massive_applications::{Frame, task_context};
use massive_geometry::{Matrix4, Transform};
use massive_renderer::SceneState;
use massive_scene::{Id, LifetimeStage, Location, LocationSpace, SceneChange};

use crate::desktop_system::DesktopSystem;

/// The renderer's CPU-side scene, fed with the desktop's submissions, for tests that check where
/// the renderer shows a location while animations run (ADR 0050).
#[derive(Debug, Default)]
pub struct RenderedScene {
    lifetimes: LifetimeStage,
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
        self.state.apply_changes(changes, animation_time, camera);
        self.camera_view = camera.presented_view;
        camera.presented_view
    }

    /// The world matrix of `location`, which no structural animation may move.
    pub fn world_matrix(&mut self, location: Id<Location>) -> Matrix4 {
        self.state.resolve_locations([location].into_iter());
        let resolved = self.state.locations();
        assert_eq!(
            resolved.get_space(location),
            LocationSpace::World,
            "an animating location has no world matrix"
        );
        *resolved.get_matrix(location)
    }

    /// Returns the alpha the renderer shows `location` with, its own multiplied by its ancestors'.
    pub fn alpha(&mut self, location: Id<Location>) -> f32 {
        self.state.resolve_locations([location].into_iter());
        self.state.locations().get_alpha(location)
    }

    /// The space each location resolves into, and its matrix in camera space.
    pub fn screens<const N: usize>(
        &mut self,
        locations: [Id<Location>; N],
    ) -> [(LocationSpace, Matrix4); N] {
        self.state.resolve_locations(locations.into_iter());
        let resolved = self.state.locations();
        let view = self.camera_view.to_matrix4();
        locations.map(|location| {
            let space = resolved.get_space(location);
            let matrix = *resolved.get_matrix(location);
            let screen = match space {
                LocationSpace::World => view * matrix,
                LocationSpace::Camera => matrix,
            };
            (space, screen)
        })
    }
}
