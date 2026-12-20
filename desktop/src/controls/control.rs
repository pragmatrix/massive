use std::any::Any;

use super::{LayoutItem, arrangement_tree};

/// A self-contained, single-phase UI control. Controls may be leaves or composites that define
/// arrangements and own child controls directly.
///
/// Layout never calls a control, so a layout run needs no access to the controls and the tree
/// never holds one.
pub trait Control {
    /// Returns the outermost of the control's layout items.
    fn layout_item(&self) -> &LayoutItem;

    /// Applies the sizes the last layout run gave the control's layout items, and lets the child
    /// controls below a resized item do the same.
    fn apply_layout(&mut self) {}
}

/// Takes a control out of layout at once and lets it fade out where it was placed.
///
/// The control lives until its fade ends, so its visuals stay on screen while they fade. A control
/// that was never shown, or one that exits in a snapping transaction, drops at once.
pub fn exit(control: impl Control + Any + Send + Sync) {
    arrangement_tree::fade_out(control.layout_item().to_ref());
    todo!("keep `control` alive until its fade ends")
}
