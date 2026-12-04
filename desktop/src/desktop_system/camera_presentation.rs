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

/// The camera's desired view, its animation, and its presentation mode (ADR 0050).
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
    /// Where the presentation ends once its animation settles, or the frozen view. A settled
    /// camera presents it as is, free of drift from a round trip through its view transform.
    target: PixelCamera,
}

/// Whether synchronizing the camera snapped it. The desktop then snaps every location below its
/// root, because the animations aimed at where the camera was heading.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraSynchronization {
    Snapped,
    Unchanged,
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
    pub fn synchronize(&mut self, mode: CameraPresentationMode) -> CameraSynchronization {
        let synchronization = match (mode, self.desired) {
            (CameraPresentationMode::Animate, Some(desired)) => {
                self.target = desired;
                self.view.animate_if_changed(
                    desired.view_transform(),
                    structural_animation::DURATION,
                    structural_animation::INTERPOLATION,
                );
                CameraSynchronization::Unchanged
            }
            (CameraPresentationMode::Snap, Some(desired)) => {
                self.target = desired;
                self.view.snap(desired.view_transform());
                CameraSynchronization::Snapped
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
                CameraSynchronization::Unchanged
            }
            _ => CameraSynchronization::Unchanged,
        };
        debug_assert_eq!(
            *self.view.target(),
            self.target.view_transform(),
            "the camera's view must head toward the view of its target"
        );
        synchronization
    }

    /// Whether synchronizing in `mode` would leave the presented camera as it is. A gesture freezes
    /// the camera behind its desired view, so the transaction after it has to synchronize even when
    /// the desired view stays the same.
    pub fn is_synchronized(&self, mode: CameraPresentationMode) -> bool {
        match mode {
            CameraPresentationMode::Animate => {
                self.desired.is_none_or(|desired| desired == self.target)
            }
            CameraPresentationMode::Snap => {
                !self.view.is_animating()
                    && self.desired.is_none_or(|desired| desired == self.target)
            }
            CameraPresentationMode::Freeze => !self.view.is_animating(),
        }
    }

    /// Advance the camera's animation to the current cycle's animation time and return the
    /// presented camera with its target. Requires a live frame.
    pub fn present(&mut self) -> CameraUpdate {
        let view = *self.view.proceed();
        CameraUpdate {
            presented: self.presented_at(view),
            target: self.target,
        }
    }

    /// The camera presented at the latest [`Self::present`].
    #[cfg(test)]
    pub fn presented(&self) -> PixelCamera {
        self.presented_at(*self.view.latest())
    }

    /// The camera the presentation ends at once its animation finished.
    pub fn target(&self) -> &PixelCamera {
        &self.target
    }

    fn presented_at(&self, view: Transform) -> PixelCamera {
        if self.view.is_animating() {
            PixelCamera::from_view_transform(view, PixelCamera::DEFAULT_FOVY)
        } else {
            self.target
        }
    }
}
