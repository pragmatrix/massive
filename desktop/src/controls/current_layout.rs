//! The task-local queue through which layout item handles reach their task's layout processor
//! (ADR 0046, ADR 0052).

use std::cell::RefCell;
use std::future::Future;
use std::mem;
use std::thread;

use massive_applications::task_context;
use massive_scene::Id;
use massive_scene::id_generator::IdGenerator;
use tokio::task_local;

use massive_animation::AnimationMode;

use super::{LayoutChange, LayoutItem};

task_local! {
    // A `RefCell`, because the task-local hands out a shared reference. Every access borrows it for
    // one push, query, or drain only, so no handle code runs while it is borrowed.
    static LAYOUT_CHANGES: RefCell<LayoutChangeQueue>;
}

/// The layout changes a task has queued since its last layout pass, and its layout item ids.
#[derive(Debug, Default)]
struct LayoutChangeQueue {
    changes: Vec<QueuedLayoutChange>,
    /// How many times a layout pass has taken `changes`. An item is placed once this exceeds the
    /// count its handle stored at creation, so the queue tracks no items.
    passes_taken: u64,
    /// The ids of the task's layout items, which index the tables of the task's layout processor.
    item_ids: IdGenerator<LayoutItem>,
}

impl LayoutChangeQueue {
    fn push(&mut self, change: LayoutChange) {
        self.changes.push(QueuedLayoutChange {
            animation_mode: task_context::animation_mode(),
            change,
        });
    }
}

/// A layout change with the animation mode its task had when the change was queued, so a change
/// queued inside a snap scope still snaps when a later layout pass takes it (ADR 0052).
#[derive(Debug)]
pub struct QueuedLayoutChange {
    pub animation_mode: AnimationMode,
    pub change: LayoutChange,
}

/// Runs `future` with an empty layout change queue installed for its task.
///
/// The task's layout item handles queue their changes there, and its layout processor takes them.
/// It runs inside a task context, because every queued change reads the task's animation mode.
pub async fn install<F: Future>(future: F) -> F::Output {
    LAYOUT_CHANGES.scope(RefCell::default(), future).await
}

/// Queues `change` with the task's current animation mode.
///
/// A change is lost without a panic only while a panic unwinds, because the handles an unwinding
/// task drops may outlive its queue, and a second panic would abort the process. Anywhere else a
/// lost change would leave its layout item and its location behind, so it panics.
pub fn queue_change(change: LayoutChange) {
    let reached = LAYOUT_CHANGES
        .try_with(|queue| {
            // The queue is borrowed already only when a handle drops while a panic unwinds out of
            // a push.
            let Ok(mut queue) = queue.try_borrow_mut() else {
                return false;
            };
            queue.push(change);
            true
        })
        .unwrap_or(false);
    assert!(
        reached || thread::panicking(),
        "A layout item handle could not reach its task's layout change queue, so its change is \
         lost; install one with `current_layout::install` (ADR 0052)"
    );
}

/// Returns how many times a layout pass has taken the queued changes.
pub fn passes_taken() -> u64 {
    with_queue(|queue| queue.passes_taken)
}

/// Acquires the id of a new layout item in the current task.
pub fn acquire_item_id() -> Id<LayoutItem> {
    with_queue(|queue| queue.item_ids.acquire())
}

/// Moves the queued changes into `changes` and counts the pass that takes them.
///
/// The queue keeps the emptied buffer that `changes` held, so a layout pass allocates nothing in
/// steady state.
pub fn take_changes_into(changes: &mut Vec<QueuedLayoutChange>) {
    assert!(
        changes.is_empty(),
        "The layout pass left changes it took unprocessed"
    );
    with_queue(|queue| {
        mem::swap(&mut queue.changes, changes);
        queue.passes_taken += 1;
    });
}

/// Releases the id of a dropped layout item, so later items can reuse it.
///
/// The layout processor calls it when it takes the item's `Drop`, so no queued change can name an
/// id that a newer item reuses.
pub fn release_item_id(item: Id<LayoutItem>) {
    with_queue(|queue| queue.item_ids.release(item));
}

fn with_queue<R>(f: impl FnOnce(&mut LayoutChangeQueue) -> R) -> R {
    LAYOUT_CHANGES
        .try_with(|queue| f(&mut queue.borrow_mut()))
        .expect("No layout change queue is installed; install one with `current_layout::install`")
}

/// A task to run the tests of the layout item handles and the layout processor in.
#[cfg(test)]
pub mod test_task {
    use std::future::Future;

    use massive_animation::{AnimationCoordinator, MovementRuntime};
    use massive_applications::task_context::{self, TaskContext};
    use massive_renderer::FontManager;
    use massive_scene::{AnyCollector, SceneChange};
    use massive_shapes::ShapingEngineKind;

    use super::install;

    /// Runs `future` with a task context and a layout change queue installed, as the desktop's task
    /// runs.
    pub async fn with_layout_task<F: Future>(future: F) -> F::Output {
        let context = TaskContext::new(
            AnyCollector::for_type::<SceneChange>(),
            AnimationCoordinator::new(),
            MovementRuntime::default(),
            // Any engine compiled into this build works: the tests never shape.
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        );
        task_context::with_context(context, install(future)).await
    }
}
