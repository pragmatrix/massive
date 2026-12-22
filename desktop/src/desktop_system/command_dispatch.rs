use std::fmt;

use anyhow::{Context, Result};
use log::{debug, warn};
use serde_json::json;

use super::change::set_focus;
use super::change::{
    Changes, ConfigurationChange, DesktopChange, InstancePresentation, ToggleFullScreenModeTarget,
};
use super::effects::DesktopEffect;
use super::selection::Selection;
use super::{
    ConfigurationCommand, DesktopCommand, DesktopSystem, DesktopTarget, FocusIntent,
    FocusableTarget, KeyboardFocusReason, Planned, RunningInstances, SelectionOperation,
    StartInstance, ZoomLevel, reparenting, view_size,
};
use crate::instance_manager::{InstanceManager, ViewPath};
use crate::instance_presenter::InstanceRoot;
use crate::instance_store::InstanceKind;
use crate::policy::when::{self, ResizingWindow, TogglingFullScreen, Ungrouping};
use crate::projects::{
    DEFAULT_NEW_LAUNCHER_NAME, DEFAULT_NEW_PROJECT_NAME, FullScreenMode, LaunchProfile,
    LaunchProfileId, LauncherPresenter, NamedProject, ProjectId, ProjectPresenter, ProjectSlot,
    SlotAssignment, SlotContent, SlotPosition,
};
use crate::security::{self, ConfiguringMcp, ResizingPanels};

use massive_applications::prelude::*;
use massive_applications::{
    ConfigurationRequest, ConfigurationTarget, CreationMode, InstanceChange, InstanceId,
    InstanceSubmission, SlotShift, ViewChange, ViewEvent, ViewRole,
};
use massive_geometry::SizePx;

/// The outcome of applying a change: its follow-up changes. The effects a change makes necessary
/// are marked while it is applied (ADR 0043).
#[derive(Debug, Default)]
pub struct ChangeOutput {
    /// Additional changes to schedule.
    pub changes: Changes,
}

impl ChangeOutput {
    pub fn changes(changes: Changes) -> Self {
        Self { changes }
    }

    pub fn combine(&mut self, other: Self) {
        self.changes += other.changes;
    }
}

impl DesktopSystem {
    /// Plans a command and reports a refused configuration command as [`Planned::Refused`], for an
    /// issuer that tells someone why nothing changes, such as a tool answering an agent (ADR 0036).
    pub fn plan_or_refuse(&self, command: DesktopCommand) -> Result<Planned> {
        match command {
            DesktopCommand::Configuration(command) => self.configuration_planning().plan(*command),
            command => self.plan(command).map(Planned::Changes),
        }
    }

