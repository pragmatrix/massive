//! Task-local access to the contexts owned by one UI task.
//!
//! The task's animation world lives in the crate-only [`animation`] module; the re-exports below
//! are the consumer-facing part of it.
//!
//! Each trait named `Task` plus the type or capability it extends, such as [`TaskAnimated`], gives
//! that type methods that read the task's contexts, so the call site names no shaper or clock
//! (ADR 0008). They mirror methods that take the context explicitly, such as `animate_with`.
//!
//! These traits live here rather than next to their types in `massive-shapes`, `massive-motion`
//! or `massive-animation`, because the task-locals they read are installed above those crates.

use std::cell::RefCell;
use std::fmt;
use std::future::Future;
use std::sync::Once;

use tokio::task_local;

use massive_animation::{AnimationCoordinator, MovementRuntime};
use massive_renderer::{FontManager, ShapingContext};
use massive_scene::{AnyCollector, SceneChange, register_current_queue};
use massive_util::ChangeSet;

pub(crate) mod animation;
mod shaper;

/// The animation accessors an application may call.
pub use animation::{
    SnapScope, TaskAnimated, TaskMovement, TaskMovementBuilder, TaskTimeScale,
    allocate_animation_time, animation_mode, animation_time, movement, snap_scope,
    with_animation_and_movement,
};

/// The owning shaping handle an application holds while it shapes, and the trait that shapes one
/// text through it.
pub use shaper::{Shaper, TaskShaper, shaper};

/// The frame-cycle protocol: driven by [`Frame`](crate::Frame), not by applications.
pub(crate) use animation::{
    AnimationState, begin_frame_cycle, end_frame_cycle, end_frame_cycle_detached,
    with_animation_state, with_frame_animation,
};

task_local! {
    // A `RefCell`, because the task-local hands out a shared reference. Every access borrows it
    // for one push or drain only, so no handle code runs while the queue is borrowed (ADR 0040).
    static CHANGES: RefCell<AnyCollector>;
    static ANIMATION: RefCell<AnimationState>;
    // `Option` so an owning `Shaper` can move the context out and restore it on drop;
    // `fonts()` borrows the slot in place instead, so a manager read never creates a handle.
    static SHAPER: RefCell<Option<ShapingContext>>;
}

/// The contexts a UI task runs with: its change queue, animation coordinator, movement runtime,
/// and shaping context.
///
/// [`with_context`] installs them as the task's task-locals, so every call inside the task reaches
/// the same queue, clock, movement runtime, and scratch. Each instance and the application task
/// build their own, which is what keeps one task's animation and shaping state out of another's
/// (ADR 0006, ADR 0008).
#[derive(Debug)]
pub struct TaskContext {
    pub changes: AnyCollector,
    pub animation: AnimationCoordinator,
    pub movement: MovementRuntime,
    pub shaping_context: ShapingContext,
}

impl TaskContext {
    /// The contexts of one UI task.
    pub fn new(
        changes: AnyCollector,
        animation: AnimationCoordinator,
        movement: MovementRuntime,
        shaping_context: ShapingContext,
    ) -> Self {
        Self {
            changes,
            animation,
            movement,
            shaping_context,
        }
    }
}

/// Run a future with the supplied contexts installed as task-local values.
pub async fn with_context<F: Future>(contexts: TaskContext, future: F) -> F::Output {
    let cells = TaskCells::new(contexts);
    CHANGES
        .scope(cells.changes, async move {
            ANIMATION
                .scope(cells.animation, SHAPER.scope(cells.shaper, future))
                .await
        })
        .await
}

/// Run a future with the supplied contexts installed, and return its output together with the
/// changes the task made after its final submission.
///
/// The task's animation state and shaping context drop before the queue is drained, so the
/// releases of what they held, such as the handles in movement closures, are part of these
/// changes. An instance's host forwards them, so what the instance held until its end still ends
/// (ADR 0040).
pub async fn with_context_and_final_changes<C, F>(
    contexts: TaskContext,
    future: F,
) -> (F::Output, ChangeSet<C>)
where
    C: From<SceneChange> + fmt::Debug + Send + 'static,
    F: Future,
{
    let cells = TaskCells::new(contexts);
    CHANGES
        .scope(cells.changes, async move {
            let output = ANIMATION
                .scope(cells.animation, SHAPER.scope(cells.shaper, future))
                .await;
            (output, take_changes::<C>())
        })
        .await
}

/// Drop a value with the supplied contexts installed, for a value that holds scene handles but
/// never ran inside its task, such as an instance future whose runtime failed to start. Returns
/// the changes the drop made, like [`with_context_and_final_changes`].
///
/// Handles must be dropped inside a task, so their releases reach a change queue (ADR 0040).
pub fn drop_with_context<C, T>(contexts: TaskContext, value: T) -> ChangeSet<C>
where
    C: From<SceneChange> + fmt::Debug + Send + 'static,
{
    let cells = TaskCells::new(contexts);
    CHANGES.sync_scope(cells.changes, || {
        ANIMATION.sync_scope(cells.animation, || {
            SHAPER.sync_scope(cells.shaper, || drop(value))
        });
        take_changes::<C>()
    })
}

