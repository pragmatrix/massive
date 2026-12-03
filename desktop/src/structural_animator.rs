//! The structural animator runs structural animations alongside the camera's own animation
//! (ADR 0048, ADR 0049).
//!
//! Presenters get their locations from it and set local targets, visibility, and parents on them.
//! Settled locations stay attached to their real parents in `LocationSpace::World`, while moving
//! locations lift temporarily into `LocationSpace::Camera` and land back once settled. The animator
//! is the only writer of its locations' transform and alpha, so a presenter fades its own content
//! on a child location. The rules live in [`Structure`], and this module connects them to the scene
//! and the movement runtime.

mod structure;

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_geometry::{PixelCamera, Transform};
use massive_motion::{AnimationAllocator, AnimationProgress};
use massive_scene::prelude::*;
use massive_scene::{Id, LocationParent, LocationSpace};
use tokio::task_local;

use self::structure::{CameraOp, Op, Presence, ScenePlacement, Structure};

task_local! {
    /// The desktop task's animator, installed by [`scope`] like the movement runtime is installed
    /// by the task context (ADR 0008). A `RefCell`, because every access borrows it for one push,
    /// one read, or one drain only.
    static ANIMATOR: RefCell<StructuralAnimator>;
}

/// Runs `future` with the desktop task's structural animator installed. Every structural location
/// and camera update of the task runs inside it.
pub async fn scope<F: Future>(future: F) -> F::Output {
    ANIMATOR
        .scope(
            RefCell::new(StructuralAnimator::new(PixelCamera::default())),
            future,
        )
        .await
}

/// Animates the camera toward `camera` in the current transaction's commit (ADR 0049).
pub fn animate_camera(camera: PixelCamera) {
    ANIMATOR.with(|animator| {
        let mut animator = animator.borrow_mut();
        if animator.camera.presented != camera {
            animator.camera.is_animating = true;
        }
        animator.enqueue(PendingOp::AnimateCamera(camera));
    });
}

/// Snaps the camera to `camera` and lands any lifted locations in the current transaction's
/// commit (ADR 0049).
pub fn snap_camera(camera: PixelCamera) {
    ANIMATOR.with(|animator| {
        let mut animator = animator.borrow_mut();
        animator.camera.is_animating = false;
        animator.enqueue(PendingOp::SnapCamera(camera));
    });
}

/// Stops any running camera animation at the transform currently shown without snapping lifted
/// locations (ADR 0049).
pub fn freeze_camera() {
    ANIMATOR.with(|animator| {
        let mut animator = animator.borrow_mut();
        animator.camera.is_animating = false;
        animator.enqueue(PendingOp::FreezeCamera);
    });
}

/// The camera the animator last applied. Read after `frame.render_submission()` so a committed
/// transaction's camera travels in the same `RenderSubmission` (ADR 0049).
pub fn presented_camera() -> PixelCamera {
    ANIMATOR.with(|animator| animator.borrow().camera.presented)
}

/// Whether the camera currently has an animation running or queued.
pub fn camera_is_animating() -> bool {
    ANIMATOR.with(|animator| animator.borrow().camera.is_animating)
}

/// A scene location whose transform and parent the animator owns. Dropping it removes the
/// location.
#[derive(Debug)]
pub struct StructuralLocation {
    id: Id<Location>,
}

impl StructuralLocation {
    /// Creates a root location in world space. The desktop creates its own location this way, and
    /// every other managed location hangs below it.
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

    /// Inserts an already-submitted scene location and its transform under this location.
    ///
    /// Used by `InstancePresenter`, whose `InstanceRoot` submits its placement location before the
    /// presenter is attached to its launcher (ADR 0049).
    pub fn insert_child_from(
        &self,
        location: Handle<Location>,
        transform: Handle<Transform>,
    ) -> StructuralLocation {
        insert_from(Some(self.id), location, transform)
    }

    /// Sets the transform relative to the current parent that the location moves to, and whether it
    /// is visible. A hidden location fades out with everything below it. A target that does not
    /// animate snaps the location and every location below it.
    pub fn set_target(&self, target: Transform, visible: bool, animate: bool) {
        enqueue_change(Op::SetTarget {
            id: self.id,
            target: Presence::new(target, visible),
            animate,
        });
    }

    /// Shows the location at `local` relative to its parent before its first target arrives, so
    /// that the first target animates from there.
    pub fn show_at(&self, local: Transform) {
        enqueue_change(Op::ShowAt { id: self.id, local });
    }

    /// Moves the location under `parent`. It lifts from where it is shown and animates from there
    /// toward its target under `parent`.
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
    insert_from(parent, location, transform)
}

