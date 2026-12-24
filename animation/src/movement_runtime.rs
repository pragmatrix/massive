//! Long-lived, type-erased animations that outlive a single frame.
//!
//! A [`Movement`] owns a value of type `T` and a closure that applies animation progress to it.
//! It is mounted into a [`MovementRuntime`] and driven across many frames, unlike the
//! frame-scoped animations created directly on a `Frame`.
//!
//! # Lifecycle
//!
//! - **Mount**: [`MovementInstance`] stores a value, apply closure, and optional completion event;
//!   [`MovementRuntime::mount`] registers it and returns a [`Movement`] handle.
//! - **Modify**: [`Movement::queue_modification`] queues a closure that mutates the value and may
//!   start animations. The closure receives an [`AnimationAllocator`] that records the movement's
//!   ending time (the latest end across all its animations). Right after the closure ran, the
//!   runtime applies the movement once more, at the cycle's animation time. This puts the new
//!   value on screen in the same frame (see [`MovementRuntime::run_actions`]).
//! - **Animate**: [`MovementRuntime::apply_animations`] advances every movement with a pending
//!   ending time each cycle, until the first cycle at or past that time. It then clears the
//!   ending time and emits the movement's completion event, if any.
//! - **Snap**: A modification queued with [`AnimationMode::Snap`] snaps the motions it
//!   starts. Such a motion shows its target at once and allocates no animation time. The caller
//!   picks the mode when it queues the modification, because the runtime may run it after the
//!   caller's snap scope has ended.
//! - **Drop**: Dropping the [`Movement`] handle queues a `Drop` action that unregisters it.
//!   [`Movement::release_when_settled`] defers that until the movement's animations have ended.
//!
//! # Concurrency model
//!
//! Actions are queued into a shared inbox (via `Arc<Mutex<Vec<_>>>`) from any thread, then drained
//! on the runtime's thread by [`MovementRuntime::run_actions`]. The runtime owns the movement
//! values, so the apply closures and the value type `T` must be `Send + Sync`. The [`Movement`]
//! handle is only an opaque identity; it never dereferences the value.
//!
//! # Completion events
//!
//! A movement's completion callback produces a type-erased event when its animations finish. The
//! runtime returns these from
//! [`MovementRuntime::apply_animations`]; the caller downcasts them to its own event type. This is
//! how a movement signals that it has stopped, so callers do not need to track animation activity
//! themselves.

use std::any::Any;
use std::cmp::max;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::sync::Arc;
use std::time::Duration;

use massive_motion::{AnimationAllocation, AnimationAllocator, AnimationProgress, Instant};
use parking_lot::Mutex;

use crate::{AnimationCoordinator, AnimationMode, CycleEnd};

pub struct MovementRuntime {
    movements: HashMap<MovementReference, MountedMovement>,
    /// The number of movements mounted so far. It identifies the next one.
    mounted_count: u64,
    action_inbox: Arc<Mutex<Vec<MovementAction>>>,
    // Reused while draining the inbox so recurring actions retain their allocation capacity.
    actions: Vec<MovementAction>,
}

impl fmt::Debug for MovementRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Movements")
            .field("count", &self.movements.len())
            .finish()
    }
}

impl Default for MovementRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl MovementRuntime {
    pub fn new() -> Self {
        Self {
            movements: Default::default(),
            mounted_count: 0,
            action_inbox: Arc::new(Mutex::new(Vec::new())),
            actions: Vec::new(),
        }
    }

    /// Mount a fully configured movement instance and return its handle.
    pub fn mount<T, F>(&mut self, instance: MovementInstance<T, F>) -> Movement<T>
    where
        T: Any + Send + Sync,
        F: FnMut(&mut T, AnimationProgress) + Send + Sync + 'static,
    {
        let instance = Box::new(instance);
        let reference = Movement::new(
            MovementReference(self.mounted_count),
            self.action_inbox.clone(),
        );
        self.mounted_count += 1;
        self.movements.insert(
            reference.instance,
            MountedMovement {
                movement: instance,
                activity: Activity::Idle,
            },
        );

        reference
    }

