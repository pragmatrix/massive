use massive_controls::ControlDomain;

use crate::desktop_system::{DesktopCommand, ZoomLevel};

/// The types that the desktop's controls share.
#[derive(Debug)]
pub struct DesktopDomain;

impl ControlDomain for DesktopDomain {
    type Command = DesktopCommand;
    /// The view asks for no facts. The instance is the first control that does.
    type KeyFacts = ();
    type ZoomLevel = ZoomLevel;
}
