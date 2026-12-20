//! Controls and the arrangement tree they change directly through their layout items (ADR 0052).
//!
//! The module imports nothing from the rest of the desktop, so it can move to a shared UI crate once
//! an application outside the desktop builds controls in its own view.

mod arrangement;
mod arrangement_tree;
mod control;
pub mod current_layout;
mod layout_item;
#[cfg(test)]
mod tests;

pub use arrangement::*;
pub use control::*;
pub use current_layout::Hit;
pub use layout_item::*;
