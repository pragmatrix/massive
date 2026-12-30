mod launcher_face;

use std::borrow::BorrowMut;

use uuid::Uuid;

use massive_applications::{InstanceId, ViewEvent};
use massive_controls::layouter::{Visor, VisorInput, VisorStyle};
use massive_controls::prelude::*;
use massive_controls::{
    CameraContext, Control, ControlBehavior, ControlLayout, ControlLayoutMember, FocusReason,
    KeyOutcome, OfferedKeyInput, assemble_control, box_corners, pixel_perfect_camera,
    turned_camera,
};
use massive_geometry::PixelCamera;
use massive_input::Direction;
use massive_layout::{ChildIndex, LayerRole, LayerSizing, Layered};

use launcher_face::LauncherFace;

use super::{DesktopDomain, InstanceControl, InstanceParts};
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    DesktopCommand, DesktopTarget, FocusIntent, InstanceOrigin, McpActivation, SelectionOperation,
    Shortcut, StartInstance, ZoomLevel,
};
use crate::instance_store::InstanceKind;
use crate::policy::constants::visor;
use crate::policy::when::{self, PressingCommandEnter};
use crate::projects::LaunchProfileId;

/// A launcher and its running instances.
///
/// The instances are its only children. They stand on a visor in front of the launcher's face,
/// which fades out behind them.
pub type LauncherControl = Control<LauncherParts, DesktopDomain>;

/// The launcher-specific half of a [`LauncherControl`]: its face, and how it reacts to keys, events,
/// and focus.
///
/// [`Control`] is generic and owns the instances as its children, so without this type it would not
/// know what makes it a launcher.
#[derive(Debug)]
pub struct LauncherParts {
    id: LaunchProfileId,
    face: LauncherFace,
}

impl LauncherParts {
    /// Creates the control of a launcher without instances.
    pub fn assemble(
        id: LaunchProfileId,
        name: &str,
        mcp_activation: McpActivation,
        slot_extent: SizePx,
    ) -> LauncherControl {
        let parts = Self {
            id,
            face: LauncherFace::new(name, mcp_activation.launcher_background(), slot_extent),
        };
        let visor = Visor::new(VisorStyle {
            max_arc_radians: visor::MAX_ARC_RADIANS,
            arc_softness_child_count: visor::ARC_SOFTNESS_INSTANCE_COUNT,
        });
        // The face gives the launcher its size, and with it the size of the visor.
        let layout = ControlLayout::arranged(
            Layered::new(LayerSizing::PrimaryChild),
            [
                (ControlLayoutMember::part(Self::face), LayerRole::Primary),
                (ControlLayoutMember::children(visor), LayerRole::Other),
            ],
        );
        let mut launcher = assemble_control(parts, COLLAPSED_WITHOUT_CENTER, layout);
        launcher
            .layout_item_mut()
            .set_hit_target(DesktopTarget::Launcher(id));
        launcher
    }

    pub fn id(&self) -> LaunchProfileId {
        self.id
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.face.set_slot_extent(slot_extent);
    }

    /// Returns the face for the layout to place.
    fn face(&mut self) -> &mut dyn ControlPart {
        &mut self.face
    }

    /// Returns the command that starts an instance with the launcher's parameters.
    fn start_instance(&self, kind: InstanceKind) -> DesktopCommand {
        StartInstance {
            origin: InstanceOrigin::Launcher(self.id),
            instance: Uuid::new_v4().into(),
            root: None,
            kind,
            focus: FocusIntent::Follow,
        }
        .into()
    }
}

/// The input of a visor that no instance is at the center of, because none had the focus yet or the
/// one that had it last has stopped.
const COLLAPSED_WITHOUT_CENTER: VisorInput<InstanceId> = VisorInput {
    center: None,
    is_expanded: false,
};

/// The operations of a launcher on its instances, which are children and not one of its parts.
///
/// It is a trait, because only `massive-controls` can add methods to [`Control`].
pub trait LauncherOperations: BorrowMut<LauncherControl> {
    /// Returns the instances in the order they have on the visor.
    fn instances(&self) -> impl ExactSizeIterator<Item = &InstanceControl> {
        self.borrow().children.iter().map(|child| {
            child
                .get::<InstanceParts>()
                .expect("the children of a launcher are instances")
        })
    }

    fn instances_mut(&mut self) -> impl ExactSizeIterator<Item = &mut InstanceControl> {
        self.borrow_mut().children.iter_mut().map(|child| {
            child
                .get_mut::<InstanceParts>()
                .expect("the children of a launcher are instances")
        })
    }

    fn instance(&self, instance: InstanceId) -> Option<&InstanceControl> {
        self.instances()
            .find(|control| control.content.id() == instance)
    }

    fn instance_mut(&mut self, instance: InstanceId) -> Option<&mut InstanceControl> {
        self.instances_mut()
            .find(|control| control.content.id() == instance)
    }

    /// Adds an instance at `position` on the visor. The first one hides the launcher's face.
    ///
    /// It animates in from `originator`, the layout item of the instance it was started from.
    fn insert_instance(
        &mut self,
        position: usize,
        mut instance: InstanceControl,
        originator: Option<LayoutItemRef>,
    ) {
        if let Some(originator_box) = originator.and_then(LayoutItemRef::target_box) {
            instance.layout_item_mut().enter_from(originator_box);
        }
        let launcher = self.borrow_mut();
        if launcher.children.is_empty() {
            launcher.content.face.fade_out();
        }
        let id = instance.content.id();
        launcher.children.insert_at(position.into(), id, instance);
    }

