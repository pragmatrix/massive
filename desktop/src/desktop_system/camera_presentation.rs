use massive_applications::{AmbientAnimation, task_context};
use massive_geometry::{PixelCamera, Transform};
use massive_motion::Animated;
use massive_renderer::CameraUpdate;

use crate::policy::constants::structural_animation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraPresentationMode {
    Animate,
    Snap,
    Freeze,
}

impl CameraPresentationMode {
    pub fn permit_camera_moves(self) -> bool {
        match self {
            Self::Animate | Self::Snap => true,
            Self::Freeze => false,
        }
    }
}

/// The camera's desired view, the animation of its view, and the target that animation ends at
/// (ADR 0050).
///
/// The camera stays in the desktop, because the desktop needs the live camera to freeze it, to
/// submit it, and to hit test. Structural animations run in the renderer and read the presented and
/// the target camera from each submission.
///
/// The presentation is settled at `target`, animating toward it, or held behind `desired` after a
/// gesture froze it, until the next synchronization that animates or snaps. Without a desired
/// view, the camera stays at `target`.
#[derive(Debug)]
pub struct CameraPresentation {
    /// The camera that frames the keyboard focus. [`Self::synchronize`] makes it the `target`
    /// unless a gesture freezes the camera. `None` while nothing has the keyboard focus.
    desired: Option<PixelCamera>,
    /// The camera's view transform `V`, animated toward the view of `target`.
    view: Animated<Transform>,
    /// Where the presentation ends once its animation settles, or the frozen view.
    target: PixelCamera,
}

impl CameraPresentation {
    pub fn new(initial: PixelCamera) -> Self {
        Self {
            desired: None,
            view: Animated::new(initial.view_transform()),
            target: initial,
        }
    }

    pub fn set_desired(&mut self, desired: Option<PixelCamera>) {
        self.desired = desired;
    }

    /// Present the desired view in `mode`. Requires a live frame.
    pub fn synchronize(&mut self, mode: CameraPresentationMode) {
        match (mode, self.desired) {
            (CameraPresentationMode::Animate, Some(desired)) => {
                self.target = desired;
                self.view.animate_if_changed(
                    desired.view_transform(),
                    structural_animation::DURATION,
                    structural_animation::INTERPOLATION,
                );
            }
            (CameraPresentationMode::Snap, Some(desired)) => {
                self.target = desired;
                self.view.snap(desired.view_transform());
            }
            (CameraPresentationMode::Freeze, _) if self.view.is_animating() => {
                let frozen = *self.view.proceed();
                self.target = PixelCamera::from_view_transform(frozen, PixelCamera::DEFAULT_FOVY);
                // The view snaps to the target's own transform rather than to `frozen`, so the
                // two stay exactly equal despite the round trip.
                self.view.snap(self.target.view_transform());
                // The renderer's animations retarget toward the frozen view, so the desktop has to
                // keep submitting until they arrive.
                task_context::allocate_animation_time(structural_animation::DURATION);
            }
            _ => {}
        }
        debug_assert_eq!(
            *self.view.target(),
            self.target.view_transform(),
            "the camera's view must head toward the view of its target"
        );
    }

    /// Whether synchronizing in `mode` would leave the presented camera as it is. A gesture freezes
    /// the camera behind its desired view, so the transaction after it has to synchronize even when
    /// the desired view stays the same.
    pub fn is_synchronized(&self, mode: CameraPresentationMode) -> bool {
        let targets_desired = self.desired.is_none_or(|desired| desired == self.target);
        match mode {
            CameraPresentationMode::Animate => targets_desired,
            CameraPresentationMode::Snap => !self.view.is_animating() && targets_desired,
            CameraPresentationMode::Freeze => !self.view.is_animating(),
        }
    }

    /// Advance the camera's animation to the current cycle's animation time and return the
    /// presented view with the target's view. Requires a live frame.
    pub fn present(&mut self) -> CameraUpdate {
        CameraUpdate {
            presented_view: *self.view.proceed(),
            target_view: self.target.view_transform(),
        }
    }

    /// The view presented at the latest [`Self::present`].
    #[cfg(test)]
    pub fn presented_view(&self) -> Transform {
        *self.view.latest()
    }

    /// The camera the presentation ends at once its animation finished.
    pub fn target(&self) -> &PixelCamera {
        &self.target
    }
}

#[cfg(test)]
mod tests {
    use massive_animation::{AnimationCoordinator, MovementRuntime};
    use massive_applications::begin_frame;
    use massive_applications::task_context::TaskContext;
    use massive_renderer::{FontManager, ShapingEngineKind};
    use massive_scene::{AnyCollector, SceneChange};

    use super::*;

    /// A camera animation that ended by itself leaves the view exactly at the target's view. A
    /// freeze then finds nothing to stop, and synchronizing toward the same desired camera starts
    /// no second animation.
    #[tokio::test]
    async fn an_ended_camera_animation_stays_synchronized() {
        let pixel_perfect = PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY);
        let start = PixelCamera::look_at(
            Transform::from_translation((-300.0, 20.0, 0.0)),
            pixel_perfect * 0.5,
            PixelCamera::DEFAULT_FOVY,
        );
        let end = PixelCamera::look_at(
            Transform::from_translation((1234.5, 678.25, 0.0)),
            pixel_perfect * 1.7,
            PixelCamera::DEFAULT_FOVY,
        );

        task_context::with_context(task_context(), async {
            let mut camera = CameraPresentation::new(start);
            camera.set_desired(Some(end));

            let frame = begin_frame();
            camera.synchronize(CameraPresentationMode::Animate);
            let animation_start = task_context::animation_time();
            drop(frame.submission::<SceneChange>());

            let mut frame = begin_frame();
            frame.upgrade_to_refresh_cycle(animation_start + structural_animation::DURATION);
            let _ = camera.present();
            camera.synchronize(CameraPresentationMode::Freeze);
            camera.synchronize(CameraPresentationMode::Animate);
            assert!(camera.is_synchronized(CameraPresentationMode::Snap));
            drop(frame.submission::<SceneChange>());
        })
        .await;
    }

    fn task_context() -> TaskContext {
        TaskContext::new(
            AnyCollector::for_type::<SceneChange>(),
            AnimationCoordinator::new(),
            MovementRuntime::default(),
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        )
    }
}
