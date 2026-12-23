//! Task-local access to the contexts owned by one UI task.
//!
//! A [`TaskContext`] holds a task's change queue, animation state, and shaping context, and
//! [`with_context`] installs it. A [`FrameCycle`] opens the task's animation cycle, which most
//! animation accessors require.
//!
//! Each trait named `Task` plus the type or capability it extends, such as [`TaskAnimated`], gives
//! that type methods that read the task's contexts, so the call site names no shaper or clock
//! (ADR 0008). They mirror methods that take the context explicitly, such as `animate_with`.
//!
//! These traits live here rather than next to their types in `massive-shapes`, `massive-motion`
//! or `massive-animation`, because the task-locals they read are installed above those crates.

mod animation;
mod frame_cycle;
mod shaper;
mod task_context;

// The functions of the frame-cycle protocol stay private, because only a `FrameCycle` may open or
// close a cycle (ADR 0008).
pub use animation::{
    SnapScope, TaskAnimated, TaskMovement, TaskMovementBuilder, TaskTimeScale,
    allocate_animation_time, animation_mode, animation_time, movement, snap_scope,
    with_animation_and_movement,
};
pub use frame_cycle::FrameCycle;
/// The owning shaping handle an application holds while it shapes, and the trait that shapes one
/// text through it.
pub use shaper::{Shaper, TaskShaper, shaper};
pub use task_context::{
    TaskContext, drop_with_context, fonts, submit, take_changes, with_context,
    with_context_and_final_changes,
};
