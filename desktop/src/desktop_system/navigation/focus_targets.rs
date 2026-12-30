//! Focus landing: which target the keyboard focus lands on when a slot, launcher or project is
//! entered (ADR 0018). Shared by zoom, slot removal, and, for launchers, arrow keys.

use massive_controls::{ControlBehavior, FocusReason};

use crate::controls::{DesktopControl, LauncherParts};
use crate::desktop_system::topology::DesktopTopology;
use crate::desktop_system::{DesktopTarget, NavigationState};
use crate::projects::{LaunchProfileId, ProjectId, SlotContent};

/// Resolves the focus target a slot, launcher or project lands on.
#[derive(Debug)]
pub struct FocusTargets<'a> {
    control: &'a DesktopControl,
    topology: DesktopTopology<'a>,
    navigation_state: &'a NavigationState,
}

impl<'a> FocusTargets<'a> {
    pub fn new(
        control: &'a DesktopControl,
        topology: DesktopTopology<'a>,
        navigation_state: &'a NavigationState,
    ) -> Self {
        Self {
            control,
            topology,
            navigation_state,
        }
    }

    /// Lands focus on a slot's content without a direction: a launcher focuses its center
    /// instance, else its first instance, else itself; a project is focused as a slot (ADR 0018).
    pub fn slot_focus_target(&self, content: SlotContent) -> DesktopTarget {
        match content {
            SlotContent::Launcher(launcher) => {
                self.focus_target_for_launcher(launcher, FocusReason::Entering)
            }
            SlotContent::Project(project) => DesktopTarget::Project(project),
        }
    }

    /// The leaf a project is entered down to: its focus slots followed through nested projects,
    /// else its first launcher depth first, else the project itself.
    pub fn focus_target_for_project(&self, project: ProjectId) -> DesktopTarget {
        if let Some(content) = self.last_focused_content(project) {
            return self.focus_target_for_slot(content);
        }

        if let Some(launcher) = self.first_launcher_depth_first(project) {
            return self.focus_target_for_launcher(launcher, FocusReason::Entering);
        }

        DesktopTarget::Project(project)
    }

    /// The content a zoom into `project` lands on: its focus slot, else its first slot.
    pub fn entry_content(&self, project: ProjectId) -> Option<SlotContent> {
        self.last_focused_content(project).or_else(|| {
            self.topology
                .configuration
                .first_slot(project)
                .map(|(_, content)| content)
        })
    }

    /// Returns what the focus goes to when it goes to `launcher`: the instance that the launcher
    /// names, else the launcher itself.
    pub fn focus_target_for_launcher(
        &self,
        launcher: LaunchProfileId,
        reason: FocusReason,
    ) -> DesktopTarget {
        let control = self
            .control
            .launcher(launcher, self.topology.configuration)
            .expect("a configured launcher has a control");
        match LauncherParts::find_child_to_focus(control, reason) {
            Some(index) => self
                .topology
                .instance_focus_target(control.children.child_input(index)),
            None => DesktopTarget::Launcher(launcher),
        }
    }

    fn last_focused_content(&self, project: ProjectId) -> Option<SlotContent> {
        let slot = self.navigation_state.focus_slot(project)?;
        self.topology.configuration.content_at((project, slot))
    }

    fn focus_target_for_slot(&self, content: SlotContent) -> DesktopTarget {
        match content {
            SlotContent::Launcher(launcher) => {
                self.focus_target_for_launcher(launcher, FocusReason::Entering)
            }
            SlotContent::Project(project) => self.focus_target_for_project(project),
        }
    }

    fn first_launcher_depth_first(&self, project: ProjectId) -> Option<LaunchProfileId> {
        for (_, content) in self.topology.configuration.ordered_slots_of(project) {
            match content {
                SlotContent::Launcher(launcher) => return Some(launcher),
                SlotContent::Project(nested) => {
                    if let Some(launcher) = self.first_launcher_depth_first(nested) {
                        return Some(launcher);
                    }
                }
            }
        }
        None
    }
}
