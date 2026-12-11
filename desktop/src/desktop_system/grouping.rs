//! Grouping wraps slots into a new project (Cmd+G, ADR 0026). The new project takes the slots'
//! place, so they stay where they were on the desktop, one nesting level deeper. Cmd+G keeps the
//! focus and selects the grouped slots around it, unless it groups a lone project.
//!
//! Ungrouping is the inverse (Cmd+Shift+G). It moves a project's slots into the project's parent,
//! starting at the project's own slot, removes the project, and selects the ungrouped slots.

use euclid::{point2, vec2};

use super::change::{Changes, ConfigurationChange, DesktopChange, TopologyChange, set_focus};
use super::configuration_planning::plan_add_project_topology;
use super::reparenting;
use super::selection::Selection;
use super::{DesktopTarget, FocusableTarget, KeyboardFocusReason, ProjectPart};
use crate::policy::when::UngroupingFocus;
use crate::projects::{
    NamedProject, ProjectId, ProjectSlot, ProjectSlots, RuntimeConfiguration, SlotContent,
    SlotMove, SlotPosition, matrix_bounding_box, slots_after_grouping,
};

/// What grouping does with the keyboard focus and the selection, as
/// [`grouping_focus`](crate::policy::when::grouping_focus) decides it.
///
/// The plan needs its own type because selecting the grouped slots needs the focused slot's
/// position, which the rule does not know. The planner adds that position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusAfterGrouping {
    /// The focus stays, and a selection in the grouped slots' matrix collapses (ADR 0025).
    Keep,
    /// The focus stays on the content at this slot of the parent, one of the grouped slots. The
    /// grouped slots are then selected around it, so Cmd+Shift+G gives them back at once.
    SelectAround(SlotPosition),
    /// The new project takes the focus.
    FocusNewProject,
}

/// Plans grouping the `selected_slots` into `into_project`, and moving the focus or selecting the
/// grouped slots as `focus` asks.
///
/// The changes run in this order, because each one needs what the one before it creates. The
/// `Group` change creates the project and its presenter. The topology change adds the project's
/// nodes under the parent's matrix. The re-parents then move each slot's node and presenter under
/// the new project's matrix, which keeps its running instances and the keyboard focus, and lets it
/// animate into place. The focus and the selection come last. The selection then survives the
/// `Group` change, which collapses the selection in the parent's matrix.
pub fn plan(
    selected_slots: ProjectSlots,
    into_project: NamedProject,
    focus: FocusAfterGrouping,
    configuration: &RuntimeConfiguration,
) -> Changes {
    let parent = selected_slots.project;
    let project = into_project.id;
    let moves = slots_after_grouping(&selected_slots.positions).moves;
    let mut changes = Changes::Empty;
    changes <<= ConfigurationChange::Group {
        slots: selected_slots,
        into_project,
    };
    changes += plan_add_project_topology(project, DesktopTarget::matrix(parent));
    for &SlotMove { from, .. } in &moves {
        changes += reparenting::plan(ProjectSlot::new(parent, from), project, configuration);
    }
    match focus {
        FocusAfterGrouping::Keep => {}
        FocusAfterGrouping::SelectAround(focused) => {
            changes <<= DesktopChange::SetSelection(grouped_selection(focused, &moves));
        }
        FocusAfterGrouping::FocusNewProject => {
            changes += set_focus(
                Some(FocusableTarget::Project(project)),
                KeyboardFocusReason::AddSlotContent,
            );
        }
    }
    changes
}

/// The selection that covers all grouped slots in the new project's matrix, around the slot that
/// the parent's `focused` slot moves to. The grouped slots keep their arrangement, so their
/// bounding box spans the whole new matrix.
fn grouped_selection(focused: SlotPosition, moves: &[SlotMove]) -> Selection {
    let focused_move = moves
        .iter()
        .find(|slot_move| slot_move.from == focused)
        .expect("the focus sits in a grouped slot");
    let grouped = matrix_bounding_box(moves.iter().map(|slot_move| slot_move.to.into()));
    Selection::from_rect(focused_move.to, grouped)
}

