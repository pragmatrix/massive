use std::any::Any;
use std::fmt::Debug;

use massive_geometry::PixelCamera;
use massive_input::{Direction, ViewEvent};
use massive_layout::ChildIndex;

use super::{Control, ControlId};
use crate::control_behavior::{
    CameraContext, ControlBehavior, ControlDomain, FocusReason, Hittability, KeyOutcome,
    OfferedKeyInput,
};
use crate::control_part::ControlPart;

/// A control whose type is not known, so that controls of different kinds can be kept in one list.
///
/// Only [`Control`] implements it. A walk reaches the controls inside a control through it.
pub trait AnyControl<D: ControlDomain>: ControlPart + Any + Debug + Send {
    fn id(&self) -> ControlId;

    /// See [`ControlBehavior::handle_event`].
    fn handle_event(&mut self, event: ViewEvent) -> Option<D::Command>;

    /// See [`Control::find_control_to_focus`].
    fn find_control_to_focus(&self, reason: FocusReason) -> Option<ControlId>;

    /// See [`ControlBehavior::handle_key_input`].
    fn handle_key_input(&self, key: &OfferedKeyInput<D>) -> KeyOutcome<D::Command>;

    /// See [`ControlBehavior::handle_key_input_for_inner_control`].
    fn handle_key_input_for_inner_control(
        &self,
        key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command>;

    /// See [`ControlBehavior::camera`].
    fn camera(
        &self,
        focused_child: Option<ChildIndex>,
        context: &CameraContext<D>,
    ) -> Option<PixelCamera>;

    /// See [`ControlBehavior::hittability`].
    fn hittability(&self) -> Hittability;

    /// See [`ControlChildren::index_of`](super::ControlChildren::index_of).
    fn index_of_child(&self, control: ControlId) -> Option<ChildIndex>;

    fn child(&self, index: ChildIndex) -> &dyn AnyControl<D>;

    fn child_mut(&mut self, index: ChildIndex) -> &mut dyn AnyControl<D>;

    /// See [`ChildLayouter::neighbor`](crate::layouter::ChildLayouter::neighbor).
    fn neighbor_of_child(
        &self,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex>;

    /// See [`ChildLayouter::column_of`](crate::layouter::ChildLayouter::column_of).
    fn column_of_child(&self, child: ChildIndex) -> Option<u32>;

    /// Remembers `child` as the one that last had the focus.
    fn remember_focused_child(&mut self, child: ChildIndex);
}

impl<D: ControlDomain> dyn AnyControl<D> {
    /// Returns the control if its parts are a `C`.
    pub fn get<C: ControlBehavior<D>>(&self) -> Option<&Control<C, D>> {
        (self as &dyn Any).downcast_ref()
    }

    /// Returns the control for changing it if its parts are a `C`.
    pub fn get_mut<C: ControlBehavior<D>>(&mut self) -> Option<&mut Control<C, D>> {
        (self as &mut dyn Any).downcast_mut()
    }

    /// Takes the control out of its box if its parts are a `C`, or returns it unchanged.
    pub fn downcast<C: ControlBehavior<D>>(self: Box<Self>) -> Result<Control<C, D>, Box<Self>> {
        if self.get::<C>().is_none() {
            return Err(self);
        }
        let control: Box<dyn Any> = self;
        Ok(*control
            .downcast()
            .expect("the type was checked just before"))
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> AnyControl<D> for Control<C, D> {
    fn id(&self) -> ControlId {
        self.id()
    }

    fn handle_event(&mut self, event: ViewEvent) -> Option<D::Command> {
        C::handle_event(self, event)
    }

    fn find_control_to_focus(&self, reason: FocusReason) -> Option<ControlId> {
        self.find_control_to_focus(reason)
    }

    fn handle_key_input(&self, key: &OfferedKeyInput<D>) -> KeyOutcome<D::Command> {
        C::handle_key_input(self, key)
    }

    fn handle_key_input_for_inner_control(
        &self,
        key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command> {
        C::handle_key_input_for_inner_control(self, key)
    }

    fn camera(
        &self,
        focused_child: Option<ChildIndex>,
        context: &CameraContext<D>,
    ) -> Option<PixelCamera> {
        C::camera(self, focused_child, context)
    }

    fn hittability(&self) -> Hittability {
        C::hittability(self)
    }

    fn index_of_child(&self, control: ControlId) -> Option<ChildIndex> {
        self.children.index_of(control)
    }

    fn child(&self, index: ChildIndex) -> &dyn AnyControl<D> {
        &self.children[index]
    }

    fn child_mut(&mut self, index: ChildIndex) -> &mut dyn AnyControl<D> {
        &mut self.children[index]
    }

    fn neighbor_of_child(
        &self,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex> {
        self.children.neighbor_in_column(child, direction, column)
    }

    fn column_of_child(&self, child: ChildIndex) -> Option<u32> {
        self.children.column_of(child)
    }

    fn remember_focused_child(&mut self, child: ChildIndex) {
        self.children.remember_focused(child);
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> From<Control<C, D>> for Box<dyn AnyControl<D>> {
    fn from(control: Control<C, D>) -> Self {
        Box::new(control)
    }
}
