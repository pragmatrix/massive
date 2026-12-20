use std::cmp::max;

use massive_geometry::Transform;

use super::{ArrangementRule, ChildIndex, LayoutScratch, Layouter, centered_offset, placement_at};
use crate::{ChildPlacement, MeasuredLayout, Offset, Rect, Size};

/// Lays its children over each other in one box, such as a launcher's tile under its visor
/// (ADR 0046).
///
/// Every child is centered on the box along each axis and stretches to the box along the axes it
/// is expandable on, so a child larger than the box overflows it evenly on both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layered {
    pub sizing: LayerSizing,
}

/// How `Layered` computes its measured size from its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSizing {
    /// Measures as large as the largest child along each axis, and accepts more space only along
    /// the axes every child stretches on, so no child is left smaller than the box.
    MaxOfChildren,
    /// Uses one designated child's measured layout (such as `LauncherFace` in `LauncherControl`),
    /// so the other children never change the box.
    PrimaryChild(ChildIndex),
}

impl Layouter for Layered {
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        _scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        match self.sizing {
            LayerSizing::MaxOfChildren => {
                let mut layers = MeasuredLayout::new(Size::EMPTY, [true; 3]);
                for child in children {
                    for axis in 0..3 {
                        layers.size[axis] = max(layers.size[axis], child.size[axis]);
                        layers.expandable_axes[axis] &= child.expandable_axes[axis];
                    }
                }
                layers
            }
            LayerSizing::PrimaryChild(index) => *children.get(*index).expect(
                "A `PrimaryChild` layer was measured without its primary child. Insert it in the \
                 transaction that creates the layer",
            ),
        }
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, _scratch: &mut LayoutScratch) {
        let box_size = children.parent_size;
        for (child, placement) in children.measurements.iter().zip(children.placements) {
            let size = Size([0, 1, 2].map(|axis| {
                if child.expandable_axes[axis] {
                    max(child.size[axis], box_size[axis])
                } else {
                    child.size[axis]
                }
            }));
            let offset = Offset([0, 1, 2].map(|axis| centered_offset(box_size[axis], size[axis])));
            *placement = placement_at(Rect::new(offset, size));
        }
    }
}

/// Layers keep no input per child. `LayerSizing::PrimaryChild` shifts its index when a child
/// enters or leaves before it, so it keeps naming the same child.
impl ArrangementRule for Layered {
    type ChildInput = ();

    fn child_inserted(&mut self, index: ChildIndex, _input: ()) {
        if let LayerSizing::PrimaryChild(primary) = &mut self.sizing
            && index <= *primary
        {
            *primary = (**primary + 1).into();
        }
    }

    /// Panics when the primary child leaves, because the layer would lose what sizes it.
    fn child_removed(&mut self, index: ChildIndex) {
        let LayerSizing::PrimaryChild(primary) = &mut self.sizing else {
            return;
        };
        assert_ne!(
            index, *primary,
            "The primary child of a `PrimaryChild` layer was removed, so nothing sizes the layer"
        );
        if index < *primary {
            *primary = (**primary - 1).into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouters::placements_of;

    #[test]
    fn a_primary_child_sizes_the_layers_and_larger_children_overflow_centered() {
        let layered = Layered {
            sizing: LayerSizing::PrimaryChild(0.into()),
        };
        let tile = MeasuredLayout::from(Size([100, 60, 0]));
        let visor = MeasuredLayout::from(Size([300, 60, 0]));

        let measured = layered.measure(&[tile, visor], &mut LayoutScratch::default());
        let placements = placements_of(&layered, measured.size, &[tile, visor]);

        assert_eq!(measured, tile);
        assert_eq!(
            placements[1].rect,
            Rect::new([-100, 0, 0].into(), [300, 60, 0].into())
        );
    }

    #[test]
    fn the_primary_child_index_follows_its_child_when_others_enter_and_leave_before_it() {
        let mut layered = Layered {
            sizing: LayerSizing::PrimaryChild(0.into()),
        };

        layered.child_inserted(0.into(), ());
        layered.child_inserted(2.into(), ());
        assert_eq!(layered.sizing, LayerSizing::PrimaryChild(1.into()));

        layered.child_removed(0.into());
        assert_eq!(layered.sizing, LayerSizing::PrimaryChild(0.into()));
    }

    #[test]
    fn max_of_children_stretches_expandable_layers_to_the_largest() {
        let layered = Layered {
            sizing: LayerSizing::MaxOfChildren,
        };
        let backdrop = MeasuredLayout::new(Size::EMPTY, [true, true, false]);
        let content = MeasuredLayout::from(Size([40, 30, 0]));

        let measured = layered.measure(&[backdrop, content], &mut LayoutScratch::default());
        let placements = placements_of(&layered, measured.size, &[backdrop, content]);

        assert_eq!(measured, MeasuredLayout::from(Size([40, 30, 0])));
        assert_eq!(
            placements[0].rect,
            Rect::new(Offset::ZERO, [40, 30, 0].into())
        );
    }
}
