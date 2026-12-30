//! How a control reacts: its behavior, and what the behavior is asked with.

use std::fmt::Debug;

use massive_geometry::{PixelCamera, SizePx};
use massive_input::{Direction, ViewEvent};
use massive_layout::ChildIndex;

use crate::control::{Control, ControlId};
use crate::key_input::KeyInput;
use crate::layouter::ChildLayouter;

/// The types that all controls of one control tree share.
///
/// They let controls that do not know each other work in the same tree.
pub trait ControlDomain: Debug + Sized + 'static {
    /// What a control asks the application to do.
    type Command;
    /// What a control has to know for a key and cannot see from its place in the tree.
    type KeyFacts;
    /// How much a camera shows around the focused control.
    type ZoomLevel: Copy;
}

/// Decides how a control reacts, such as to a key or to the focus.
///
/// Where its parts and children go is not decided here but by its
/// [`ControlLayout`](crate::ControlLayout), because a layout run never calls a control.
///
/// Every function has a default that changes nothing, so a control states only what it does. A
/// control is `Send`, because the task that owns the control tree may move between threads.
pub trait ControlBehavior<D: ControlDomain>: Debug + Send + Sized + 'static {
    /// Names the layout inputs that this control sets.
    ///
    /// Any child layouter with the same inputs can arrange the children.
    type ChildLayouter: ChildLayouter + ?Sized;

    /// Decides what a key does while this control has the focus itself.
    fn handle_key_input(
        _control: &Control<Self, D>,
        _key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Decides what a key does while a control inside this one has the focus.
    ///
    /// Without it, a shortcut such as the one that starts an instance would not work while an
    /// application has the focus.
    fn handle_key_input_for_inner_control(
        _control: &Control<Self, D>,
        _key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Handles an event that was sent to this control, such as a click on it.
    ///
    /// Returns the command that the event stands for, or `None` when it stands for none.
    fn handle_event(_control: &mut Control<Self, D>, _event: ViewEvent) -> Option<D::Command> {
        None
    }

    /// Computes the camera that shows this control or a part of it.
    ///
    /// `focused_child` is `None` when this control itself has the focus. Returns `None` to leave
    /// the camera to the control around this one.
    fn camera(
        _control: &Control<Self, D>,
        _focused_child: Option<ChildIndex>,
        _context: &CameraContext<D>,
    ) -> Option<PixelCamera> {
        None
    }

    /// Finds the child that the focus goes on to, or returns `None` to keep it in this control.
    fn find_child_to_focus(
        _control: &Control<Self, D>,
        _reason: FocusReason,
    ) -> Option<ChildIndex> {
        None
    }

    /// Returns which controls a ray can hit, of this one and those inside it.
    ///
    /// Each control inside still decides for itself.
    fn hittability(_control: &Control<Self, D>) -> Hittability {
        Hittability::All
    }
}

/// Which controls a ray can hit, of a control and those inside it.
///
/// The ray passes through a control that it cannot hit to what is behind it. Without it, a view
/// that shows nothing yet would take the clicks that should select its instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hittability {
    All,
    AllButItself,
}

/// A key that a control may consume, together with the key facts.
///
/// Without the facts, a control could not decide about a key that depends on what it cannot see from
/// its place in the control tree.
#[derive(Debug)]
pub struct OfferedKeyInput<'a, D: ControlDomain> {
    pub input: &'a KeyInput,
    pub facts: &'a D::KeyFacts,
}

/// What a control did with a key.
#[derive(Debug)]
pub enum KeyOutcome<C> {
    /// The control has no use for the key, so the next one is asked.
    Pass,
    Consumed(C),
    /// Send the event to the control that returned it, once it can be changed.
    Forward(ViewEvent),
}

/// Which of the controls on the path to the focused one is asked for a key first.
///
/// Without it, either no shortcut could win over the focused application, or no application could
/// keep a key that the desktop uses, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOrder {
    OutermostFirst,
    FocusedFirst,
}

/// Where the delivery of a key ended.
///
/// The caller derives the input focus from it.
#[derive(Debug)]
pub enum KeyDelivery<C> {
    /// No control had a use for the key, or the focused control is not inside.
    Dropped,
    Consumed(C),
    Forwarded {
        to: ControlId,
        event: ViewEvent,
    },
}

/// Why the focus goes to a control, or on to one of its children.
///
/// A control picks another child for an arrow key than for Enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusReason {
    /// An arrow key moved the focus in this direction.
    Moving(Direction),
    /// Zoom In goes one step down.
    ZoomingIn,
    /// Enter goes down as far as possible.
    Entering,
    /// The control takes the place of one that had the focus, such as one that was removed.
    Replacing,
}

/// The column that the arrow keys up and down keep to.
///
/// Without it, passing a short row would move the focus to another column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationColumn {
    /// The control whose children have these columns.
    pub parent: ControlId,
    pub column: u32,
}

/// What a control needs to know to compute a camera, besides what it holds itself.
///
/// Without it, every control would have to keep the size of the window and the zoom level.
#[derive(Debug)]
pub struct CameraContext<D: ControlDomain> {
    pub zoom_level: D::ZoomLevel,
    /// The size of the window that the camera has to fill.
    pub window_size: SizePx,
}
