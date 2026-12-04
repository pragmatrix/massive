use massive_applications::{Frame, task_context};
use massive_geometry::{Matrix4, PixelCamera};
use massive_renderer::{AnimationFrame, SceneState};
use massive_scene::{Id, LifetimeStage, Location, LocationSpace, SceneChange};

use crate::desktop_system::DesktopSystem;

/// The renderer's CPU-side scene, fed with the desktop's submissions, for tests that check where
/// the renderer shows a location while animations run (ADR 0050).
#[derive(Debug, Default)]
pub struct RenderedScene {
    lifetimes: LifetimeStage,
    state: SceneState,
    /// The camera of the latest submission.
    camera: PixelCamera,
}

impl RenderedScene {
    /// Submit `frame` as the desktop does at the end of a frame, apply the submission as the
    /// window renderer does, and return the presented camera.
    pub fn submit(&mut self, system: &mut DesktopSystem, frame: Frame) -> PixelCamera {
        let animation_time = task_context::animation_time();
        let camera_update = system.present_camera();
        let animation_frame = AnimationFrame::new(
            animation_time,
            &camera_update.presented,
            &camera_update.target,
        );
        let (changes, _) = frame.submission::<SceneChange>().into_parts();
        let changes = self.lifetimes.resolve(changes.release());
        self.state.apply_changes(changes, animation_frame);
        self.camera = camera_update.presented;
        camera_update.presented
    }

    /// The space each location resolves into, and its matrix in camera space.
    pub fn screens<const N: usize>(
        &mut self,
        locations: [Id<Location>; N],
    ) -> [(LocationSpace, Matrix4); N] {
        self.state.resolve_locations(locations.into_iter());
        let resolved = self.state.locations();
        let view = self.camera.view_transform().to_matrix4();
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
