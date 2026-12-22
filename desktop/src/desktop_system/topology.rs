//! What lies where on the desktop: which project a launcher is in, which launcher an instance
//! belongs to, and what the desktop consists of below any of them.

use std::iter;

use log::error;

use massive_applications::InstanceId;

use crate::desktop_system::{FocusableTarget, ProjectPart};
use crate::instance_store::InstanceStore;
use crate::policy::when::{self, InstanceSuccessor};
use crate::projects::{LaunchProfileId, ProjectId, ProjectSlot, RuntimeConfiguration, SlotContent};
use crate::{DesktopTarget, DirectionBias, OrderedHierarchy};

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

    /// Whether `target` is on the desktop.
    pub fn exists(self, target: FocusableTarget) -> bool {
        match target {
            FocusableTarget::Desktop => true,
            FocusableTarget::Project(project) => self.configuration.project(project).is_some(),
            FocusableTarget::Launcher(launcher) => {
                self.configuration.slot_of_content(launcher).is_some()
            }
            FocusableTarget::Instance(instance) => self.instances.get(instance).is_some(),
            FocusableTarget::View(instance, view) => self
                .instances
                .get(instance)
                .and_then(|state| state.view.as_ref())
                .is_some_and(|shown| shown.id() == view),
        }
    }

    /// The target directly above `target`. `None` for the desktop, and for a target that is not on
    /// it.
    pub fn parent(self, target: FocusableTarget) -> Option<FocusableTarget> {
        let hosting_project = |content: SlotContent| {
            let slot = self.configuration.slot_of_content(content)?;
            Some(FocusableTarget::Project(slot.project))
        };
        match target {
            FocusableTarget::Desktop => None,
            FocusableTarget::Project(ProjectId::ROOT) => Some(FocusableTarget::Desktop),
            FocusableTarget::Project(project) => hosting_project(project.into()),
            FocusableTarget::Launcher(launcher) => hosting_project(launcher.into()),
            FocusableTarget::Instance(instance) => {
                let state = self.instances.get(instance)?;
                Some(FocusableTarget::Launcher(state.launcher))
            }
            FocusableTarget::View(instance, _) => self
                .exists(target)
                .then_some(FocusableTarget::Instance(instance)),
        }
    }

    /// `target` and everything above it, up to the desktop.
    pub fn parent_chain(
        self,
        target: FocusableTarget,
    ) -> impl Iterator<Item = FocusableTarget> + 'a {
        iter::successors(Some(target), move |&target| self.parent(target))
    }

    pub fn is_at_or_below(self, target: FocusableTarget, ancestor: FocusableTarget) -> bool {
        self.parent_chain(target).any(|above| above == ancestor)
    }

    /// The nearest enclosing project, including a project target itself.
    /// `Desktop` resolves to the root; other targets must belong to a live project.
    pub fn project_of_target(self, target: FocusableTarget) -> ProjectId {
        if target == FocusableTarget::Desktop {
            error!("project_of_target reached the Desktop root; resolving to the root project");
            return ProjectId::ROOT;
        }
        self.parent_chain(target)
            .find_map(|above| match above {
                FocusableTarget::Project(project) => Some(project),
                FocusableTarget::Desktop
                | FocusableTarget::Launcher(_)
                | FocusableTarget::Instance(_)
                | FocusableTarget::View(..) => None,
            })
            .unwrap_or_else(|| panic!("target {target:?} must belong to a project"))
    }

    /// The launcher `target` is or belongs to. `None` for the desktop and for projects.
    pub fn launcher_of_target(self, target: FocusableTarget) -> Option<LaunchProfileId> {
        match target {
            FocusableTarget::Desktop | FocusableTarget::Project(_) => None,
            FocusableTarget::Launcher(launcher) => Some(launcher),
            FocusableTarget::Instance(instance) | FocusableTarget::View(instance, _) => {
                Some(self.instances.get(instance)?.launcher)
            }
        }
    }

    /// The slot content a target belongs to: its nearest launcher or nested project. `None` for
    /// the desktop and the root project, which no slot hosts.
    pub fn slot_content_of_target(self, target: FocusableTarget) -> Option<SlotContent> {
        match target {
            FocusableTarget::Desktop | FocusableTarget::Project(ProjectId::ROOT) => None,
            FocusableTarget::Project(project) => Some(project.into()),
            FocusableTarget::Launcher(_)
            | FocusableTarget::Instance(_)
            | FocusableTarget::View(..) => self.launcher_of_target(target).map(Into::into),
        }
    }

    /// The slot `target` belongs to, together with its content. An instance belongs to its
    /// launcher's slot. `None` for the desktop and the root project, which no slot hosts.
    pub fn slot_of_target(self, target: FocusableTarget) -> Option<(SlotContent, ProjectSlot)> {
        let content = self.slot_content_of_target(target)?;
        let slot = self
            .configuration
            .slot_of_content(content)
            .expect("slot content sits in a slot");
        Some((content, slot))
    }

    /// Whether an instance runs anywhere below `content`, at any depth. Removing slot content would
    /// quit those instances, so the planner refuses the removal while any run.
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
    pub fn instance_focus_target(self, instance: InstanceId) -> FocusableTarget {
        match &self.instances[instance].view {
            Some(view) => FocusableTarget::View(instance, view.id()),
            None => FocusableTarget::Instance(instance),
        }
    }

    /// The target that takes over the keyboard focus when `instance` stops, as the desktop policy
    /// chooses it. `None` when `focused` is neither the instance nor its view.
    pub fn replacement_focus_for_stopping_instance(
        self,
        focused: FocusableTarget,
        instance: InstanceId,
    ) -> Option<FocusableTarget> {
        if focused.instance() != Some(instance) {
            return None;
        }

        when::stopping_focused_instance()
            .into_iter()
            .find_map(|successor| match successor {
                InstanceSuccessor::Neighbor(bias) => self
                    .neighbor_of_instance(instance, bias)
                    .map(|neighbor| self.instance_focus_target(neighbor)),
                InstanceSuccessor::Launcher => {
                    Some(FocusableTarget::Launcher(self.instances[instance].launcher))
                }
            })
    }

    /// The instance next to `instance` on the visor: the one on the side of `bias`, or else the one
    /// on the other side. `None` when the instance is alone.
    fn neighbor_of_instance(self, instance: InstanceId, bias: DirectionBias) -> Option<InstanceId> {
        let siblings = self
            .instances
            .of_launcher(self.instances[instance].launcher);
        let index = siblings
            .iter()
            .position(|sibling| *sibling == instance)
            .expect("a running instance is on its launcher's visor");
        let before = index.checked_sub(1).map(|before| siblings[before]);
        let after = siblings.get(index + 1).copied();
        match bias {
            DirectionBias::Begin => before.or(after),
            DirectionBias::End => after.or(before),
        }
    }

    /// Panics when `hierarchy` has a target in another place than this topology.
    ///
    /// It accepts slot content that the hierarchy lacks, because at boot the configuration is
    /// complete while the hierarchy is still built up one slot at a time.
    pub fn assert_matches_hierarchy(self, hierarchy: &OrderedHierarchy<DesktopTarget>) {
        match hierarchy.get_nested(&DesktopTarget::Desktop) {
            [] => {}
            [root] => {
                assert_eq!(*root, ProjectId::ROOT.into());
                self.assert_project_matches_hierarchy(ProjectId::ROOT, hierarchy);
            }
            nested => panic!("the desktop holds more than the root project: {nested:?}"),
        }
    }

    fn assert_project_matches_hierarchy(
        self,
        project: ProjectId,
        hierarchy: &OrderedHierarchy<DesktopTarget>,
    ) {
        assert_eq!(
            hierarchy.get_nested(&project.into()),
            [
                DesktopTarget::header(project),
                DesktopTarget::matrix(project)
            ]
        );
        for content in hierarchy.matrix_slots(project) {
            let hosting_project = self
                .configuration
                .slot_of_content(content)
                .map(|slot| slot.project);
            assert_eq!(hosting_project, Some(project), "{content:?} is misplaced");
            match content {
                SlotContent::Project(nested) => {
                    self.assert_project_matches_hierarchy(nested, hierarchy);
                }
                SlotContent::Launcher(launcher) => {
                    self.assert_launcher_matches_hierarchy(launcher, hierarchy);
                }
            }
        }
    }

    fn assert_launcher_matches_hierarchy(
        self,
        launcher: LaunchProfileId,
        hierarchy: &OrderedHierarchy<DesktopTarget>,
    ) {
        let instances = self.instances.of_launcher(launcher);
        let expected: Vec<DesktopTarget> = instances.iter().map(|&id| id.into()).collect();
        assert_eq!(hierarchy.get_nested(&launcher.into()), expected);
        for &instance in instances {
            let view = self.instances[instance].view.as_ref();
            let expected: Vec<DesktopTarget> = iter::once(DesktopTarget::title_bar(instance))
                .chain(view.map(|view| DesktopTarget::view(instance, view.id())))
                .collect();
            assert_eq!(hierarchy.get_nested(&instance.into()), expected);
        }
    }
}

