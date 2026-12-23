mod aggregates;
mod application_registry;
// Outposts, hit layers, and hit clipping have no user yet besides the tests (ADR 0052).
#[cfg_attr(not(test), expect(dead_code))]
mod controls;
pub(crate) mod desktop;
mod desktop_controls;
mod desktop_environment;
mod desktop_system;
mod effect_scheduler;
mod event_router;
mod focus_path;
mod hit_tester;
mod instance_manager;
mod instance_store;
mod policy;
mod projects;
mod security;
mod targeted_event;
mod tools;
mod view_state;
mod window_state;

pub use aggregates::*;
pub use desktop::Desktop;
pub use desktop_environment::*;
pub use desktop_system::DesktopTarget;
pub use event_router::EventRouter;
pub use event_router::HitTest;
pub use event_router::{PointerFocusChange, PointerFocusTarget, RouterOutput, RouterStep};
pub use massive_shapes::{FontPolicy, ShapingEngineKind};
pub use targeted_event::EventTransition;
