//! What lies where on the desktop: which project a launcher is in, which launcher an instance
//! belongs to, and what the desktop consists of below any of them.

use std::collections::HashMap;
use std::iter;

use log::error;

use massive_applications::InstanceId;
use massive_controls::PathResolver;

use crate::controls::{DesktopControl, InstanceOperations, LauncherOperations, slot_content};
use crate::desktop_system::DesktopTarget;
use crate::instance_store::InstanceStore;
use crate::policy::when::{self, InstanceSuccessor};
use crate::projects::{LaunchProfileId, ProjectId, ProjectSlot, RuntimeConfiguration, SlotContent};

/// Answers what lies above and below a target.
///
/// It stores nothing of its own. Every answer comes from the configuration, which places the
/// projects and the launchers, and from the running instances.
#[derive(Debug, Clone, Copy)]
pub struct DesktopTopology<'a> {
    pub configuration: &'a RuntimeConfiguration,
    pub instances: &'a InstanceStore,
}

impl<'a> DesktopTopology<'a> {
    pub fn new(configuration: &'a RuntimeConfiguration, instances: &'a InstanceStore) -> Self {
        Self {
            configuration,
            instances,
        }
    }

    /// Returns whether `target` is on the desktop.
    pub fn exists(self, target: DesktopTarget) -> bool {
        match target {
            DesktopTarget::Desktop => true,
            DesktopTarget::Project(project) => self.configuration.project(project).is_some(),
            DesktopTarget::Launcher(launcher) => {
                self.configuration.slot_of_content(launcher).is_some()
            }
            DesktopTarget::Instance(instance) => self.instances.get(instance).is_some(),
            DesktopTarget::View(instance, view) => self
                .instances
                .get(instance)
                .is_some_and(|state| state.view == Some(view)),
        }
    }

    /// Returns the target directly above `target`. `None` for the desktop, and for a target that is
    /// not on it.
    pub fn parent(self, target: DesktopTarget) -> Option<DesktopTarget> {
        let hosting_project = |content: SlotContent| {
            let slot = self.configuration.slot_of_content(content)?;
            Some(DesktopTarget::Project(slot.project))
        };
        match target {
            DesktopTarget::Desktop => None,
            DesktopTarget::Project(ProjectId::ROOT) => Some(DesktopTarget::Desktop),
            DesktopTarget::Project(project) => hosting_project(project.into()),
            DesktopTarget::Launcher(launcher) => hosting_project(launcher.into()),
            DesktopTarget::Instance(instance) => {
                let state = self.instances.get(instance)?;
                Some(DesktopTarget::Launcher(state.launcher()))
            }
            DesktopTarget::View(instance, _) => self
                .exists(target)
                .then_some(DesktopTarget::Instance(instance)),
        }
    }