impl OrderedHierarchy<DesktopTarget> {
    /// The matrix children of `project`, classified as slot contents.
    ///
    /// Slots are implicit — there is no slot node in the topology and no `SlotId`
    /// — so a slot is exactly a matrix-placed child of `ProjectMatrix` that hosts
    /// content. The order is the matrix's child order, which the layout algorithm
    /// zips against its child measurements, so callers that place slots may rely
    /// on it. Slots the matrix has no child for are simply absent.
    ///
    /// The *position* of each slot is configuration data, not topology state; see
    /// `RuntimeConfiguration::slot_of_content`.
    pub fn matrix_slots(
        &self,
        project: ProjectId,
    ) -> impl Iterator<Item = SlotContent> + Clone + '_ {
        self.get_nested(&DesktopTarget::matrix(project))
            .iter()
            .map(|target| match target {
                DesktopTarget::Launcher(launcher_id) => SlotContent::Launcher(*launcher_id),
                DesktopTarget::Project(project_id, ProjectPart::Project) => {
                    SlotContent::Project(*project_id)
                }
                other => panic!(
                    "project matrix children must be launcher or project targets, found {other:?}"
                ),
            })
    }

    /// The launchers of `project` in matrix child order. Slot contents that are
    /// nested projects are skipped, so the layout's zip with child measurements
    /// uses [`Self::matrix_slots`].
    pub fn matrix_launchers(&self, project: ProjectId) -> impl Iterator<Item = LaunchProfileId> {
        let targets = self.get_nested(&DesktopTarget::matrix(project)).to_vec();
        targets.into_iter().filter_map(|target| match target {
            DesktopTarget::Launcher(launcher_id) => Some(launcher_id),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use uuid::Uuid;

    use massive_applications::{InstanceParameters, ViewId};
    use massive_renderer::RenderPacing;

    use super::*;
    use crate::instance_store::{InstanceKind, InstanceState};
    use crate::projects::persistence::parse_configuration;
    use crate::view_state::ViewState;

    /// The focus moves to the neighbor's view, wherever inside the stopping instance it was.
    #[test]
    fn a_stopping_instance_hands_the_focus_to_its_neighbors_view() {
        let mut desktop = OneLauncher::new();
        let first = desktop.start_instance(0);
        let second = desktop.start_instance(1);
        let first_view = desktop.show_view(first);
        let second_view = desktop.show_view(second);

        for focused in [
            FocusableTarget::Instance(first),
            FocusableTarget::View(first, first_view),
        ] {
            assert_eq!(
                desktop
                    .topology()
                    .replacement_focus_for_stopping_instance(focused, first),
                Some(FocusableTarget::View(second, second_view))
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
            Some(FocusableTarget::Launcher(desktop.launcher))
        );
    }

    /// The documented exception: `Desktop` goes *down* to its single child, the root project,
    /// instead of up like every other target.
    #[test]
    fn project_of_target_resolves_the_desktop_root_to_the_root_project() {
        assert_eq!(
            OneLauncher::new()
                .topology()
                .project_of_target(FocusableTarget::Desktop),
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
            let state = InstanceState {
                launcher: self.launcher,
                parameters: InstanceParameters::default(),
                full_screen: InstanceKind::Primary.into(),
                pacing: RenderPacing::default(),
                view: None,
            };
            self.instances.insert(instance, position, state);
            instance
        }

        fn show_view(&mut self, instance: InstanceId) -> ViewId {
            let view = ViewId::new();
            self.instances.get_mut(instance).unwrap().view = Some(ViewState::new(view));
            view
        }
    }

    #[test]
    fn matrix_slots_classify_launcher_and_project_content_in_child_order() {
        let project = ProjectId::new();
        let launcher = LaunchProfileId::new();
        let nested = ProjectId::new();
        let hierarchy =
            hierarchy_with_matrix(project, &[DesktopTarget::Launcher(launcher), nested.into()]);

        assert_eq!(
            hierarchy.matrix_slots(project).collect::<Vec<_>>(),
            vec![
                SlotContent::Launcher(launcher),
                SlotContent::Project(nested),
            ]
        );
    }

    #[test]
    fn matrix_launchers_skips_nested_project_slots() {
        let project = ProjectId::new();
        let launcher = LaunchProfileId::new();
        let hierarchy = hierarchy_with_matrix(
            project,
            &[
                DesktopTarget::Project(ProjectId::new(), ProjectPart::Project),
                DesktopTarget::Launcher(launcher),
            ],
        );

        assert_eq!(
            hierarchy.matrix_launchers(project).collect::<Vec<_>>(),
            vec![launcher]
        );
    }

    fn hierarchy_with_matrix(
        project: ProjectId,
        slots: &[DesktopTarget],
    ) -> OrderedHierarchy<DesktopTarget> {
        let mut hierarchy = OrderedHierarchy::default();
        hierarchy
            .add_nested(
                project.into(),
                [
                    DesktopTarget::header(project),
                    DesktopTarget::matrix(project),
                ],
            )
            .unwrap();
        for slot in slots {
            hierarchy
                .add(DesktopTarget::matrix(project), slot.clone())
                .unwrap();
        }
        hierarchy
    }
}
