use std::borrow::BorrowMut;
#[cfg(test)]
use std::sync::Arc;

use massive_applications::InstanceId;
use massive_controls::layouter::{Matrix, MatrixStyle, SlotInput, SlotScale, SlotsInput};
use massive_controls::prelude::*;
use massive_controls::{
    AnyControl, CameraContext, Control, ControlBehavior, ControlLayout, ControlLayoutMember,
    KeyOutcome, OfferedKeyInput, OverviewBounds, TitleBar, TitleBarHeight, TitleBarStyle,
    assemble_control,
};
use massive_geometry::PixelCamera;
use massive_layout::{ChildIndex, VStack};

use super::{DesktopDomain, InstanceOperations, LauncherControl, LauncherOperations};
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    DesktopCommand, DesktopTarget, McpActivation, SelectionOperation, Shortcut, ZoomLevel,
    project_header_text,
};
use crate::policy::colors;
use crate::policy::constants::{matrix, mcp_indicator, project};
use crate::projects::{ProjectId, RuntimeConfiguration, SlotContent, SlotPosition};

/// A project: its header above the matrix with its slots (ADR 0011).
///
/// What the slots hold, launchers and nested projects, are its only children. They are in no
/// particular order, because the matrix places each one at the position in its layout input.
pub type ProjectControl = Control<ProjectParts, DesktopDomain>;

/// The control of what a slot holds, which is a [`LauncherControl`] or a [`ProjectControl`].
pub type SlotControl = dyn AnyControl<DesktopDomain>;

/// The project-specific half of a [`ProjectControl`]: its header, and how it reacts to keys and
/// which camera shows it.
///
/// [`Control`] is generic and owns the slots as its children, so without this type it would not
/// know what makes it a project.
#[derive(Debug)]
pub struct ProjectParts {
    id: ProjectId,
    header: TitleBar,
}

impl ProjectParts {
    /// Creates the control of a project without slots.
    pub fn assemble(
        id: ProjectId,
        header_text: &str,
        mcp_activation: McpActivation,
        slots: SlotsInput,
    ) -> ProjectControl {
        let style = TitleBarStyle {
            background_color: mcp_activation.project_header_background(),
            text_color: colors::title_bar::TEXT,
            font_size: project::HEADER_FONT_SIZE,
            indent: 0.0,
            height: TitleBarHeight::AtLeast(project::HEADER_MIN_HEIGHT),
            color_motion_profile: mcp_indicator::COLOR_PROFILE,
        };
        let parts = Self {
            id,
            header: TitleBar::new(style, header_text),
        };
        let padding = [project::PADDING, project::PADDING, 0];
        let layout = ControlLayout::stacked(
            VStack::new(project::HEADER_SPACING, (padding, padding)),
            [
                ControlLayoutMember::part(Self::header),
                ControlLayoutMember::children(Matrix::new(MatrixStyle {
                    spacing: matrix::INTERVAL_SPACING,
                })),
            ],
        );
        let mut project = assemble_control(parts, slots, layout);
        project
            .layout_item_mut()
            .set_hit_target(DesktopTarget::Project(id));
        project
    }

    pub fn id(&self) -> ProjectId {
        self.id
    }

    /// See [`TitleBar::text_shapes`].
    #[cfg(test)]
    pub fn header_text_shapes(&self) -> Arc<[Shape]> {
        self.header.text_shapes()
    }

    /// Shows a changed header text or MCP activation (ADR 0036).
    pub fn set_header(&mut self, text: &str, mcp_activation: McpActivation) {
        self.header.set_text(text);
        self.header
            .set_background_color(mcp_activation.project_header_background());
    }

    /// Fades the header out on `slot`, one of the slots of the project that is ungrouped.
    ///
    /// The header moves along with that slot, so it stays above the slots while they move.
    /// `nesting_depth` is the number of projects above this one. A header covers those of projects
    /// with a lower one while they fade out, too (see [`TitleBar::fade_out_on`]).
    pub fn fade_out_header_on(self, slot: LayoutItemRef, nesting_depth: usize) {
        self.header.fade_out_on(slot, nesting_depth);
    }

    /// Returns the header for the layout to place.
    fn header(&mut self) -> &mut dyn ControlPart {
        &mut self.header
    }
}

/// The operations of a project that reach its slots, which are children and not one of its parts,
/// or the project's own layout item.
///
/// It is a trait, because only `massive-controls` can add methods to [`Control`].
pub trait ProjectOperations: BorrowMut<ProjectControl> {
    fn slot(&self, content: SlotContent) -> Option<&SlotControl> {
        let index = self.index_of_slot(content)?;
        Some(&self.borrow().children[index])
    }

    fn slot_mut(&mut self, content: SlotContent) -> Option<&mut SlotControl> {
        let index = self.index_of_slot(content)?;
        Some(&mut self.borrow_mut().children[index])
    }

