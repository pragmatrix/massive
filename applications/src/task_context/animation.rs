//! The task's animation world: the frame-cycle protocol, movement mounting, and the traits that
//! animate values on the task's clock.
//!
//! Crate-only on purpose (ADR 0008): animation access is gated on a live frame, so the witness
//! that carries the gate must not be reachable by consumers.

use std::any::Any;
use std::marker::PhantomData;
use std::panic::Location;
use std::time::Duration;

use massive_animation::{
    AnimationCoordinator, AnimationMode, CycleEnd, Movement, MovementInstance, MovementRuntime,
    TimeScale,
};
use massive_motion::{
    Animated, AnimationAllocation, AnimationAllocator, AnimationProgress, Instant, Interpolatable,
    Interpolation,
};

use super::ANIMATION;

/// The task's animation world, gated by the frame witness.
#[derive(Debug)]
pub struct AnimationState {
    coordinator: AnimationCoordinator,
    movement: MovementRuntime,
    /// Public so [`Frame`](crate::Frame) releases its own witness under the borrow it already
    /// holds; the crate-only module keeps it out of consumer reach.
    pub witness: Option<FrameWitness>,
}

impl AnimationState {
    pub fn new(coordinator: AnimationCoordinator, movement: MovementRuntime) -> Self {
        Self {
            coordinator,
            movement,
            witness: None,
        }
    }

    pub fn assert_frame_live(&self) {
        if self.witness.is_none() {
            panic!(
                "animation state is only accessible inside a frame: no frame is live, \
                 call begin_frame() first"
            );
        }
    }

    /// Whether an animation cycle is open. A frame's cycle stays open from `begin_frame()` until
    /// its submission, so the frame's drop reads an open cycle as a missing submission.
    pub fn is_cycle_open(&self) -> bool {
        self.coordinator.cycle_time().is_some()
    }

    /// Flush queued movement actions, then close the cycle and report how it ended.
    ///
    /// Actions are flushed first: completion events arrive during refresh cycles and may queue
    /// successor actions, which must not wait for an unrelated event.
    pub fn flush_and_end_cycle(&mut self) -> CycleEnd {
        self.movement.run_actions(&mut self.coordinator);
        self.coordinator.end_cycle()
    }
}

/// Proof that a frame is live and the task's animation state may be accessed.
///
/// Records the creation site, so the panic for a second live `begin_frame()` names both frames.
#[derive(Debug)]
pub struct FrameWitness {
    created_at: &'static Location<'static>,
}

/// The current frame's animation timestamp: the cycle's start time.
pub fn animation_time() -> Instant {
    with_frame_animation(|animation| animation.animation_time())
}

/// Allocates an animation duration on the current frame's clock, or returns
/// [`AnimationAllocation::Snap`] inside a snap scope.
pub fn allocate_animation_time(duration: Duration) -> AnimationAllocation {
    with_animation_state(|state| {
        match state.coordinator.animation_mode() {
            AnimationMode::Animate => state.assert_frame_live(),
            // A snap reads no clock, so it needs no live frame. Only tests snap outside a frame.
            AnimationMode::Snap => {}
        }
        state.coordinator.allocate_animation_time(duration)
    })
}

/// Opens a snap scope of the current task, which snaps every allocation of animation time until
/// it drops (see [`SnapScope`]). It needs no live frame.
pub fn snap_scope() -> SnapScope {
    with_animation_state(|state| state.coordinator.begin_snap_scope());
    SnapScope {
        _not_send_sync: PhantomData,
    }
}

/// Returns whether what the current task sets now animates, or snaps because a snap scope is
/// open. It needs no live frame.
pub fn animation_mode() -> AnimationMode {
    with_animation_state(|state| state.coordinator.animation_mode())
}

