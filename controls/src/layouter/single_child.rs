use massive_geometry::Transform;
use massive_input::Direction;
use massive_layout::{
    ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout, Size, VStack,
};

use super::{ChildLayouter, ControlLayoutInputs};

/// Arranges the one child of a control that wraps another one, such as a desktop's root project.
///
/// Placing more than one child panics.
#[derive(Debug)]
pub struct SingleChild;

impl ChildLayouter for SingleChild {
    type ControlLayoutInput = ();
    type ChildLayoutInput = ();

    /// The control asks for what its child asks for, and for nothing while it has none.
    fn measure(
        &self,
        _inputs: &ControlLayoutInputs<(), ()>,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        match children {
            [] => Size::EMPTY.into(),
            _ => VStack::default().measure(children, scratch),
        }
    }

    fn place(
        &self,
        _inputs: &ControlLayoutInputs<(), ()>,
        children: ChildPlacement<'_, Transform, 3>,
        scratch: &mut LayoutScratch,
    ) {
        assert!(
            children.measurements.len() <= 1,
            "`SingleChild` arranges one child, but its control has {}",
            children.measurements.len()
        );
        VStack::default().place(children, scratch);
    }

    fn neighbor(
        &self,
        _inputs: &ControlLayoutInputs<(), ()>,
        _child: ChildIndex,
        _direction: Direction,
        _column: Option<u32>,
    ) -> Option<ChildIndex> {
        None
    }
}
