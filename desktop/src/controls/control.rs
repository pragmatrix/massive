use std::any::Any;

use massive_applications::task_context::{TaskMovement, movement};
use massive_motion::{Animated, Interpolation};

use super::arrangement_tree::with_tree;
use super::{LayoutItem, Resizes};

/// A self-contained, single-phase UI control. Controls may be leaves or composites that define
/// arrangements and own child controls directly.
///
/// Layout never calls a control, so a layout run needs no access to the controls and the tree
/// never holds one.
pub trait Control {
    /// Returns the outermost of the control's layout items.
    fn layout_item(&self) -> &LayoutItem;

    /// Takes the sizes of the control's layout items from `resizes` and applies them, and lets the
    /// child controls below a resized item do the same. It must not change the layout, such as by
    /// measuring, adding, or removing a layout item, because layout runs once per transaction.
    fn apply_layout(&mut self, _resizes: &mut Resizes) {}
}

/// Takes a control out of layout at once and fades it out where the last run placed it.
///
/// The control lives until its fade ends, so its visuals stay on screen while they fade. It drops
/// at once when the transaction snaps, nothing of it is shown, or it moved to another parent or
/// anchor since the last run.
pub fn exit(control: impl Control + Any + Send + Sync) {
    let item = control.layout_item().to_ref();
    let Some(duration) = with_tree(|tree| tree.fade_out(item)) else {
        return;
    };
    // The movement shows nothing. It starts in the same animation cycle as the fade and takes as
    // long, so releasing it drops the control when the fade has ended.
    let fade = movement(Animated::new(0.0), |_, _| {}).mount();
    fade.modify(move |progress: &mut Animated<f64>, context| {
        progress.animate_with(context, 1.0, duration, Interpolation::Linear);
    });
    fade.release_when_settled(control);
}
