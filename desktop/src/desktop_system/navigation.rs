use std::collections::HashMap;

use anyhow::Result;
use log::error;

use super::change::{Changes, DesktopChange, set_focus};
use super::topology::DesktopTopology;
use super::{DesktopSystem, Direction, FocusableTarget, KeyboardFocusReason};
use crate::projects::{
    LaunchProfileId, ProjectId, ProjectSlot, RuntimeConfiguration, SlotContent, SlotPosition,
};

mod focus_targets;
mod matrix_navigation;
mod zoom_geometry;
mod zoom_navigation;

pub use focus_targets::FocusTargets;
pub use matrix_navigation::MatrixNavigation;
use matrix_navigation::NavigationStep;
pub use zoom_geometry::ZoomGeometry;
use zoom_navigation::ZoomNavigation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HorizontalDirection {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerticalDirection {
    Up,
    Down,
}

/// What navigation remembers from one step to the next.
#[derive(Debug, Default)]
pub struct NavigationState {
    column_affinity: Option<u32>,
    /// The slot where entering a project continues, which is the one of its slots that had the
    /// focus last. A project whose slots never had the focus has no entry.
    focus_slots: HashMap<ProjectId, SlotPosition>,
}

impl NavigationState {
    /// Computes the column affinity a navigation step would produce, without mutating.
    ///
    /// Horizontal moves clear the affinity; the first vertical move latches the origin
    /// column; subsequent vertical moves keep the latched column. The returned value is
    /// also the preferred column to feed into matrix navigation.
    fn plan_column_affinity(
        &self,
        direction: Direction,
        origin: Option<SlotPosition>,
    ) -> Option<u32> {
        if horizontal(direction).is_some() {
            return None;
        }

        if vertical(direction).is_some() && self.column_affinity.is_none() {
            return origin.map(|origin| origin.column);
        }

        self.column_affinity
    }

    pub fn commit_column_affinity(&mut self, column_affinity: Option<u32>) {
        self.column_affinity = column_affinity;
    }

    /// Returns the slot where entering `project` continues, or `None` when none of its slots had
    /// the focus. The slot may be unassigned since.
    pub fn focus_slot(&self, project: ProjectId) -> Option<SlotPosition> {
        self.focus_slots.get(&project).copied()
    }

    /// Makes `slot` the one where entering its project continues.
    pub fn remember_focus_slot(&mut self, slot: ProjectSlot) {
        self.focus_slots.insert(slot.project, slot.position);
    }

    /// Forgets the focus slot of a removed `project`.
    pub fn forget_focus_slot(&mut self, project: ProjectId) {
        self.focus_slots.remove(&project);
    }
}

#[derive(Debug, Clone)]
pub struct NavigationPlan {
    candidate: FocusableTarget,
    column_affinity: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
enum NavigationOrigin {
    MatrixSlot(ProjectSlot),
    Child {
        launcher: LaunchProfileId,
        index: usize,
    },
}

impl DesktopSystem {
    /// Plans a navigation command into changes without mutating state.
    ///
    /// Navigation depends only on the keyboard-focused target, never on the zoom level; it
    /// commits focus and column affinity, and the camera frames the new focus at the same zoom
    /// level (ADR 0018).
    pub(super) fn plan_navigate(&self, direction: Direction) -> Result<Changes> {
        // If nothing is focused (i.e. the whole window does not have the focused), we probably
        // don't want to do anything and this is perhaps even an error.
        let Some(focused) = self.keyboard_focus.focused() else {
            error!("Navigation request without active focus");
            return Ok(Changes::Empty);
        };

        let Some(plan) = plan_navigation_candidate(
            self.aggregates.topology(),
            &self.navigation_state,
            focused,
            direction,
        ) else {
            return Ok(Changes::Empty);
        };

        // Architecture: Totally confusing that set_focus may also change the navigation affinity.
        let mut changes = set_focus(Some(plan.candidate), KeyboardFocusReason::Navigate);
        changes <<= DesktopChange::SetNavigationAffinity(plan.column_affinity);
        Ok(changes)
    }

    pub(super) fn zoom_navigation(&self) -> ZoomNavigation<'_> {
        ZoomNavigation::new(
            self.zoom_geometry(),
            self.focus_targets(),
            self.keyboard_focus.focused(),
            self.zoom_level,
        )
    }

    pub(super) fn zoom_geometry(&self) -> ZoomGeometry<'_> {
        ZoomGeometry::new(
            &self.aggregates.hierarchy,
            self.aggregates.topology(),
            &self.layout_state,
            self.window_state.inner_size,
        )
    }

    pub(super) fn focus_targets(&self) -> FocusTargets<'_> {
        FocusTargets::new(self.aggregates.topology(), &self.navigation_state)
    }
}