    /// Returns `target` and everything above it, up to the desktop.
    pub fn parent_chain(self, target: DesktopTarget) -> impl Iterator<Item = DesktopTarget> + 'a {
        iter::successors(Some(target), move |&target| self.parent(target))
    }

    pub fn is_at_or_below(self, target: DesktopTarget, ancestor: DesktopTarget) -> bool {
        self.parent_chain(target).any(|above| above == ancestor)
    }

    /// Returns the nearest enclosing project, including a project target itself.
    ///
    /// `Desktop` resolves to the root; other targets must belong to a live project.
    pub fn project_of_target(self, target: DesktopTarget) -> ProjectId {
        if target == DesktopTarget::Desktop {
            error!("project_of_target reached the Desktop root; resolving to the root project");
            return ProjectId::ROOT;
        }
        self.parent_chain(target)
            .find_map(|above| match above {
                DesktopTarget::Project(project) => Some(project),
                DesktopTarget::Desktop
                | DesktopTarget::Launcher(_)
                | DesktopTarget::Instance(_)
                | DesktopTarget::View(..) => None,
            })
            .unwrap_or_else(|| panic!("target {target:?} must belong to a project"))
    }

    /// Returns the launcher `target` is or belongs to. `None` for the desktop and for projects.
    pub fn launcher_of_target(self, target: DesktopTarget) -> Option<LaunchProfileId> {
        match target {
            DesktopTarget::Desktop | DesktopTarget::Project(_) => None,
            DesktopTarget::Launcher(launcher) => Some(launcher),
            DesktopTarget::Instance(instance) | DesktopTarget::View(instance, _) => {
                Some(self.instances.get(instance)?.launcher())
            }
        }
    }

    /// Returns the slot content a target belongs to: its nearest launcher or nested project. `None`
    /// for the desktop and the root project, which no slot hosts.
    pub fn slot_content_of_target(self, target: DesktopTarget) -> Option<SlotContent> {
        match target {
            DesktopTarget::Desktop | DesktopTarget::Project(ProjectId::ROOT) => None,
            DesktopTarget::Project(project) => Some(project.into()),
            DesktopTarget::Launcher(_) | DesktopTarget::Instance(_) | DesktopTarget::View(..) => {
                self.launcher_of_target(target).map(Into::into)
            }
        }
    }

    /// Returns the slot `target` belongs to, together with its content. An instance belongs to its
    /// launcher's slot. `None` for the desktop and the root project, which no slot hosts.
    pub fn slot_of_target(self, target: DesktopTarget) -> Option<(SlotContent, ProjectSlot)> {
        let content = self.slot_content_of_target(target)?;
        let slot = self
            .configuration
            .slot_of_content(content)
            .expect("slot content sits in a slot");
        Some((content, slot))
    }

    /// Returns whether an instance runs anywhere below `content`, at any depth. Removing slot
    /// content would quit those instances, so the planner refuses the removal while any run.
    pub fn has_instances_below(self, content: SlotContent) -> bool {
        match content {
            SlotContent::Launcher(launcher) => !self.instances.of_launcher(launcher).is_empty(),
            SlotContent::Project(project) => self
                .configuration
                .ordered_slots_of(project)
                .any(|(_, content)| self.has_instances_below(content)),
        }
    }

    /// Resolves an instance to its view when it shows one, so keyboard focus reaches the view;
    /// otherwise, the instance itself.
    pub fn instance_focus_target(self, instance: InstanceId) -> DesktopTarget {
        match self.instances[instance].view {
            Some(view) => DesktopTarget::View(instance, view),
            None => DesktopTarget::Instance(instance),
        }
    }

    /// Returns the target that takes over the keyboard focus when `instance` stops, as the desktop
    /// policy chooses it. `None` when `focused` is neither the instance nor its view.
    pub fn replacement_focus_for_stopping_instance(
        self,
        focused: DesktopTarget,
        instance: InstanceId,
    ) -> Option<DesktopTarget> {
        if focused.instance() != Some(instance) {
            return None;
        }

        let launcher = self.instances[instance].launcher();
        let siblings = self.instances.of_launcher(launcher);
        let index = siblings
            .iter()
            .position(|sibling| *sibling == instance)
            .expect("a running instance is on its launcher's visor");
        let sibling_target = |index: usize| {
            let sibling = siblings.get(index)?;
            Some(self.instance_focus_target(*sibling))
        };

        when::stopping_focused_instance()
            .into_iter()
            .find_map(|successor| match successor {
                InstanceSuccessor::Previous => index.checked_sub(1).and_then(sibling_target),
                InstanceSuccessor::Next => sibling_target(index + 1),
                InstanceSuccessor::Launcher => Some(DesktopTarget::Launcher(launcher)),
            })
    }

    /// Panics when `control` does not show exactly what is on the desktop, each in its place.
    ///
    /// Only the visor of the launcher that runs the `focused` instance is expanded. Call it after
    /// the layout run, which has measured every slot.
    pub fn assert_matches_controls(self, control: &DesktopControl, focused: Option<InstanceId>) {
        let expanded = focused.map(|instance| self.instances[instance].launcher());
        self.assert_project_matches_control(ProjectId::ROOT, control, expanded);
    }

    fn assert_project_matches_control(
        self,
        project: ProjectId,
        control: &DesktopControl,
        expanded: Option<LaunchProfileId>,
    ) {
        let configured: HashMap<_, _> = self
            .configuration
            .ordered_slots_of(project)
            .map(|(position, content)| (content, position))
            .collect();
        let slots = &control
            .project(project, self.configuration)
            .unwrap_or_else(|| panic!("{project:?} has no control"))
            .children;
        assert_eq!(
            slots.len(),
            configured.len(),
            "{project:?} shows a wrong number of slots"
        );
        let shown: HashMap<_, _> = slots
            .iter()
            .enumerate()
            .map(|(index, slot)| (slot_content(slot), slots.child_input(index.into()).position))
            .collect();
        assert_eq!(shown, configured, "{project:?} shows the wrong slots");
        for &content in configured.keys() {
            match content {
                SlotContent::Project(nested) => {
                    self.assert_project_matches_control(nested, control, expanded);
                }
                SlotContent::Launcher(launcher) => {
                    self.assert_launcher_matches_control(launcher, control, expanded);
                }
            }
        }
    }

    fn assert_launcher_matches_control(
        self,
        launcher: LaunchProfileId,
        control: &DesktopControl,
        expanded: Option<LaunchProfileId>,
    ) {
        let control = control
            .launcher(launcher, self.configuration)
            .unwrap_or_else(|| panic!("{launcher:?} has no control"));
        let shown: Vec<_> = control
            .instances()
            .map(|instance| instance.content.id())
            .collect();
        let running = self.instances.of_launcher(launcher);
        assert_eq!(shown, running, "{launcher:?} shows the wrong instances");
        assert_eq!(
            control.children.control_input().is_expanded,
            expanded == Some(launcher),
            "{launcher:?} does not follow the focus"
        );
        for &instance in running {
            let shown = control
                .instance(instance)
                .and_then(|control| control.view().content.application_view_id());
            let created = self.instances[instance].view;
            assert_eq!(shown, created, "{instance:?} shows the wrong view");
        }
    }
}