    /// Plan the execution of a command. A refused configuration command plans nothing, and the
    /// refusal is logged.
    pub fn plan(&self, command: DesktopCommand) -> Result<Changes> {
        match command {
            DesktopCommand::Configuration(configuration_command) => Ok(changes_of(
                self.configuration_planning().plan(*configuration_command)?,
            )),
            DesktopCommand::ConfigureSelection(operation) => {
                let Some(command) = self.command_for_selection(operation) else {
                    return Ok(Changes::Empty);
                };
                Ok(changes_of(self.configuration_planning().plan(command)?))
            }
            DesktopCommand::StartInstance(start) => {
                let StartInstance {
                    launcher,
                    instance,
                    root,
                    parameters,
                    kind,
                    focus,
                } = *start;
                // An instance an agent starts does not appear next to, or animate out of, the
                // instance the user works in, which may lie outside the agent's MCP root.
                let originator_instance = match focus {
                    FocusIntent::Follow => self
                        .keyboard_focus
                        .focused()
                        .and_then(|focused| focused.instance()),
                    FocusIntent::Keep => None,
                };
                let originating_details = originator_instance
                    .map(|originator| self.get_origination_details(launcher, originator));
                let insertion_pos = originating_details
                    .as_ref()
                    .map(|d| d.insertion_pos)
                    .unwrap_or(0);
                let (root, view_parent) = match root {
                    Some(root) => (root, None),
                    // Rare case: only a spawned instance needs new scene objects, so the task
                    // context's change queue is used here instead of being threaded through `plan`.
                    None => {
                        let (root, view_parent) = InstanceRoot::new();
                        (root, Some(view_parent))
                    }
                };

                let mut changes: Changes = if let Some(view_parent) = view_parent {
                    // The spawned application's `size_px` seeds its canvas: a
                    // fullscreen primary instance presents at the window below its
                    // title bar, not the panel, so it must start at that size or
                    // its first frames render panel-sized and reflow on Resized
                    // (ADR 0014, ADR 0019).
                    let initial_size_px = view_size(
                        kind.initial_full_screen_mode(
                            self.aggregates.configuration[launcher].full_screen_mode,
                        ),
                        self.default_panel_size,
                        self.window_state.inner_size,
                        self.aggregates.instance_title_bar_metrics.height,
                    );
                    let mut spawn_parameters = parameters.clone();
                    spawn_parameters.insert(
                        "size_px".to_string(),
                        json!([initial_size_px.width, initial_size_px.height]),
                    );
                    vec![DesktopChange::SpawnInstance {
                        instance,
                        view_parent,
                        parameters: spawn_parameters,
                    }]
                } else {
                    Vec::new()
                }
                .into();

                changes <<= DesktopChange::PresentInstance(
                    InstancePresentation {
                        launcher,
                        position: insertion_pos,
                        initial_center_translation: originating_details
                            .and_then(|od| od.initial_center_translation),
                        instance,
                        root,
                        parameters,
                        kind,
                    }
                    .into(),
                );
                if focus == FocusIntent::Follow {
                    changes <<= DesktopChange::SetZoomLevel(ZoomLevel::Focus);
                    changes += set_focus(
                        Some(FocusableTarget::Instance(instance)),
                        KeyboardFocusReason::PresentInstance,
                    );
                }

                Ok(changes)
            }
            DesktopCommand::StopInstance(instance) => {
                // Set up a replacement focus first.
                //
                // Detail: This causes an unfocus event sent to the instance's view which may
                // unexpected while tear down.
                let replacement_focus = self.keyboard_focus.focused().and_then(|focused| {
                    self.aggregates
                        .topology()
                        .replacement_focus_for_stopping_instance(focused, instance)
                });

                let mut changes = Changes::Empty;
                if let Some(focus) = replacement_focus {
                    changes += set_focus(Some(focus), KeyboardFocusReason::StopInstanceReplacement);
                }
                changes += [
                    DesktopChange::HideInstance(instance),
                    DesktopChange::ShutdownInstance(instance),
                ];

                Ok(changes)
            }
            DesktopCommand::Navigate(direction) => self.plan_navigate(direction),
            DesktopCommand::ExtendSelection(direction) => Ok(self.selection.plan_extend(
                direction,
                self.keyboard_focus.focused(),
                &self.selection_context(),
            )),
            DesktopCommand::SelectAll(project) => Ok(Selection::plan_select_all(
                project,
                self.keyboard_focus.focused(),
                &self.selection_context(),
            )),
            DesktopCommand::CollapseSelection => {
                Ok(DesktopChange::SetSelection(Selection::default()).into())
            }
            DesktopCommand::Escape => Ok(self.zoom_navigation().plan_escape()),
            DesktopCommand::Zoom(zoom) => Ok(self.zoom_navigation().plan_zoom(zoom)),
            DesktopCommand::ToggleFullScreen => {
                let fully_in_on_instance = self
                    .keyboard_focus
                    .focused()
                    .is_some_and(|focused| focused.is_instance_target())
                    && self.zoom_navigation().is_fully_zoomed_in();
                match when::toggling_full_screen(
                    self.window_state.is_fullscreen,
                    fully_in_on_instance,
                ) {
                    TogglingFullScreen::Mode => self.plan_toggle_full_screen_mode(),
                    TogglingFullScreen::Window => Ok(DesktopChange::ToggleWindowFullScreen.into()),
                }
            }
        }
    }

    /// The configuration command that `operation` stands for on the current selection (ADR 0024).
    /// `None` when the selection holds nothing the operation applies to, or when a desktop policy
    /// guard refuses it.
    fn command_for_selection(&self, operation: SelectionOperation) -> Option<ConfigurationCommand> {
        match operation {
            SelectionOperation::AddLauncher => {
                let focused = self.keyboard_focus.focused()?;
                let Some(anchor) = self.aggregates.topology().slot_content_of_target(focused)
                else {
                    warn!("{focused:?} sits in no slot to add next to");
                    return None;
                };
                Some(ConfigurationCommand::AddNextTo {
                    anchor,
                    content: new_slot_assignment(ConfigurationTarget::Launcher, None),
                    focus: FocusIntent::Follow,
                })
            }
            SelectionOperation::Remove => self.removal_command_for_focus(),
            SelectionOperation::Group => {
                let Some(slots) = self.keyboard_focus.focused().and_then(|focused| {
                    self.selection
                        .selected_slots(focused, &self.selection_context())
                }) else {
                    warn!("The focus sits in no slot to group");
                    return None;
                };
                Some(ConfigurationCommand::Group {
                    slots,
                    into_project: NamedProject::new(ProjectId::new(), DEFAULT_NEW_PROJECT_NAME),
                    focus: FocusIntent::Follow,
                })
            }
            SelectionOperation::Ungroup => self.ungroup_command_for_selection(),
            SelectionOperation::Move(direction) => {
                let Some((parent, block)) = self.keyboard_focus.focused().and_then(|focused| {
                    self.selection
                        .selected_rect(focused, &self.selection_context())
                }) else {
                    warn!("The focus sits in no slot to move");
                    return None;
                };
                Some(ConfigurationCommand::MoveSlots {
                    parent,
                    block,
                    direction,
                })
            }
        }
    }

