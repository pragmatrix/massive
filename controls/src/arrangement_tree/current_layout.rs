//! Runs layout and hit testing for the layout items of the current task (ADR 0052).

use std::any::Any;
use std::future::Future;

use massive_geometry::Vector3;
use massive_motion::MotionProfile;
use massive_scene::{CameraRay, LocationSpace};

use super::tree::{self, ArrangementTree};
use super::{LayoutItemRef, Resizes};

/// The layout item that a hit test found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit<T> {
    pub item: LayoutItemRef,
    /// The item's hit target.
    pub target: T,
    /// Where the item was hit, in its own coordinates.
    pub local_pos: Vector3,
    /// The distance from the camera, from 0 on the near plane to 1 on the far plane.
    pub t: f64,
    pub space: LocationSpace,
}

/// Runs `future` with an empty arrangement tree.
///
/// The layout items it creates move with `motion_profile`.
pub async fn install<F: Future>(motion_profile: MotionProfile, future: F) -> F::Output {
    let tree = ArrangementTree::new(motion_profile);
    tree::scope(tree, future).await
}

/// Returns whether a layout run has anything to do.
pub fn needs_layout() -> bool {
    tree::with_tree(|tree| tree.needs_layout())
}

/// Lays out what changed since the last run.
///
/// When that resized items, calls `walk` once, which passes `resizes` to
/// [`ControlPart::apply_layout`](crate::ControlPart::apply_layout) of the outermost control.
///
/// Items animate to their new places when the calling transaction animates.
///
/// Panics when `walk` changes the layout, and when it does not reach a leaf that got a new size,
/// such as an outpost without an owner.
pub fn lay_out(resizes: &mut Resizes, walk: impl FnOnce(&mut Resizes)) {
    tree::with_tree(|tree| tree.lay_out(resizes));
    if resizes.is_empty() {
        return;
    }
    walk(resizes);
    assert!(
        !needs_layout(),
        "A control changed the layout while it applied its size, such as by measuring, adding, or \
         removing a layout item (ADR 0052)"
    );
    tree::with_tree(|tree| tree.check_taken(resizes));
}

/// Finds the frontmost layout item under `camera_ray` that is visible and has a hit target.
///
/// Items in camera space are in front of items in world space.
///
/// Panics when the hit target is not a `T`.
pub fn hit_test<T: Any + Clone>(camera_ray: &CameraRay) -> Option<Hit<T>> {
    tree::with_tree(|tree| tree.hit_test(camera_ray))
}

/// Finds what `ray` hits first of `item` and everything inside it.
///
/// [`hit_test`] would return an item outside instead when that covers them. Only visible items with
/// a hit target are hit, and what an item owns counts as inside. The ray passes through the items
/// that `is_hittable` refuses.
///
/// Panics when the hit target is not a `T`.
pub fn hit_test_inside<T: Any + Clone>(
    ray: &CameraRay,
    item: LayoutItemRef,
    is_hittable: impl Fn(LayoutItemRef) -> bool,
) -> Option<Hit<T>> {
    let mut hits = tree::with_tree(|tree| tree.hits_inside(ray, item));
    // Asked while the tree is not borrowed, so that the answer may depend on a layout item.
    hits.retain(|hit| is_hittable(hit.item));
    tree::with_tree(|tree| tree.frontmost_target(hits))
}

/// Returns where `camera_ray` meets the plane of `item`, in the item's coordinates, or `None` when
/// it does not, or when the item is not visible.
///
/// The point may lie outside the item, so a drag can follow the pointer after it left the item.
pub fn hit_test_plane(camera_ray: &CameraRay, item: LayoutItemRef) -> Option<Vector3> {
    let target = item.target_box().filter(|target| target.visible)?;
    camera_ray.intersect_model_z0(target.bounds.pivoted_at_origin(), target.space)
}

/// A task with an arrangement tree, for tests.
#[cfg(test)]
pub mod test_task {
    use std::fmt;
    use std::future::Future;
    use std::time::Duration;

    use massive_animation::{AnimationCoordinator, MovementRuntime};
    use massive_context::{self as task_context, TaskContext};
    use massive_motion::{Interpolation, MotionProfile};
    use massive_scene::{AnyCollector, SceneChange};
    use massive_shapes::{FontManager, ShapingEngineKind};

    use super::install;

    /// How the layout runs of the task move and resize what they place.
    pub const MOTION_PROFILE: MotionProfile =
        MotionProfile::new(Duration::from_millis(250), Interpolation::CubicOut);

    /// Runs `future` with a task context and an arrangement tree installed, as a UI task runs.
    pub async fn with_layout_task<F: Future>(future: F) -> F::Output {
        with_layout_task_collecting::<SceneChange, F>(future).await
    }

    /// Runs `future` like `with_layout_task`, with a scene change queue of change type `C`, so
    /// a test can install a queue whose pushes never allocate.
    pub async fn with_layout_task_collecting<C, F>(future: F) -> F::Output
    where
        C: From<SceneChange> + fmt::Debug + Send + 'static,
        F: Future,
    {
        let context = TaskContext::new(
            AnyCollector::for_type::<C>(),
            AnimationCoordinator::new(),
            MovementRuntime::default(),
            // Any engine compiled into this build works. A test that shapes text loads its font.
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        );
        let layout = install(MOTION_PROFILE, future);
        task_context::with_context(context, layout).await
    }
}
