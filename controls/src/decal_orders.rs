//! The decal orders of this crate's controls, from the lowest to the highest.
//!
//! The renderer draws a visual with a higher decal order over one with a lower. The controls overlap
//! in one window, so their orders are only right together.

/// The text of a title bar, over its background, which has no decal order.
pub const TITLE_BAR_TEXT: usize = 0;

/// Returns the order of the background of a title bar that fades out. Its text takes the next one.
///
/// It covers the bars that are shown, and with a higher `nesting_depth` also the other bars that
/// fade out, each with its text.
pub fn fading_title_bar_background(nesting_depth: usize) -> usize {
    TITLE_BAR_TEXT + 1 + 2 * nesting_depth
}

/// The hover outline, over all title bars that fade out.
pub const HOVER_OUTLINE: usize = BADGE - 1;

/// The badge, over everything else in the window.
pub const BADGE: usize = usize::MAX;