/// Plans a navigation step without mutating navigation state.
///
/// Resolves the candidate target and the column affinity the step would commit.
/// Call `apply_navigation_plan` to commit the affinity once the move is taken.
fn plan_navigation_candidate(
    topology: DesktopTopology<'_>,
    navigation_state: &NavigationState,
    from: FocusableTarget,
    direction: Direction,
) -> Option<NavigationPlan> {
    let configuration = topology.configuration;
    let origin = resolve_navigation_origin(topology, from)?;
    let origin_position = navigation_origin_position(configuration, origin);
    let column_affinity = navigation_state.plan_column_affinity(direction, origin_position);
    let matrix_navigation = MatrixNavigation::new(topology);
    let step = navigate_from_origin(matrix_navigation, origin, direction, column_affinity)?;
    // An escape into an ancestor matrix re-latches the vertical affinity from the column of the
    // slot hosting the origin there; the nested matrix's column means nothing in it.
    let column_affinity = match step.escaped_from {
        Some(position) if vertical(direction).is_some() => Some(position.column),
        _ => column_affinity,
    };
    let target = match step.target {
        FocusableTarget::Project(project) => {
            remembered_project_target(navigation_state, configuration, project)
        }
        target => target,
    };
    let candidate = resolve_navigation_focus_target(topology, target, direction);
    Some(NavigationPlan {
        candidate,
        column_affinity,
    })
}

/// The target a navigation landing on `project` focuses: the leaf its focus slots lead to, so
/// moving back to where focus came from restores it. A project without a remembered focus slot
/// is focused as a slot, and so is a nested project the descent reaches without one.
fn remembered_project_target(
    navigation_state: &NavigationState,
    configuration: &RuntimeConfiguration,
    project: ProjectId,
) -> FocusableTarget {
    let remembered = navigation_state
        .focus_slot(project)
        .and_then(|slot| configuration.content_at((project, slot)));

    match remembered {
        Some(SlotContent::Project(nested)) => {
            remembered_project_target(navigation_state, configuration, nested)
        }
        Some(content) => content.focusable_target(),
        None => FocusableTarget::Project(project),
    }
}

fn resolve_navigation_origin(
    topology: DesktopTopology<'_>,
    from: FocusableTarget,
) -> Option<NavigationOrigin> {
    match from {
        FocusableTarget::Launcher(launcher_id) => topology
            .configuration
            .slot_of_content(launcher_id)
            .map(NavigationOrigin::MatrixSlot),
        FocusableTarget::Project(project) => topology
            .configuration
            .slot_of_content(project)
            .map(NavigationOrigin::MatrixSlot),
        FocusableTarget::Instance(instance_id) => {
            let launcher = topology.instances[instance_id].launcher();
            let index = topology
                .instances
                .of_launcher(launcher)
                .iter()
                .position(|instance| *instance == instance_id)?;
            Some(NavigationOrigin::Child { launcher, index })
        }
        FocusableTarget::View(instance, _) => {
            resolve_navigation_origin(topology, FocusableTarget::Instance(instance))
        }
        FocusableTarget::Desktop => None,
    }
}

fn navigation_origin_position(
    configuration: &RuntimeConfiguration,
    origin: NavigationOrigin,
) -> Option<SlotPosition> {
    match origin {
        NavigationOrigin::MatrixSlot(slot) => Some(slot.position),
        NavigationOrigin::Child { launcher, .. } => configuration
            .slot_of_content(launcher)
            .map(|launcher_slot| launcher_slot.position),
    }
}

fn navigate_from_origin(
    matrix_navigation: MatrixNavigation<'_>,
    origin: NavigationOrigin,
    direction: Direction,
    preferred_column: Option<u32>,
) -> Option<NavigationStep> {
    match origin {
        NavigationOrigin::MatrixSlot(slot) => {
            matrix_navigation.navigate_from_matrix_slot(slot, direction, preferred_column)
        }
        NavigationOrigin::Child { launcher, index } => {
            matrix_navigation.navigate_from_child(launcher, index, direction, preferred_column)
        }
    }
}

