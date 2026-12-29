use std::convert::Infallible;

use massive_geometry::Transform;
use massive_input::Direction;
use massive_layout::{ChildIndex, ChildPlacement, LayoutScratch, MeasuredLayout, Size};

use super::{ChildLayouter, ControlLayoutInputs};

/// Arranges no children, for a control that has none, such as a hosted view.
#[derive(Debug)]
pub struct NoChildren;

impl ChildLayouter for NoChildren {
    type ControlLayoutInput = ();
    /// No child can be inserted, because this type has no value.
    type ChildLayoutInput = Infallible;

    fn measure(
        &self,
        _inputs: &ControlLayoutInputs<(), Infallible>,
        _children: &[MeasuredLayout<3>],
        _scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        Size::EMPTY.into()
    }

    fn place(
        &self,
        _inputs: &ControlLayoutInputs<(), Infallible>,
        _children: ChildPlacement<'_, Transform, 3>,
        _scratch: &mut LayoutScratch,
    ) {
    }

    fn neighbor(
        &self,
        _inputs: &ControlLayoutInputs<(), Infallible>,
        _child: ChildIndex,
        _direction: Direction,
        _column: Option<u32>,
    ) -> Option<ChildIndex> {
        None
    }
}