    /// The removal of the focused slot's content that Cmd+Shift+W issues. The planner refuses it
    /// while instances run below the content.
    fn removal_command_for_focus(&self) -> Option<ConfigurationCommand> {
        // The root project sits in no slot, so the focus on it, or on the desktop, removes nothing.
        let focused = self.keyboard_focus.focused()?;
        let (_, slot) = self.aggregates.topology().slot_of_target(focused)?;
        Some(ConfigurationCommand::ClearSlot {
            slot,
            shift: SlotShift::default(),
            instances: RunningInstances::Refuse,
        })
    }

    /// The ungrouping Cmd+Shift+G issues: of the focused project, or of the one whose slots are all
    /// selected (ADR 0029). Nothing for the root, which has no parent matrix to take its slots.
    fn ungroup_command_for_selection(&self) -> Option<ConfigurationCommand> {
        let focused = self.keyboard_focus.focused();
        let focused_project = match focused {
            Some(FocusableTarget::Project(project)) => Some(project),
            _ => None,
        };
        // Selecting all slots of the root does not count.
        let selected_project = focused
            .and_then(|focused| {
                self.selection
                    .fully_selected_project(focused, &self.selection_context())
            })
            .filter(|&project| project != ProjectId::ROOT);
        let project = match when::ungrouping(
            focused_project.is_some(),
            selected_project.is_some(),
            self.selection.is_extended(),
        ) {
            Ungrouping::UngroupFocusedProject => {
                focused_project.expect("the keyboard focus is on a project")
            }
            Ungrouping::UngroupSelectedProject => {
                selected_project.expect("the selection covers a project")
            }
            refusal @ Ungrouping::RefuseUnlessFocusedOrFullySelected => {
                return refused(refusal);
            }
        };
        (project != ProjectId::ROOT).then_some(ConfigurationCommand::Ungroup {
            project,
            focus: FocusIntent::Follow,
        })
    }

    /// Plans `ToggleFullScreenMode` (ADR 0014): a primary instance resolves to its
    /// launcher's mode; an assistant instance resolves to its own. A launcher
    /// without instances is a no-op.
    fn plan_toggle_full_screen_mode(&self) -> Result<Changes> {
        let mut changes: Changes = Changes::Empty;

        match self.keyboard_focus.focused() {
            Some(FocusableTarget::Launcher(launcher))
                if !self.aggregates.instances.of_launcher(launcher).is_empty() =>
            {
                changes <<= DesktopChange::ToggleFullScreenMode(
                    ToggleFullScreenModeTarget::Launcher(launcher),
                );
            }
            Some(FocusableTarget::Instance(instance) | FocusableTarget::View(instance, _)) => {
                // An assistant toggles its own temporary mode; a base
                // instance toggles its launcher's mode (ADR 0014).
                let state = &self.aggregates.instances[instance];
                let toggle = match state.kind() {
                    InstanceKind::Assistant => {
                        ToggleFullScreenModeTarget::AssistantInstance(instance)
                    }
                    InstanceKind::Primary => ToggleFullScreenModeTarget::Launcher(state.launcher),
                };
                changes <<= DesktopChange::ToggleFullScreenMode(toggle);
            }
            _ => {}
        }

        Ok(changes)
    }