/// The task-local values a task context installs.
struct TaskCells {
    changes: RefCell<AnyCollector>,
    /// One `AnimationState` owns the coordinator and the movement runtime for the task's lifetime.
    animation: RefCell<AnimationState>,
    shaper: RefCell<Option<ShapingContext>>,
}

impl TaskCells {
    fn new(contexts: TaskContext) -> Self {
        register_current_queue_once();
        let TaskContext {
            changes,
            animation,
            movement,
            shaping_context,
        } = contexts;
        Self {
            changes: RefCell::new(changes),
            animation: RefCell::new(AnimationState::new(animation, movement)),
            shaper: RefCell::new(Some(shaping_context)),
        }
    }
}

/// Register, once per process, how scene handles reach the current task's change queue.
///
/// Every function that installs task contexts builds its cells through [`TaskCells::new`], which
/// calls this, so the registration happens before any handle can be used.
fn register_current_queue_once() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| register_current_queue(collect_change));
}

/// The hook through which scene handles reach the change queue of the task they are used in
/// (ADR 0040).
///
/// It does not panic when the queue is borrowed already. That only happens when a handle drops while
/// a panic unwinds out of a push, and a second panic would abort the process.
fn collect_change(change: SceneChange) -> bool {
    CHANGES
        .try_with(|changes| {
            let Ok(mut changes) = changes.try_borrow_mut() else {
                return false;
            };
            changes.send(change);
            true
        })
        .unwrap_or(false)
}

/// The font manager of the current task's shaping owner: the manager the shell built from the
/// [`FontPolicy`](massive_renderer::FontPolicy) passed to `shell::run`.
///
/// Reads the manager through the installed [`ShapingContext`], its owner, without taking the
/// context out of the task-local or opening a [`Shaper`] handle.
///
/// The one constraint is exclusivity: a [`Shaper`] handle holds the context checked out for as
/// long as it is open, so reading the manager while shaping is an inherent conflict and `fonts()`
/// panics then. Install the task context with [`with_context`] before calling it, and drop any
/// open handle first.
pub fn fonts() -> FontManager {
    SHAPER
        .try_with(|slot| {
            slot.borrow()
                .as_ref()
                .unwrap_or_else(|| {
                    panic!(
                        "shaping context checked out: a Shaper handle is open in this task, so \
                         fonts() cannot read the manager while shaping; drop the handle before \
                         reading fonts()"
                    )
                })
                .manager()
        })
        .unwrap_or_else(|_| {
            panic!(
                "no shaping context installed: fonts() requires the task context, so call \
                 task_context::with_context before reading fonts()"
            )
        })
}

pub fn submit<C>(change: C)
where
    C: From<SceneChange> + fmt::Debug + Send + 'static,
{
    CHANGES.with(|changes| changes.borrow_mut().collect::<C>(change));
}