/// Snaps every allocation of animation time in the task that opened it until it is dropped
/// (ADR 0052).
///
/// While the scope is open, a motion that allocates its time shows its target at once and
/// allocates none, so the task runs no refresh cycles for it.
///
/// A motion already running on a value the scope sets ends, unless it already heads for the new
/// target. Other running motions keep running, even those of the same movement.
///
/// A movement's modification snaps when the task queues it while the scope is open, whenever the
/// runtime runs it. A movement whose motions all start inside the scope emits no completion event,
/// because none of them runs.
///
/// The scope belongs to the task that opened it and must be dropped there.
#[must_use]
#[derive(Debug)]
pub struct SnapScope {
    // Dropped in another task, the scope would end that task's snap scope. The raw-pointer
    // PhantomData makes `SnapScope` `!Send` and `!Sync`, so it stays in its task.
    _not_send_sync: PhantomData<*const ()>,
}

impl Drop for SnapScope {
    fn drop(&mut self) {
        with_animation_state(|state| state.coordinator.end_snap_scope());
    }
}

/// Queues a movement's modifications in the current task, so that a snap scope of the task covers
/// those queued inside it (see [`SnapScope`]).
pub trait TaskMovement<T> {
    /// Queues a closure that mutates the movement's value and may start motions, which snap if the
    /// current task has a snap scope open now, whenever the closure runs.
    ///
    /// It reads the task's animation state, so a movement's modifier or apply closure, which runs
    /// while that state is borrowed, must not call it.
    fn modify(
        &self,
        modifier: impl FnOnce(&mut T, &mut dyn AnimationAllocator) + Send + Sync + 'static,
    );
}

impl<T> TaskMovement<T> for Movement<T>
where
    T: Any + Send + Sync,
{
    fn modify(
        &self,
        modifier: impl FnOnce(&mut T, &mut dyn AnimationAllocator) + Send + Sync + 'static,
    ) {
        self.queue_modification(animation_mode(), modifier);
    }
}

/// Animates and reads a value on the current task's animation clock, so the call site names no
/// allocator. Inside a snap scope, `animate` shows the target at once.
pub trait TaskAnimated<T> {
    /// Animate the value to `target` over `duration`, allocating the start time from the task's
    /// frame. Inside a snap scope, the value shows `target` at once. A target the value already
    /// heads for is skipped, as [`Animated::animate_with`] explains.
    fn animate(&mut self, target: T, duration: Duration, interpolation: Interpolation);

    /// Advance the animation to the task's current animation time and read the value.
    fn proceed(&mut self) -> &T;
}

impl<T> TaskAnimated<T> for Animated<T>
where
    T: Send + Interpolatable + PartialEq + 'static,
{
    fn animate(&mut self, target: T, duration: Duration, interpolation: Interpolation) {
        self.animate_with(&mut TaskAnimationAllocator, target, duration, interpolation);
    }

    fn proceed(&mut self) -> &T {
        Animated::proceed_with(self, animation_time())
    }
}

/// Allocates animation time on the current task's frame, so that [`TaskAnimated::animate`] keeps
/// the rules of [`Animated::animate_with`] instead of repeating them.
#[derive(Debug)]
struct TaskAnimationAllocator;

impl AnimationAllocator for TaskAnimationAllocator {
    fn allocate_animation_time(&mut self, duration: Duration) -> AnimationAllocation {
        allocate_animation_time(duration)
    }
}

/// Create and advance a [`TimeScale`] on the current task's frame clock.
///
/// The explicit twins [`TimeScale::new_with`] and [`TimeScale::scale_seconds_with`] take the
/// timestamp.
pub trait TaskTimeScale {
    /// Create a [`TimeScale`] whose first update cycle starts in the current frame.
    fn new() -> Self;

    /// Scale a value that is relative to seconds by the current frame's elapsed time.
    fn scale_seconds(&mut self) -> f64;
}

impl TaskTimeScale for TimeScale {
    fn new() -> Self {
        TimeScale::new_with(animation_time())
    }

    fn scale_seconds(&mut self) -> f64 {
        TimeScale::scale_seconds_with(self, animation_time())
    }
}