    /// Drain the action inbox and run each queued action.
    ///
    /// Call this once per cycle, after animations have been applied, so that actions queued by
    /// completion events take effect in the same cycle.
    ///
    /// After a modify, the runtime applies the movement right away, at the cycle's animation time.
    /// A modify only changes the movement's value. Otherwise only refresh cycles,
    /// which follow the display refresh, write a movement's value to the scene. Without the extra
    /// apply, a modify would show up one frame late. A modify that changes the value without
    /// starting an animation would never show up, because nothing would schedule the movement for a
    /// refresh cycle.
    ///
    /// Showing a modify one frame late becomes visible when the task also writes a scene object
    /// directly in the same transaction. A movement drawn relative to that object has to show its
    /// new value in the same frame, or it lags one frame behind.
    ///
    /// The extra apply does not move running animations forward, because an event processing
    /// cycle keeps the animation time of the cycle before it while animations run
    /// ([`AnimationCoordinator::begin_cycle`]).
    ///
    /// As a consequence, a movement's apply closure runs after every modify, also when no
    /// animation is running, and it has to handle that case. The extra apply often produces the
    /// values that are already shown. Writing them with `update_if_changed` avoids submitting
    /// unchanged values to the scene again.
    pub fn run_actions(&mut self, coordinator: &mut AnimationCoordinator) {
        mem::swap(&mut self.actions, &mut *self.action_inbox.lock());
        // There is no current cycle only when an instance flushes its actions during teardown. No
        // frame follows in which an animation could run, so its modifies snap, and they are not
        // applied, because nothing is shown any more.
        let cycle_time = coordinator.cycle_time();

        for action in self.actions.drain(..) {
            match action {
                MovementAction::Modify {
                    movement,
                    modifier,
                    mode,
                } => {
                    if let Some(instance) = self.movements.get_mut(&movement) {
                        let mode = match cycle_time {
                            Some(_) => mode,
                            None => AnimationMode::Snap,
                        };
                        let mut allocator = MovementAnimationAllocator {
                            coordinator,
                            activity: &mut instance.activity,
                            mode,
                        };
                        modifier(instance.movement.as_any_mut(), &mut allocator);
                        if let Some(time) = cycle_time {
                            instance
                                .movement
                                .apply_animations(AnimationProgress::Proceed(time));
                        }
                    }
                }
                MovementAction::Release(reference, kept) => {
                    let Some(instance) = self.movements.get_mut(&reference) else {
                        continue;
                    };
                    match instance.activity {
                        Activity::Idle => {
                            self.movements.remove(&reference);
                        }
                        Activity::Animating(until) => {
                            instance.activity = Activity::Settling { until, _kept: kept };
                        }
                        Activity::Settling { .. } => panic!("a movement is released once"),
                    }
                }
                MovementAction::Drop(reference) => {
                    // The handle that `release_when_settled` consumed queues this after its
                    // `Release`. A settling movement stays until its animations end.
                    if self.movements.get(&reference).is_some_and(|instance| {
                        !matches!(instance.activity, Activity::Settling { .. })
                    }) {
                        self.movements.remove(&reference);
                    }
                }
            }
        }
    }

    /// Runs all queued actions, then ends the cycle and returns how it ended.
    ///
    /// The actions run first, because completion events arrive during refresh cycles and may queue
    /// successor actions, which must not wait for an unrelated event.
    pub fn flush_and_end_cycle(&mut self, coordinator: &mut AnimationCoordinator) -> CycleEnd {
        self.run_actions(coordinator);
        coordinator.end_cycle()
    }

    /// Advance all animating movements to the given instant.
    ///
    /// Returns the completion events of movements that reached their ending time this cycle. A
    /// movement stops being advanced once its ending time is reached, so callers can rely on the
    /// completion event (rather than external activity tracking) to know when it has stopped.
    pub fn apply_animations(&mut self, instant: Instant) -> Vec<Box<dyn Any + Send>> {
        let mut events = Vec::new();
        let mut settled = Vec::new();
        for (reference, movement) in &mut self.movements {
            let ending_time = match movement.activity {
                Activity::Idle => continue,
                Activity::Animating(until) | Activity::Settling { until, .. } => until,
            };

            movement
                .movement
                .apply_animations(AnimationProgress::Proceed(instant));

            // Keep applying through the first cycle at or past the movement end, then stop.
            if instant >= ending_time {
                if let Activity::Settling { .. } = movement.activity {
                    settled.push(*reference);
                }
                movement.activity = Activity::Idle;
                if let Some(event) = movement.movement.completion_event() {
                    events.push(event);
                }
            }
        }
        for reference in settled {
            self.movements.remove(&reference);
        }

        events
    }
}

#[must_use]
#[derive(Debug)]
pub struct Movement<T> {
    instance: MovementReference,
    actions_inbox: Arc<Mutex<Vec<MovementAction>>>,
    marker: PhantomData<fn(T)>,
}

impl<T> Movement<T> {
    fn new(instance: MovementReference, actions_inbox: Arc<Mutex<Vec<MovementAction>>>) -> Self {
        Self {
            instance,
            actions_inbox,
            marker: PhantomData,
        }
    }

