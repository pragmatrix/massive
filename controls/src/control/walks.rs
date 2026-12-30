//! The walks through a control and everything inside it.
//!
//! Each reads the owners of a layout item once, from the inside out, and then goes from child to
//! child, from the outside in.

use std::iter;

use smallvec::SmallVec;

use massive_geometry::{PixelCamera, Vector3};
use massive_input::Direction;
use massive_layout::ChildIndex;
use massive_scene::CameraRay;

use super::{AnyControl, Control, ControlId};
use crate::arrangement_tree::{LayoutItemRef, current_layout};
use crate::control_behavior::{
    CameraContext, ControlBehavior, ControlDomain, FocusReason, Hittability, KeyDelivery, KeyOrder,
    KeyOutcome, NavigationColumn, OfferedKeyInput,
};
use crate::focus_path::{FocusPath, PathResolver};
use crate::key_input::KeyInput;

/// The number of controls that a [`ControlPath`] holds without allocating.
///
/// A view in the root project is the 5th control on its path: desktop, project, launcher, instance,
/// view. Each nested project adds one, so this is enough for three of them. An estimate, bounded
/// below by the 5 and above by the 16 bytes that each control takes on the stack.
const INLINE_PATH_LENGTH: usize = 8;

/// The controls from the one where a walk starts to one inside it, from the outside in.
///
/// A key and a camera ask these controls one after the other.
#[derive(Debug)]
pub struct ControlPath<'a, D: ControlDomain>(SmallVec<[&'a dyn AnyControl<D>; INLINE_PATH_LENGTH]>);

impl<'a, D: ControlDomain> ControlPath<'a, D> {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &'a dyn AnyControl<D>> {
        self.0.iter().copied()
    }

    /// Returns the controls from the inside out, each with its child on the path.
    ///
    /// The child is `None` for the innermost control.
    fn inside_out(&self) -> impl Iterator<Item = (&'a dyn AnyControl<D>, Option<ChildIndex>)> {
        let mut inner: Option<ControlId> = None;
        self.iter().rev().map(move |control| {
            let child_on_path = inner.replace(control.id()).map(|child| {
                control
                    .index_of_child(child)
                    .expect("a path leads from each control to one of its children")
            });
            (control, child_on_path)
        })
    }
}

/// The walks through this control and everything inside it.
impl<C: ControlBehavior<D>, D: ControlDomain> Control<C, D> {
    /// Finds the control with the id `control`: this one, a child, or one further inside.
    ///
    /// Returns `None` when it was dropped, is in another control tree, or is not reached through
    /// children.
    pub fn find_control(&self, control: ControlId) -> Option<&dyn AnyControl<D>> {
        self.path_to(control)?.iter().next_back()
    }

    /// Finds a control for changing it. See [`Self::find_control`].
    pub fn find_control_mut(&mut self, control: ControlId) -> Option<&mut dyn AnyControl<D>> {
        let owners = control
            .layout_item()
            .owners_below(self.id().layout_item())?;
        let mut innermost: &mut dyn AnyControl<D> = self;
        for item in owners.outside_in() {
            if let Some(index) = innermost.index_of_child(ControlId(item)) {
                innermost = innermost.child_mut(index);
            }
        }
        (innermost.id() == control).then_some(innermost)
    }

