use std::cmp::max;

use massive_geometry::Transform;

use super::{ArrangementLayouter, ChildIndex, LayoutScratch, Layouter, placement_at};
use crate::{ChildPlacement, LayoutAxis, MeasuredLayout, Offset, Rect, Size, Thickness};

/// Puts its children one after the other along `AXIS`, such as a project's header above its matrix
/// (ADR 0046).
///
/// When the stack gets more space than it asked for, its children that are expandable along `AXIS`
/// share the rest. Along the other axes, an expandable child fills the stack, and any other child
/// starts at the leading edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stack<const AXIS: usize> {
    /// The space between two children.
    pub spacing: u32,
    /// The space around the children. It is part of the stack's size.
    pub padding: Thickness<3>,
}

/// Stacks its children from top to bottom.
pub type VStack = Stack<{ LayoutAxis::VERTICAL.0 }>;

/// Stacks its children from left to right.
pub type HStack = Stack<{ LayoutAxis::HORIZONTAL.0 }>;

impl<const AXIS: usize> Stack<AXIS> {
    pub fn new(spacing: u32, padding: impl Into<Thickness<3>>) -> Self {
        Self {
            spacing,
            padding: padding.into(),
        }
    }
}

impl<const AXIS: usize> Layouter for Stack<AXIS> {
    /// The stack is expandable along `AXIS` if any child is, and along another axis only if all
    /// children are.
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        _scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        let gaps = children.len().saturating_sub(1) as u32;
        let mut content_size = Size::EMPTY;
        content_size[AXIS] = gaps * self.spacing;
        let mut expandable_axes = [true; 3];
        expandable_axes[AXIS] = false;

        for child in children {
            for axis in 0..3 {
                if axis == AXIS {
                    content_size[axis] += child.size[axis];
                    expandable_axes[axis] |= child.expandable_axes[axis];
                } else {
                    content_size[axis] = max(content_size[axis], child.size[axis]);
                    expandable_axes[axis] &= child.expandable_axes[axis];
                }
            }
        }

        MeasuredLayout::new(
            self.padding.leading + content_size + self.padding.trailing,
            expandable_axes,
        )
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, _scratch: &mut LayoutScratch) {
        let content_size = Size([0, 1, 2].map(|axis| {
            children.parent_size[axis]
                .saturating_sub(self.padding.leading[axis] + self.padding.trailing[axis])
        }));
        // The space the stack got beyond what it asked for. It can also get less for one pass (see
        // `ChildPlacement::parent_size`).
        let gain = children.parent_size[AXIS].saturating_sub(children.parent_measured_size[AXIS]);
        let expandable_children = children
            .measurements
            .iter()
            .filter(|child| child.expandable_axes[AXIS])
            .count() as u32;
        let mut expandable_index = 0;

        let mut cursor = Offset::from(self.padding.leading);
        for (child, placement) in children.measurements.iter().zip(children.placements) {
            let mut size = child.size;
            for axis in 0..3 {
                if !child.expandable_axes[axis] {
                    continue;
                }
                if axis == AXIS {
                    size[axis] += gain_share(gain, expandable_children, expandable_index);
                    expandable_index += 1;
                } else {
                    size[axis] = max(size[axis], content_size[axis]);
                }
            }
            *placement = placement_at(Rect::new(cursor, size));
            cursor[AXIS] += (size[AXIS] + self.spacing) as i32;
        }
    }
}

/// Returns how much of `gain` the expandable child at `expandable_index` gets. The first children
/// get the pixels that remain after an even split.
fn gain_share(gain: u32, expandable_children: u32, expandable_index: u32) -> u32 {
    gain / expandable_children + u32::from(expandable_index < gain % expandable_children)
}

impl<const AXIS: usize> ArrangementLayouter for Stack<AXIS> {
    type ChildInput = ();

    fn child_inserted(&mut self, _index: ChildIndex, _input: ()) {}

    fn child_removed(&mut self, _index: ChildIndex) {}
}

#[cfg(test)]
mod tests {
    use massive_geometry::Vector3;

    use super::*;
    use crate::layouters::placements_of;

    #[test]
    fn a_stack_accepts_more_across_only_when_every_child_does() {
        let header = MeasuredLayout::new([0, 10, 0].into(), [true, false, false]);
        let matrix = MeasuredLayout::new([100, 50, 0].into(), [false, true, false]);

        let measured = VStack::default().measure(&[header, matrix], &mut LayoutScratch::default());

        assert_eq!(measured.expandable_axes, [false, true, false]);
    }

    #[test]
    fn vstack_stretches_across_and_shares_its_gain_among_expandable_children() {
        let stack = VStack::new(3, ([5, 5, 0], [5, 5, 0]));
        let header = MeasuredLayout::new([0, 10, 0].into(), [true, false, false]);
        let first_matrix = MeasuredLayout::new([100, 20, 0].into(), [false, true, false]);
        let second_matrix = MeasuredLayout::new([100, 20, 0].into(), [false, true, false]);

        // Measured at 110 x 66, placed 5 pixels taller.
        let placements = placements_of(
            &stack,
            [110, 71, 0].into(),
            &[header, first_matrix, second_matrix],
        );

        let rects: Vec<_> = placements.iter().map(|placement| placement.rect).collect();
        assert_eq!(
            rects,
            [
                Rect::new([5, 5, 0].into(), [100, 10, 0].into()),
                Rect::new([5, 18, 0].into(), [100, 23, 0].into()),
                Rect::new([5, 44, 0].into(), [100, 22, 0].into()),
            ]
        );
    }

    #[test]
    fn hstack_keeps_planar_children_at_its_back_and_measures_the_deepest() {
        let planar = MeasuredLayout::from(Size([10, 10, 0]));
        let deep = MeasuredLayout::from(Size([20, 10, 8]));
        let stack = HStack::default();

        let placements = placements_of(&stack, [30, 10, 8].into(), &[planar, deep]);

        assert_eq!(
            stack
                .measure(&[planar, deep], &mut LayoutScratch::default())
                .size,
            Size([30, 10, 8])
        );
        assert_eq!(
            placements[0].rect,
            Rect::new([0, 0, 0].into(), [10, 10, 0].into())
        );
        // The transform is pivoted at the center of the child's box.
        assert_eq!(
            placements[1].transform.translate,
            Vector3::new(20.0, 5.0, 4.0)
        );
    }
}
