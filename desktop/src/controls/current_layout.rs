//! The entry points through which the desktop runs a task's layout and hit tests its layout items
//! (ADR 0052).

use std::future::Future;
use std::time::Duration;

use massive_geometry::{Point, Vector3};
use massive_motion::Interpolation;
use massive_renderer::RenderGeometry;
use massive_scene::LocationSpace;

use super::LayoutItemRef;
use super::arrangement_tree::{self, ArrangementTree};

/// The layout item a ray meets first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub item: LayoutItemRef,
    pub local_pos: Vector3,
    /// The hit's distance along the world ray, which orders hits front to back (see `RayHit::t`).
    pub t: f64,
    pub space: LocationSpace,
}

/// Runs `future` with an empty arrangement tree. A run animates its placements with `duration`
/// and `interpolation`, and hit testing treats hits closer than `coplanar_t_epsilon` as coplanar.
pub async fn install<F: Future>(
    duration: Duration,
    interpolation: Interpolation,
    coplanar_t_epsilon: f64,
    future: F,
) -> F::Output {
    let tree = ArrangementTree::new(duration, interpolation, coplanar_t_epsilon);
    arrangement_tree::scope(tree, future).await
}

/// Returns whether a layout run has anything to do.
pub fn needs_layout() -> bool {
    arrangement_tree::with_tree(|tree| tree.needs_layout())
}

/// Lays out what changed since the last run, in the animation mode of the transaction that calls
/// it. Returns whether any item got a new size.
pub fn lay_out() -> bool {
    arrangement_tree::with_tree(ArrangementTree::lay_out)
}

/// Panics if a leaf's resize was not taken, which catches an outpost without its owner. A
/// leaf that no run places is exempt, because it is resized again when it is shown.
pub fn check_taken() {
    arrangement_tree::with_tree(ArrangementTree::check_taken);
}

/// Finds the hit-testable layout item that the ray under `screen_point` meets first.
pub fn hit_test(geometry: &RenderGeometry, screen_point: Point) -> Option<Hit> {
    let _ = (geometry, screen_point);
    todo!()
}

/// Projects `screen_point` onto the local `z = 0` plane of `item`'s target box, also outside the
/// box, so a drag keeps reporting positions after the pointer left the item.
pub fn hit_test_plane(
    geometry: &RenderGeometry,
    screen_point: Point,
    item: LayoutItemRef,
) -> Option<Vector3> {
    let _ = (geometry, screen_point, item);
    todo!()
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
        let layout = install(
            Duration::from_millis(250),
            Interpolation::CubicOut,
            1e-6,
            future,
        );
        task_context::with_context(context, layout).await
    }
}
