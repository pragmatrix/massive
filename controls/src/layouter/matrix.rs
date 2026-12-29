use std::any::Any;
use std::cmp::{Ordering, max};
use std::num::NonZeroU32;

use derive_more::{Constructor, From};
use euclid::vec2;

use massive_geometry::{Quaternion, Size3, SizePx, Transform, TransformedBox, Vector3};
use massive_input::Direction;
use massive_layout::{
    ChildIndex, ChildPlacement, LayoutScratch, MeasuredLayout, Offset, Placement, Rect, Size,
};

use super::{ChildLayouter, ControlLayoutInputs, scale_to_fit};
use crate::control::ControlChildren;
use crate::control_behavior::{ControlBehavior, ControlDomain};

/// Arranges children in the columns and rows of a grid (ADR 0023).
///
/// Every column is one slot extent wide, and a row is as tall as its tallest slot. A child is shown
/// centered in its slot.
#[derive(Debug)]
pub struct Matrix {
    pub style: MatrixStyle,
}

/// How a [`Matrix`] looks, whatever is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixStyle {
    /// The gap in pixels between two columns, and the one between two rows.
    pub spacing: [u32; 2],
}

impl Matrix {
    /// Computes the box that the columns and rows of `rect` cover, such as for a selection.
    ///
    /// Returns `None` before the first layout run or while a child was not measured yet, when
    /// `rect` is empty or reaches beyond the matrix, or when another child layouter arranges the
    /// children.
    pub fn area_box<C, D>(
        children: &ControlChildren<C, D>,
        rect: MatrixRect,
    ) -> Option<TransformedBox>
    where
        C: ControlBehavior<D, ChildLayouter = Matrix>,
        D: ControlDomain,
    {
        let matrix_box = children.layout_item().target_box()?.bounds;
        let measured_size = children.measured()?.size;
        children.read_arrangement(|layouter, inputs, sizes| {
            let layouter: &dyn Any = layouter;
            let matrix: &Self = layouter.downcast_ref()?;
            matrix.area_box_in(matrix_box, measured_size, inputs, sizes, rect)
        })?
    }

    /// Computes the box that the columns and rows of `rect` cover, the spacing between them
    /// included, in a matrix that is shown at `matrix_box`.
    ///
    /// It is for a matrix that does not arrange the children of a control, which [`Self::area_box`]
    /// needs.
    ///
    /// `measured_size` is the size that the matrix asked for, and `children` are the sizes of its
    /// children. Returns `None` when `rect` is empty or reaches beyond the columns and rows.
    // TODO: Merge it into `area_box` once the desktop's project is a `Control` (ADR 0055, step 5).
    pub fn area_box_in(
        &self,
        matrix_box: TransformedBox,
        measured_size: Size<3>,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        children: &[MeasuredLayout<3>],
        rect: MatrixRect,
    ) -> Option<TransformedBox> {
        if rect.is_empty() {
            return None;
        }
        let mut rows = LayoutScratch::default();
        self.lay_out_rows(inputs, children, shared_scale(inputs, children), &mut rows);

        let first = SlotPosition::from(rect.min).indices();
        let last = SlotPosition::from(rect.max - vec2(1, 1)).indices();
        if last[0] >= inputs.control.column_count.get() as usize || last[1] >= rows.extents.len() {
            return None;
        }
        let first_slot = self.slot_rect(&inputs.control, first, &rows);
        let last_slot = self.slot_rect(&inputs.control, last, &rows);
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

    /// Computes the height of every row into `rows.extents`, and where it starts into
    /// `rows.starts`.
    ///
    /// A row without slots has no height, but keeps its spacing. An empty matrix has one row as
    /// tall as a slot extent, so that it stays as readable as one with a slot.
    fn lay_out_rows(
        &self,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        children: &[MeasuredLayout<3>],
        shared_scale: f64,
        rows: &mut LayoutScratch,
    ) {
        let SlotsInput {
            column_count,
            slot_extent,
        } = inputs.control;
        rows.extents.clear();
        rows.starts.clear();
        if inputs.children.is_empty() {
            rows.extents.push(slot_extent.height);
        }
        for (slot, child) in inputs.children.iter().zip(children) {
            let [column, row] = slot.position.indices();
            assert!(
                column < column_count.get() as usize,
                "a slot sits inside the columns of its matrix"
            );
            if rows.extents.len() <= row {
                rows.extents.resize(row + 1, 0);
            }
            let height = shown_extent(child.size[1], slot.scale.factor(shared_scale));
            rows.extents[row] = max(rows.extents[row], height);
        }

        let mut start = 0;
        for height in &rows.extents {
            rows.starts.push(start);
            start += (height + self.style.spacing[1]) as i32;
        }
    }

    /// Returns the rect of the slot at the column and row in `indices`, relative to the first slot.
    fn slot_rect(&self, slots: &SlotsInput, indices: [usize; 2], rows: &LayoutScratch) -> Rect<3> {
        let [column, row] = indices;
        let width = slots.slot_extent.width;
        let left = column as i32 * (width + self.style.spacing[0]) as i32;
        Rect::new(
            [left, rows.starts[row], 0].into(),
            [width, rows.extents[row], 0].into(),
        )
    }
}

/// What the matrix needs to know about its control.
#[derive(Debug, Clone, Copy)]
pub struct SlotsInput {
    /// The number of columns to lay out, also those without a slot.
    pub column_count: NonZeroU32,
    /// The width of every slot, and the height of those whose content is not higher.
    pub slot_extent: SizePx,
}

/// What the matrix needs to know about each slot.
#[derive(Debug, Clone, Copy)]
pub struct SlotInput {
    pub position: SlotPosition,
    pub scale: SlotScale,
}

/// How large the content of a slot is shown.
///
/// Without it, launchers would shrink together with the nested projects that have to fit a slot.
#[derive(Debug, Clone, Copy)]
pub enum SlotScale {
    /// The content keeps its size, such as a launcher.
    Unscaled,
    /// The content shares one scale with all others of this kind, so that their sizes stay
    /// comparable, such as nested projects.
    Shared,
}

impl SlotScale {
    /// Returns the scale of a slot when the slots with a shared scale have `shared_scale`.
    fn factor(self, shared_scale: f64) -> f64 {
        match self {
            Self::Unscaled => 1.0,
            Self::Shared => shared_scale,
        }
    }
}

/// A slot's column and row in a matrix. The slot there may be assigned or unassigned.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Constructor, From)]
pub struct SlotPosition {
    pub column: u32,
    pub row: u32,
}

/// Orders positions row by row, and each row by column.
impl Ord for SlotPosition {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.row, self.column).cmp(&(other.row, other.column))
    }
}

