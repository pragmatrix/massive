use std::fmt;
use std::marker::PhantomData;

use massive_geometry::{Quaternion, Transform, Vector3};
use massive_input::Direction;
use massive_layout::{
    ChildIndex, ChildPlacement, LayoutScratch, MeasuredLayout, Placement, Rect, Size,
};

use super::{ChildLayouter, ControlLayoutInputs, scale_to_fit};

/// The smallest radius of the arc, in pixels, which children without a width get.
///
/// An estimate: above 0, so that the arc still turns its children, and far below the width of any
/// child that can be seen.
const MIN_RADIUS: f64 = 1.0;

/// Arranges children on an arc that turns one of them to the front (ADR 0044).
///
/// While the visor is not expanded, all children are at the front and only the one in the center is
/// visible. A child that is larger than the visor is scaled down until it fits (ADR 0046).
///
/// `T` names a child, such as the id of an instance.
#[derive(Debug)]
pub struct Visor<T> {
    pub style: VisorStyle,
    child_name: PhantomData<fn(T)>,
}

impl<T> Visor<T> {
    pub fn new(style: VisorStyle) -> Self {
        Self {
            style,
            child_name: PhantomData,
        }
    }
}

/// How far the arc of a visor bends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisorStyle {
    /// The widest angle the arc reaches.
    pub max_arc_radians: f64,
    /// The number of children that controls how fast the arc approaches its widest angle.
    pub arc_softness_child_count: f64,
}

/// What the visor needs to know about its control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisorInput<T> {
    /// The child at the front. While it is `None`, the first child is.
    ///
    /// It must be one of the children, so whoever takes that child also clears this.
    pub center: Option<T>,
    /// Whether all children are shown, and not only the one at the front.
    pub is_expanded: bool,
}

impl<T: Copy + PartialEq + fmt::Debug + Send + 'static> ChildLayouter for Visor<T> {
    type ControlLayoutInput = VisorInput<T>;
    type ChildLayoutInput = T;

    /// The visor asks for no space and takes what it gets.
    fn measure(
        &self,
        _inputs: &ControlLayoutInputs<VisorInput<T>, T>,
        _children: &[MeasuredLayout<3>],
        _scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        MeasuredLayout::new(Size::EMPTY, [true, true, false])
    }

    fn place(
        &self,
        inputs: &ControlLayoutInputs<VisorInput<T>, T>,
        children: ChildPlacement<'_, Transform, 3>,
        _scratch: &mut LayoutScratch,
    ) {
        let visor_size = children.parent_size;
        let scale_of = |child: &MeasuredLayout<3>| scale_to_fit(child.size, visor_size);
        let width_of = |child: &MeasuredLayout<3>| f64::from(child.size[0]) * scale_of(child);

        let (Some(first), Some(last)) =
            (children.measurements.first(), children.measurements.last())
        else {
            return;
        };
        // The distance from the first center to the last if the children stood side by side.
        let flat_span = children.measurements.iter().map(width_of).sum::<f64>()
            - (width_of(first) + width_of(last)) * 0.5;
        let is_expanded = inputs.control.is_expanded;
        let center_index = center_index(inputs);
        let visor_center = Vector3::new(
            f64::from(visor_size[0]) * 0.5,
            f64::from(visor_size[1]) * 0.5,
            0.0,
        );

        for (index, (child, placement)) in children
            .measurements
            .iter()
            .zip(children.placements)
            .enumerate()
        {
            // The children of a collapsed visor all stand at the front, so an expanding visor fans
            // them out from there.
            let on_arc = if is_expanded {
                let child_count = children.measurements.len();
                self.style
                    .arc_transform(index, center_index, child_count, flat_span)
            } else {
                Transform::IDENTITY
            };
            let transform = Transform::new(
                visor_center + on_arc.translate,
                on_arc.rotate,
                scale_of(child),
            );
            *placement = Placement::new(transform, Rect::new(Default::default(), child.size))
                .with_visibility(is_expanded || index == center_index);
        }
    }

    fn neighbor(
        &self,
        inputs: &ControlLayoutInputs<VisorInput<T>, T>,
        child: ChildIndex,
        direction: Direction,
        _column: Option<u32>,
    ) -> Option<ChildIndex> {
        let neighbor = match direction {
            Direction::Left => child.checked_sub(1)?,
            Direction::Right => *child + 1,
            Direction::Up | Direction::Down => return None,
        };
        (neighbor < inputs.children.len()).then(|| neighbor.into())
    }
}

