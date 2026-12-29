//! What runs applications and shows their views.
//!
//! The **instance manager** ([`InstanceManager`]) runs each instance of an application on a thread
//! of its own. A **hosted view** ([`HostedView`]) shows the view of an instance and tells the
//! application its size. It hangs the view below an **instance root** ([`InstanceRoot`]), which
//! exists before the hosted view, because an instance is started with its place in the scene.

mod hosted_view;
mod instance_manager;
mod view_window_state;

pub use hosted_view::{ApplicationView, HostedView, HostedViewStyle, InstanceRoot};
pub use instance_manager::{InstanceEnd, InstanceManager, ViewPath};
pub use view_window_state::ViewWindowState;
