//! The camera's desired view: it frames the keyboard focus at the zoom level, and keeps an
//! extended selection in view (ADR 0018, ADR 0032).

use massive_geometry::PixelCamera;

use super::DesktopSystem;

impl DesktopSystem {
    /// Returns the camera that frames the keyboard focus at the zoom level, widened to an extended
    /// selection. `None` while nothing has the keyboard focus.
    pub fn desired_camera(&self) -> Option<PixelCamera> {
        let focused = self.keyboard_focus.focused()?;
        let zoom_geometry = self.zoom_geometry();
        let camera = zoom_geometry.resolve_camera_for_target(focused, self.zoom_level);
        let Some(outline) = self.selection_outline(focused) else {
            return Some(camera);
        };
        let selection_camera = zoom_geometry.camera_for_selection(&outline, self.slot_extent());
        Some(zoom_geometry.joined_camera(camera, selection_camera))
    }
}