impl VisorStyle {
    /// Returns where the child at `index` stands on the arc, relative to the one in the center.
    ///
    /// `flat_span` is the distance of the first child's center from the last one's when all stand
    /// side by side.
    fn arc_transform(
        &self,
        index: usize,
        center_index: usize,
        child_count: usize,
        flat_span: f64,
    ) -> Transform {
        if child_count <= 1 {
            return Transform::IDENTITY;
        }
        let arc = self.arc_radians(child_count);
        let radius = (flat_span / arc).max(MIN_RADIUS);
        let steps_from_center = index as f64 - center_index as f64;
        let angle = arc * steps_from_center / (child_count - 1) as f64;
        Transform::new(
            Vector3::new(radius * angle.sin(), 0.0, radius * (1.0 - angle.cos())),
            Quaternion::from_rotation_y(-angle),
            1.0,
        )
    }

    /// Returns the angle between the first and the last of `child_count` children.
    ///
    /// It grows with each child, but never beyond the widest angle.
    fn arc_radians(&self, child_count: usize) -> f64 {
        let share = 1.0 - (-(child_count as f64) / self.arc_softness_child_count).exp();
        self.max_arc_radians * share
    }
}

fn center_index<T: PartialEq>(inputs: &ControlLayoutInputs<VisorInput<T>, T>) -> usize {
    let Some(center) = &inputs.control.center else {
        return 0;
    };
    inputs
        .children
        .iter()
        .position(|child| child == center)
        .expect("the center of a visor is one of its children")
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;

    const VISOR_SIZE: Size<3> = Size([300, 200, 0]);
    const STYLE: VisorStyle = VisorStyle {
        max_arc_radians: FRAC_PI_2,
        arc_softness_child_count: 4.0,
    };

    /// Every child starts from the front when the visor expands, so a collapsed visor keeps the
    /// hidden ones there.
    #[test]
    fn a_collapsed_visor_keeps_all_children_at_the_front_and_shows_only_the_center() {
        let placements = place(centered_on_last(false), [VISOR_SIZE; 3]);

        let front = Transform::from_translation(Vector3::new(150.0, 100.0, 0.0));
        assert!(placements.iter().all(|p| p.transform == front));
        let visible: Vec<_> = placements.iter().map(|p| p.visible).collect();
        assert_eq!(visible, [false, false, true]);
    }

    /// The arc turns, so the center stands at the front wherever it is in the order.
    #[test]
    fn an_expanded_visor_turns_its_center_to_the_front() {
        let placements = place(centered_on_last(true), [VISOR_SIZE; 3]);

        let front = Vector3::new(150.0, 100.0, 0.0);
        assert_eq!(placements[2].transform, Transform::from_translation(front));
        for beside in &placements[..2] {
            assert!(beside.visible);
            assert!(beside.transform.translate.x < front.x);
            assert!(beside.transform.translate.z > front.z);
        }
    }

    #[test]
    fn a_child_larger_than_the_visor_is_scaled_to_fit() {
        let sizes = [
            Size([600, 200, 0]),
            Size([300, 800, 0]),
            Size([150, 100, 0]),
        ];
        let scales = place(centered_on_last(false), sizes).map(|p| p.transform.scale);
        assert_eq!(scales, [0.5, 0.25, 1.0]);
    }

    /// Up and down leave the visor, and so do left and right at its ends.
    #[test]
    fn only_left_and_right_find_a_neighbor() {
        let inputs = inputs(centered_on_last(true), 3);
        let neighbor = |child: usize, direction| {
            let neighbor = Visor::new(STYLE).neighbor(&inputs, child.into(), direction, None);
            neighbor.map(usize::from)
        };

        assert_eq!(neighbor(1, Direction::Left), Some(0));
        assert_eq!(neighbor(1, Direction::Right), Some(2));
        assert_eq!(neighbor(0, Direction::Left), None);
        assert_eq!(neighbor(2, Direction::Right), None);
        assert_eq!(neighbor(1, Direction::Up), None);
        assert_eq!(neighbor(1, Direction::Down), None);
    }

    /// Returns the input of a visor with the children 0, 1, and 2, whose center is 2.
    fn centered_on_last(is_expanded: bool) -> VisorInput<usize> {
        VisorInput {
            center: Some(2),
            is_expanded,
        }
    }

    fn place<const N: usize>(
        control: VisorInput<usize>,
        child_sizes: [Size<3>; N],
    ) -> [Placement<Transform, 3>; N] {
        let children = child_sizes.map(MeasuredLayout::from);
        let mut placements = [Placement::new(Transform::IDENTITY, Rect::EMPTY); N];
        Visor::new(STYLE).place(
            &inputs(control, N),
            ChildPlacement::new(VISOR_SIZE, Size::EMPTY, &children, &mut placements),
            &mut LayoutScratch::default(),
        );
        placements
    }

    fn inputs(
        control: VisorInput<usize>,
        child_count: usize,
    ) -> ControlLayoutInputs<VisorInput<usize>, usize> {
        ControlLayoutInputs {
            control,
            children: (0..child_count).collect(),
        }
    }
}