    /// Queue a closure that mutates the movement's value and may start animations.
    ///
    /// The closure runs on the runtime's thread during the next [`MovementRuntime::run_actions`].
    /// Animations started here are tracked against the movement's ending time, or snap when
    /// `mode` is [`AnimationMode::Snap`].
    pub fn queue_modification(
        &self,
        mode: AnimationMode,
        modifier: impl FnOnce(&mut T, &mut dyn AnimationAllocator) + Send + Sync + 'static,
    ) where
        T: Any + Send + Sync,
    {
        self.actions_inbox.lock().push(MovementAction::Modify {
            movement: self.instance,
            modifier: Box::new(move |value, context| {
                let value = value
                    .downcast_mut::<T>()
                    .expect("movement reference has the wrong value type");
                modifier(value, context);
            }),
            mode,
        });
    }

    /// Drops the handle, but keeps the movement and `keep` until its running animations have
    /// ended. Its completion event, if it has one, still arrives then.
    ///
    /// A presenter that is removed while it fades out passes the scene objects its movement does
    /// not own as `keep`, so they stay visible until the fade has ended.
    pub fn release_when_settled(self, keep: impl Any + Send + Sync) {
        self.actions_inbox
            .lock()
            .push(MovementAction::Release(self.instance, Box::new(keep)));
    }
}

impl<T> Drop for Movement<T> {
    fn drop(&mut self) {
        self.actions_inbox
            .lock()
            .push(MovementAction::Drop(self.instance));
    }
}

/// Identifies a mounted movement. The runtime never gives the same reference to two movements, so
/// an action that arrives after its movement is gone finds nothing.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
struct MovementReference(u64);

trait AnimatableMovement: Any + Send + Sync {
    fn as_any_mut(&mut self) -> &mut (dyn Any + Send);

    fn apply_animations(&mut self, progress: AnimationProgress);

    fn completion_event(&mut self) -> Option<Box<dyn Any + Send>>;
}

struct MountedMovement {
    movement: Box<dyn AnimatableMovement>,
    activity: Activity,
}

/// Whether a mounted movement animates, and whether its handle still owns it. A released movement
/// that does not animate is dropped at once, so it has no state of its own.
enum Activity {
    Idle,
    /// Animates until the instant, the latest end of its animations.
    Animating(Instant),
    /// Animates until `until`, after [`Movement::release_when_settled`] gave up its handle. It is
    /// dropped then, together with what it keeps.
    Settling {
        until: Instant,
        /// Held only so that it is dropped with the movement.
        _kept: Box<dyn Any + Send + Sync>,
    },
}

impl Activity {
    /// Extends the animating time to at least `end`. A settling movement stays settling.
    fn animate_until(&mut self, end: Instant) {
        match self {
            Self::Idle => *self = Self::Animating(end),
            Self::Animating(until) | Self::Settling { until, .. } => *until = max(*until, end),
        }
    }
}

pub struct MovementInstance<T, F> {
    value: T,
    apply_animations: F,
    completion_event: Option<Box<dyn FnMut() -> Box<dyn Any + Send> + Send + Sync>>,
}

impl<T, F> MovementInstance<T, F> {
    pub fn new(
        value: T,
        apply_animations: F,
        completion_event: Option<Box<dyn FnMut() -> Box<dyn Any + Send> + Send + Sync>>,
    ) -> Self {
        Self {
            value,
            apply_animations,
            completion_event,
        }
    }
}

impl<T, F> AnimatableMovement for MovementInstance<T, F>
where
    T: Any + Send + Sync,
    F: FnMut(&mut T, AnimationProgress) + Send + Sync + 'static,
{
    fn as_any_mut(&mut self) -> &mut (dyn Any + Send) {
        &mut self.value
    }

    fn apply_animations(&mut self, progress: AnimationProgress) {
        (self.apply_animations)(&mut self.value, progress);
    }

    fn completion_event(&mut self) -> Option<Box<dyn Any + Send>> {
        self.completion_event
            .as_mut()
            .map(|completion_event| completion_event())
    }
}

/// Allocates the animation time of one modification at the coordinator and tracks the
/// movement's ending time.
struct MovementAnimationAllocator<'a> {
    coordinator: &'a mut AnimationCoordinator,
    activity: &'a mut Activity,
    mode: AnimationMode,
}

impl AnimationAllocator for MovementAnimationAllocator<'_> {
    fn allocate_animation_time(&mut self, duration: Duration) -> AnimationAllocation {
        match self.mode {
            AnimationMode::Animate => {
                let start = self.coordinator.allocate_animation_start(duration);
                self.activity.animate_until(start + duration);
                AnimationAllocation::Animate(start)
            }
            AnimationMode::Snap => AnimationAllocation::Snap,
        }
    }
}

