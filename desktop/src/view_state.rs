//! What the desktop knows about the view an instance shows. It is dropped with the view, so nothing
//! kept about a view outlives it.

use winit::window::CursorIcon;

use massive_applications::ViewId;
use massive_geometry::Rect;
use massive_input::HeldKeys;

/// The view an instance shows, as far as the desktop has to know it.
#[derive(Debug)]
pub struct ViewState {
    id: ViewId,
    /// What the window shows while the view is focused.
    pub window_state: ViewWindowState,
    pub held_keys: HeldKeys,
}

impl ViewState {
    pub fn new(id: ViewId) -> Self {
        Self {
            id,
            window_state: ViewWindowState::default(),
            held_keys: HeldKeys::default(),
        }
    }

    pub fn id(&self) -> ViewId {
        self.id
    }
}

#[derive(Debug, Clone, Default)]
pub struct ViewWindowState {
    pub title: String,
    pub cursor: CursorIcon,
    /// View-local text input area; `Some` enables the IME while the view is focused.
    pub ime_area: Option<Rect>,
}