    /// Searches the slot that shows `content`.
    fn index_of_slot(&self, content: SlotContent) -> Option<ChildIndex> {
        let mut slots = self.borrow().children.iter();
        let index = slots.position(|slot| slot_content(slot) == content)?;
        Some(index.into())
    }

    /// Shows `slot`, a launcher or a nested project, at `position`.
    ///
    /// A control that was shown in another project animates to its new place.
    fn insert_slot(&mut self, position: SlotPosition, slot: impl Into<Box<SlotControl>>) {
        let slot = slot.into();
        let scale = match slot_content(&*slot) {
            // A launcher asks for exactly one slot extent (ADR 0044), so it is never scaled.
            SlotContent::Launcher(_) => SlotScale::Unscaled,
            SlotContent::Project(_) => SlotScale::Shared,
        };
        let children = &mut self.borrow_mut().children;
        let end = children.len().into();
        children.insert_at(end, SlotInput { position, scale }, slot);
    }

    /// Takes the control of `content` out of the project, to drop it or to insert it elsewhere.
    fn take_slot(&mut self, content: SlotContent) -> Box<SlotControl> {
        let index = self
            .index_of_slot(content)
            .expect("the content sits in a slot of this project");
        self.borrow_mut().children.take(index)
    }

    /// Moves the slot with `content` to `position`.
    fn set_slot_position(&mut self, content: SlotContent, position: SlotPosition) {
        let index = self
            .index_of_slot(content)
            .expect("the content sits in a slot of this project");
        let children = &mut self.borrow_mut().children;
        let slot = children.child_input(index);
        children.set_input(index, SlotInput { position, ..slot });
    }

    /// Sets the size of a slot, here and in all projects below.
    fn set_slot_extent(&mut self, slot_extent: SizePx) {
        let children = &mut self.borrow_mut().children;
        children.update_input(|slots| slots.slot_extent = slot_extent);
        for slot in children.iter_mut() {
            match known_slot_mut(slot) {
                KnownSlotControl::Project(project) => project.set_slot_extent(slot_extent),
                KnownSlotControl::Launcher(launcher) => {
                    launcher.content.set_slot_extent(slot_extent);
                }
            }
        }
    }

    /// Gives every view in the project, and in all projects below, its size from `view_size_of`.
    ///
    /// It walks the controls, because searching each instance by its id would scan the slots around
    /// it and the instances beside it every time.
    fn set_view_sizes(&mut self, view_size_of: &impl Fn(InstanceId) -> SizePx) {
        for slot in self.borrow_mut().children.iter_mut() {
            match known_slot_mut(slot) {
                KnownSlotControl::Project(project) => project.set_view_sizes(view_size_of),
                KnownSlotControl::Launcher(launcher) => {
                    for instance in launcher.instances_mut() {
                        let view_size = view_size_of(instance.content.id());
                        instance.view_mut().content.set_view_size(view_size);
                    }
                }
            }
        }
    }

    /// Refreshes the MCP indicators of the project and of everything below it (ADR 0036).
    ///
    /// `mcp_activation` is the one around the project. An MCP root covers its whole subtree, so a
    /// project that is itself an MCP root activates MCP for everything below it, even when nothing
    /// around it does.
    fn refresh_mcp_indicators(
        &mut self,
        mcp_activation: McpActivation,
        configuration: &RuntimeConfiguration,
    ) {
        let project = self.borrow_mut();
        let configured = &configuration[project.content.id];
        let mcp_activation = match configured.mcp {
            Some(_) => McpActivation::Active,
            None => mcp_activation,
        };
        project
            .content
            .set_header(&project_header_text(configured), mcp_activation);
        for slot in project.children.iter_mut() {
            match known_slot_mut(slot) {
                KnownSlotControl::Project(nested) => {
                    nested.refresh_mcp_indicators(mcp_activation, configuration);
                }
                KnownSlotControl::Launcher(launcher) => launcher.set_mcp_activation(mcp_activation),
            }
        }
    }

    /// Lets a new group appear around its slots, while `slot`, one of them, moves into it
    /// (ADR 0026).
    fn animate_in_with(&mut self, slot: LayoutItemRef) {
        let project = self.borrow_mut();
        project.layout_item_mut().follow(slot);
        project.content.header.fade_in();
    }

    /// Keeps the project and its header with `slot`, a slot anywhere below it, while a grouping or
    /// ungrouping moves the header to another place above `slot` (ADR 0052).
    ///
    /// Call it before `slot` is taken out of its project. Nothing else may be in the project,
    /// because it would be dragged along.
    fn move_header_on(&mut self, slot: LayoutItemRef) {
        let project = self.borrow_mut();
        project.content.header.move_on(slot);
        project.layout_item_mut().follow(slot);
    }
}

impl ProjectOperations for ProjectControl {}

