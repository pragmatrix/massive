mod aggregates;
mod application_registry;
mod coordinate_mapper;
// Nothing uses the controls until the desktop migrates to them (ADR 0052, Phase 4).
#[expect(dead_code)]
#[cfg_attr(not(test), expect(unused_imports))]
mod controls;
pub(crate) mod desktop;
#[expect(dead_code, unused_imports)]
mod desktop_controls;
mod desktop_environment;
mod desktop_presenter;
mod desktop_system;
mod effect_scheduler;
mod event_router;
mod focus_path;
mod hit_tester;
mod instance_manager;
mod instance_presenter;
mod instance_store;
mod policy;
mod projects;
mod security;
mod structural_location;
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
