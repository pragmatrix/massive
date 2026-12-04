use anyhow::Result;

use massive_geometry::PixelCamera;
use massive_motion::Instant;
use massive_scene::SceneChangeSet;

use crate::{RenderPacing, RenderTarget};

/// Rationale: This was introduced at a time camera updates were separate from scene changes,
/// leading to synchronization issues (or multiple redraws that were not needed).
///
/// So the intent here is to gather everything the renderer needs to know for an update and process
/// it all at once.
#[must_use]
#[derive(Debug)]
pub struct RenderSubmission {
    pub changes: SceneChangeSet,
    pub pacing: RenderPacing,
    /// `None` when the camera did not change, and the renderer then keeps the last one it received.
    pub camera_update: Option<CameraUpdate>,
    /// The animation time of the cycle that built this submission. The renderer evaluates the
    /// structural animations at it, so they show the same instant as the submission's camera.
    pub animation_time: Instant,
}

impl RenderSubmission {
    pub fn new(changes: SceneChangeSet, pacing: RenderPacing, animation_time: Instant) -> Self {
        Self {
            changes,
            pacing,
            camera_update: None,
            animation_time,
        }
    }

    pub fn with_camera_update(mut self, camera_update: CameraUpdate) -> Self {
        self.camera_update = Some(camera_update);
        self
    }

    pub fn with_pacing(mut self, pacing: RenderPacing) -> Self {
        self.pacing = pacing;
        self
    }

    pub fn submit_to(self, target: &mut dyn RenderTarget) -> Result<()> {
        target.render(self)
    }
}

/// The camera a submission presents, together with the camera its animation heads for. The two
/// travel together because structural animations read both at the submission's animation time
/// (ADR 0050).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraUpdate {
    /// The camera shown at the submission's animation time.
    pub presented: PixelCamera,
    /// The camera the camera's animation ends at. Animations aim at where a location is shown once
    /// the camera has settled there, and end only once `presented` equals it.
    pub target: PixelCamera,
}
