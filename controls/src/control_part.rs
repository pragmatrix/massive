use crate::arrangement_tree::{LayoutItem, LayoutItemRef, Resizes};

/// Something that a layout can place.
///
/// A layout only needs this much, so it arranges a title bar and a whole project in the same way.
pub trait ControlPart {
    /// Returns the outermost layout item.
    fn layout_item(&self) -> LayoutItemRef;

    /// Returns the outermost layout item, for a layout to place it.
    fn layout_item_mut(&mut self) -> &mut LayoutItem;

    /// Applies the new sizes in `resizes`, and passes `resizes` on to what is inside.
    ///
    /// Called after a layout run that resized items. It must not change the layout, such as by
    /// adding or removing an item or by setting its size.
    fn apply_layout(&mut self, _resizes: &mut Resizes) {}
}
