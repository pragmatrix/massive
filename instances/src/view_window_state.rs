use winit::window::CursorIcon;

use massive_geometry::Rect;

/// What the application asks of the window that shows its view.
#[derive(Debug, Clone, Default)]
pub struct ViewWindowState {
    pub title: String,
    pub cursor: CursorIcon,
    /// View-local text input area; `Some` enables the IME while the view is focused.
    pub ime_area: Option<Rect>,
}
