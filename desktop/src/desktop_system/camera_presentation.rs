use massive_geometry::PixelCamera;

use crate::structural_animator;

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

/// Coordinates the camera's desired view and presentation mode with the structural animator
/// (ADR 0049).
#[derive(Debug)]
pub struct CameraPresentation {
    desired: Option<PixelCamera>,
    /// The camera the presentation ends at once its animation settles, or the frozen view.
    target: PixelCamera,
}

impl CameraPresentation {
    pub fn new(initial: PixelCamera) -> Self {
        Self {
            desired: None,
            target: initial,
        }
    }

    pub fn set_desired(&mut self, desired: Option<PixelCamera>) {
        self.desired = desired;
    }

    pub fn synchronize(&mut self, mode: CameraPresentationMode) {
        match mode {
            CameraPresentationMode::Animate => {
                if let Some(desired) = self.desired {
                    self.target = desired;
                    structural_animator::animate_camera(desired);
                }
            }
            CameraPresentationMode::Snap => {
                if let Some(desired) = self.desired {
                    self.target = desired;
                    structural_animator::snap_camera(desired);
                }
            }
            CameraPresentationMode::Freeze => {
                if structural_animator::camera_is_animating() {
                    self.target = structural_animator::presented_camera();
                    structural_animator::freeze_camera();
                }
            }
        }
    }

    /// Whether synchronizing in `mode` would leave the presented camera as it is. A gesture freezes
    /// the camera behind its desired view, so the transaction after it has to synchronize even when
    /// the desired view stays the same.
    pub fn is_synchronized(&self, mode: CameraPresentationMode) -> bool {
        let at_desired = self.desired.is_none_or(|desired| desired == self.target);
        let animating = structural_animator::camera_is_animating();
        match mode {
            CameraPresentationMode::Animate => at_desired,
            CameraPresentationMode::Snap => at_desired && !animating,
            CameraPresentationMode::Freeze => !animating,
        }
    }

    /// The camera the structural animator last applied.
    pub fn presented(&self) -> PixelCamera {
        structural_animator::presented_camera()
    }

    /// The camera the presentation ends at once its animation finished.
    pub fn target(&self) -> &PixelCamera {
        &self.target
    }
}
