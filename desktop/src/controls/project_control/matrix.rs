use std::cmp::max;

use euclid::vec2;

use massive_geometry::{Quaternion, Size3, SizePx, Transform, TransformedBox, Vector3};
use massive_layout::{
    ArrangementLayouter, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout,
    Offset, Placement, Rect, Size,
};

use crate::controls::scale_to_fit;
use crate::policy::constants::matrix::INTERVAL_SPACING;
use crate::projects::{MatrixRect, SlotContent, SlotPosition};

/// Places a project's slots in columns and rows (ADR 0023).
///
/// Every column is one slot extent wide, and a row is as tall as its tallest slot. A slot's content
/// is shown centered in the slot. A nested project is scaled down until it fits a slot extent.
#[derive(Debug)]
pub struct Matrix {
    /// One entry per child.
    slots: Vec<(SlotPosition, SlotContent)>,
    /// The number of columns the project shares with its sibling projects (ADR 0035), so columns
    /// line up across them.
    column_count: u32,
    slot_extent: SizePx,
}

impl Matrix {
    pub fn new(column_count: u32, slot_extent: SizePx) -> Self {
        Self {
            slots: Vec::new(),
            column_count,
            slot_extent,
        }
    }

    pub fn set_column_count(&mut self, column_count: u32) {
        self.column_count = column_count;
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.slot_extent = slot_extent;
    }

    pub fn slot_positions(&self) -> impl Iterator<Item = (SlotContent, SlotPosition)> {
        self.slots
            .iter()
            .map(|&(position, content)| (content, position))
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
        let mut rows = LayoutScratch::default();
        self.lay_out_rows(children, self.project_scale(children), &mut rows);

        let first = SlotPosition::from(rect.min).indices();
        let last = SlotPosition::from(rect.max - vec2(1, 1)).indices();
        if last[0] >= self.column_count as usize || last[1] >= rows.extents.len() {
            return None;
        }
        let first_slot = self.slot_rect(first, &rows);
        let last_slot = self.slot_rect(last, &rows);
        let area_end = last_slot.offset + last_slot.size.into();
        let area_size =
            Size([0, 1, 2].map(|axis| (area_end[axis] - first_slot.offset[axis]) as u32));
        let area_size = Size3::from(area_size);

        let matrix_height = Vector3::from(matrix_box.size).y as u32;
        let top = rows_offset(matrix_height, measured_size[1]);
        let area_origin = matrix_box.pivoted_at_origin()
            * Transform::from_xy(
                f64::from(first_slot.offset[0]),
                f64::from(first_slot.offset[1] + top),
            );
        Some(TransformedBox::new(
            area_origin.pivoted_at(area_size.center()),
            area_size,
        ))
    }

    /// Computes the scale all nested projects are shown at. They share one, so that their sizes
    /// stay comparable (ADR 0023).
    // Architecture: the shared scale is under discussion, see ADR 0023, "Under discussion".
    fn project_scale(&self, children: &[MeasuredLayout<3>]) -> f64 {
        let mut largest = Size::EMPTY;
        for ((_, content), child) in self.slots.iter().zip(children) {
            match content {
                SlotContent::Project(_) => {
                    largest = Size([0, 1, 2].map(|axis| max(largest[axis], child.size[axis])));
                }
                SlotContent::Launcher(_) => {}
            }
        }
        scale_to_fit(largest, self.slot_extent.into())
    }

    /// Computes the height of every row into `rows.extents`, and where it starts into
    /// `rows.starts`.
    ///
    /// A row without slots has no height, but keeps its spacing. An empty matrix has one row as
    /// tall as a slot extent, so an empty project stays as readable as one with a launcher.
    fn lay_out_rows(
        &self,
        children: &[MeasuredLayout<3>],
        project_scale: f64,
        rows: &mut LayoutScratch,
    ) {
        rows.extents.clear();
        rows.starts.clear();
        if self.slots.is_empty() {
            rows.extents.push(self.slot_extent.height);
        }
        for ((position, content), child) in self.slots.iter().zip(children) {
            let [column, row] = position.indices();
            assert!(
                column < self.column_count as usize,
                "a slot sits inside its matrix's shared columns"
            );
            if rows.extents.len() <= row {
                rows.extents.resize(row + 1, 0);
            }
            let height = shown_extent(child.size[1], slot_scale(*content, project_scale));
            rows.extents[row] = max(rows.extents[row], height);
        }

        let mut start = 0;
        for height in &rows.extents {
            rows.starts.push(start);
            start += (height + INTERVAL_SPACING[1]) as i32;
        }
    }

