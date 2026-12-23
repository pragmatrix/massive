//! A short-lived bundle of one animation cycle over the task's change queue.
//!
//! The [`AnimationCoordinator`] is owned by exactly one context (an instance or the application),
//! while the change queue is installed per task. The frame opens and closes the animation cycle
//! and drains the task's queue at submission time (ADR 0008). [`Frame::render_to`] and
//! [`Frame::render_submission`] expose the application task's scene queue.

use std::fmt;

use anyhow::Result;

use massive_animation::CycleEnd;
use massive_context::FrameCycle;
use massive_motion::Instant;
use massive_renderer::{RenderPacing, RenderSubmission, RenderTarget};
use massive_scene::SceneChange;
use massive_util::ChangeSet;

use crate::task_context;

/// The bounds a frame's change kind `C` must satisfy, stated once so generic code over
/// [`FrameSubmission`] can name them.
pub trait Change: From<SceneChange> + fmt::Debug + Send + 'static {}

impl<C> Change for C where C: From<SceneChange> + fmt::Debug + Send + 'static {}

#[derive(Debug)]
pub struct Frame {
    /// The frame cannot leave its task, because the cycle cannot.
    cycle: FrameCycle,
}

#[derive(Debug)]
pub struct FrameSubmission<C: Change> {
    changes: ChangeSet<C>,
    pacing: RenderPacing,
    /// The animation time of the frame's cycle.
    animation_time: Instant,
}

impl<C: Change> FrameSubmission<C> {
    pub fn into_parts(self) -> (ChangeSet<C>, RenderPacing) {
        (self.changes, self.pacing)
    }
}

impl<C: Change> FrameSubmission<C>
where
    SceneChange: From<C>,
{
    /// Render submission; only the application task's scene queue produces one,
    /// because only there `C = SceneChange`.
    pub fn into_render_submission(self) -> RenderSubmission {
        RenderSubmission::new(
            self.changes.map(SceneChange::from),
            self.pacing,
            self.animation_time,
        )
    }
}

/// Begin a frame, which owns the task's animation cycle until it is submitted or dropped.
///
/// The cycle's start time, and with it the frame's animation timestamp, is fixed here. A task
/// context must be installed. Panics when another frame of the task is still live.
#[track_caller]
pub fn begin_frame() -> Frame {
    Frame {
        cycle: FrameCycle::begin(),
    }
}

impl Frame {
    pub fn upgrade_to_refresh_cycle(&mut self, vblank_time: Instant) {
        self.cycle.upgrade_to_refresh_cycle(vblank_time);
    }

    /// Submit this frame's changes to `render_target` in one call: the application task's scene
    /// queue drained and rendered.
    pub fn render_to(self, render_target: &mut dyn RenderTarget) -> Result<()> {
        render_target.render(self.render_submission())
    }

    /// The application task's render submission.
    pub fn render_submission(self) -> RenderSubmission {
        self.submission::<SceneChange>().into_render_submission()
    }

    /// End the animation cycle and drain the task's change queue into a submission of the
    /// change kind `C`.
    pub fn submission<C: Change>(self) -> FrameSubmission<C> {
        let (animation_time, cycle_end) = self.cycle.end();

        FrameSubmission {
            changes: task_context::take_changes::<C>(),
            pacing: pacing_for(cycle_end),
            animation_time,
        }
    }
}

/// The pacing a cycle end asks of the next frame.
///
/// [`CycleEnd`] is animation vocabulary and [`RenderPacing`] render-target vocabulary, so the
/// mapping lives here, with the frame that submits under it. Instance teardown maps its detached
/// cycle end the same way: the last pacing of the instance is the pacing its final submission
/// carries.
pub fn pacing_for(cycle_end: CycleEnd) -> RenderPacing {
    match cycle_end {
        CycleEnd::Animating => RenderPacing::Smooth,
        CycleEnd::Settled => RenderPacing::Fast,
    }
}
