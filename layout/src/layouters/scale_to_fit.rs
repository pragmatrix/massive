use massive_geometry::Transform;

use super::{Layouter, centered_offset, placement_at};
use crate::{ChildPlacement, MeasuredLayout, Offset, Rect, Size};

/// Shows its one child in a box of a given size, scaled uniformly so it fits and centered, such as
/// a view laid out at another resolution than the space it is shown in.
///
/// The child keeps its measured size in its own coordinates, because the scale, not its size,
/// makes it fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleToFit {
    /// The box the arrangement measures as.
    pub size: Size<3>,
}

impl Layouter for ScaleToFit {
    fn measure(&self, _children: &[MeasuredLayout<3>]) -> MeasuredLayout<3> {
        self.size.into()
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>) {
        assert_eq!(
            children.measurements.len(),
            1,
            "ScaleToFit arranges exactly one child"
        );
        let box_size = children.parent_size;
        let child_size = children.measurements[0].size;
        let offset =
            Offset([0, 1, 2].map(|axis| centered_offset(box_size[axis], child_size[axis])));
        children.placements[0] = placement_at(
            Rect::new(offset, child_size),
            fitting_scale(child_size, box_size),
        );
    }
}

/// Computes the largest uniform scale at which a child of `child_size` fits into `box_size`.
///
/// Only the axes along which both have extent limit the scale, so a planar box fits a deep child
/// by its width and height, and a planar child is never squeezed by the box's depth. A child that
/// no axis limits stays unscaled.
fn fitting_scale(child_size: Size<3>, box_size: Size<3>) -> f64 {
    (0..3)
        .filter(|&axis| child_size[axis] > 0 && box_size[axis] > 0)
        .map(|axis| f64::from(box_size[axis]) / f64::from(child_size[axis]))
        .reduce(f64::min)
        .unwrap_or(1.0)
}

#[cfg(test)]
mod tests {
    use massive_geometry::Vector3;

    use super::*;
    use crate::layouters::placements_of;

    #[test]
    fn scales_uniformly_by_the_tighter_axis_around_the_box_center() {
        let layouter = ScaleToFit {
            size: [100, 100, 0].into(),
        };
        let view = MeasuredLayout::from(Size([200, 100, 0]));

        let placements = placements_of(&layouter, layouter.size, &[view]);

        assert_eq!(placements[0].transform.scale, 0.5);
        assert_eq!(placements[0].rect.size, view.size);
        assert_eq!(
            placements[0].transform.translate,
            Vector3::new(50.0, 50.0, 0.0)
        );
    }

    #[test]
    fn depth_limits_the_scale_only_when_both_the_box_and_the_child_have_it() {
        let deep_child = Size([50, 50, 40]);
        let planar_child = Size([50, 50, 0]);

        assert_eq!(fitting_scale(deep_child, Size([100, 100, 0])), 2.0);
        assert_eq!(fitting_scale(planar_child, Size([100, 100, 10])), 2.0);
        assert_eq!(fitting_scale(deep_child, Size([100, 100, 10])), 0.25);
    }
}
