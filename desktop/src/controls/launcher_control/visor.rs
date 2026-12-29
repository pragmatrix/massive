use massive_applications::InstanceId;
use massive_controls::layouter::{
    self, ChildLayouter, ControlLayoutInputs, VisorInput, VisorStyle,
};
use massive_geometry::Transform;
use massive_layout::{
    ArrangementLayouter, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout,
};

use crate::policy::constants::visor;

/// Places a launcher's instances on an arc (ADR 0044).
///
/// The arc turns until the center instance faces the front. A collapsed visor shows only the center
/// instance.
///
/// An instance larger than the slot, such as one in Full Screen Mode, is scaled down until it fits
/// (ADR 0046).
#[derive(Debug)]
pub struct Visor {
    layouter: layouter::Visor<InstanceId>,
    inputs: ControlLayoutInputs<VisorInput<InstanceId>, InstanceId>,
}

impl Visor {
    pub fn new() -> Self {
        Self {
            layouter: layouter::Visor::new(VisorStyle {
                max_arc_radians: visor::MAX_ARC_RADIANS,
                arc_softness_child_count: visor::ARC_SOFTNESS_INSTANCE_COUNT,
            }),
            inputs: ControlLayoutInputs {
                control: VisorInput {
                    center: None,
                    is_expanded: false,
                },
                children: Vec::new(),
            },
        }
    }

    pub fn center_instance(&self) -> Option<InstanceId> {
        self.inputs.control.center
    }

    pub fn set_center_instance(&mut self, instance: InstanceId) {
        self.inputs.control.center = Some(instance);
    }

    pub fn is_expanded(&self) -> bool {
        self.inputs.control.is_expanded
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.inputs.control.is_expanded = expanded;
    }
}

impl Layouter for Visor {
    /// The visor asks for no space and takes what it gets, which is the slot its launcher fills.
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

impl ArrangementLayouter for Visor {
    type ChildInput = InstanceId;

    fn child_inserted(&mut self, index: ChildIndex, instance: InstanceId) {
        self.inputs.children.insert(*index, instance);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        let removed = self.inputs.children.remove(*index);
        if self.inputs.control.center == Some(removed) {
            self.inputs.control.center = None;
        }
    }
}