    /// Returns the rect of the slot at the column and row in `indices`, relative to the first slot.
    fn slot_rect(&self, indices: [usize; 2], rows: &LayoutScratch) -> Rect<3> {
        let [column, row] = indices;
        let width = self.slot_extent.width;
        let left = column as i32 * (width + INTERVAL_SPACING[0]) as i32;
        Rect::new(
            [left, rows.starts[row], 0].into(),
            [width, rows.extents[row], 0].into(),
        )
    }
}

impl Layouter for Matrix {
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        self.lay_out_rows(children, self.project_scale(children), scratch);
        let last_slot = [self.column_count as usize - 1, scratch.extents.len() - 1];
        let last_slot = self.slot_rect(last_slot, scratch);
        let end = last_slot.offset + last_slot.size.into();
        MeasuredLayout::new(
            [end[0] as u32, end[1] as u32, 0].into(),
            // The width is exactly the columns, which line up with those of the sibling projects
            // (ADR 0035).
            [false, true, false],
        )
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch) {
        let project_scale = self.project_scale(children.measurements);
        self.lay_out_rows(children.measurements, project_scale, scratch);
        let top = rows_offset(children.parent_size[1], children.parent_measured_size[1]);

        let slots = self.slots.iter().zip(children.measurements);
        for (((position, content), child), placement) in slots.zip(children.placements) {
            let scale = slot_scale(*content, project_scale);
            let slot = self.slot_rect(position.indices(), scratch);
            let size = expanded_size(child, slot.size, scale);
            let offset = Offset([
                slot.offset[0] + centering_offset(slot.size[0], shown_extent(size[0], scale)),
                top + slot.offset[1] + centering_offset(slot.size[1], shown_extent(size[1], scale)),
                0,
            ]);
            // The center of the exact scaled size, so rounding never moves the content's corner off
            // the pixel grid.
            let center =
                Vector3::from_array(offset.0.map(f64::from)) + Size3::from(size).center() * scale;
            *placement = Placement::new(
                Transform::new(center, Quaternion::IDENTITY, scale),
                Rect::new(offset, size),
            );
        }
    }
}

impl ArrangementLayouter for Matrix {
    type ChildInput = (SlotPosition, SlotContent);

    fn child_inserted(&mut self, index: ChildIndex, slot: (SlotPosition, SlotContent)) {
        self.slots.insert(*index, slot);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        self.slots.remove(*index);
    }
}

/// Returns the scale a slot's content is shown at. A launcher asks for exactly one slot extent
/// (ADR 0044), so it is never scaled.
fn slot_scale(content: SlotContent, project_scale: f64) -> f64 {
    match content {
        SlotContent::Launcher(_) => 1.0,
        SlotContent::Project(_) => project_scale,
    }
}

/// Returns the size of `child` in its own coordinates, stretched to a slot of `slot_size` along the
/// axes it is expandable along.
fn expanded_size(child: &MeasuredLayout<3>, slot_size: Size<3>, scale: f64) -> Size<3> {
    Size([0, 1, 2].map(|axis| {
        if child.expandable_axes[axis] {
            // Rounded down, so the content stays inside its slot.
            max(
                child.size[axis],
                (f64::from(slot_size[axis]) / scale).floor() as u32,
            )
        } else {
            child.size[axis]
        }
    }))
}

/// Returns how many pixels `extent` covers at `scale`, rounded up so that content never sticks out
/// of its slot.
fn shown_extent(extent: u32, scale: f64) -> u32 {
    (f64::from(extent) * scale).ceil() as u32
}

/// Returns where the first row starts. A matrix taller than its rows, because its project fills a
/// taller slot, shows them centered (ADR 0023).
fn rows_offset(matrix_height: u32, measured_height: u32) -> i32 {
    centering_offset(matrix_height, measured_height)
}

