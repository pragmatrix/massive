//! Controls, and the layout items that place them on screen (ADR 0052).
//!
//! A control owns its state, its visuals, and its layout items. A layout item is a box with a place
//! in the scene. It is either a [`Leaf`], which states its own size, or an [`Arrangement`], which
//! measures and places the items inserted into it. An item that belongs in no arrangement, such as
//! a tooltip, is anchored to another item.
//!
//! A change of a layout item does not move anything yet. [`current_layout::lay_out`] runs layout
//! once per transaction for everything that changed. When items got a new size, their controls then
//! apply it in [`Control::apply_layout`].
//!
//! Layout finds the control of a resized item by walking up from the item. That fails for an item
//! that is placed away from its control, such as a menu in an overlay. Such an item is called an
//! outpost, and it names its owner, an item of the control it belongs to.
//!
//! The module imports nothing from the rest of the desktop, so it can become a crate of its own.

mod arrangement;
mod arrangement_tree;
mod control;
pub mod current_layout;
mod layout_item;
pub mod prelude;
#[cfg(test)]
mod tests;

pub use arrangement::*;
pub use arrangement_tree::{LayoutItem, LayoutItemRef, Resizes};
pub use control::*;
pub use current_layout::Hit;
pub use layout_item::*;