impl PathResolver<DesktopTarget> for DesktopTopology<'_> {
    fn parent(&self, target: &DesktopTarget) -> Option<DesktopTarget> {
        DesktopTopology::parent(*self, *target)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use uuid::Uuid;

    use massive_applications::{InstanceParameters, ViewId};

    use super::*;
    use crate::instance_store::{InstanceKind, InstanceState};
    use crate::projects::persistence::parse_configuration;

    /// The focus moves to the neighbor's view, wherever inside the stopping instance it was.
    #[test]
    fn a_stopping_instance_hands_the_focus_to_its_neighbors_view() {
        let mut desktop = OneLauncher::new();
        let first = desktop.start_instance(0);
        let second = desktop.start_instance(1);
        let first_view = desktop.show_view(first);
        let second_view = desktop.show_view(second);

        for focused in [
            DesktopTarget::Instance(first),
            DesktopTarget::View(first, first_view),
        ] {
            assert_eq!(
                desktop
                    .topology()
                    .replacement_focus_for_stopping_instance(focused, first),
                Some(DesktopTarget::View(second, second_view))
            );
        }
        assert_eq!(
            desktop
                .topology()
                .replacement_focus_for_stopping_instance(second.into(), first),
            None
        );
    }

    #[test]
    fn the_last_stopping_instance_hands_the_focus_to_its_launcher() {
        let mut desktop = OneLauncher::new();
        let instance = desktop.start_instance(0);

        assert_eq!(
            desktop
                .topology()
                .replacement_focus_for_stopping_instance(instance.into(), instance),
            Some(DesktopTarget::Launcher(desktop.launcher))
        );
    }

    /// The documented exception: `Desktop` goes *down* to its single child, the root project,
    /// instead of up like every other target.
    #[test]
    fn project_of_target_resolves_the_desktop_root_to_the_root_project() {
        assert_eq!(
            OneLauncher::new()
                .topology()
                .project_of_target(DesktopTarget::Desktop),
            ProjectId::ROOT
        );
    }

    struct OneLauncher {
        configuration: RuntimeConfiguration,
        launcher: LaunchProfileId,
        instances: InstanceStore,
    }

    impl OneLauncher {
        fn new() -> Self {
            let configuration =
                parse_configuration(Path::new("test.kdl"), r#"launcher only at="0,0""#).unwrap();
            let launcher = configuration.boot_launcher().unwrap();
            Self {
                configuration,
                launcher,
                instances: InstanceStore::default(),
            }
        }

        fn topology(&self) -> DesktopTopology<'_> {
            DesktopTopology::new(&self.configuration, &self.instances)
        }

        fn start_instance(&mut self, position: usize) -> InstanceId {
            let instance = Uuid::new_v4().into();
            let state = InstanceState::new(
                self.launcher,
                InstanceParameters::default(),
                InstanceKind::Primary,
            );
            self.instances.insert(instance, position, state);
            instance
        }

        fn show_view(&mut self, instance: InstanceId) -> ViewId {
            let view = ViewId::new();
            self.instances.get_mut(instance).unwrap().view = Some(view);
            view
        }
    }
}