/// Normalizes a raw navigation result into a concrete, focusable target.
///
/// Matrix navigation may return a `Launcher` shell. This step converts launcher targets into
/// concrete child instances when appropriate, and an instance resolves to its view when it has one.
/// A project target stays the project (ADR 0018). This is the directional variant of
/// [`FocusTargets::slot_focus_target`]: a launcher whose visor has no center instance picks its
/// edge instance by direction.
fn resolve_navigation_focus_target(
    topology: DesktopTopology<'_>,
    target: FocusableTarget,
    direction: Direction,
) -> FocusableTarget {
    match target {
        FocusableTarget::Launcher(launcher_id) => {
            concrete_navigation_target(topology, launcher_id, direction)
        }
        FocusableTarget::Instance(instance) => topology.instance_focus_target(instance),
        target => target,
    }
}

/// Chooses a concrete focus target for a launcher.
///
/// If the launcher has instances, returns the preferred instance's focus target for the
/// direction: the visor's center instance when it has one, otherwise the edge instance the
/// direction enters from.
/// Otherwise, it falls back to the launcher itself.
fn concrete_navigation_target(
    topology: DesktopTopology<'_>,
    launcher_id: LaunchProfileId,
    direction: Direction,
) -> FocusableTarget {
    let instances = topology.instances.of_launcher(launcher_id);
    let preferred_index = topology
        .instances
        .center_visor_instance(launcher_id)
        .and_then(|center| instances.iter().position(|instance| *instance == center));

    if let Some(target_index) =
        select_concrete_instance_index(instances.len(), direction, preferred_index)
    {
        topology.instance_focus_target(instances[target_index])
    } else {
        FocusableTarget::Launcher(launcher_id)
    }
}

fn select_concrete_instance_index(
    instance_count: usize,
    direction: Direction,
    preferred_index: Option<usize>,
) -> Option<usize> {
    if instance_count == 0 {
        return None;
    }

    if let Some(preferred_index) = preferred_index
        && preferred_index < instance_count
    {
        return Some(preferred_index);
    }

    match direction {
        Direction::Left => Some(instance_count - 1),
        Direction::Right | Direction::Up | Direction::Down => Some(0),
    }
}

fn horizontal(direction: Direction) -> Option<HorizontalDirection> {
    match direction {
        Direction::Left => Some(HorizontalDirection::Left),
        Direction::Right => Some(HorizontalDirection::Right),
        Direction::Up | Direction::Down => None,
    }
}

fn vertical(direction: Direction) -> Option<VerticalDirection> {
    match direction {
        Direction::Up => Some(VerticalDirection::Up),
        Direction::Down => Some(VerticalDirection::Down),
        Direction::Left | Direction::Right => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concrete_instance_selection_prefers_directional_edge() {
        assert_eq!(
            select_concrete_instance_index(3, Direction::Left, None),
            Some(2)
        );
        assert_eq!(
            select_concrete_instance_index(3, Direction::Right, None),
            Some(0)
        );
        assert_eq!(
            select_concrete_instance_index(3, Direction::Up, None),
            Some(0)
        );
        assert_eq!(
            select_concrete_instance_index(3, Direction::Down, None),
            Some(0)
        );
    }

    #[test]
    fn concrete_instance_selection_returns_none_for_empty_launcher() {
        assert_eq!(
            select_concrete_instance_index(0, Direction::Left, None),
            None
        );
    }

    #[test]
    fn concrete_instance_selection_prefers_the_center_instance() {
        assert_eq!(
            select_concrete_instance_index(4, Direction::Left, Some(2)),
            Some(2)
        );
    }

    #[test]
    fn concrete_instance_selection_ignores_an_invalid_center_instance() {
        assert_eq!(
            select_concrete_instance_index(2, Direction::Right, Some(7)),
            Some(0)
        );
    }

    #[test]
    fn navigation_state_clears_column_affinity_on_horizontal_navigation() {
        let mut state = NavigationState::default();

        let vertical = state.plan_column_affinity(Direction::Down, Some((3, 0).into()));
        state.commit_column_affinity(vertical);
        let horizontal = state.plan_column_affinity(Direction::Right, Some((3, 1).into()));
        state.commit_column_affinity(horizontal);
        let next_vertical = state.plan_column_affinity(Direction::Up, Some((1, 1).into()));
        state.commit_column_affinity(next_vertical);

        assert_eq!(vertical, Some(3));
        assert_eq!(horizontal, None);
        assert_eq!(next_vertical, Some(1));
    }

    #[test]
    fn navigation_state_reset_all_clears_affinity() {
        let mut state = NavigationState::default();

        let initial = state.plan_column_affinity(Direction::Down, Some((4, 0).into()));
        state.commit_column_affinity(initial);
        state.commit_column_affinity(None);
        let vertical = state.plan_column_affinity(Direction::Down, Some((2, 1).into()));
        state.commit_column_affinity(vertical);

        assert_eq!(vertical, Some(2));
    }
}
