use massive_controls::ControlDomain;

use crate::desktop_system::{DesktopCommand, Shortcut, ZoomLevel};

/// The [control domain](ControlDomain) of the desktop's controls.
///
/// Without it, they could not be nested in one control tree.
#[derive(Debug)]
pub struct DesktopDomain;

impl ControlDomain for DesktopDomain {
    type Command = DesktopCommand;
    type KeyFacts = DesktopKeyFacts;
    type ZoomLevel = ZoomLevel;
}

/// What the desktop's controls have to know for a key.
///
/// Without it, every control would recognize the shortcut again, and none could tell whether the
/// camera is close enough for Cmd+Enter.
#[derive(Debug, Clone, Copy)]
pub struct DesktopKeyFacts {
    /// `None` when the key is no shortcut of the desktop.
    pub shortcut: Option<Shortcut>,
    /// Whether the camera shows the focused control itself. Cmd+Enter acts only then.
    pub fully_zoomed_in: bool,
    pub selection_is_extended: bool,
}
