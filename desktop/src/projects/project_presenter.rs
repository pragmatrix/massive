use std::cmp::max;

use anyhow::Result;

use massive_geometry::{Point, SizePx, Transform, TransformedRect};
use massive_layout::{ChildPlacement, LayoutAxis, MeasuredLayout, Offset};
use massive_scene::{Id, Location, Presence};

use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    AppliedPlacement, DesktopCommand, KeyContext, KeyFocus, KeyHandler, KeyInput, KeyOutcome,
    LayoutContext, McpActivation, ProjectPart, SelectionOperation, Shortcut, TargetLayout,
    expand_cross_axis_child_sizes, expand_main_axis_child_size, measure_container,
    place_container_children,
};
use crate::policy::constants::project;
use crate::projects::{ProjectId, SlotPosition};
use crate::structural_location::StructuralLocation;

use super::matrix_layout::{measure_matrix, place_matrix_children};
use super::title_bar_presenter::{TitleBarPresenter, TitleBarStyle};

#[derive(Debug)]
pub struct ProjectPresenter {
    id: ProjectId,
    /// The project's own structural location. It flies when it moves, and it moves under
    /// another matrix when the project's slot moves there.
    location: StructuralLocation,
    pub header: TitleBarPresenter,
    pub matrix: ProjectMatrixPresenter,
    pub last_focused_slot: Option<SlotPosition>,
    /// The corner a new group animates in from, in its parent matrix's coordinates. The group's
    /// first placement takes it. It is `None` from then on, and for every other project.
    entering_from: Option<Point>,
}

impl ProjectPresenter {
    pub fn new(
        id: ProjectId,
        header_text: &str,
        mcp_activation: McpActivation,
        location: StructuralLocation,
    ) -> Self {
        let mut header = TitleBarPresenter::new(
            TitleBarStyle {
                background_color: mcp_activation.project_header_background(),
                font_size: project::HEADER_FONT_SIZE,
                indent: 0.0,
            },
            location.id(),
        );
        header.set_text(header_text);
        let matrix = ProjectMatrixPresenter {
            location: location.insert_child(),
        };

        Self {
            id,
            location,
            header,
            matrix,
            last_focused_slot: None,
            entering_from: None,
        }
    }

    /// Shows a changed header text or MCP activation (ADR 0036).
    pub fn set_header(&mut self, text: &str, mcp_activation: McpActivation) {
        self.header.set_text(text);
        self.header
            .set_background_color(mcp_activation.project_header_background());
    }

    /// Moves the project under `matrix`. It flies from where it is shown.
    pub fn reparent(&mut self, matrix: Id<Location>) {
        self.location.reparent(matrix);
    }

    /// Fades the project out where it is shown, and drops it once the fade has ended. Only its
    /// header fades, and it moves along while the project still animates. The rest disappears at
    /// once.
    pub fn fade_out(self) {
        self.header.fade_out(self.location);
    }

    /// Lets a new group animate into its own slot from `origin`, the corner of its slots' bounds
    /// in the parent matrix's coordinates (ADR 0026).
    ///
    /// The group starts there at the scale of its first placement, so its header only moves. Its
    /// matrix starts in the group's frame, and the slots re-parented into it stay where they are
    /// shown (ADR 0048).
    pub fn animate_in_from(&mut self, origin: Point) {
        self.entering_from = Some(origin);
        self.header.fade_in();
    }
}

/// A project receives no text input, so Enter, with or without Cmd, enters it while it is the
/// keyboard focus (ADR 0018). Cmd+A selects all slots of the project whose matrix holds the focused
/// slot, unless an instance has the focus, whose application keeps Cmd+A (ADR 0030).
impl KeyHandler for ProjectPresenter {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome {
        let selects_all =
            context.focused_slot_project == Some(self.id) && context.focus != KeyFocus::Instance;
        let command = match Shortcut::from_input(input) {
            Some(Shortcut::SelectAll) if selects_all => DesktopCommand::SelectAll(self.id),
            _ if !context.is_focused => return KeyOutcome::Pass,
            Some(Shortcut::Enter | Shortcut::CommandEnter) => DesktopCommand::Zoom(Zoom::Enter),
            Some(Shortcut::RemoveSlot) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::Remove)
            }
            _ => return KeyOutcome::Pass,
        };
        KeyOutcome::Consumed(command.into())
    }
}

/// A project stacks its header above its matrix; the header is at least readable, the matrix holds
/// the slots (ADR 0011).
impl TargetLayout for ProjectPresenter {
    type Part = ProjectPart;