    /// Returns the controls from this one to `control`.
    ///
    /// Without it, every walk would have to find its own way from the owners of a layout item to
    /// the controls.
    ///
    /// Returns `None` when [`Self::find_control`] does not find `control`.
    pub fn path_to(&self, control: ControlId) -> Option<ControlPath<'_, D>> {
        let owners = control
            .layout_item()
            .owners_below(self.id().layout_item())?;
        let mut innermost: &dyn AnyControl<D> = self;
        let mut path = SmallVec::from_slice(&[innermost]);
        // Items that are no children, such as the arrangement that holds them, lead nowhere.
        for item in owners.outside_in() {
            if let Some(index) = innermost.index_of_child(ControlId(item)) {
                innermost = innermost.child(index);
                path.push(innermost);
            }
        }
        // A control that is kept as a part is no child, so the way to it ends before.
        (innermost.id() == control).then_some(ControlPath(path))
    }

    /// Offers a key to the controls from this one to the focused one, in the given order.
    ///
    /// Ends at the first control that does not pass it on.
    pub fn offer_key_input(
        &self,
        focused: ControlId,
        input: &KeyInput,
        order: KeyOrder,
        facts: &D::KeyFacts,
    ) -> KeyDelivery<D::Command> {
        let Some(path) = self.path_to(focused) else {
            return KeyDelivery::Dropped;
        };
        let mut unasked = path.iter();
        let asked = iter::from_fn(|| match order {
            KeyOrder::OutermostFirst => unasked.next(),
            KeyOrder::FocusedFirst => unasked.next_back(),
        });
        let key = OfferedKeyInput { input, facts };
        for control in asked {
            let outcome = if control.id() == focused {
                control.handle_key_input(&key)
            } else {
                control.handle_key_input_for_inner_control(&key)
            };
            match outcome {
                KeyOutcome::Pass => {}
                KeyOutcome::Consumed(command) => return KeyDelivery::Consumed(command),
                KeyOutcome::Forward(event) => {
                    return KeyDelivery::Forwarded {
                        to: control.id(),
                        event,
                    };
                }
            }
        }
        KeyDelivery::Dropped
    }

    /// Finds the control inside this one that the focus goes on to.
    ///
    /// Returns `None` when this control keeps the focus.
    pub fn find_control_to_focus(&self, reason: FocusReason) -> Option<ControlId> {
        let child = &self.children[C::find_child_to_focus(self, reason)?];
        let reason_inside = match reason {
            // Zoom In goes one step only.
            FocusReason::ZoomingIn => FocusReason::Replacing,
            FocusReason::Moving(_) | FocusReason::Entering | FocusReason::Replacing => reason,
        };
        child
            .find_control_to_focus(reason_inside)
            .or_else(|| Some(child.id()))
    }

    /// Finds the control that an arrow key focuses, and the navigation column from then on.
    ///
    /// Returns `None` when there is nothing in that direction.
    pub fn find_focus_after_arrow(
        &self,
        focused: ControlId,
        direction: Direction,
        column: Option<NavigationColumn>,
    ) -> Option<(ControlId, Option<NavigationColumn>)> {
        let path = self.path_to(focused)?;
        path.inside_out().find_map(|(control, child_on_path)| {
            let child = child_on_path?;
            let parent = control.id();
            // A column that was set in another control counts nothing here.
            let column_here = column
                .filter(|column| column.parent == parent)
                .map(|column| column.column);
            let neighbor = control.neighbor_of_child(child, direction, column_here)?;
            let neighbor = control.child(neighbor);
            let focused = neighbor
                .find_control_to_focus(FocusReason::Moving(direction))
                .unwrap_or_else(|| neighbor.id());
            let column = match direction {
                Direction::Up | Direction::Down => {
                    column_here.or_else(|| control.column_of_child(child))
                }
                Direction::Left | Direction::Right => None,
            };
            Some((
                focused,
                column.map(|column| NavigationColumn { parent, column }),
            ))
        })
    }

    /// Lets every control on the way to `focused` remember the child that leads there.
    ///
    /// The focus can then return the same way, such as with Enter.
    ///
    /// Call it when the focus is about to leave `focused`. Changes nothing when `focused` is no
    /// longer inside this control.
    pub fn remember_focus(&mut self, focused: ControlId) {
        if self.find_control(focused).is_none() {
            return;
        }
        let owners = focused
            .layout_item()
            .owners_below(self.id().layout_item())
            .expect("a control was just found through its owners");
        let mut innermost: &mut dyn AnyControl<D> = self;
        for item in owners.outside_in() {
            if let Some(index) = innermost.index_of_child(ControlId(item)) {
                innermost.remember_focused_child(index);
                innermost = innermost.child_mut(index);
            }
        }
    }

    /// Computes the camera for the focused control, or returns `None` when no control knows one.
    pub fn compute_camera_for(
        &self,
        focused: ControlId,
        context: &CameraContext<D>,
    ) -> Option<PixelCamera> {
        self.path_to(focused)?
            .inside_out()
            .find_map(|(control, focused_child)| control.camera(focused_child, context))
    }

    /// Finds what `ray` hits in this control, and where it hits it.
    ///
    /// Returns this control when the ray hits nothing inside, even when its
    /// [hittability](ControlBehavior::hittability) is [`Hittability::AllButItself`]. While a
    /// control has `captured` the pointer, only the plane of that control is tested.
    ///
    /// Returns `None` when the ray also misses the plane, when the control is not visible, or when
    /// the captured one is no longer inside.
    pub fn hit_test(
        &self,
        ray: &CameraRay,
        captured: Option<ControlId>,
    ) -> Option<(ControlId, Vector3)> {
        let plane_of = |control: ControlId| {
            let local_pos = current_layout::hit_test_plane(ray, control.layout_item())?;
            Some((control, local_pos))
        };
        match captured {
            Some(captured) => plane_of(self.find_control(captured)?.id()),
            None => {
                let is_hittable = |item| self.is_hittable(item);
                current_layout::hit_test_inside(ray, self.id().layout_item(), is_hittable)
                    .map(|hit| (hit.target, hit.local_pos))
                    .or_else(|| plane_of(self.id()))
            }
        }
    }

    /// Returns whether a ray can hit the control whose outermost layout item is `item`.
    ///
    /// A control that another one holds as a part cannot be hit, as no part can.
    fn is_hittable(&self, item: LayoutItemRef) -> bool {
        let Some(control) = self.find_control(ControlId(item)) else {
            return false;
        };
        match control.hittability() {
            Hittability::All => true,
            Hittability::AllButItself => false,
        }
    }
}

/// Tells the event router which controls the pointer and the focus enter and leave.
impl<C: ControlBehavior<D>, D: ControlDomain> PathResolver<ControlId> for Control<C, D> {
    fn parent(&self, control: &ControlId) -> Option<ControlId> {
        let path = self.path_to(*control)?;
        path.iter().rev().nth(1).map(|parent| parent.id())
    }

    // Not the default, which asks for one parent after the other and walks down to each again.
    fn resolve_path(&self, control: Option<&ControlId>) -> FocusPath<ControlId> {
        let Some(&control) = control else {
            return Vec::new().into();
        };
        let ids: Vec<_> = match self.path_to(control) {
            Some(path) => path.iter().map(|control| control.id()).collect(),
            // The router still has to tell a control that was dropped or taken that it is left.
            None => vec![control],
        };
        ids.into()
    }
}