    pub fn apply_change(
        &mut self,
        change: DesktopChange,
        instance_manager: &mut InstanceManager,
    ) -> Result<ChangeOutput> {
        match change {
            DesktopChange::SpawnInstance {
                instance,
                view_parent,
                parameters,
            } => {
                // Probably pull the name of the application into SpawnInstance?
                let application = self
                    .env
                    .applications
                    .get_named(&self.env.primary_application)
                    .context("Internal error, application not registered")?;

                instance_manager.spawn(
                    instance,
                    application,
                    CreationMode::New(parameters),
                    view_parent,
                )?;
            }
            DesktopChange::ShutdownInstance(instance) => {
                // This might fail if StopInstance gets triggered with an instance that ended in
                // itself (shouldn't the instance_manager keep it until we finally free it).
                if let Err(e) = instance_manager.request_shutdown(instance) {
                    warn!("Failed to shutdown instance, it may be gone already: {e}");
                };
            }
            DesktopChange::PresentInstance(presentation) => {
                self.present_instance(*presentation)?;
            }
            DesktopChange::HideInstance(instance) => {
                self.hide_instance(instance, instance_manager)?;
            }
            DesktopChange::SetFocus { target } => {
                self.focus(target, instance_manager)?;
            }
            DesktopChange::SetNavigationAffinity(column_affinity) => {
                self.navigation_state
                    .commit_column_affinity(column_affinity);
            }
            DesktopChange::SetSelection(selection) => self.set_selection(selection),
            DesktopChange::SetInputFocus(input_focus) => {
                self.keyboard_focus.set_input_focus(input_focus);
                // The hover outline marks the keyboard focus only while the input focus is at a
                // desktop level.
                DesktopEffect::UpdateHover.mark();
            }
            DesktopChange::SetZoomLevel(level) => {
                if self.zoom_level != level {
                    self.zoom_level = level;
                    self.set_selection(Selection::default());
                    DesktopEffect::ShowZoomLevel.mark();
                }
            }
            DesktopChange::ToggleFullScreenMode(target) => {
                let changed_targets: Vec<DesktopTarget> = match target {
                    ToggleFullScreenModeTarget::Launcher(launcher) => {
                        let mode = self.aggregates.configuration[launcher].full_screen_mode;
                        self.aggregates
                            .configuration
                            .launcher_mut(launcher)
                            .expect("the launcher of a focused target is in the configuration")
                            .full_screen_mode = mode.toggled();

                        self.aggregates
                            .instances
                            .of_launcher(launcher)
                            .iter()
                            .flat_map(|&instance| self.instance_view_targets(instance))
                            .collect()
                    }
                    ToggleFullScreenModeTarget::AssistantInstance(instance) => {
                        self.toggle_assistant_full_screen_mode(instance);

                        self.instance_view_targets(instance)
                    }
                };

                // The fullscreen scale lives on the views' placements AND their
                // measurements (panel size vs window size), so the toggle must
                // measure the views: the Instance measure treats already-measured
                // children as valid, and Place(Instance) computed from a stale
                // window-size view measurement dead-ends the visor layout until
                // the next focus or rotation re-measures.
                // The live mode toggle is a configuration change the caller
                // persists (ADR 0013; 0014).
                for target in changed_targets {
                    DesktopEffect::Measure(target).mark();
                }
                DesktopEffect::PersistConfiguration.mark();
            }
            DesktopChange::WindowResized(window_state) => {
                if window_state == self.window_state {
                    return Ok(ChangeOutput::default());
                }
                match when::resizing_window(window_state.inner_size.is_empty()) {
                    ResizingWindow::Resize => {}
                    ResizingWindow::KeepLastSize => return Ok(ChangeOutput::default()),
                }
                self.window_state = window_state;
                // Only instances in Full Screen Mode are measured at the window size (ADR 0014,
                // ADR 0019). Measuring an instance does not measure its title bar and view again,
                // so each of them is marked.
                //
                // Looking at every instance to find them is an accepted exception to the incremental
                // work AGENTS.md asks for. Avoiding it needs a stored set of these instances.
                let configuration = &self.aggregates.configuration;
                for (instance, state) in self.aggregates.instances.iter() {
                    match state.presented_full_screen_mode(configuration) {
                        FullScreenMode::Regular => {}
                        FullScreenMode::FullScreen => {
                            for target in self.instance_view_targets(instance) {
                                DesktopEffect::Measure(target).mark();
                            }
                        }
                    }
                }
                DesktopEffect::UpdateDesiredCamera.mark();
                DesktopEffect::LayoutZoomLevelIndicator.mark();
            }
            DesktopChange::ToggleWindowFullScreen => {
                // The handling decides the requested state from the recorded live state. The window
                // reports its new state only after the host set it, so a second toggle in the same
                // transaction marks the same effect and asks for the same state.
                DesktopEffect::SetWindowFullScreen.mark();
            }
            DesktopChange::ResizeAll(size_px) => {
                self.default_panel_size = size_px;
                for (instance, state) in self.aggregates.instances.iter() {
                    let Some(view) = &state.view else {
                        continue;
                    };
                    if let Err(error) = instance_manager
                        .send_view_event((instance, view.id()), ViewEvent::Resized(size_px))
                    {
                        warn!("Failed to resize instance {instance:?}: {error}");
                    }
                }
                // Root measurement otherwise reuses descendant measurements made for the previous
                // panel extent, leaving project and matrix slots at their old sizes.
                self.layout_state.clear();
                DesktopEffect::Measure(DesktopTarget::Desktop).mark();
            }
            DesktopChange::ForwardEvents(transitions) => {
                // The forwarded transitions may move the pointer focus, which the hover outline
                // marks.
                DesktopEffect::UpdateHover.mark();
                let commands = self.forward_event_transitions(transitions, instance_manager)?;
                let mut changes = Changes::default();
                for command in commands {
                    changes += self.plan(command)?;
                }
                return Ok(ChangeOutput::changes(changes));
            }
            DesktopChange::IntegrateInstanceSubmission(instance_id, instance_submission) => {
                return self.apply_instance_submission(
                    instance_id,
                    instance_submission,
                    instance_manager,
                );
            }
            DesktopChange::Project(project_change) => {
                // A change elsewhere leaves the selection's slots where they are, so an agent
                // working in another project does not take the user's selection away (ADR 0036).
                // Ungrouping also moves the slots of the project it removes.
                let ungrouped = match &project_change {
                    ConfigurationChange::Ungroup { slot } => {
                        self.aggregates.configuration.content_at(*slot)
                    }
                    _ => None,
                };
                let under_selection = !project_change.keeps_selection()
                    && self.project_holding_selection().is_some_and(|holding| {
                        project_change.touched_projects().contains(&holding)
                            || ungrouped == Some(SlotContent::Project(holding))
                    });
                if under_selection {
                    self.set_selection(Selection::default());
                }
                DesktopEffect::PersistConfiguration.mark();
                return self.apply_project_change(project_change, instance_manager);
            }
        }

        Ok(ChangeOutput::default())
    }

