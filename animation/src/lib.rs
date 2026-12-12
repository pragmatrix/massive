//! The animation cycle of a task: its animation coordinator and its movement runtime (see the
//! glossary). How a single value moves lives in `massive-motion`.

mod animation_coordinator;
mod movement_runtime;
mod time_scale;

pub use animation_coordinator::*;
pub use movement_runtime::*;
pub use time_scale::*;
