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
    sizing: LayerSizing,
    /// The child inserted as `LayerRole::Primary`. The rule keeps it, not the control, so it stays
    /// on that child however others enter and leave, and in whatever order the children drop.
    primary: Option<ChildIndex>,
}

impl Layered {
    pub fn new(sizing: LayerSizing) -> Self {
        Self {
            sizing,
            primary: None,
        }
    }
}

/// How `Layered` computes its measured size from its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSizing {
    /// Measures as large as the largest child along each axis, and accepts more space only along
    /// the axes every child stretches on, so no child is left smaller than the box.
    MaxOfChildren,
    /// Uses the measured layout of the child inserted as `LayerRole::Primary` (such as
    /// `LauncherFace` in `LauncherControl`), so the other children never change the box.
    PrimaryChild,
}

/// What a child is to its `Layered` arrangement, given when it is inserted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerRole {
    /// Sizes the layer under `LayerSizing::PrimaryChild`. A layer has at most one.
    Primary,
    Other,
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
            LayerSizing::PrimaryChild => {
                let primary = self.primary.expect(
                    "A `PrimaryChild` layer was measured without a primary child. Insert one as \
                     `LayerRole::Primary` in the transaction that creates or empties the layer",
                );
                children[*primary]
            }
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

/// The primary child's index shifts when another child enters or leaves before it, so it keeps
/// naming the same child.
impl ArrangementRule for Layered {
    type ChildInput = LayerRole;

    /// Panics on a second primary child, because only one can size the layer.
    fn child_inserted(&mut self, index: ChildIndex, role: LayerRole) {
        match role {
            LayerRole::Primary => {
                assert!(
                    self.primary.is_none(),
                    "A `Layered` arrangement got a second `LayerRole::Primary` child"
                );
                self.primary = Some(index);
            }
            LayerRole::Other => {
                if let Some(primary) = &mut self.primary
                    && index <= *primary
                {
                    *primary = (**primary + 1).into();
                }
            }
        }
    }

    fn child_removed(&mut self, index: ChildIndex) {
        let Some(primary) = self.primary else {
            return;
        };
        if index == primary {
            self.primary = None;
        } else if index < primary {
            self.primary = Some((*primary - 1).into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouters::placements_of;

    #[test]
    fn a_primary_child_sizes_the_layers_and_larger_children_overflow_centered() {
        let mut layered = Layered::new(LayerSizing::PrimaryChild);
        layered.child_inserted(0.into(), LayerRole::Primary);
        layered.child_inserted(1.into(), LayerRole::Other);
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
        let mut layered = Layered::new(LayerSizing::PrimaryChild);

        layered.child_inserted(0.into(), LayerRole::Other);
        layered.child_inserted(0.into(), LayerRole::Primary);
        layered.child_inserted(0.into(), LayerRole::Other);
        layered.child_inserted(3.into(), LayerRole::Other);
        assert_eq!(layered.primary, Some(1.into()));

        layered.child_removed(0.into());
        assert_eq!(layered.primary, Some(0.into()));
    }

    #[test]
    fn a_primary_child_can_leave_and_a_new_one_take_its_place() {
        let mut layered = Layered::new(LayerSizing::PrimaryChild);
        layered.child_inserted(0.into(), LayerRole::Other);
        layered.child_inserted(1.into(), LayerRole::Primary);

        layered.child_removed(1.into());
        layered.child_inserted(0.into(), LayerRole::Primary);

        assert_eq!(layered.primary, Some(0.into()));
    }

    #[test]
    fn max_of_children_stretches_expandable_layers_to_the_largest() {
        let layered = Layered::new(LayerSizing::MaxOfChildren);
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