    /// Applies `change` to the configuration and marks the projects it touched, so that their shared
    /// column counts are refreshed once the transaction's changes have all run (ADR 0035).
    fn apply_project_change(
        &mut self,
        change: ConfigurationChange,
        instance_manager: &InstanceManager,
    ) -> Result<ChangeOutput> {
        for project in change.touched_projects() {
            DesktopEffect::RefreshColumnCount(project).mark();
        }
        for project in change.mcp_indicator_projects() {
            DesktopEffect::RefreshMcpIndicators(project).mark();
        }
        self.apply_configuration_change(change, instance_manager)?;
        self.aggregates.debug_assert_structure_matches();
        Ok(ChangeOutput::default())
    }

    /// Applies `change` to the configuration, and with it to the hierarchy and the presenters.
    fn apply_configuration_change(
        &mut self,
        change: ConfigurationChange,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        match change {
            ConfigurationChange::AssignSlot {
                parent,
                slot,
                assignment,
            } => {
                let target = assignment.content();
                // The presenter is built from what the aggregate stored, not what
                // the payload claimed: the parent comes back from the mutation, the
                // stored name is read from the aggregate (it may have been
                // re-indexed to stay unique).
                let parent = self
                    .aggregates
                    .configuration
                    .assign_slot(parent, slot, assignment);
                self.add_slot_content(parent, target)?;
            }
            ConfigurationChange::ClearSlot { slot } => {
                if let Some(content) = self.aggregates.configuration.content_at(slot) {
                    self.move_focus_out_of(
                        content.focusable_target(),
                        slot.project.into(),
                        instance_manager,
                    )?;
                    self.remove_target(&content.target())?;
                }
                // A cleared project takes its whole subtree along, so every presenter below it
                // goes too. Its counts are dropped by the refresh, which finds it gone.
                let removed = self.aggregates.configuration.clear_slot(slot);
                for content in removed.content {
                    match content {
                        SlotContent::Launcher(launcher) => {
                            self.aggregates.launchers.remove(&launcher)?;
                        }
                        SlotContent::Project(project) => {
                            self.aggregates.projects.remove(&project)?;
                            self.navigation_state.forget_focus_slot(project);
                            DesktopEffect::RefreshColumnCount(project).mark();
                        }
                    }
                }
                for root in removed.mcp_roots {
                    DesktopEffect::AnnounceMcpRoot(root).mark();
                }
            }
            ConfigurationChange::MoveSlot { source, dest } => {
                if self.aggregates.configuration.move_slot(source, dest) {
                    if source.project != dest.project {
                        let content = self
                            .aggregates
                            .configuration
                            .content_at(dest)
                            .expect("the moved content sits in the destination slot");
                        reparenting::apply(content, dest.project, &mut self.aggregates)?;
                    }
                    DesktopEffect::Measure(DesktopTarget::matrix(source.project)).mark();
                }
            }
            ConfigurationChange::Group {
                slots,
                into_project,
            } => {
                let project = into_project.id;
                self.aggregates
                    .configuration
                    .group_slots(&slots, &into_project);
                let contents = self.slot_contents_of(project);
                let followed_content = *contents.first().expect("a grouping takes slots");
                let content_location = self.aggregates.slot_content_location(followed_content).id();
                self.add_slot_content(Some(slots.project), project.into())?;
                self.aggregates
                    .projects
                    .get_mut(&project)
                    .expect("the grouped project has a presenter")
                    .animate_in_with(content_location);
                for content in contents {
                    reparenting::apply(content, project, &mut self.aggregates)?;
                }
            }
            ConfigurationChange::Ungroup { slot } => {
                let project = self
                    .aggregates
                    .configuration
                    .child_project_at(slot.project, slot.position)
                    .expect("an ungrouped slot holds a project");
                let contents = self.slot_contents_of(project);
                let moved_content = *contents.first().expect("an ungrouped project holds slots");
                self.aggregates.configuration.ungroup_slot(slot);
                // The contents leave the project's matrix before the project fades out attached to
                // one of them, or each would be the other's parent in the scene.
                for content in contents {
                    reparenting::apply(content, slot.project, &mut self.aggregates)?;
                }
                self.move_focus_out_of(project.into(), slot.project.into(), instance_manager)?;
                self.remove_target(&project.into())?;
                let presenter = self.aggregates.projects.remove(&project)?;
                presenter
                    .fade_out_attached_to(self.aggregates.slot_content_location(moved_content));
                self.navigation_state.forget_focus_slot(project);
                DesktopEffect::RefreshColumnCount(project).mark();
            }
            ConfigurationChange::SwapSlots { parent, a, b } => {
                self.aggregates.configuration.swap_slots(parent, a, b);
                DesktopEffect::Measure(DesktopTarget::matrix(parent)).mark();
            }
            ConfigurationChange::RelocateSlots { parent, moves } => {
                self.aggregates.configuration.relocate_slots(parent, &moves);
                DesktopEffect::Measure(DesktopTarget::matrix(parent)).mark();
            }
            // The startup launcher is consumed at boot (`Setup`); the runtime model
            // does not retain the resolved launcher. The path is what persists, so
            // the aggregate records it and the document derives from it.
            ConfigurationChange::SetStartupPath(path) => {
                self.aggregates.configuration.set_startup_path(path);
            }
            ConfigurationChange::ConfigureMcp { project, mcp } => {
                self.aggregates.configuration.configure_mcp(project, mcp);
                DesktopEffect::AnnounceMcpRoot(project).mark();
            }
        }

        Ok(())
    }

