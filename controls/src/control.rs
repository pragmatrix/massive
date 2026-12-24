use crate::arrangement_tree::{LayoutItem, Resizes};

/// A part of the user interface with its state, visuals, and layout items.
///
/// It may own other controls.
///
/// Layout works only on the layout items and never calls a control.
pub trait Control {
    /// Returns the outermost layout item of the control.
    fn layout_item(&self) -> &LayoutItem;

    /// Applies the new sizes in `resizes` to the control, and passes `resizes` on to its child
    /// controls.
    ///
    /// Called after a layout run that resized items. It must not change the layout, such as by
    /// adding or removing an item or by setting its size.
    fn apply_layout(&mut self, _resizes: &mut Resizes) {}
}
