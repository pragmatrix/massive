//! The task-local arena of layout items that every handle of a task changes directly (ADR 0052).

use std::any::Any;
use std::cell::RefCell;
use std::time::Duration;

use massive_layout::{ArrangementRule, Layouter};
use massive_motion::Interpolation;
use tokio::task_local;

use super::LayoutItemRef;

task_local! {
    // A `RefCell`, because the task-local hands out a shared reference. Every handle call borrows
    // it for its own change only, so a second borrow means a closure touched a layout item while
    // `Arrangement::update` lent out a rule.
    static TREE: RefCell<ArrangementTree>;
}

/// The only copy of a task's spatial structure: one row per layout item, with its containment,
/// anchoring, owner, measurement, and placement (ADR 0052, P3).
#[derive(Debug)]
pub struct ArrangementTree {}

/// An arrangement rule with its child input type erased, so the tree can hold rules of every type
/// and still tell one that a child left when the child's handle drops.
pub trait ErasedRule: Layouter + Any {
    fn child_removed(&mut self, position: usize);
}

impl<L: ArrangementRule + Any> ErasedRule for L {
    fn child_removed(&mut self, position: usize) {
        ArrangementRule::child_removed(self, position);
    }
}

/// Runs `f` with the current task's tree.
///
/// Panics when no tree is installed or when it is already borrowed, and names the cause, because
/// a closure passed to `Arrangement::update` that touches a layout item borrows it a second time.
pub fn with_tree<R>(f: impl FnOnce(&mut ArrangementTree) -> R) -> R {
    let _ = f;
    todo!()
}

/// Runs `f` with the current task's tree, or does nothing when the task has none or a panic
/// unwinds, so a handle's `Drop` never panics.
pub fn try_with_tree(f: impl FnOnce(&mut ArrangementTree)) {
    let _ = f;
    todo!()
}

/// Takes `item` and its outposts out of their arrangements and out of hit testing, and lets the
/// next run fade them out. `LayoutItem::fade_out` and `exit` share it, because `exit` holds the
/// control's item only through a shared reference.
pub fn fade_out(item: LayoutItemRef) {
    let _ = item;
    todo!()
}

impl ArrangementTree {
    pub fn new(duration: Duration, interpolation: Interpolation, coplanar_t_epsilon: f64) -> Self {
        let _ = (duration, interpolation, coplanar_t_epsilon);
        todo!()
    }
}

/// Runs `future` with `tree` as its task's arrangement tree.
pub async fn scope<F: Future>(tree: ArrangementTree, future: F) -> F::Output {
    TREE.scope(RefCell::new(tree), future).await
}