type ModifyMovement =
    Box<dyn FnOnce(&mut (dyn Any + Send), &mut dyn AnimationAllocator) + Send + Sync>;

enum MovementAction {
    Modify {
        movement: MovementReference,
        modifier: ModifyMovement,
        mode: AnimationMode,
    },
    /// Keeps the movement and the boxed value until its animations have ended, even though the
    /// handle drops.
    Release(MovementReference, Box<dyn Any + Send + Sync>),
    Drop(MovementReference),
}

impl fmt::Debug for MovementAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Modify { .. } => formatter.write_str("Modify"),
            Self::Release(_, _) => formatter.write_str("Release"),
            Self::Drop(_) => formatter.write_str("Drop"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use massive_motion::{Animated, Interpolation, MotionProfile};

    const MOTION_PROFILE: MotionProfile =
        MotionProfile::new(Duration::from_secs(1), Interpolation::Linear);

    /// A modify reaches the scene in the same flush that runs it. A value change without an
    /// animation is shown, although no animation would ever apply it. A newly started animation
    /// is shown at its start value and keeps running, so nothing is finished as with a snap. When
    /// a running animation gets a new target in a later event processing cycle, the movement is
    /// shown as it was last applied, not moved forward to that cycle's time.
    #[test]
    fn modified_movements_are_drawn_in_the_same_flush() {
        let mut coordinator = AnimationCoordinator::new();
        let mut runtime = MovementRuntime::new();
        let drawn = Arc::new(Mutex::new(None));
        let sink = drawn.clone();
        let movement = runtime.mount(MovementInstance::new(
            Animated::new(0.0),
            move |value: &mut Animated<f64>, progress| {
                *sink.lock() = Some(*value.proceed_with(progress));
            },
            None,
        ));
        coordinator.begin_cycle();

        movement.queue_modification(AnimationMode::Animate, |value, _| value.snap(1.0));
        runtime.run_actions(&mut coordinator);
        assert_eq!(*drawn.lock(), Some(1.0));

        movement.queue_modification(AnimationMode::Animate, |value, context| {
            value.animate_with(context, 2.0, MOTION_PROFILE)
        });
        runtime.run_actions(&mut coordinator);
        assert_eq!(*drawn.lock(), Some(1.0));
        assert!(
            runtime
                .movements
                .values()
                .all(|movement| matches!(movement.activity, Activity::Animating(_))),
            "the started animation keeps running"
        );

        let start = coordinator.animation_time();
        coordinator.end_cycle();
        coordinator.upgrade_to_refresh_cycle(start + Duration::from_millis(500));
        runtime.apply_animations(coordinator.animation_time());
        assert_eq!(*drawn.lock(), Some(1.5));
        coordinator.end_cycle();

        coordinator.begin_cycle();
        movement.queue_modification(AnimationMode::Animate, |value, context| {
            value.animate_with(context, 3.0, MOTION_PROFILE)
        });
        runtime.run_actions(&mut coordinator);
        assert_eq!(*drawn.lock(), Some(1.5));
    }

    /// A released movement keeps animating, and what it keeps alive is dropped only once its
    /// animation has ended.
    #[test]
    fn a_released_movement_is_dropped_once_it_settled() {
        let mut coordinator = AnimationCoordinator::new();
        let mut runtime = MovementRuntime::new();
        let held = Arc::new(());
        let movement = runtime.mount(MovementInstance::new(
            Animated::new(1.0),
            |value: &mut Animated<f64>, progress| {
                value.proceed_with(progress);
            },
            None,
        ));
        coordinator.begin_cycle();

        movement.queue_modification(AnimationMode::Animate, |value, context| {
            value.animate_with(context, 0.0, MOTION_PROFILE)
        });
        movement.release_when_settled(held.clone());
        runtime.run_actions(&mut coordinator);
        assert_eq!(Arc::strong_count(&held), 2, "the fade is still running");

        let start = coordinator.animation_time();
        coordinator.end_cycle();
        coordinator.upgrade_to_refresh_cycle(start + Duration::from_millis(500));
        runtime.apply_animations(coordinator.animation_time());
        assert_eq!(Arc::strong_count(&held), 2, "the fade is still running");
        coordinator.end_cycle();

        coordinator.upgrade_to_refresh_cycle(start + MOTION_PROFILE.duration);
        runtime.apply_animations(coordinator.animation_time());
        assert_eq!(
            Arc::strong_count(&held),
            1,
            "the settled movement is dropped"
        );
    }
}
