//! Task-local access to the contexts owned by one UI task.
//!
//! A [`TaskContext`] holds what one task needs to draw: the queue of its scene changes, its
//! animation state, and its shaping context for text. [`with_context`] installs it, and the
//! functions here reach it from anywhere in the task.
//!
//! A task handles each event in one **animation cycle**, in which every animated value reads the
//! same animation time. A [`FrameCycle`] opens and ends it. Whatever reads the animation time, such
//! as [`animation_time`] or [`TaskAnimated::animate`], panics without one.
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

// The functions of the frame-cycle protocol stay private, because only a `FrameCycle` opens a cycle
// (ADR 0008). Instance teardown ends one without it, through `with_animation_and_movement`.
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
