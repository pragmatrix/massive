//! Arranging the children of a control: what a child layouter is, and the ready-made ones.
//!
//! The layouters for the parts of a control, such as `VStack`, are in `massive-layout`.

mod matrix;
mod no_children;
mod single_child;
mod visor;

use std::any::Any;
use std::fmt::Debug;

use massive_geometry::Transform;
use massive_input::Direction;
use massive_layout::{ChildIndex, ChildPlacement, LayoutScratch, MeasuredLayout, Size};

pub use matrix::{
    Matrix, MatrixPoint, MatrixRect, MatrixStyle, MatrixUnit, SlotInput, SlotPosition, SlotScale,
    SlotsInput,
};
pub use no_children::NoChildren;
pub use single_child::SingleChild;
pub use visor::{Visor, VisorInput, VisorStyle};

/// Arranges the children of a control, and finds the neighbor of a child.
///
/// Both follow from the same positions, so one type answers both.
pub trait ChildLayouter: Any + Debug + Send {
    /// What it needs to know about the control, such as the number of columns.
    type ControlLayoutInput: Copy + Send + 'static;
    /// What it needs to know about each child, such as its slot position.
    type ChildLayoutInput: Copy + Send + 'static;

    /// Computes the size of all children together.
    fn measure(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3>;

    /// Places the children.
    fn place(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        children: ChildPlacement<'_, Transform, 3>,
        scratch: &mut LayoutScratch,
    );

    /// Finds the child that an arrow key in `direction` reaches from `child`.
    ///
    /// `column` is the navigation column, or `None` when it was not set among these children.
    /// Returns `None` when there is no child in that direction.
    fn neighbor(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex>;

    /// Returns the column of a child, or `None` when the children are not arranged in columns.
    ///
    /// Without it, up and down would lose their column when they pass a shorter row.
    fn column_of(
        &self,
        _inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        _child: ChildIndex,
    ) -> Option<u32> {
        None
    }
}

/// Everything that a child layouter needs to know besides the sizes of the children.
#[derive(Debug)]
pub struct ControlLayoutInputs<I, C> {
    pub control: I,
    /// One for each child, in their order.
    pub children: Vec<C>,
}

/// Returns the scale at which `size` fits `available`, at most 1.
fn scale_to_fit(size: Size<3>, available: Size<3>) -> f64 {
    [0, 1]
        .into_iter()
        .filter(|&axis| size[axis] > available[axis])
        .map(|axis| f64::from(available[axis]) / f64::from(size[axis]))
        .fold(1.0, f64::min)
}
