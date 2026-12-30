//! The controls that show the desktop: its projects, launchers, and running instances (ADR 0052).
//!
//! They are nested like what they show. The [`DesktopControl`] holds the root project, a
//! [`ProjectControl`] holds a launcher or a nested project for each of its slots, a
//! [`LauncherControl`] holds its running instances, and an [`InstanceControl`] shows the view of the
//! application.
//!
//! Their building blocks that know nothing of the desktop, such as the title bar, are in
//! `massive-controls`. What shows the view of an application is in `massive-instances`.
//!
//! Which slots, launchers, and instances exist is decided elsewhere, in the desktop configuration
//! and the instance store. Every change of those is followed by the same change here.

mod desktop_control;
mod desktop_domain;
mod instance_control;
mod launcher_control;
mod project_control;

pub use desktop_control::DesktopControl;
pub use desktop_domain::{DesktopDomain, DesktopKeyFacts};
pub use instance_control::{
    InstanceControl, InstanceOperations, InstanceParts, InstanceTitleBarMetrics, TITLE_SEPARATOR,
    instance_extent,
};
pub use launcher_control::{LauncherControl, LauncherOperations, LauncherParts};
pub use project_control::{
    ProjectControl, ProjectOperations, ProjectParts, SlotControl, slot_content,
};