/// Mutably access the current task's animation coordinator. Requires a live frame.
///
/// The frame witness is the only gate on animation state, so this panics without one.
/// [`end_frame_cycle_detached`] and [`with_animation_and_movement`] are the frame-free alternatives.
pub fn with_frame_animation<R>(f: impl FnOnce(&mut AnimationCoordinator) -> R) -> R {
    with_animation_state(|state| {
        state.assert_frame_live();
        f(&mut state.coordinator)
    })
}

/// Mutably access the current task's animation coordinator and movement runtime together, without
/// requiring a live frame.
pub fn with_animation_and_movement<R>(
    f: impl FnOnce(&mut AnimationCoordinator, &mut MovementRuntime) -> R,
) -> R {
    with_animation_state(|state| f(&mut state.coordinator, &mut state.movement))
}

/// End the current frame's animation cycle and return its animation time and how it ended.
///
/// The time is read before the cycle closes, under the same borrow.
pub fn end_frame_cycle() -> (Instant, CycleEnd) {
    with_animation_state(|state| {
        state.assert_frame_live();
        let animation_time = state.coordinator.animation_time();
        (animation_time, state.flush_and_end_cycle())
    })
}

/// Ends the current animation cycle without a frame, for instance teardown.
///
/// Teardown runs after the run loop has returned, so normally no frame is live. It does not
/// check for one, because during a panic unwind a frame can still be held, and teardown runs in a
/// `Drop`, where a second panic would abort.
pub fn end_frame_cycle_detached() -> CycleEnd {
    with_animation_state(AnimationState::flush_and_end_cycle)
}

/// Acquire the frame witness and begin the animation cycle: the one opener of a frame.
///
/// Returns where the blocking frame was begun if one is already live.
pub fn begin_frame_cycle(
    created_at: &'static Location<'static>,
) -> Result<(), &'static Location<'static>> {
    with_animation_state(|state| {
        if let Some(witness) = &state.witness {
            return Err(witness.created_at);
        }
        state.witness = Some(FrameWitness { created_at });
        state.coordinator.begin_cycle();
        Ok(())
    })
}

pub fn movement<T, F>(value: T, apply_animations: F) -> TaskMovementBuilder<T, F>
where
    T: Any + Send + Sync,
    F: FnMut(&mut T, AnimationProgress) + Send + Sync + 'static,
{
    TaskMovementBuilder {
        value,
        apply_animations,
        completion_event: None,
    }
}

/// Configuration for a movement that has not yet been mounted.
#[must_use]
pub struct TaskMovementBuilder<T, F> {
    value: T,
    apply_animations: F,
    completion_event: Option<Box<dyn FnMut() -> Box<dyn Any + Send> + Send + Sync + 'static>>,
}

impl<T, F> TaskMovementBuilder<T, F> {
    pub fn completion_event<E, G>(mut self, mut completion_event: G) -> Self
    where
        E: Any + Send,
        G: FnMut() -> E + Send + Sync + 'static,
    {
        self.completion_event = Some(Box::new(move || Box::new(completion_event())));
        self
    }
}

impl<T, F> TaskMovementBuilder<T, F>
where
    T: Any + Send + Sync,
    F: FnMut(&mut T, AnimationProgress) + Send + Sync + 'static,
{
    pub fn mount(self) -> Movement<T> {
        let Self {
            value,
            apply_animations,
            completion_event,
        } = self;

        // Mounting needs no frame, because it happens at presenter construction, before any frame
        // exists. It touches only the movement runtime's action inbox.
        with_animation_state(|state| {
            state.movement.mount(MovementInstance::new(
                value,
                apply_animations,
                completion_event,
            ))
        })
    }
}

/// Mutably borrow the task's animation state, panicking on re-entry.
pub fn with_animation_state<R>(f: impl FnOnce(&mut AnimationState) -> R) -> R {
    ANIMATION.with(|state| {
        let mut state = state
            .try_borrow_mut()
            .unwrap_or_else(|_| panic!("task_context animation state was re-entered"));
        f(&mut state)
    })
}