    fn measure(
        &self,
        part: ProjectPart,
        context: &LayoutContext,
        children: &[MeasuredLayout<2>],
    ) -> MeasuredLayout<2> {
        match part {
            ProjectPart::Project => {
                let size = measure_container(
                    LayoutAxis::VERTICAL,
                    (project::PADDING, project::PADDING).into(),
                    project::HEADER_SPACING,
                    children.iter().map(|child| child.size),
                );
                // A project fills its slot vertically (ADR 0023). Its width already holds the
                // columns it shares with its sibling projects, so it never stretches across
                // (ADR 0035).
                MeasuredLayout::new(size, [false, true])
            }
            // The header stretches across the project's width and elides a name that does not
            // fit. It measures no width, so a project's name never changes its size or, through the
            // shared scale, its siblings' (ADR 0034).
            ProjectPart::Header => {
                let height = max(
                    self.header.measured_size().height,
                    project::HEADER_MIN_HEIGHT,
                );
                MeasuredLayout::new(SizePx::new(0, height).into(), [true, false])
            }
            // The matrix is exactly as wide as its columns, and the project as wide as its matrix,
            // so it never stretches across (ADR 0035). The project gives it the height it gains.
            ProjectPart::Matrix => measure_matrix(self.id, context, children).into(),
        }
    }

    fn place_children(
        &self,
        part: ProjectPart,
        context: &LayoutContext,
        children: ChildPlacement<'_, Transform, 2>,
    ) {
        match part {
            ProjectPart::Project => {
                let padding = (project::PADDING, project::PADDING).into();
                let mut child_sizes: Vec<_> = expand_cross_axis_child_sizes(
                    LayoutAxis::VERTICAL,
                    padding,
                    children.parent_size,
                    children.measurements,
                )
                .collect();
                assert_eq!(
                    child_sizes.len(),
                    2,
                    "a project holds a header and a matrix"
                );
                // The matrix takes the height a stretched project gains, so it can center its
                // intervals in it.
                expand_main_axis_child_size(
                    LayoutAxis::VERTICAL,
                    children.parent_size,
                    children.parent_measured_size,
                    &mut child_sizes,
                    1,
                );
                place_container_children(
                    LayoutAxis::VERTICAL,
                    project::HEADER_SPACING as i32,
                    Offset::from(padding.leading),
                    child_sizes,
                    children.placements,
                );
            }
            ProjectPart::Header => assert!(children.placements.is_empty(), "{part:?} is a leaf"),
            ProjectPart::Matrix => place_matrix_children(
                self.id,
                context,
                children.parent_size,
                children.parent_measured_size,
                children.measurements,
                children.placements,
            ),
        }
    }

    fn set_placement(
        &mut self,
        part: ProjectPart,
        placement: TransformedRect,
        visible: bool,
        animate: bool,
    ) -> Result<AppliedPlacement> {
        match part {
            ProjectPart::Project => {
                let presence = Presence::new(placement.pivoted_at_origin(), visible);
                match self.entering_from.take() {
                    Some(origin) if animate => self
                        .location
                        .fly_in_from(group_start(origin, placement).pivoted_at_origin(), presence),
                    _ => self.location.set_presence(presence, animate),
                }
            }
            ProjectPart::Header => self.header.set_placement(placement, animate),
            ProjectPart::Matrix => self.matrix.location.set_presence(
                Presence::new(placement.pivoted_at_origin(), visible),
                animate,
            ),
        }
        Ok(AppliedPlacement::Applied)
    }
}

/// The matrix below the project's header. Its slots' presenters hang under its location.
#[derive(Debug)]
pub struct ProjectMatrixPresenter {
    location: StructuralLocation,
}

impl ProjectMatrixPresenter {
    pub fn location(&self) -> &StructuralLocation {
        &self.location
    }
}

/// The start of a new group at `origin` for its first placement `first`. It keeps the placement's
/// scale and size, so the group only moves into its slot.
fn group_start(origin: Point, first: TransformedRect) -> TransformedRect {
    let transform = first.transform;
    let at_origin = Transform::new(origin.with_z(0.0), transform.rotate, transform.scale);
    TransformedRect::new(at_origin.pivoted_at(first.rect().center()), first.size)
}

#[cfg(test)]
mod tests {
    use massive_geometry::{Quaternion, Size, Vector3};

    use super::*;

    /// A new group starts at its corner but already at its final scale. Starting at scale 1 makes
    /// its header shrink while the group moves in.
    #[test]
    fn a_new_group_starts_at_the_scale_of_its_first_placement() {
        let first = TransformedRect::new(
            Transform::new((900.0, 600.0, 0.0), Quaternion::IDENTITY, 0.8),
            Size::new(400.0, 300.0),
        );

        let start = group_start(Point::new(100.0, 50.0), first);

        let corner = start.pivoted_at_origin();
        assert_eq!(corner.translate, Vector3::new(100.0, 50.0, 0.0));
        assert_eq!(corner.scale, 0.8);
        assert_eq!(start.size, first.size);
    }
}