    fn slot_contents_of(&self, project: ProjectId) -> Vec<SlotContent> {
        self.aggregates
            .configuration
            .ordered_slots_of(project)
            .map(|(_, content)| content)
            .collect()
    }

    /// Adds the presenter of new `content` and its place in the hierarchy, below the matrix of
    /// `parent`, or below the desktop for the root project, which has no parent.
    fn add_slot_content(&mut self, parent: Option<ProjectId>, content: SlotContent) -> Result<()> {
        let under = parent.map_or(DesktopTarget::Desktop, DesktopTarget::matrix);
        self.aggregates
            .hierarchy
            .add(under.clone(), content.target())?;
        DesktopEffect::Measure(under).mark();

        match content {
            SlotContent::Launcher(id) => {
                let parent = parent.expect("a launcher sits in the slot of a project");
                let name = self.aggregates.configuration[id].name.clone();
                self.insert_launcher_presenter(parent, id, name)
            }
            SlotContent::Project(id) => {
                let parts = [DesktopTarget::header(id), DesktopTarget::matrix(id)];
                self.aggregates.hierarchy.add_nested(id.into(), parts)?;
                self.insert_project_presenter(parent, id)
            }
        }
    }

    /// Inserts the projector presenter for a newly created project. The plan
    /// guarantees the id does not exist yet — the root is created by a parentless
    /// `AssignSlot`, and every nested project arrives via `AssignSlot` with a
    /// fresh id — so an existing presenter is an invariant violation and fails
    /// loudly here.
    fn insert_project_presenter(&mut self, parent: Option<ProjectId>, id: ProjectId) -> Result<()> {
        // A nested project's scene node hangs under the matrix that hosts its slot:
        // its placement is relative to that matrix. The root project — with
        // no parent — is placed in the desktop's own space.
        let parent_location = match parent {
            Some(parent) => self.aggregates.project_matrix_location(parent),
            None => &self.desktop_presenter.location,
        };
        let location = parent_location.insert_child();
        let presenter = ProjectPresenter::new(
            id,
            &self.project_header_text(id),
            self.mcp_activation(id),
            location,
        );
        self.aggregates.projects.insert(id, presenter)
    }

    /// Inserts the launcher presenter for a newly assigned launcher. `AssignSlot`
    /// never re-assigns an existing launcher id, so an existing presenter is an
    /// invariant violation and fails loudly here.
    fn insert_launcher_presenter(
        &mut self,
        parent: ProjectId,
        id: LaunchProfileId,
        name: String,
    ) -> Result<()> {
        let location = self
            .aggregates
            .project_matrix_location(parent)
            .insert_child();
        let presenter = LauncherPresenter::new(
            location,
            id,
            name,
            self.mcp_activation(parent),
            massive_geometry::Size::default(),
        );
        self.aggregates.launchers.insert(id, presenter)
    }

    fn apply_instance_submission(
        &mut self,
        instance: InstanceId,
        submission: InstanceSubmission,
        instance_manager: &InstanceManager,
    ) -> Result<ChangeOutput> {
        let (changes, pacing) = submission.into_parts();
        let mut output = ChangeOutput::default();

        for change in changes.release() {
            output.combine(self.apply_instance_change(instance, change, instance_manager)?);
        }

        self.set_instance_pacing(instance, pacing);
        Ok(output)
    }

    fn apply_instance_change(
        &mut self,
        instance: InstanceId,
        change: InstanceChange,
        instance_manager: &InstanceManager,
    ) -> Result<ChangeOutput> {
        match change {
            InstanceChange::Scene(change) => {
                submit(change);
                Ok(ChangeOutput::default())
            }
            InstanceChange::CreateView(creation_info) => {
                self.present_view(instance, &creation_info)?;
                let mut output = ChangeOutput::default();

                // If this instance is currently focused and the new view is primary, make it
                // foreground so that the view is focused. Emitted as a follow-up change so the
                // focus transition (and its navigation-affinity reset) flows through change
                // application like every other focus change.
                if let (Some(FocusableTarget::Instance(focused_instance)), ViewRole::Primary) =
                    (self.keyboard_focus.focused(), &creation_info.role)
                    && focused_instance == instance
                {
                    output.changes += set_focus(
                        Some(FocusableTarget::View(instance, creation_info.id)),
                        KeyboardFocusReason::PromotePrimaryView,
                    );
                }
                Ok(output)
            }
            InstanceChange::DestroyView(id) => {
                let view_path: ViewPath = (instance, id).into();
                self.hide_view(view_path, instance_manager)?;
                Ok(ChangeOutput::default())
            }
            InstanceChange::View(view_id, command) => {
                let view_path: ViewPath = (instance, view_id).into();
                self.apply_view_change(view_path, command)?;
                Ok(ChangeOutput::default())
            }
            InstanceChange::Configuration(request) => {
                self.apply_configuration_request(instance, request)
            }
        }
    }