/// Registers an already-submitted scene location and transform under `parent`.
fn insert_from(
    parent: Option<Id<Location>>,
    mut location: Handle<Location>,
    transform: Handle<Transform>,
) -> StructuralLocation {
    let scene_parent = match parent {
        Some(parent) => LocationParent::Location(parent),
        None => LocationParent::Root(LocationSpace::World),
    };
    location.set_parent(scene_parent);
    let id = location.id();
    enqueue(PendingOp::Insert {
        id,
        parent,
        handles: LocationHandles {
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

/// The task-local animator holding its movement, the cycle's pending operations, and the camera
/// state last applied.
#[derive(Debug)]
struct StructuralAnimator {
    movement: Movement<SceneStructure>,
    /// Operations queued during the current cycle. Enqueuing into an empty queue registers one
    /// `modify` action on `movement` to drain and commit the whole batch at cycle end.
    pending: Vec<PendingOp>,
    /// Updated on every apply so frame submission and `CameraPresentation` read the camera the
    /// movement actually drew.
    camera: CameraState,
}

impl StructuralAnimator {
    fn new(initial_camera: PixelCamera) -> Self {
        Self {
            movement: movement(SceneStructure::new(initial_camera), SceneStructure::apply).mount(),
            pending: Vec::new(),
            camera: CameraState {
                presented: initial_camera,
                is_animating: false,
            },
        }
    }

    /// Appends `op` to `pending`. When `pending` was empty, registers one `modify` action on
    /// `movement` so the movement runtime drains and commits every queued operation at cycle end.
    fn enqueue(&mut self, op: PendingOp) {
        self.pending.push(op);
        if self.pending.len() == 1 {
            self.movement.modify(|scene_structure, context| {
                let ops = ANIMATOR.with(|animator| mem::take(&mut animator.borrow_mut().pending));
                scene_structure.commit(ops, context);
            });
        }
    }
}

/// The movement's value: the model and the scene handles of every managed location.
#[derive(Debug)]
struct SceneStructure {
    structure: Structure<Id<Location>>,
    locations: HashMap<Id<Location>, LocationHandles>,
    /// The exact target camera, preserved when settled so round-tripping through `view_transform`
    /// never introduces floating-point drift. `None` while frozen at an intermediate frame until
    /// `apply` records the frozen camera.
    target_camera: Option<PixelCamera>,
}

impl SceneStructure {
    fn new(initial_camera: PixelCamera) -> Self {
        Self {
            structure: Structure::new(initial_camera.view_transform()),
            locations: HashMap::new(),
            target_camera: Some(initial_camera),
        }
    }

    fn commit(&mut self, ops: Vec<PendingOp>, context: &mut dyn AnimationAllocator) {
        let ops: Vec<_> = ops.into_iter().map(|op| self.apply_to_scene(op)).collect();
        self.structure.commit(ops, context);
    }

    /// Applies handle ownership changes for `op` and returns the model's operation.
    ///
    /// Scene parents are written in `apply` rather than here, so a re-parented location switches
    /// straight to `LocationSpace::Camera` without an intermediate parent update.
    fn apply_to_scene(&mut self, op: PendingOp) -> Op<Id<Location>> {
        match op {
            PendingOp::Insert {
                id,
                parent,
                handles,
            } => {
                self.locations.insert(id, handles);
                Op::Insert { id, parent }
            }
            PendingOp::AnimateCamera(camera) => {
                self.target_camera = Some(camera);
                Op::Camera(CameraOp::Animate(camera.view_transform()))
            }
            PendingOp::SnapCamera(camera) => {
                self.target_camera = Some(camera);
                Op::Camera(CameraOp::Snap(camera.view_transform()))
            }
            PendingOp::FreezeCamera => {
                self.target_camera = None;
                Op::Camera(CameraOp::Freeze)
            }
            PendingOp::Change(op) => {
                match &op {
                    Op::Remove(id) => {
                        self.locations.remove(id);
                    }
                    Op::Insert { .. } | Op::Camera(_) => {
                        panic!("inserts and camera updates use dedicated pending ops")
                    }
                    Op::SetParent { .. } | Op::ShowAt { .. } | Op::SetTarget { .. } => {}
                }
                op
            }
        }
    }

    fn apply(&mut self, progress: AnimationProgress) {
        let locations = &mut self.locations;
        let camera_view = self.structure.apply(progress, |id, placement, presence| {
            let handles = locations
                .get_mut(&id)
                .expect("a managed location has location handles");
            let parent = match placement {
                ScenePlacement::Attached(Some(parent)) => LocationParent::Location(parent),
                ScenePlacement::Attached(None) => LocationParent::Root(LocationSpace::World),
                ScenePlacement::Lifted => LocationParent::Root(LocationSpace::Camera),
            };
            handles.location.set_parent(parent);
            handles.location.set_alpha(presence.alpha);
            handles.transform.update_if_changed(presence.transform);
        });
        let is_animating = self.structure.camera_is_animating();
        let presented = if is_animating {
            PixelCamera::from_view_transform(camera_view, PixelCamera::DEFAULT_FOVY)
        } else {
            *self.target_camera.get_or_insert_with(|| {
                PixelCamera::from_view_transform(camera_view, PixelCamera::DEFAULT_FOVY)
            })
        };
        let _animator_ended = ANIMATOR.try_with(|animator| {
            animator.borrow_mut().camera = CameraState {
                presented,
                is_animating,
            };
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct CameraState {
    presented: PixelCamera,
    is_animating: bool,
}

#[derive(Debug)]
struct LocationHandles {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

/// An operation in the queue. Inserts carry location handles, and camera ops carry the exact
/// `PixelCamera` so settled frames keep it without round-trip drift.
#[derive(Debug)]
enum PendingOp {
    Insert {
        id: Id<Location>,
        parent: Option<Id<Location>>,
        handles: LocationHandles,
    },
    AnimateCamera(PixelCamera),
    SnapCamera(PixelCamera),
    FreezeCamera,
    Change(Op<Id<Location>>),
}