/// Plans ungrouping the non-empty `project`, and selecting its ungrouped slots when the focus moves
/// to them.
///
/// The changes run in this order, because each one needs the state the one before it leaves:
///
/// 1. When the focus moves, it moves to a slot at a corner of the ungrouped slots (see
///    [`ungrouped_selection`]). The project's removal would otherwise move the focus to the parent
///    project.
/// 2. Slots of the parent that are in the way are pushed aside.
/// 3. Each of the project's slots is re-parented under the parent's matrix. This happens while the
///    project is still placed, so the slots animate from where they are.
/// 4. The project's topology node is removed. Its slots are no longer below it.
/// 5. The `Ungroup` change moves the slots into the parent's configuration and removes the
///    project there.
/// 6. When the focus moved, the selection reaches from the focused slot to the opposite corner. It
///    comes last, so that it survives the focus and configuration changes before it.
pub fn plan_ungroup(
    project: ProjectId,
    focus: UngroupingFocus,
    configuration: &RuntimeConfiguration,
) -> Changes {
    let project_slot = configuration
        .slot_of_content(project)
        .expect("an ungrouped project sits in a slot");
    let ProjectSlot {
        project: parent,
        position: slot,
    } = project_slot;
    let moves = configuration.slots_after_ungrouping(project, slot);
    let destinations: Vec<_> = moves.iter().map(|slot_move| slot_move.to).collect();

    let mut changes = Changes::Empty;
    let selection = match focus {
        UngroupingFocus::MoveToUngroupedSlots => {
            let (focused, selection) =
                ungrouped_focus(project, slot, &moves, &destinations, configuration);
            changes += set_focus(
                Some(focused.focusable_target()),
                KeyboardFocusReason::Ungroup,
            );
            selection
        }
        UngroupingFocus::Keep => None,
    };
    for push in configuration.ungroup_pushes(parent, slot, &destinations) {
        changes <<= ConfigurationChange::MoveSlot {
            source: ProjectSlot::new(parent, push.from),
            dest: ProjectSlot::new(parent, push.to),
        };
    }
    for SlotMove { from, .. } in moves {
        changes += reparenting::plan(ProjectSlot::new(project, from), parent, configuration);
    }
    changes <<= TopologyChange::Remove(DesktopTarget::Project(project, ProjectPart::Project));
    changes <<= ConfigurationChange::Ungroup { slot: project_slot };
    if let Some(ungrouped) = selection {
        changes <<= DesktopChange::SetSelection(ungrouped);
    }
    changes
}

/// The ungrouped slot content that takes the focus, and the selection that covers the ungrouped
/// slots from there. `project` sits at `slot`, and `moves` moves each of its slots to one of the
/// `destinations` in the parent.
fn ungrouped_focus(
    project: ProjectId,
    slot: SlotPosition,
    moves: &[SlotMove],
    destinations: &[SlotPosition],
    configuration: &RuntimeConfiguration,
) -> (SlotContent, Option<Selection>) {
    let selection = ungrouped_selection(destinations);
    // Without an assigned corner, the slot that moves to the project's own slot takes the focus, or
    // else the first slot.
    let focused_destination = selection.map(|(corner, _)| corner).unwrap_or_else(|| {
        destinations
            .iter()
            .copied()
            .find(|destination| *destination == slot)
            .or(destinations.first().copied())
            .expect("only a project with slots is ungrouped")
    });
    let focused_move = moves
        .iter()
        .find(|slot_move| slot_move.to == focused_destination)
        .expect("a slot moves to the focused destination");
    let focused = configuration
        .content_at((project, focused_move.from))
        .expect("a moved slot has content");
    (focused, selection.map(|(_, ungrouped)| ungrouped))
}

/// The selection that covers all ungrouped slots at `destinations` (ADR 0026): the destination at
/// a corner of their bounding box, which takes the focus, and the selection that reaches the
/// opposite corner. The corners are tried from the top-left, then the top-right, the bottom-left,
/// and the bottom-right. `None` when every corner is unassigned.
fn ungrouped_selection(destinations: &[SlotPosition]) -> Option<(SlotPosition, Selection)> {
    let bounds = matrix_bounding_box(destinations.iter().map(|&destination| destination.into()));
    let (first, last) = (bounds.min, bounds.max - vec2(1, 1));
    let top_right = point2(last.x, first.y);
    let bottom_left = point2(first.x, last.y);
    [
        (first, last),
        (top_right, bottom_left),
        (bottom_left, top_right),
        (last, first),
    ]
    .into_iter()
    .find(|(corner, _)| destinations.contains(&(*corner).into()))
    .map(|(corner, opposite)| {
        let offset = opposite.to_i32() - corner.to_i32();
        (corner.into(), Selection::from_diagonal(offset))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(column: u32, row: u32) -> SlotPosition {
        SlotPosition::new(column, row)
    }

    /// The focus takes the first assigned corner in reading order, and the selection reaches the
    /// opposite corner. Without an assigned corner, nothing is selected.
    #[test]
    fn the_ungrouped_selection_starts_at_the_first_assigned_corner() {
        assert_eq!(
            ungrouped_selection(&[at(1, 1), at(2, 2)]),
            Some((at(1, 1), Selection::from_diagonal(vec2(1, 1))))
        );
        assert_eq!(
            ungrouped_selection(&[at(2, 1), at(1, 2)]),
            Some((at(2, 1), Selection::from_diagonal(vec2(-1, 1))))
        );
        assert_eq!(
            ungrouped_selection(&[at(1, 0), at(0, 1), at(2, 1), at(1, 2)]),
            None
        );
        assert_eq!(
            ungrouped_selection(&[at(3, 0)]),
            Some((at(3, 0), Selection::default()))
        );
    }
}
