use massive_applications::InstanceId;
use massive_geometry::{Quaternion, Transform, Vector3};
use massive_layout::{
    ArrangementRule, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout,
    Placement, Rect, Size,
};

use crate::policy::constants::visor;

/// Keeps the radius positive when the instances have no width.
const MIN_RADIUS: f64 = 1.0;

/// Places a launcher's instances on an arc (ADR 0044).
///
/// The arc turns until the center instance faces the front. A collapsed visor shows only the center
/// instance.
///
/// An instance larger than the slot, such as one in Full Screen Mode, is scaled down until it fits
/// (ADR 0046).
#[derive(Debug, Default)]
pub struct Visor {
    /// One entry per child.
    instances: Vec<InstanceId>,
    /// The instance at the front. While it is `None`, the first instance is.
    center: Option<InstanceId>,
    expanded: bool,
}

impl Visor {
    pub fn set_center(&mut self, center: InstanceId) {
        self.center = Some(center);
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.expanded = expanded;
    }

    fn center_index(&self) -> usize {
        let Some(center) = self.center else {
            return 0;
        };
        self.instances
            .iter()
            .position(|&instance| instance == center)
            .expect("the center instance is on the visor")
    }
}

impl Layouter for Visor {
    /// The visor asks for no space and takes what it gets, which is the slot its launcher fills.
    fn measure(&self, _: &[MeasuredLayout<3>], _: &mut LayoutScratch) -> MeasuredLayout<3> {
        MeasuredLayout::new(Size::EMPTY, [true, true, false])
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, _: &mut LayoutScratch) {
        let slot_size = children.parent_size;
        let scale_of = |child: &MeasuredLayout<3>| scale_to_fit(child.size, slot_size);
        let width_of = |child: &MeasuredLayout<3>| f64::from(child.size[0]) * scale_of(child);

        let (Some(first), Some(last)) =
            (children.measurements.first(), children.measurements.last())
        else {
            return;
        };
        // The distance from the first center to the last if the instances stood side by side.
        let flat_span = children.measurements.iter().map(width_of).sum::<f64>()
            - (width_of(first) + width_of(last)) * 0.5;
        let center_index = self.center_index();
        let slot_center = Vector3::new(
            f64::from(slot_size[0]) * 0.5,
            f64::from(slot_size[1]) * 0.5,
            0.0,
        );

        for (index, (child, placement)) in children
            .measurements
            .iter()
            .zip(children.placements)
            .enumerate()
        {
            // The instances of a collapsed visor all stand at the front, so an expanding visor fans
            // them out from there.
            let on_arc = if self.expanded {
                arc_transform(index, center_index, children.measurements.len(), flat_span)
            } else {
                Transform::IDENTITY
            };
            let transform = Transform::new(
                slot_center + on_arc.translate,
                on_arc.rotate,
                scale_of(child),
            );
            *placement = Placement::new(transform, Rect::new(Default::default(), child.size))
                .with_visibility(self.expanded || index == center_index);
        }
    }
}

impl ArrangementRule for Visor {
    type ChildInput = InstanceId;

    fn child_inserted(&mut self, index: ChildIndex, instance: InstanceId) {
        self.instances.insert(*index, instance);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        let removed = self.instances.remove(*index);
        if self.center == Some(removed) {
            self.center = None;
        }
    }
}

/// Returns the scale at which `size` fits `slot_size`, at most 1.
fn scale_to_fit(size: Size<3>, slot_size: Size<3>) -> f64 {
    [0, 1]
        .into_iter()
        .filter(|&axis| size[axis] > slot_size[axis])
        .map(|axis| f64::from(slot_size[axis]) / f64::from(size[axis]))
        .fold(1.0, f64::min)
}

/// Returns where the instance at `index` stands on the arc, relative to the center instance.
///
/// `flat_span` is the distance of the first instance's center from the last one's when all stand
/// side by side.
fn arc_transform(
    index: usize,
    center_index: usize,
    instance_count: usize,
    flat_span: f64,
) -> Transform {
    if instance_count <= 1 {
        return Transform::IDENTITY;
    }
    let arc = arc_radians(instance_count);
    let radius = (flat_span / arc).max(MIN_RADIUS);
    let steps_from_center = index as f64 - center_index as f64;
    let angle = arc * steps_from_center / (instance_count - 1) as f64;
    Transform::new(
        Vector3::new(radius * angle.sin(), 0.0, radius * (1.0 - angle.cos())),
        Quaternion::from_rotation_y(-angle),
        1.0,
    )
}

/// Returns the angle between the first and the last of `instance_count` instances. It grows with
/// each instance, but never beyond a limit.
fn arc_radians(instance_count: usize) -> f64 {
    let share = 1.0 - (-(instance_count as f64) / visor::ARC_SOFTNESS_INSTANCE_COUNT).exp();
    visor::MAX_ARC_RADIANS * share
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    const SLOT_SIZE: Size<3> = Size([300, 200, 0]);

    /// Every instance starts from the front when the visor expands, so a collapsed visor keeps the
    /// hidden ones there.
    #[test]
    fn a_collapsed_visor_keeps_all_instances_at_the_front_and_shows_only_the_center() {
        let mut visor = visor_with_instances(3);
        visor.set_center(visor.instances[2]);
        let placements = place(&visor, [SLOT_SIZE; 3]);

        let front = Transform::from_translation(Vector3::new(150.0, 100.0, 0.0));
        assert!(placements.iter().all(|p| p.transform == front));
        let visible: Vec<_> = placements.iter().map(|p| p.visible).collect();
        assert_eq!(visible, [false, false, true]);
    }

    /// The arc turns, so the center instance stands at the front wherever it is in the order.
    #[test]
    fn an_expanded_visor_turns_its_center_instance_to_the_front() {
        let mut visor = visor_with_instances(3);
        visor.set_expanded(true);
        visor.set_center(visor.instances[2]);
        let placements = place(&visor, [SLOT_SIZE; 3]);

        let front = Vector3::new(150.0, 100.0, 0.0);
        assert_eq!(placements[2].transform, Transform::from_translation(front));
        for beside in &placements[..2] {
            assert!(beside.visible);
            assert!(beside.transform.translate.x < front.x);
            assert!(beside.transform.translate.z > front.z);
        }
    }

    /// An instance in Full Screen Mode is as large as the window (ADR 0014).
    #[test]
    fn an_instance_larger_than_the_slot_is_scaled_to_fit() {
        let visor = visor_with_instances(3);
        let sizes = [
            Size([600, 200, 0]),
            Size([300, 800, 0]),
            Size([150, 100, 0]),
        ];
        let scales = place(&visor, sizes).map(|p| p.transform.scale);
        assert_eq!(scales, [0.5, 0.25, 1.0]);
    }

    fn visor_with_instances(count: usize) -> Visor {
        let mut visor = Visor::default();
        for index in 0..count {
            visor.child_inserted(index.into(), Uuid::new_v4().into());
        }
        visor
    }

    fn place<const N: usize>(
        visor: &Visor,
        instance_sizes: [Size<3>; N],
    ) -> [Placement<Transform, 3>; N] {
        let children = instance_sizes.map(MeasuredLayout::from);
        let mut placements = [Placement::new(Transform::IDENTITY, Rect::EMPTY); N];
        visor.place(
            ChildPlacement::new(SLOT_SIZE, Size::EMPTY, &children, &mut placements),
            &mut LayoutScratch::default(),
        );
        placements
    }
}