/// Returns what `slot`, a child of a project, shows.
///
/// Without it, the control of a slot could not be found by the name that the configuration knows.
pub fn slot_content(slot: &SlotControl) -> SlotContent {
    match known_slot(slot) {
        KnownSlotControl::Project(project) => project.content.id.into(),
        KnownSlotControl::Launcher(launcher) => launcher.content.id().into(),
    }
}

/// The control of a slot with its type known, borrowed as a `P` or an `L`.
///
/// Without it, every function that treats projects and launchers differently would have to ask for
/// both types and handle a control that is neither.
#[derive(Debug)]
enum KnownSlotControl<P, L> {
    Project(P),
    Launcher(L),
}

/// Finds out whether `slot` is a project or a launcher.
///
/// Panics when it is another kind of control.
fn known_slot(slot: &SlotControl) -> KnownSlotControl<&ProjectControl, &LauncherControl> {
    if let Some(project) = slot.get() {
        KnownSlotControl::Project(project)
    } else if let Some(launcher) = slot.get() {
        KnownSlotControl::Launcher(launcher)
    } else {
        panic!("A slot holds neither a project nor a launcher (ADR 0055): {slot:?}")
    }
}

/// Finds out whether `slot` is a project or a launcher, for changing it.
///
/// Panics when it is another kind of control.
fn known_slot_mut(
    slot: &mut SlotControl,
) -> KnownSlotControl<&mut ProjectControl, &mut LauncherControl> {
    const SAME_TYPE: &str = "the type was found out just before";
    match known_slot(slot) {
        KnownSlotControl::Project(_) => KnownSlotControl::Project(slot.get_mut().expect(SAME_TYPE)),
        KnownSlotControl::Launcher(_) => {
            KnownSlotControl::Launcher(slot.get_mut().expect(SAME_TYPE))
        }
    }
}

impl ControlBehavior<DesktopDomain> for ProjectParts {
    type ChildLayouter = Matrix;

    /// Enters the project or removes its slot (ADR 0018).
    fn handle_key_input(
        _project: &ProjectControl,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand> {
        KeyOutcome::Consumed(match key.facts.shortcut {
            Some(Shortcut::Enter | Shortcut::CommandEnter) => DesktopCommand::Zoom(Zoom::Enter),
            Some(Shortcut::RemoveSlot) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::Remove)
            }
            _ => return KeyOutcome::Pass,
        })
    }

    /// Selects all slots of the project (ADR 0030).
    fn handle_key_input_for_inner_control(
        project: &ProjectControl,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand> {
        match key.facts.shortcut {
            Some(Shortcut::SelectAll) => {
                KeyOutcome::Consumed(DesktopCommand::SelectAll(project.content.id))
            }
            _ => KeyOutcome::Pass,
        }
    }

    /// Computes the camera that shows the project, or the row of the focused child.
    fn camera(
        project: &ProjectControl,
        focused_child: Option<ChildIndex>,
        context: &CameraContext<DesktopDomain>,
    ) -> Option<PixelCamera> {
        let bounds = match (context.zoom_level, focused_child) {
            (ZoomLevel::Focus | ZoomLevel::Slot, None) | (ZoomLevel::Project, Some(_)) => {
                project_bounds(project)
            }
            (ZoomLevel::Row, Some(child)) => row_bounds(project, child),
            _ => return None,
        };
        bounds.camera(context.window_size)
    }
}

/// Computes the bounds of the project with everything in it. Instances on an expanded visor reach
/// beyond it.
fn project_bounds(project: &ProjectControl) -> OverviewBounds {
    project
        .children
        .iter()
        .map(|slot| match known_slot(slot) {
            KnownSlotControl::Project(nested) => project_bounds(nested),
            KnownSlotControl::Launcher(launcher) => launcher_bounds(launcher),
        })
        .fold(bounds_of(project), OverviewBounds::joined)
}

fn launcher_bounds(launcher: &LauncherControl) -> OverviewBounds {
    launcher
        .instances()
        .map(bounds_of)
        .fold(bounds_of(launcher), OverviewBounds::joined)
}

/// Computes the bounds of all slots in the row of `child`.
fn row_bounds(project: &ProjectControl, child: ChildIndex) -> OverviewBounds {
    let children = &project.children;
    let row = children.child_input(child).position.row;
    children
        .iter()
        .enumerate()
        .filter(|(index, _)| children.child_input((*index).into()).position.row == row)
        .map(|(_, slot)| bounds_of(slot))
        .reduce(OverviewBounds::joined)
        .expect("the row of a child holds that child")
}

/// Computes the bounds of a control itself, once its animations have ended.
fn bounds_of(part: &(impl ControlPart + ?Sized)) -> OverviewBounds {
    let target = part.layout_item().target_box();
    OverviewBounds::of(
        &target
            .expect("the camera frames only what has been laid out")
            .bounds,
    )
}
