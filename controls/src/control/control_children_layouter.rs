use std::fmt;

use massive_geometry::Transform;
use massive_layout::{
    ArrangementLayouter, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout,
};

use crate::child_layouter::{ChildLayouter, ControlLayoutInputs};

/// Arranges the children of every control, by asking the control's child layouter.
///
/// It keeps the layout inputs, so that a child layouter holds nothing but its style.
pub struct ControlChildrenLayouter<I, C> {
    pub child_layouter: Box<dyn ChildLayouter<ControlLayoutInput = I, ChildLayoutInput = C>>,
    pub inputs: ControlLayoutInputs<I, C>,
}

/// Leaves out the inputs, because they do not have to implement `Debug`.
impl<I, C> fmt::Debug for ControlChildrenLayouter<I, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlChildrenLayouter")
            .field("child_layouter", &self.child_layouter)
            .field("child_count", &self.inputs.children.len())
            .finish_non_exhaustive()
    }
}

impl<I: Copy + Send + 'static, C: Copy + Send + 'static> Layouter
    for ControlChildrenLayouter<I, C>
{
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        self.child_layouter.measure(&self.inputs, children, scratch)
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch) {
        self.child_layouter.place(&self.inputs, children, scratch);
    }
}

impl<I: Copy + Send + 'static, C: Copy + Send + 'static> ArrangementLayouter
    for ControlChildrenLayouter<I, C>
{
    type ChildInput = C;

    fn child_inserted(&mut self, index: ChildIndex, input: C) {
        self.inputs.children.insert(*index, input);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        self.inputs.children.remove(*index);
    }
}
