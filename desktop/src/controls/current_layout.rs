//! The entry points through which the desktop runs a task's layout and hit tests its layout items
//! (ADR 0052).

use std::any::Any;
use std::future::Future;
use std::time::Duration;

use massive_geometry::{Point, Vector3};
use massive_motion::Interpolation;
use massive_renderer::RenderGeometry;
use massive_scene::LocationSpace;

use super::arrangement_tree::{self, ArrangementTree};
use super::{LayoutItemRef, Resizes};

/// The layout item a ray meets first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit<T> {
    pub item: LayoutItemRef,
    /// The item's hit target.
    pub target: T,
    pub local_pos: Vector3,
    /// Where the ray meets the item between the near plane (0) and the far plane (1), which orders
    /// the hits of one space front to back.
    pub t: f64,
    pub space: LocationSpace,
}

/// Runs `future` with an empty arrangement tree. A run animates its placements with `duration`
/// and `interpolation`.
pub async fn install<F: Future>(
    duration: Duration,
    interpolation: Interpolation,
    future: F,
) -> F::Output {
    let tree = ArrangementTree::new(duration, interpolation);
    arrangement_tree::scope(tree, future).await
}

/// Returns whether a layout run has anything to do.
pub fn needs_layout() -> bool {
    arrangement_tree::with_tree(|tree| tree.needs_layout())
}

/// Lays out what changed since the last run, in the animation mode of the transaction that calls
/// it. When the run resized an item, calls `walk` once, which passes `resizes` down the control
/// tree so each control takes its size.
///
/// Panics when the walk changes the layout, because the result would then depend on how often
/// layout repeats. Also panics when the walk leaves the size of a leaf, which catches an outpost
/// without its owner.
pub fn lay_out(resizes: &mut Resizes, walk: impl FnOnce(&mut Resizes)) {
    arrangement_tree::with_tree(|tree| tree.lay_out(resizes));
    if resizes.is_empty() {
        return;
    }
    walk(resizes);
    assert!(
        !needs_layout(),
        "A control changed the layout while it applied its size, such as by measuring, adding, or \
         removing a layout item (ADR 0052)"
    );
    arrangement_tree::with_tree(|tree| tree.check_taken(resizes));
}

/// Finds the visible layout item with a hit target that the ray under `screen_point` meets first.
/// Panics when its target is not a `T`.
pub fn hit_test<T: Any + Clone>(geometry: &RenderGeometry, screen_point: Point) -> Option<Hit<T>> {
    arrangement_tree::with_tree(|tree| tree.hit_test(geometry, screen_point))
}

/// Projects `screen_point` onto the local `z = 0` plane of `item`'s target box, also outside the
/// box, so a drag keeps reporting positions after the pointer left the item. Returns `None` for an
/// invisible item.
pub fn hit_test_plane(
    geometry: &RenderGeometry,
    screen_point: Point,
    item: LayoutItemRef,
) -> Option<Vector3> {
    let target = item.target_box().filter(|target| target.visible)?;
    let model = target.bounds.pivoted_at_origin().to_matrix4();
    geometry.unproject_to_model_z0(screen_point, &model, target.space)
}

/// A task to run the tests of the arrangement tree in.
#[cfg(test)]
pub mod test_task {
    use std::fmt;
    use std::future::Future;
    use std::time::Duration;

    use massive_animation::{AnimationCoordinator, MovementRuntime};
    use massive_applications::task_context::{self, TaskContext};
    use massive_motion::Interpolation;
    use massive_renderer::FontManager;
    use massive_scene::{AnyCollector, SceneChange};
    use massive_shapes::ShapingEngineKind;

    use super::install;

    /// Runs `future` with a task context and an arrangement tree installed, as the desktop's task
    /// runs.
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
            // Any engine compiled into this build works, because the tests never shape.
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        );
        let layout = install(Duration::from_millis(250), Interpolation::CubicOut, future);
        task_context::with_context(context, layout).await
    }
}