    fn apply_view_change(&mut self, view_path: ViewPath, change: ViewChange) -> Result<()> {
        // We can never be sure if the instance does exist here.
        let Some(state) = self.aggregates.instances.get_mut(view_path.instance) else {
            return Ok(());
        };
        let window_state = &mut state
            .view_mut(view_path.view)
            .context("The instance does not show this view")?
            .window_state;
        match change {
            ViewChange::Resize(_extends) => {
                // Resize isn't supported yet.
                todo!("View Resizes aren't supported yet");
            }
            ViewChange::SetTitle(title) => {
                debug!("Setting title: {title}");
                self.aggregates
                    .instance_presenters
                    .get_mut(&view_path.instance)
                    .expect("a running instance has a presenter")
                    .set_view_title(&title);
                window_state.title = title;
            }
            ViewChange::SetCursor(cursor) => {
                debug!("Setting cursor: {cursor}");
                window_state.cursor = cursor;
            }
            ViewChange::SetImeArea(area) => window_state.ime_area = area,
        }

        Ok(())
    }

    /// Builds the configuration command a CLI request stands for and plans it (ADR 0024). The
    /// request names content by names and target paths, relative to the instance the CLI runs in.
    fn apply_configuration_request(
        &self,
        instance: InstanceId,
        request: ConfigurationRequest,
    ) -> Result<ChangeOutput> {
        let current_project = self
            .aggregates
            .topology()
            .project_of_target(instance.into());
        let command = match &request {
            ConfigurationRequest::Add { target, name } => {
                let Some(anchor) = self
                    .aggregates
                    .topology()
                    .slot_content_of_target(instance.into())
                else {
                    warn!("{instance:?} sits in no slot to add next to");
                    return Ok(ChangeOutput::default());
                };
                ConfigurationCommand::AddNextTo {
                    anchor,
                    content: new_slot_assignment(*target, name.clone()),
                    focus: FocusIntent::Follow,
                }
            }
            ConfigurationRequest::Assign {
                target,
                name,
                column,
                row,
                under,
                shift,
            } => {
                let parent = match under {
                    Some(path) => self
                        .aggregates
                        .configuration
                        .resolve_project_path(current_project, path),
                    None => Some(current_project),
                };
                let Some(parent) = parent else {
                    warn!("Project path '{under:?}' does not resolve");
                    return Ok(ChangeOutput::default());
                };
                ConfigurationCommand::AssignSlot {
                    parent: Some(parent),
                    slot: SlotPosition::new(*column, *row),
                    content: new_slot_assignment(*target, Some(name.clone())),
                    shift: *shift,
                }
            }
            ConfigurationRequest::Remove { target, name } => {
                let content = match target {
                    ConfigurationTarget::Project => {
                        let project = match name {
                            Some(name) => {
                                let Some(project) = self
                                    .aggregates
                                    .configuration
                                    .nearest_project(name, self.focused_project())
                                else {
                                    warn!("Project '{name}' not found");
                                    return Ok(ChangeOutput::default());
                                };
                                project
                            }
                            None => current_project,
                        };
                        if project == ProjectId::ROOT {
                            warn!("The root project cannot be removed");
                            return Ok(ChangeOutput::default());
                        }
                        SlotContent::Project(project)
                    }
                    ConfigurationTarget::Launcher => {
                        let launcher = match name {
                            Some(name) => {
                                let Some(launcher) =
                                    self.aggregates.configuration.nearest_launcher(
                                        current_project,
                                        name,
                                        self.focused_launcher(),
                                    )
                                else {
                                    warn!("Launcher '{name}' not found in the current project");
                                    return Ok(ChangeOutput::default());
                                };
                                launcher
                            }
                            None => self.aggregates.instances[instance].launcher,
                        };
                        SlotContent::Launcher(launcher)
                    }
                };
                let Some(slot) = self.aggregates.configuration.slot_of_content(content) else {
                    return Ok(ChangeOutput::default());
                };
                ConfigurationCommand::ClearSlot {
                    slot,
                    shift: SlotShift::default(),
                    instances: RunningInstances::Stop,
                }
            }
            ConfigurationRequest::MoveLauncher { direction } => {
                let launcher = self.aggregates.instances[instance].launcher;
                let Some(launcher_slot) = self.aggregates.configuration.slot_of_content(launcher)
                else {
                    warn!("The focused launcher has no slot");
                    return Ok(ChangeOutput::default());
                };
                let position = launcher_slot.position;
                let Some(next_position) = position.neighbor(*direction) else {
                    warn!(
                        "Ignoring {direction:?} launcher move from slot ({}, {})",
                        position.column, position.row,
                    );
                    return Ok(ChangeOutput::default());
                };

                // Onto an assigned neighbor, the move exchanges the two, so the launcher always
                // moves by one slot.
                ConfigurationCommand::MoveSlot {
                    source: launcher_slot,
                    dest: ProjectSlot::new(launcher_slot.project, next_position),
                }
            }
            ConfigurationRequest::PushLauncher { direction } => {
                let launcher = self.aggregates.instances[instance].launcher;
                let Some(slot) = self.aggregates.configuration.slot_of_content(launcher) else {
                    warn!("The focused launcher has no slot");
                    return Ok(ChangeOutput::default());
                };
                ConfigurationCommand::PushSlot {
                    slot,
                    direction: *direction,
                }
            }
            ConfigurationRequest::SetStartup { path } => {
                let path = match path {
                    Some(path) => {
                        let Some(launcher) = self
                            .aggregates
                            .configuration
                            .resolve_launcher_path(current_project, path)
                        else {
                            warn!("Startup path '{path}' does not resolve");
                            return Ok(ChangeOutput::default());
                        };
                        Some(
                            self.aggregates
                                .configuration
                                .launcher_target_path(launcher)?,
                        )
                    }
                    None => None,
                };
                ConfigurationCommand::SetStartupPath(path)
            }
            ConfigurationRequest::ConfigureMcp { path, mcp } => {
                let configuration = &self.aggregates.configuration;
                match security::configuring_mcp(
                    configuration.mcp_root_of(current_project).is_some(),
                ) {
                    ConfiguringMcp::Allow => {}
                    refusal => {
                        warn!("Refused to configure MCP: {refusal:?}");
                        return Ok(ChangeOutput::default());
                    }
                }
                let project = match path {
                    Some(path) => configuration.resolve_project_path(current_project, path),
                    None => Some(current_project),
                };
                let Some(project) = project else {
                    warn!("Project path '{path:?}' does not resolve");
                    return Ok(ChangeOutput::default());
                };
                ConfigurationCommand::ConfigureMcp {
                    project,
                    mcp: mcp.clone(),
                }
            }
            ConfigurationRequest::Resize { size_px } => {
                let size_px: SizePx = (*size_px).into();
                match security::resizing_panels(size_px.is_empty()) {
                    ResizingPanels::Allow => {}
                    refusal => {
                        warn!("Refused to resize the panels: {refusal:?}");
                        return Ok(ChangeOutput::default());
                    }
                }
                return Ok(ChangeOutput::changes(
                    DesktopChange::ResizeAll(size_px).into(),
                ));
            }
            ConfigurationRequest::Undo => todo!(),
            ConfigurationRequest::Redo => todo!(),
        };
        Ok(ChangeOutput::changes(changes_of(
            self.configuration_planning().plan(command)?,
        )))
    }