impl PartialOrd for SlotPosition {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl SlotPosition {
    /// Returns the column and the row, indexed by axis: the column along the horizontal axis 0, the
    /// row along the vertical axis 1.
    pub fn indices(self) -> [usize; 2] {
        [self.column as usize, self.row as usize]
    }

    /// Returns the position one step in `direction`, or `None` past the edge of the matrix.
    pub fn neighbor(self, direction: Direction) -> Option<SlotPosition> {
        match direction {
            Direction::Left => self
                .column
                .checked_sub(1)
                .map(|column| SlotPosition::new(column, self.row)),
            Direction::Right => self
                .column
                .checked_add(1)
                .map(|column| SlotPosition::new(column, self.row)),
            Direction::Up => self
                .row
                .checked_sub(1)
                .map(|row| SlotPosition::new(self.column, row)),
            Direction::Down => self
                .row
                .checked_add(1)
                .map(|row| SlotPosition::new(self.column, row)),
        }
    }
}

impl From<MatrixPoint> for SlotPosition {
    fn from(point: MatrixPoint) -> Self {
        Self {
            column: point.x,
            row: point.y,
        }
    }
}

/// Coordinates in a matrix, counted in columns along x and rows along y (ADR 0028).
pub struct MatrixUnit;

/// A position as a point in matrix coordinates, the column along x and the row along y.
pub type MatrixPoint = euclid::Point2D<u32, MatrixUnit>;

impl From<SlotPosition> for MatrixPoint {
    fn from(position: SlotPosition) -> Self {
        Self::new(position.column, position.row)
    }
}

/// A rectangle of positions in a matrix.
///
/// Like every `Box2D`, it excludes its maximum, so `max` lies one column and one row past the
/// bottom-right position it contains.
pub type MatrixRect = euclid::Box2D<u32, MatrixUnit>;

impl ChildLayouter for Matrix {
    type ControlLayoutInput = SlotsInput;
    type ChildLayoutInput = SlotInput;

    /// The width is exactly the columns, so that matrices with the same column count and slot extent
    /// line up. A matrix accepts more height.
    fn measure(
        &self,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        self.lay_out_rows(inputs, children, shared_scale(inputs, children), scratch);
        let last_slot = [
            inputs.control.column_count.get() as usize - 1,
            scratch.extents.len() - 1,
        ];
        let last_slot = self.slot_rect(&inputs.control, last_slot, scratch);
        let end = last_slot.offset + last_slot.size.into();
        MeasuredLayout::new(
            [end[0] as u32, end[1] as u32, 0].into(),
            [false, true, false],
        )
    }