/// Returns where content of `span` starts to sit centered in `extent`, on a whole pixel.
fn centering_offset(extent: u32, span: u32) -> i32 {
    (extent.saturating_sub(span) / 2) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{LaunchProfileId, ProjectId};

    const SLOT_EXTENT: SizePx = SizePx::new(300, 200);

    /// The largest nested project is scaled down until it fits a slot extent, and the others share
    /// its scale. A smaller one is never enlarged.
    #[test]
    fn nested_projects_share_a_scale_that_fits_without_enlarging() {
        let scales = |sizes: &[[u32; 2]]| -> Vec<f64> {
            let children = sizes.iter().map(|&[width, height]| fixed(width, height));
            let slots = (0..).map(|column| nested_project(column, 0));
            let (_, placements) = lay_out(slots.zip(children).collect(), 4, None);
            placements.iter().map(|p| p.transform.scale).collect()
        };

        assert_eq!(scales(&[[600, 200], [300, 200]]), [0.5, 0.5]);
        assert_eq!(scales(&[[300, 800], [300, 200]]), [0.25, 0.25]);
        assert_eq!(scales(&[[150, 100]]), [1.0]);
    }

    /// Columns line up across rows and sibling projects, so a column without slots keeps its width,
    /// also past the last slot.
    #[test]
    fn every_column_spans_the_slot_width_regardless_of_its_slots() {
        let slots = vec![
            (launcher(0, 0), fixed(50, 40)),
            (launcher(2, 0), fixed(300, 70)),
        ];
        let (measured, _) = lay_out(slots, 4, None);

        let [column_spacing, _] = INTERVAL_SPACING;
        assert_eq!(measured.size[0], 4 * 300 + 3 * column_spacing);
        assert_eq!(measured.size[1], 70);
    }

    #[test]
    fn content_stretches_to_its_slot_only_along_its_expandable_axes() {
        let sizes = |expandable_axes| {
            let slots = vec![
                (launcher(0, 0), fixed(300, 180)),
                (
                    launcher(1, 0),
                    MeasuredLayout::new([100, 50, 0].into(), expandable_axes),
                ),
            ];
            let (_, placements) = lay_out(slots, 2, None);
            placements[1].rect.size
        };

        assert_eq!(sizes([false, true, false]), Size([100, 180, 0]));
        assert_eq!(sizes([true, true, false]), Size([300, 180, 0]));
        assert_eq!(sizes([false, false, false]), Size([100, 50, 0]));
    }

    /// Scaled content stretches in its own coordinates, so that it fills the slot on screen.
    #[test]
    fn scaled_content_stretches_until_it_fills_its_slot() {
        let expandable = [false, true, false];
        let slots = vec![
            (launcher(0, 0), fixed(300, 200)),
            (
                nested_project(1, 0),
                MeasuredLayout::new([600, 100, 0].into(), expandable),
            ),
        ];
        let (_, placements) = lay_out(slots, 2, None);

        assert_eq!(placements[1].transform.scale, 0.5);
        assert_eq!(placements[1].rect.size, Size([600, 400, 0]));
    }

    /// A project fills a taller slot, and its rows stay together in the middle (ADR 0023).
    #[test]
    fn rows_are_centered_in_a_matrix_that_is_taller_than_them() {
        let slots = vec![(launcher(0, 0), fixed(300, 200))];
        let (_, placements) = lay_out(slots, 1, Some(500));

        assert_eq!(placements[0].rect.offset, Offset([0, 150, 0]));
    }

    type Slot = (SlotPosition, SlotContent);

    fn launcher(column: u32, row: u32) -> Slot {
        let position = SlotPosition::new(column, row);
        (position, LaunchProfileId::new().into())
    }

    fn nested_project(column: u32, row: u32) -> Slot {
        let position = SlotPosition::new(column, row);
        (position, ProjectId::new().into())
    }

    fn fixed(width: u32, height: u32) -> MeasuredLayout<3> {
        Size([width, height, 0]).into()
    }

    /// Measures a matrix and places its slots. It gets the height it asked for unless `height` says
    /// otherwise.
    fn lay_out(
        slots: Vec<(Slot, MeasuredLayout<3>)>,
        column_count: u32,
        height: Option<u32>,
    ) -> (MeasuredLayout<3>, Vec<Placement<Transform, 3>>) {
        let mut matrix = Matrix::new(column_count, SLOT_EXTENT);
        let mut children = Vec::new();
        for (index, (slot, child)) in slots.into_iter().enumerate() {
            matrix.child_inserted(index.into(), slot);
            children.push(child);
        }

        let mut scratch = LayoutScratch::default();
        let measured = matrix.measure(&children, &mut scratch);
        let mut size = measured.size;
        size[1] = height.unwrap_or(size[1]);
        let mut placements = vec![Placement::new(Transform::IDENTITY, Rect::EMPTY); children.len()];
        matrix.place(
            ChildPlacement::new(size, measured.size, &children, &mut placements),
            &mut scratch,
        );
        (measured, placements)
    }
}
