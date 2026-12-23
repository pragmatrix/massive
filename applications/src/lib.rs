use derive_more::{Display, From};
use massive_motion::Instant;
use uuid::Uuid;

mod application;
mod frame;
mod instance_context;
mod instance_environment;
mod instance_event;
mod key_event;
mod mcp;
pub mod prelude;
mod project;
mod tool;
mod view;
mod view_builder;
mod view_event;

pub use application::*;
pub use frame::*;
pub use instance_context::*;
pub use instance_environment::*;
pub use instance_event::*;
pub use key_event::*;
pub use massive_context as task_context;
pub use mcp::*;
pub use project::*;
pub use task_context::{TaskAnimated, TaskShaper, TaskTimeScale};
pub use tool::*;
pub use view::*;
pub use view_event::*;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, From, Display)]
pub struct InstanceId(Uuid);

impl InstanceId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Uuid::new_v4().into()
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, From)]
pub struct ViewId(Uuid);

impl ViewId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Uuid::new_v4().into()
    }
}

/// Identifies a shell presentation clock.
///
/// This is neither a [`ViewId`], which identifies logical application content and input targets,
/// nor a native window identifier. A presentation may be backed by a window, an embedded surface,
/// or another host-specific rendering target.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, From)]
pub struct PresentationId(Uuid);

impl PresentationId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Uuid::new_v4().into()
    }
}

/// A presentation clock tick: the presentation that became ready for the next frame, and the time
/// the shell observed the vblank that released it.
///
/// Refresh cycles start at `vblank_time`, so animated values do not depend on how long the message
/// took to reach the application.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct PresentationTick {
    pub presentation_id: PresentationId,
    pub vblank_time: Instant,
}