    fn place(
        &self,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        children: ChildPlacement<'_, Transform, 3>,
        scratch: &mut LayoutScratch,
    ) {
        let shared_scale = shared_scale(inputs, children.measurements);
        self.lay_out_rows(inputs, children.measurements, shared_scale, scratch);
        let top = rows_offset(children.parent_size[1], children.parent_measured_size[1]);

        let slots = inputs.children.iter().zip(children.measurements);
        for ((slot, child), placement) in slots.zip(children.placements) {
            let scale = slot.scale.factor(shared_scale);
            let slot = self.slot_rect(&inputs.control, slot.position.indices(), scratch);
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

    /// Left and right skip empty positions of the row. Up and down go to the next row that has a
    /// slot, and there to the slot nearest to the column.
    fn neighbor(
        &self,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex> {
        let origin = inputs.children[*child].position;
        let column = column.unwrap_or(origin.column);
        let slots = || {
            let positions = inputs.children.iter().map(|slot| slot.position);
            positions.enumerate()
        };
        let in_row = |row| slots().filter(move |(_, position)| position.row == row);
        let nearest_in_row = |row| {
            in_row(row)
                .min_by_key(|(_, position)| (position.column.abs_diff(column), position.column))
        };
        let rows = || slots().map(|(_, position)| position.row);
        let (index, _) = match direction {
            Direction::Left => in_row(origin.row)
                .filter(|(_, position)| position.column < origin.column)
                .max_by_key(|(_, position)| position.column),
            Direction::Right => in_row(origin.row)
                .filter(|(_, position)| position.column > origin.column)
                .min_by_key(|(_, position)| position.column),
            Direction::Up => nearest_in_row(rows().filter(|&row| row < origin.row).max()?),
            Direction::Down => nearest_in_row(rows().filter(|&row| row > origin.row).min()?),
        }?;
        Some(index.into())
    }

    fn column_of(
        &self,
        inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
        child: ChildIndex,
    ) -> Option<u32> {
        Some(inputs.children[*child].position.column)
    }
}

/// Computes the scale that all slots with [`SlotScale::Shared`] are shown at. The largest of them
/// fits a slot extent.
// Architecture: the shared scale is under discussion, see ADR 0023, "Under discussion".
fn shared_scale(
    inputs: &ControlLayoutInputs<SlotsInput, SlotInput>,
    children: &[MeasuredLayout<3>],
) -> f64 {
    let mut largest = Size::EMPTY;
    for (slot, child) in inputs.children.iter().zip(children) {
        match slot.scale {
            SlotScale::Shared => {
                largest = Size([0, 1, 2].map(|axis| max(largest[axis], child.size[axis])));
            }
            SlotScale::Unscaled => {}
        }
    }
    scale_to_fit(largest, inputs.control.slot_extent.into())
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

/// Returns where the first row starts. A matrix that is taller than its rows shows them centered
/// (ADR 0023).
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

    const SLOT_EXTENT: SizePx = SizePx::new(300, 200);
    const STYLE: MatrixStyle = MatrixStyle { spacing: [40, 30] };

    /// The largest child with a shared scale is scaled down until it fits a slot extent, and the
    /// others share its scale. A smaller one is never enlarged.
    #[test]
    fn slots_with_a_shared_scale_fit_without_being_enlarged() {
        let scales = |sizes: &[[u32; 2]]| -> Vec<f64> {
            let children = sizes.iter().map(|&[width, height]| fixed(width, height));
            let slots = (0..).map(|column| shared(column, 0));
            let (_, placements) = lay_out(slots.zip(children).collect(), 4, None);
            placements.iter().map(|p| p.transform.scale).collect()
        };

        assert_eq!(scales(&[[600, 200], [300, 200]]), [0.5, 0.5]);
        assert_eq!(scales(&[[300, 800], [300, 200]]), [0.25, 0.25]);
        assert_eq!(scales(&[[150, 100]]), [1.0]);
    }

    /// Columns line up across rows and matrices, so a column without slots keeps its width, also
    /// past the last slot.
    #[test]
    fn every_column_spans_the_slot_width_regardless_of_its_slots() {
        let slots = vec![
            (unscaled(0, 0), fixed(50, 40)),
            (unscaled(2, 0), fixed(300, 70)),
        ];
        let (measured, _) = lay_out(slots, 4, None);

        let [column_spacing, _] = STYLE.spacing;
        assert_eq!(measured.size[0], 4 * 300 + 3 * column_spacing);
        assert_eq!(measured.size[1], 70);
    }

    #[test]
    fn content_stretches_to_its_slot_only_along_its_expandable_axes() {
        let sizes = |expandable_axes| {
            let slots = vec![
                (unscaled(0, 0), fixed(300, 180)),
                (
                    unscaled(1, 0),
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
            (unscaled(0, 0), fixed(300, 200)),
            (
                shared(1, 0),
                MeasuredLayout::new([600, 100, 0].into(), expandable),
            ),
        ];
        let (_, placements) = lay_out(slots, 2, None);

        assert_eq!(placements[1].transform.scale, 0.5);
        assert_eq!(placements[1].rect.size, Size([600, 400, 0]));
    }

    /// A matrix fills a taller slot, and its rows stay together in the middle (ADR 0023).
    #[test]
    fn rows_are_centered_in_a_matrix_that_is_taller_than_them() {
        let slots = vec![(unscaled(0, 0), fixed(300, 200))];
        let (_, placements) = lay_out(slots, 1, Some(500));

        assert_eq!(placements[0].rect.offset, Offset([0, 150, 0]));
    }

    #[test]
    fn left_and_right_skip_empty_positions() {
        assert_eq!(neighbor(&SLOTS, 1, Direction::Left, None), Some(0));
        assert_eq!(neighbor(&SLOTS, 0, Direction::Right, None), Some(1));
    }

    #[test]
    fn up_and_down_skip_empty_positions() {
        assert_eq!(neighbor(&SLOTS, 0, Direction::Down, None), Some(2));
        assert_eq!(neighbor(&SLOTS, 2, Direction::Up, None), Some(0));
    }

    #[test]
    fn a_row_ends_at_its_outermost_slots() {
        assert_eq!(neighbor(&SLOTS, 0, Direction::Left, None), None);
        assert_eq!(neighbor(&SLOTS, 3, Direction::Right, None), None);
    }

    #[test]
    fn the_nearest_slot_of_the_row_is_the_neighbor() {
        let slots = [(6, 1), (2, 1), (4, 1), (0, 1)];

        assert_eq!(neighbor(&slots, 1, Direction::Right, None), Some(2));
        assert_eq!(neighbor(&slots, 0, Direction::Left, None), Some(2));
    }

    #[test]
    fn up_and_down_keep_to_the_given_column() {
        assert_eq!(neighbor(&SLOTS, 2, Direction::Up, Some(2)), Some(1));
    }

    #[test]
    fn down_goes_to_the_next_row_with_a_slot_and_there_to_the_nearest_column() {
        let slots = [(0, 0), (3, 1), (1, 2)];

        assert_eq!(neighbor(&slots, 0, Direction::Down, None), Some(1));
        assert_eq!(neighbor(&slots, 1, Direction::Down, None), Some(2));
    }

    /// Two slots in columns 0 and 2 of the rows 0 and 2, and one in column 1 of row 3.
    const SLOTS: [(u32, u32); 5] = [(0, 0), (2, 0), (0, 2), (2, 2), (1, 3)];

    /// Returns the neighbor of the slot with the index `child` among `slots`, which are given as
    /// column and row.
    fn neighbor(
        slots: &[(u32, u32)],
        child: usize,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<usize> {
        let inputs = inputs(4, slots.iter().map(|&(column, row)| unscaled(column, row)));
        let neighbor = Matrix { style: STYLE }.neighbor(&inputs, child.into(), direction, column);
        neighbor.map(Into::into)
    }

    fn unscaled(column: u32, row: u32) -> SlotInput {
        SlotInput {
            position: SlotPosition::new(column, row),
            scale: SlotScale::Unscaled,
        }
    }

    fn shared(column: u32, row: u32) -> SlotInput {
        SlotInput {
            position: SlotPosition::new(column, row),
            scale: SlotScale::Shared,
        }
    }

    fn fixed(width: u32, height: u32) -> MeasuredLayout<3> {
        Size([width, height, 0]).into()
    }

    /// Measures a matrix and places its slots. It gets the height it asked for unless `height` says
    /// otherwise.
    fn lay_out(
        slots: Vec<(SlotInput, MeasuredLayout<3>)>,
        column_count: u32,
        height: Option<u32>,
    ) -> (MeasuredLayout<3>, Vec<Placement<Transform, 3>>) {
        let matrix = Matrix { style: STYLE };
        let inputs = inputs(column_count, slots.iter().map(|&(slot, _)| slot));
        let children: Vec<_> = slots.iter().map(|&(_, child)| child).collect();

        let mut scratch = LayoutScratch::default();
        let measured = matrix.measure(&inputs, &children, &mut scratch);
        let mut size = measured.size;
        size[1] = height.unwrap_or(size[1]);
        let mut placements = vec![Placement::new(Transform::IDENTITY, Rect::EMPTY); children.len()];
        matrix.place(
            &inputs,
            ChildPlacement::new(size, measured.size, &children, &mut placements),
            &mut scratch,
        );
        (measured, placements)
    }

    fn inputs(
        column_count: u32,
        slots: impl IntoIterator<Item = SlotInput>,
    ) -> ControlLayoutInputs<SlotsInput, SlotInput> {
        ControlLayoutInputs {
            control: SlotsInput {
                column_count: NonZeroU32::new(column_count).expect("a matrix has a column"),
                slot_extent: SLOT_EXTENT,
            },
            children: slots.into_iter().collect(),
        }
    }
}
