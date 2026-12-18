//! Controls and the layout items they place through the layout processor (ADR 0052).
//!
//! The module imports nothing from the rest of the desktop, so it can move to a shared UI crate once
//! an application outside the desktop builds controls in its own view.

mod current_layout;
mod layout_change;
mod layout_item_handle;

use massive_scene::id_generator::IdSpace;

pub use layout_change::*;
pub use layout_item_handle::LayoutItemHandle;

/// The kind of the ids that name layout items, `Id<LayoutItem>`.
///
/// A layout item exists only as entries in the layout processor's tables, which its id indexes, so
/// this type has no values.
#[derive(Debug)]
pub enum LayoutItem {}

impl IdSpace for LayoutItem {}
