use std::num::NonZeroU32;

use massive_controls::layouter::{
    self, ChildLayouter, ControlLayoutInputs, MatrixStyle, SlotInput, SlotScale, SlotsInput,
};
use massive_geometry::{SizePx, Transform, TransformedBox};
use massive_layout::{
    ArrangementLayouter, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout, Size,
};

use crate::policy::constants::matrix::INTERVAL_SPACING;
use crate::projects::{MatrixRect, SlotContent, SlotPosition};

/// Places a project's slots in columns and rows (ADR 0023).
///
/// A nested project is scaled down until it fits a slot extent.
#[derive(Debug)]
pub struct Matrix {
    layouter: layouter::Matrix,
    /// The columns are those that the project shares with its sibling projects (ADR 0035), so they
    /// line up across them.
    inputs: ControlLayoutInputs<SlotsInput, SlotInput>,
    /// What each child shows, in the order of `inputs.children`.
    contents: Vec<SlotContent>,
}

impl Matrix {
    pub fn new(column_count: NonZeroU32, slot_extent: SizePx) -> Self {
        Self {
            layouter: layouter::Matrix {
                style: MatrixStyle {
                    spacing: INTERVAL_SPACING,
                },
            },
            inputs: ControlLayoutInputs {
                control: SlotsInput {
                    column_count,
                    slot_extent,
                },
                children: Vec::new(),
            },
            contents: Vec::new(),
        }
    }

    pub fn set_column_count(&mut self, column_count: NonZeroU32) {
        self.inputs.control.column_count = column_count;
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.inputs.control.slot_extent = slot_extent;
    }

    pub fn slot_positions(&self) -> impl Iterator<Item = (SlotContent, SlotPosition)> {
        let positions = self.inputs.children.iter().map(|slot| slot.position);
        self.contents.iter().copied().zip(positions)
    }

    /// Returns the box that the columns and rows of `rect` cover, the spacing between them
    /// included. A selection's outline goes there (ADR 0025).
    ///
    /// `matrix_box` is where the matrix is, and `measured_size` is the size it asked for. Returns
    /// `None` when `rect` reaches beyond the columns and rows.
    pub fn area_box(
        &self,
        children: &[MeasuredLayout<3>],
        measured_size: Size<3>,
        matrix_box: TransformedBox,
        rect: MatrixRect,
    ) -> Option<TransformedBox> {
        self.layouter
            .area_box_in(matrix_box, measured_size, &self.inputs, children, rect)
    }
}

impl Layouter for Matrix {
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        self.layouter.measure(&self.inputs, children, scratch)
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch) {
        self.layouter.place(&self.inputs, children, scratch);
    }
}

impl ArrangementLayouter for Matrix {
    type ChildInput = (SlotPosition, SlotContent);

    fn child_inserted(&mut self, index: ChildIndex, slot: (SlotPosition, SlotContent)) {
        let (position, content) = slot;
        let scale = match content {
            // A launcher asks for exactly one slot extent (ADR 0044), so it is never scaled.
            SlotContent::Launcher(_) => SlotScale::Unscaled,
            SlotContent::Project(_) => SlotScale::Shared,
        };
        self.inputs
            .children
            .insert(*index, SlotInput { position, scale });
        self.contents.insert(*index, content);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        self.inputs.children.remove(*index);
        self.contents.remove(*index);
    }
}
