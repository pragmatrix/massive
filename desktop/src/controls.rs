//! The controls that show the desktop: its projects, launchers, and running instances (ADR 0052).
//!
//! They are nested like what they show. The [`DesktopControl`] holds the root project, a
//! [`ProjectControl`] holds a [`SlotControl`] for each of its slots, a [`LauncherControl`] holds
//! its running instances, and an [`InstanceControl`] shows the view of the application.
//!
//! Their building blocks that know nothing of the desktop, such as the title bar, are in
//! `massive-controls`. What shows the view of an application is in `massive-instances`.
//!
//! Which slots, launchers, and instances exist is decided elsewhere, in the desktop configuration
//! and the instance store. Every change of those is followed by the same change here.

use massive_layout::Size as LayoutSize;

mod desktop_control;
mod instance_control;
mod launcher_control;
mod project_control;
mod slot_control;

pub use desktop_control::DesktopControl;
pub use instance_control::{
    InstanceControl, InstanceTitleBarMetrics, TITLE_SEPARATOR, instance_extent,
};
pub use launcher_control::LauncherControl;
pub use project_control::ProjectControl;
pub use slot_control::SlotControl;

/// Returns the scale at which `size` fits `slot_size`, at most 1.
fn scale_to_fit(size: LayoutSize<3>, slot_size: LayoutSize<3>) -> f64 {
    [0, 1]
        .into_iter()
        .filter(|&axis| size[axis] > slot_size[axis])
        .map(|axis| f64::from(slot_size[axis]) / f64::from(size[axis]))
        .fold(1.0, f64::min)
}