pub fn take_changes<C>() -> ChangeSet<C>
where
    C: From<SceneChange> + fmt::Debug + Send + 'static,
{
    CHANGES.with(|changes| changes.borrow_mut().take_all::<C>())
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::time::Duration;

    use massive_animation::{CycleEnd, Movement};
    use massive_motion::{Animated, AnimationAllocator, Instant, Interpolation};
    use massive_renderer::{FontManager, RenderPacing, ShapingEngineKind};
    use massive_scene::{AnyCollector, SceneChange};

    use super::*;

    fn contexts() -> TaskContext {
        TaskContext::new(
            AnyCollector::for_type::<SceneChange>(),
            AnimationCoordinator::new(),
            MovementRuntime::default(),
            // Any engine compiled into this build works: the tests never shape.
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        )
    }

    #[tokio::test]
    async fn access_requires_an_installed_context() {
        let panic = tokio::spawn(async { with_frame_animation(|_| ()) })
            .await
            .unwrap_err();
        assert!(panic.is_panic());
    }

    #[tokio::test]
    async fn animation_access_requires_a_live_frame() {
        with_context(contexts(), async {
            // A context is installed, but no frame is open: the gate must panic.
            let panic = tokio::spawn(async { with_frame_animation(|_| ()) })
                .await
                .unwrap_err();
            assert!(panic.is_panic());

            let frame = crate::begin_frame();
            with_frame_animation(|animation| {
                animation.upgrade_to_refresh_cycle(Instant::now());
                assert!(animation.is_refresh_cycle());
            });

            drop(frame);
            let frame = crate::begin_frame();
            with_frame_animation(|animation| {
                assert!(!animation.is_refresh_cycle());
            });
            drop(frame);
        })
        .await;
    }

    #[tokio::test]
    #[should_panic(expected = "while a frame begun at")]
    async fn double_begin_panics() {
        with_context(contexts(), async {
            let _first = crate::begin_frame();
            let _second = crate::begin_frame();
        })
        .await;
    }

    #[tokio::test]
    async fn dropped_frame_releases_the_witness() {
        with_context(contexts(), async {
            {
                let frame = crate::begin_frame();
                frame.submission::<SceneChange>();
            }
            // The unsubmitted frame's drop must release the witness, not poison it: this begin
            // must not panic.
            let frame = crate::begin_frame();
            frame.submission::<SceneChange>();
        })
        .await;
    }

    #[tokio::test]
    async fn detached_frame_end_closes_the_cycle_without_a_frame() {
        with_context(contexts(), async {
            // Only the detached form may close the cycle without a live frame.
            assert_eq!(end_frame_cycle_detached(), CycleEnd::Settled);

            // The gated end still refuses without a frame; its panic cannot be confused with
            // re-entry, since no borrow is held here.
            let panic = panic::catch_unwind(AssertUnwindSafe(end_frame_cycle));
            assert!(panic.is_err());

            // A live frame still ends through the gated path.
            let frame = crate::begin_frame();
            frame.submission::<SceneChange>();
        })
        .await;
    }

    #[tokio::test]
    async fn nested_contexts_restore_the_outer_context() {
        with_context(contexts(), async {
            let outer_frame = crate::begin_frame();
            with_frame_animation(|animation| {
                animation.upgrade_to_refresh_cycle(Instant::now());
            });
            with_context(contexts(), async {
                let inner_frame = crate::begin_frame();
                assert!(!with_frame_animation(|animation| {
                    animation.is_refresh_cycle()
                }));
                inner_frame.submission::<SceneChange>();
            })
            .await;
            assert!(with_frame_animation(
                |animation| animation.is_refresh_cycle()
            ));
            outer_frame.submission::<SceneChange>();
        })
        .await;
    }

    #[tokio::test]
    async fn sibling_tasks_do_not_share_mutable_contexts() {
        with_context(contexts(), async {
            let first = tokio::spawn(with_context(contexts(), async {
                let frame = crate::begin_frame();
                let upgraded = with_frame_animation(|animation| {
                    animation.upgrade_to_refresh_cycle(Instant::now());
                    animation.is_refresh_cycle()
                });
                frame.submission::<SceneChange>();
                upgraded
            }));
            let second = tokio::spawn(with_context(contexts(), async {
                let frame = crate::begin_frame();
                let fresh = with_frame_animation(|animation| animation.is_refresh_cycle());
                frame.submission::<SceneChange>();
                fresh
            }));
            assert!(first.await.unwrap());
            assert!(!second.await.unwrap());
        })
        .await;
    }

    #[tokio::test]
    async fn mutable_access_rejects_reentry() {
        with_context(contexts(), async {
            let frame = crate::begin_frame();
            with_frame_animation(|_| {
                let panic = panic::catch_unwind(AssertUnwindSafe(|| with_frame_animation(|_| ())));
                assert!(panic.is_err());
            });
            frame.submission::<SceneChange>();
        })
        .await;
    }

    /// A modification queued before a snap scope opens animates, even when the runtime runs it
    /// while the scope is open, because a scope covers only what is queued inside it.
    #[tokio::test]
    async fn a_modification_queued_before_a_snap_scope_animates() {
        with_context(contexts(), async {
            let movement = mount_animated();
            let frame = crate::begin_frame();
            movement.modify(animate_to_one);
            let scope = snap_scope();
            let (_, pacing) = frame.submission::<SceneChange>().into_parts();
            drop(scope);
            assert_eq!(pacing, RenderPacing::Smooth);
        })
        .await;
    }

    /// A modification queued inside a snap scope snaps, even when the runtime runs it after the
    /// scope has ended.
    #[tokio::test]
    async fn a_modification_queued_in_a_snap_scope_snaps_after_the_scope_ended() {
        with_context(contexts(), async {
            let movement = mount_animated();
            let frame = crate::begin_frame();
            let scope = snap_scope();
            movement.modify(animate_to_one);
            drop(scope);
            let (_, pacing) = frame.submission::<SceneChange>().into_parts();
            assert_eq!(pacing, RenderPacing::Fast);
        })
        .await;
    }

    fn mount_animated() -> Movement<Animated<f64>> {
        movement(Animated::new(0.0), |value: &mut Animated<f64>, progress| {
            value.proceed_with(progress);
        })
        .mount()
    }

    fn animate_to_one(value: &mut Animated<f64>, allocator: &mut dyn AnimationAllocator) {
        value.animate_with(
            allocator,
            1.0,
            Duration::from_secs(1),
            Interpolation::Linear,
        );
    }

    fn assert_send<T: Send>() {}

    #[test]
    fn contexts_are_send() {
        assert_send::<TaskContext>();
    }
}