    /// Removes an instance that has ended. The launcher's face shows again after the last one.
    ///
    /// The visor collapses when it was turned to that instance.
    fn remove_instance(&mut self, instance: InstanceId) {
        let index = self
            .instances()
            .position(|control| control.content.id() == instance)
            .expect("a removed instance is on its launcher's visor");
        let launcher = self.borrow_mut();
        launcher.children.take(index.into());
        if launcher.children.control_input().center == Some(instance) {
            launcher
                .children
                .update_input(|visor| *visor = COLLAPSED_WITHOUT_CENTER);
        }
        if launcher.children.is_empty() {
            launcher.content.face.fade_in();
        }
    }

    /// Shows a changed MCP activation of the launcher and all its instances (ADR 0036).
    fn set_mcp_activation(&mut self, mcp_activation: McpActivation) {
        let launcher = self.borrow_mut();
        launcher
            .content
            .face
            .set_background_color(mcp_activation.launcher_background());
        for instance in launcher.instances_mut() {
            instance.content.set_mcp_activation(mcp_activation);
        }
    }
}

impl LauncherOperations for LauncherControl {}

impl ControlBehavior<DesktopDomain> for LauncherParts {
    type ChildLayouter = Visor<InstanceId>;

    /// Takes keys only while the launcher has the focus itself. Those on their way to one of its
    /// instances are not meant for it.
    fn handle_key_input(
        launcher: &LauncherControl,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand> {
        if !key.is_focused {
            return KeyOutcome::Pass;
        }
        match key.facts.shortcut {
            Some(Shortcut::CommandEnter) => {
                match when::pressing_command_enter(key.facts.fully_zoomed_in) {
                    PressingCommandEnter::Act => {}
                    PressingCommandEnter::ZoomFirst => {
                        return KeyOutcome::Consumed(DesktopCommand::Zoom(Zoom::Enter));
                    }
                }
            }
            Some(Shortcut::RemoveSlot) => {
                return KeyOutcome::Consumed(DesktopCommand::ConfigureSelection(
                    SelectionOperation::Remove,
                ));
            }
            Some(Shortcut::Enter | Shortcut::StartInstance) => {}
            _ => return KeyOutcome::Pass,
        }
        let kind = InstanceKind::from_modifiers(key.input.modifiers);
        KeyOutcome::Consumed(launcher.content.start_instance(kind))
    }

    /// Starts an instance on a click, but only while no instance covers the launcher's face.
    fn handle_event(launcher: &mut LauncherControl, event: ViewEvent) -> Option<DesktopCommand> {
        // The face detects a click from the events before it, so it gets every event, also while
        // instances cover it.
        let modifiers = launcher.content.face.detect_click(event)?;
        launcher.children.is_empty().then(|| {
            let kind = InstanceKind::from_modifiers(modifiers);
            launcher.content.start_instance(kind)
        })
    }

    /// Computes the camera that shows all instances of the launcher, or the launcher itself while
    /// it has at most one.
    fn camera(
        launcher: &LauncherControl,
        focused_child: Option<ChildIndex>,
        context: &CameraContext<DesktopDomain>,
    ) -> Option<PixelCamera> {
        match context.zoom_level {
            ZoomLevel::Slot => {}
            ZoomLevel::Focus if focused_child.is_none() => {}
            _ => return None,
        }
        if launcher.children.len() <= 1 {
            let target = launcher.layout_item().target_box()?;
            return Some(pixel_perfect_camera(target.bounds.transform));
        }

        let boxes = || {
            launcher.instances().map(|instance| {
                let target = instance.layout_item().target_box();
                target
                    .expect("the camera frames only what has been laid out")
                    .bounds
            })
        };
        // The arc is turned to its center instance, so the others may all stand on one side. The
        // mean of their angles turns the camera towards them. An instance turns around the y axis
        // only, so its angle follows from two components of the quaternion.
        let angles = boxes().map(|b| 2.0 * b.transform.rotate.y.atan2(b.transform.rotate.w));
        let mean_yaw = angles.sum::<f64>() / launcher.children.len() as f64;
        // Without the box of the launcher itself, which can reach beyond the instances.
        let corners: Vec<_> = boxes()
            .flat_map(|instance| box_corners(&instance, Size::default()))
            .collect();
        turned_camera(&corners, mean_yaw, context.window_size)
    }

    /// Finds the center instance of the visor. While there is none, an arrow key finds the one at
    /// the edge the focus comes from, and any other reason the first one.
    ///
    /// Returns `None` on Zoom In, which ends at the launcher, and while there are no instances.
    fn find_child_to_focus(launcher: &LauncherControl, reason: FocusReason) -> Option<ChildIndex> {
        let children = &launcher.children;
        let last = children.len().checked_sub(1)?;
        if reason == FocusReason::ZoomingIn {
            return None;
        }
        if let Some(center) = children.control_input().center {
            let index = launcher
                .instances()
                .position(|instance| instance.content.id() == center)
                .expect("the center of a visor is one of its children");
            return Some(index.into());
        }
        let at_edge = match reason {
            FocusReason::Moving(Direction::Left) => last,
            _ => 0,
        };
        Some(at_edge.into())
    }
}
