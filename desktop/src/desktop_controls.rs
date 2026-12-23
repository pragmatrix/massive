//! The controls that show the desktop: its projects, launchers, and running instances (ADR 0052).
//!
//! They are nested like what they show. The [`DesktopControl`] holds the root project, a
//! [`ProjectControl`] holds a [`SlotControl`] for each of its slots, a [`LauncherControl`] holds
//! its running instances, and an [`InstanceControl`] shows the view of the application.
//!
//! Which slots, launchers, and instances exist is decided elsewhere, in the desktop configuration
//! and the instance store. Every change of those is followed by the same change here.

mod badge;
mod desktop_control;
mod hosted_view;
mod hover_outline;
mod instance_control;
mod launcher_control;
mod launcher_face;
mod matrix;
mod project_control;
mod slot_control;
mod title_bar;
mod visor;

pub use desktop_control::DesktopControl;
pub use hosted_view::{ApplicationView, HostedView, InstanceRoot};
pub use instance_control::{
    InstanceControl, InstanceTitleBarMetrics, TITLE_SEPARATOR, instance_extent,
};
pub use launcher_control::LauncherControl;
pub use matrix::Matrix;
pub use project_control::ProjectControl;
pub use slot_control::SlotControl;
pub use visor::Visor;
