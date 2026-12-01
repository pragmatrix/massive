//! The structural animator runs the structural animations of scene locations in absolute space
//! (ADR 0048).
//!
//! Presenters get their locations from it and set local targets and parents on them. The scene keeps
//! its nested location tree, and the animator writes the local transforms that present each
//! location's animated absolute transform under its parent. The rules live in [`Structure`], and
//! this module connects them to the scene and the movement runtime.

mod structure;

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem;

use massive_animation::{AnimationAllocator, AnimationProgress, Movement};
use massive_applications::prelude::*;
use massive_geometry::Transform;
use massive_scene::Id;
use massive_scene::prelude::*;
use tokio::task_local;

use self::structure::{Op, Structure};

task_local! {
    /// The desktop task's animator, installed by [`scope`] like the movement runtime is installed
    /// by the task context (ADR 0008). A `RefCell`, because every access borrows it for one push
    /// or one drain only.
    static ANIMATOR: RefCell<StructuralAnimator>;
}

/// Runs `future` with the desktop task's structural animator installed. Every structural location
/// of the task is created, changed, and dropped inside it.
pub async fn scope<F: Future>(future: F) -> F::Output {
    ANIMATOR
        .scope(RefCell::new(StructuralAnimator::new()), future)
        .await
}

/// A scene location whose transform the animator owns. Dropping it removes the location.
#[derive(Debug)]
pub struct StructuralLocation {
    id: Id<Location>,
}

/// The task-local animator: its movement, and the operations of the current transaction.
#[derive(Debug)]
struct StructuralAnimator {
    movement: Movement<SceneStructure>,
    /// The first operation schedules the flush that applies them all.
    pending: Vec<PendingOp>,
}

/// The movement's value: the model, and the scene handles of every managed location that the
/// model's local transforms are written to.
#[derive(Debug, Default)]
struct SceneStructure {
    structure: Structure<Id<Location>>,
    handles: HashMap<Id<Location>, SceneHandles>,
}

#[derive(Debug)]
struct SceneHandles {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

/// An operation in the queue. Only an insert carries scene handles, which the scene structure keeps.
#[derive(Debug)]
enum PendingOp {
    Insert {
        id: Id<Location>,
        parent: Option<Id<Location>>,
        handles: SceneHandles,
    },
    Change(Op<Id<Location>>),
}

impl StructuralLocation {
    /// Creates a root location in world space. The desktop creates its own location this way, and
    /// every other location hangs below it.
    pub fn new_root() -> Self {
        insert(None)
    }

    pub fn id(&self) -> Id<Location> {
        self.id
    }

    /// Creates a location under this one, so that a presenter needs only its parent's location.
    pub fn insert_child(&self) -> StructuralLocation {
        insert(Some(self.id))
    }

    /// Sets the transform relative to the current parent that the location moves to. A target that
    /// does not animate snaps the location and every location below it.
    pub fn set_target(&self, target: Transform, animate: bool) {
        enqueue_change(Op::SetTarget {
            id: self.id,
            target,
            animate,
        });
    }

    /// Shows the location at `local` relative to its parent before its first target arrives, so
    /// that the first target animates from there.
    pub fn show_at(&self, local: Transform) {
        enqueue_change(Op::ShowAt { id: self.id, local });
    }

    /// Moves the location under `parent`. It stays where it is shown, and its next target animates
    /// from there.
    pub fn set_parent(&self, parent: &StructuralLocation) {
        enqueue_change(Op::SetParent {
            id: self.id,
            parent: parent.id,
        });
    }
}

impl Drop for StructuralLocation {
    /// A location that a movement keeps, such as a project for its header's fade-out, can drop
    /// after the animator ended with its task. The location's node ended with the animator then,
    /// so there is nothing left to remove.
    fn drop(&mut self) {
        let _animator_ended = ANIMATOR.try_with(|animator| {
            animator
                .borrow_mut()
                .enqueue(PendingOp::Change(Op::Remove(self.id)))
        });
    }
}

/// Submits the scene location at once, so that the presenter can attach visuals and child
/// locations to its id in the same transaction.
fn insert(parent: Option<Id<Location>>) -> StructuralLocation {
    let unsubmitted = match parent {
        Some(parent) => identity_location().relative_to(parent),
        None => identity_location(),
    };
    let (transform, location) = unsubmitted.submit();
    let id = location.id();
    enqueue(PendingOp::Insert {
        id,
        parent,
        handles: SceneHandles {
            location,
            transform,
        },
    });
    StructuralLocation { id }
}

fn enqueue_change(op: Op<Id<Location>>) {
    enqueue(PendingOp::Change(op));
}

fn enqueue(op: PendingOp) {
    ANIMATOR.with(|animator| animator.borrow_mut().enqueue(op));
}

impl StructuralAnimator {
    fn new() -> Self {
        Self {
            movement: movement(SceneStructure::default(), SceneStructure::apply).mount(),
            pending: Vec::new(),
        }
    }

    /// Queues `op`. The first operation of a transaction schedules one modify, which flushes every
    /// operation queued until the movement runtime runs it at the end of the cycle.
    fn enqueue(&mut self, op: PendingOp) {
        self.pending.push(op);
        if self.pending.len() == 1 {
            self.movement.modify(|scene_structure, context| {
                let ops = ANIMATOR.with(|animator| mem::take(&mut animator.borrow_mut().pending));
                scene_structure.flush(ops, context);
            });
        }
    }
}

impl SceneStructure {
    fn flush(&mut self, ops: Vec<PendingOp>, context: &mut dyn AnimationAllocator) {
        let ops: Vec<_> = ops.into_iter().map(|op| self.apply_to_scene(op)).collect();
        self.structure.flush(ops, context);
    }

    /// Applies the scene's part of `op` and returns the model's part.
    fn apply_to_scene(&mut self, op: PendingOp) -> Op<Id<Location>> {
        match op {
            PendingOp::Insert {
                id,
                parent,
                handles,
            } => {
                self.handles.insert(id, handles);
                Op::Insert { id, parent }
            }
            PendingOp::Change(op) => {
                match &op {
                    Op::Remove(id) => {
                        self.handles.remove(id);
                    }
                    Op::SetParent { id, parent } => {
                        self.scene_handles(*id).location.set_parent(*parent);
                    }
                    Op::Insert { .. } => panic!("an insert carries scene handles"),
                    Op::ShowAt { .. } | Op::SetTarget { .. } => {}
                }
                op
            }
        }
    }

    fn apply(&mut self, progress: AnimationProgress) {
        let handles = &mut self.handles;
        self.structure.apply(progress, |id, local| {
            handles
                .get_mut(&id)
                .expect("a managed location has scene handles")
                .transform
                .update_if_changed(local);
        });
    }

    fn scene_handles(&mut self, id: Id<Location>) -> &mut SceneHandles {
        self.handles
            .get_mut(&id)
            .expect("a managed location has scene handles")
    }
}
