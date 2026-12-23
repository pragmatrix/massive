use std::marker::PhantomData;
use std::panic::Location;

use log::error;

use massive_animation::CycleEnd;
use massive_motion::Instant;

use crate::animation::{
    begin_frame_cycle, end_frame_cycle, with_animation_state, with_frame_animation,
};

/// Keeps the animation cycle of the current task open for one frame.
///
/// A task has at most one, and only its owner can end the cycle it opened. Dropping it without
/// [`FrameCycle::end`] ends the cycle too and logs an error.
#[must_use]
#[derive(Debug)]
pub struct FrameCycle {
    created_at: &'static Location<'static>,
    // It owns its task's frame witness and releases it on drop. A witness must never be released on
    // behalf of another task, so the raw pointer makes the type neither `Send` nor `Sync`.
    _not_send_sync: PhantomData<*mut ()>,
}

impl FrameCycle {
    /// Opens the animation cycle of the current task, which fixes the frame's animation time.
    ///
    /// Panics when the task has no context, and when another frame of the task is still live. The
    /// panic names where both began.
    #[track_caller]
    pub fn begin() -> Self {
        let created_at = Location::caller();

        // The returned site names the blocking frame so both frames appear in the panic.
        if let Err(live_at) = begin_frame_cycle(created_at) {
            panic!(
                "begin_frame() attempted at {}:{}:{} while a frame begun at {}:{}:{} is still \
                 live (a frame must be submitted before the next one opens)",
                created_at.file(),
                created_at.line(),
                created_at.column(),
                live_at.file(),
                live_at.line(),
                live_at.column(),
            );
        }

        Self {
            created_at,
            _not_send_sync: PhantomData,
        }
    }

    /// Turns the cycle into a refresh cycle, whose animation time is `vblank_time`.
    pub fn upgrade_to_refresh_cycle(&mut self, vblank_time: Instant) {
        with_frame_animation(|animation| animation.upgrade_to_refresh_cycle(vblank_time));
    }

    /// Runs the queued movement modifications and ends the cycle. Returns its animation time and
    /// how it ended.
    pub fn end(self) -> (Instant, CycleEnd) {
        end_frame_cycle()
    }
}

impl Drop for FrameCycle {
    // Release-only, unconditionally: frames are legitimately dropped unsubmitted on the normal
    // quit paths (e.g. the desktop's CloseRequested return, which then opens further frames
    // during shutdown), so a missing submit must never poison the witness for the next frame —
    // nor leak this frame's open cycle into the next frame's start time.
    fn drop(&mut self) {
        // Only `end` closes the frame's cycle, so a cycle that is still open marks the frame as
        // dropped unsubmitted. One borrow closes it and releases the witness.
        with_animation_state(|state| {
            if state.is_cycle_open() {
                state.flush_and_end_cycle();
                error!(
                    "Frame was dropped without being submitted: {}:{}:{}",
                    self.created_at.file(),
                    self.created_at.line(),
                    self.created_at.column(),
                );
            }
            state.witness = None;
        });
    }
}
