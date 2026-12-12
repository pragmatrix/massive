use anyhow::Result;

use massive_geometry::Transform;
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

/// The view transforms of the camera a submission presents and of the camera its animation heads
/// for. The two travel together because structural animations read both at the submission's
/// animation time (ADR 0050).
///
/// Views and not cameras travel, so the camera has settled exactly when the two are equal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraUpdate {
    /// The view shown at the submission's animation time.
    pub presented_view: Transform,
    /// The view the camera's animation ends at. Animations aim at where a location is shown once
    /// the camera has settled there, and end only once `presented_view` equals it.
    pub target_view: Transform,
}

impl CameraUpdate {
    /// Checks whether the camera has settled at its target.
    pub fn is_settled(&self) -> bool {
        self.presented_view == self.target_view
    }
}