    fn focused_project(&self) -> Option<ProjectId> {
        let focused = self.keyboard_focus.focused()?;
        let project = self.aggregates.topology().project_of_target(focused);
        self.aggregates
            .configuration
            .project(project)
            .map(|_| project)
    }

    fn focused_launcher(&self) -> Option<LaunchProfileId> {
        let focused = self.keyboard_focus.focused()?;
        let launcher = self.aggregates.topology().launcher_of_target(focused)?;
        self.aggregates
            .configuration
            .launcher(launcher)
            .map(|_| launcher)
    }

    /// The layout targets a change to `instance`'s presentation must measure:
    /// the instance itself plus its primary view, when it has one. The view's
    /// *measurement* (panel vs window size) and its placement both depend on
    /// Full Screen Mode, so a toggle must invalidate both.
    fn instance_view_targets(&self, instance: InstanceId) -> Vec<DesktopTarget> {
        let mut targets = vec![instance.into(), DesktopTarget::title_bar(instance)];
        if let Some(view) = self
            .aggregates
            .instances
            .get(instance)
            .and_then(|state| state.view.as_ref())
        {
            targets.push(DesktopTarget::view(instance, view.id()));
        }
        targets
    }
}

/// New, empty slot content of the requested kind, named `name` or by the kind's default.
fn new_slot_assignment(target: ConfigurationTarget, name: Option<String>) -> SlotAssignment {
    match target {
        ConfigurationTarget::Project => SlotAssignment::Project(NamedProject::new(
            ProjectId::new(),
            name.unwrap_or(DEFAULT_NEW_PROJECT_NAME.to_string()),
        )),
        ConfigurationTarget::Launcher => SlotAssignment::Launcher {
            id: LaunchProfileId::new(),
            profile: LaunchProfile {
                name: name.unwrap_or(DEFAULT_NEW_LAUNCHER_NAME.to_string()),
                params: Default::default(),
                full_screen_mode: Default::default(),
            },
        },
    }
}

/// The changes of a planned command, or none for a refused one. The user is not told why nothing
/// happens yet, so the refusal is logged.
fn changes_of(planned: Planned) -> Changes {
    match planned {
        Planned::Changes(changes) => changes,
        Planned::Refused(refusal) => {
            warn!("Refused: {refusal}");
            Changes::Empty
        }
    }
}

/// A command a desktop policy guard refused is not issued (ADR 0029).
fn refused(refusal: impl fmt::Debug) -> Option<ConfigurationCommand> {
    // The user is not told why nothing happens yet. Telling them needs the notifications described
    // in `docs/desktop-notifications-plan.md`.
    debug!("Refused: {refusal:?}");
    None
}
