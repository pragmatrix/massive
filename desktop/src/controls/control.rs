use std::any::Any;

use massive_applications::task_context::{TaskMovement, movement};
use massive_motion::{Animated, Interpolation};

use super::arrangement_tree::with_tree;
use super::{LayoutItem, Resizes};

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

/// Takes a control out of the layout and fades it out where it is.
///
/// The control is dropped when the fade ends. It is dropped at once when it is not visible, when
/// the transaction snaps, or when it got a new parent or anchor since the last run.
pub fn exit(control: impl Control + Any + Send + Sync) {
    let item = control.layout_item().to_ref();
    let Some(duration) = with_tree(|tree| tree.fade_out(item)) else {
        return;
    };
    // This movement shows nothing. It takes as long as the fade and drops the control when it ends.
    let fade = movement(Animated::new(0.0), |_, _| {}).mount();
    fade.modify(move |progress: &mut Animated<f64>, context| {
        progress.animate_with(context, 1.0, duration, Interpolation::Linear);
    });
    fade.release_when_settled(control);
}
