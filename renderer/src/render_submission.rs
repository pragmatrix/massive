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
    /// The camera presented at the submission's animation time. `None` when the submitter leaves the
    /// camera alone, as the shell does for an instance's own window, and the renderer keeps its
    /// current one.
    pub camera: Option<PixelCamera>,
    /// The animation time of the cycle that built this submission. The renderer evaluates the
    /// structural animations at it, so they show the same instant as the submission's camera.
    pub animation_time: Instant,
}

impl RenderSubmission {
    pub fn new(changes: SceneChangeSet, pacing: RenderPacing, animation_time: Instant) -> Self {
        Self {
            changes,
            pacing,
            camera: None,
            animation_time,
        }
    }

    pub fn with_camera(mut self, camera: PixelCamera) -> Self {
        self.camera = Some(camera);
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
