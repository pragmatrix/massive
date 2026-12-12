use std::fmt;

use anyhow::{Context, Result};
use log::{debug, warn};
use serde_json::json;

use super::change::set_focus;
use super::change::{
    Changes, ConfigurationChange, DesktopChange, InstancePresentation, ToggleFullScreenModeTarget,
    TopologyChange,
};
use super::effects::DesktopEffect;
use super::selection::Selection;
use super::{
    ConfigurationCommand, DesktopCommand, DesktopSystem, DesktopTarget, FocusIntent,
    FocusableTarget, KeyboardFocusReason, Planned, RunningInstances, SelectionOperation,
    StartInstance, ZoomLevel, reparenting, view_size,
};
use crate::instance_manager::{InstanceManager, ViewPath};
use crate::instance_presenter::{InstanceKind, InstanceRoot};
use crate::policy::when::{self, ResizingWindow, TogglingFullScreen, Ungrouping};
use crate::projects::{
    DEFAULT_NEW_LAUNCHER_NAME, DEFAULT_NEW_PROJECT_NAME, LaunchProfile, LaunchProfileId,
    LauncherPresenter, NamedProject, ProjectId, ProjectPresenter, ProjectSlot, SlotAssignment,
    SlotContent, SlotPosition,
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
                    FocusIntent::Follow => self.focused_path().instance(),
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
                    // Rare case: only a spawned instance needs new scene objects, so the ambient
                    // change queue is used here instead of being threaded through `plan`.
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

                changes += [
                    DesktopChange::PresentInstance(
                        InstancePresentation {
                            launcher,
                            initial_center_translation: originating_details
                                .and_then(|od| od.initial_center_translation),
                            instance,
                            root,
                            parameters,
                            kind,
                        }
                        .into(),
                    ),
                    DesktopChange::Topology(TopologyChange::Insert {
                        what: instance.into(),
                        at_index: insertion_pos,
                        under: launcher.into(),
                    }),
                    // ADR 0019: The title bar exists with the instance, ahead of its view.
                    DesktopChange::Topology(TopologyChange::Add {
                        what: DesktopTarget::title_bar(instance),
                        under: instance.into(),
                        after: None,
                    }),
                ];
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
                let launcher = self.aggregates.hierarchy.launcher_of_instance(instance);

                // Set up a replacement focus first.
                //
                // Detail: This causes an unfocus event sent to the instance's view which may
                // unexpected while tear down.
                let replacement_focus = self.focused_target().and_then(|focused| {
                    self.aggregates
                        .hierarchy
                        .resolve_replacement_focus_for_stopping_instance(&focused, instance)
                });

                let mut changes = Changes::Empty;
                if let Some(focus) = replacement_focus {
                    changes += set_focus(Some(focus), KeyboardFocusReason::StopInstanceReplacement);
                }
                changes += [
                    DesktopChange::Topology(TopologyChange::Remove(instance.into())),
                    DesktopChange::HideInstance { launcher, instance },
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
                let fully_in_on_instance = self.focused_path().instance().is_some()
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
                let focused = self.focused_target()?;
                let Some(anchor) = self.aggregates.hierarchy.slot_content_of_target(&focused)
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
        let content = self
            .aggregates
            .hierarchy
            .slot_content_of_target(&self.focused_target()?)?;
        let slot = self
            .aggregates
            .configuration
            .slot_of_content(content)
            .expect("slot content of a live target sits in a slot");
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
                if self
                    .aggregates
                    .hierarchy
                    .launcher_instances(launcher)
                    .next()
                    .is_some() =>
            {
                changes <<= DesktopChange::ToggleFullScreenMode(
                    ToggleFullScreenModeTarget::Launcher(launcher),
                );
            }
            Some(FocusableTarget::Instance(instance) | FocusableTarget::View(instance, _)) => {
                // An assistant toggles its own temporary mode; a base
                // instance toggles its launcher's mode (ADR 0014).
                let toggle = if self
                    .aggregates
                    .instances
                    .get(&instance)
                    .is_some_and(|presenter| presenter.kind() == InstanceKind::Assistant)
                {
                    ToggleFullScreenModeTarget::AssistantInstance(instance)
                } else {
                    ToggleFullScreenModeTarget::Launcher(
                        self.aggregates.hierarchy.launcher_of_instance(instance),
                    )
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
            DesktopChange::HideInstance { launcher, instance } => {
                self.hide_instance(launcher, instance)?;
            }
            DesktopChange::SetFocus { target } => {
                self.focus(target, instance_manager)?;
            }
            DesktopChange::SetNavigationAffinity(column_affinity) => {
                self.navigation_control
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
                    if let Some(focused) = self.focused_target() {
                        DesktopEffect::Measure(focused).mark();
                    }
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
                            .expect(
                                "the hierarchy's launcher of a focused target is in the configuration",
                            )
                            .full_screen_mode = mode.toggled();

                        let mut targets = vec![DesktopTarget::Launcher(launcher)];
                        for instance in self.aggregates.hierarchy.launcher_instances(launcher) {
                            targets.extend(self.instance_view_targets(instance));
                        }
                        targets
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
                match when::resizing_window(window_state.inner_size.is_empty()) {
                    ResizingWindow::Resize => {}
                    ResizingWindow::KeepLastSize => return Ok(ChangeOutput::default()),
                }
                self.window_state = window_state;
                // In Full Screen Mode the view and the title bar are measured at window resolution
                // (ADR 0014, ADR 0019). The measure pass keeps the cached sizes of measured
                // children, so the view and the title bar are measured explicitly. Instances in the
                // regular mode measure at the panel size, so their measurements stay unchanged.
                for view in self
                    .aggregates
                    .instances
                    .keys()
                    .flat_map(|&instance| self.instance_view_targets(instance))
                {
                    DesktopEffect::Measure(view).mark();
                }
                DesktopEffect::SnapPresentation.mark();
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
                for (instance, presenter) in self.aggregates.instances.iter_mut() {
                    let Some(view) = presenter.primary_view_id() else {
                        continue;
                    };
                    if let Err(error) = instance_manager
                        .send_view_event((*instance, view), ViewEvent::Resized(size_px))
                    {
                        warn!("Failed to resize instance {instance:?}: {error}");
                    }
                }
                // Root measurement otherwise reuses descendant measurements made for the previous
                // panel extent, leaving project and matrix slots at their old sizes.
                self.layout_state.clear();
                DesktopEffect::Measure(DesktopTarget::Desktop).mark();
            }
            DesktopChange::Topology(change) => {
                // Design: That's somewhat unexpected here, that `apply_topology_change` changes
                // focus. Can we make this more obvious? We should combine the `instance_manager`
                // side effects perhaps.
                self.apply_topology_change(change, instance_manager)?;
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
                return self.apply_instance_submission(instance_id, instance_submission);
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
                return self.apply_project_change(project_change);
            }
        }

        Ok(ChangeOutput::default())
    }

    pub fn apply_topology_change(
        &mut self,
        change: TopologyChange,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        match change {
            TopologyChange::Add { what, under, after } => {
                if let Some(after) = after {
                    // Design: `under` can be resolved via `after`!
                    self.aggregates.hierarchy.add_after(after, what)?;
                } else {
                    self.aggregates.hierarchy.add(under.clone(), what)?;
                }
                DesktopEffect::Measure(under).mark();
            }
            TopologyChange::AddNested { what, under } => {
                self.aggregates.hierarchy.add_nested(under.clone(), what)?;
                DesktopEffect::Measure(under).mark();
            }
            TopologyChange::Insert {
                what,
                at_index,
                under,
            } => {
                self.aggregates
                    .hierarchy
                    .insert_at(under.clone(), at_index, what)?;
                DesktopEffect::Measure(under).mark();
            }
            TopologyChange::Reparent { what, under } => {
                reparenting::apply(what, under, &mut self.aggregates)?;
            }
            TopologyChange::Remove(target) => {
                // A removed subtree may still hold pointer and/or keyboard focus. Clear pointer
                // focus and retarget keyboard focus to the parent before removal so the event
                // router is not left pointing at a removed node.
                self.unfocus_pointer_if_path_contains(&target, instance_manager)?;
                self.refocus_to_parent_if_path_contains(&target, instance_manager)?;
                let parent = self.remove_target(&target)?;
                DesktopEffect::Measure(parent).mark();
            }
        }
        Ok(())
    }

    /// Applies `change` to the configuration and marks the projects it touched, so that their shared
    /// column counts are refreshed once the transaction's changes have all run (ADR 0035).
    fn apply_project_change(&mut self, change: ConfigurationChange) -> Result<ChangeOutput> {
        for project in change.touched_projects() {
            DesktopEffect::RefreshColumnCount(project).mark();
        }
        for project in change.mcp_indicator_projects() {
            DesktopEffect::RefreshMcpIndicators(project).mark();
        }
        self.apply_configuration_change(change)
    }

    fn apply_configuration_change(&mut self, change: ConfigurationChange) -> Result<ChangeOutput> {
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
                self.insert_slot_presenter(parent, target)?;
            }
            ConfigurationChange::ClearSlot { slot } => {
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
                    DesktopEffect::Measure(DesktopTarget::matrix(source.project)).mark();
                    DesktopEffect::Measure(DesktopTarget::matrix(dest.project)).mark();
                }
            }
            ConfigurationChange::Group {
                slots,
                into_project,
            } => {
                // The content of one of the grouped slots, which the group follows while it
                // animates in. The grouped slots leave the parent's configuration below, so it is
                // read first.
                let first_content = self
                    .aggregates
                    .configuration
                    .content_at((slots.project, slots.positions[0]))
                    .expect("a grouped slot has content");
                let content_location = match first_content {
                    SlotContent::Launcher(launcher) => {
                        self.aggregates.launchers[&launcher].location().id()
                    }
                    SlotContent::Project(nested_project) => {
                        self.aggregates.projects[&nested_project].location().id()
                    }
                };
                self.aggregates
                    .configuration
                    .group_slots(&slots, &into_project);
                self.insert_slot_presenter(Some(slots.project), into_project.id.into())?;
                self.aggregates
                    .projects
                    .get_mut(&into_project.id)
                    .expect("the grouped project has a presenter")
                    .animate_in_with(content_location);
            }
            ConfigurationChange::Ungroup { slot } => {
                // The content of one of the project's slots, which the project is attached to
                // while it fades out. The slots leave the project's configuration below, so it is
                // read first.
                let held = match self.aggregates.configuration.content_at(slot) {
                    Some(SlotContent::Project(grouped)) => self.aggregates.configuration[grouped]
                        .slot_contents()
                        .next()
                        .map(|(_, content)| content),
                    _ => None,
                };
                let project = self.aggregates.configuration.ungroup_slot(slot);
                let presenter = self.aggregates.projects.remove(&project)?;
                match held {
                    Some(SlotContent::Launcher(launcher)) => {
                        presenter
                            .fade_out_attached_to(self.aggregates.launchers[&launcher].location());
                    }
                    Some(SlotContent::Project(held)) => {
                        presenter.fade_out_attached_to(self.aggregates.projects[&held].location());
                    }
                    None => presenter.fade_out(),
                }
                DesktopEffect::Measure(DesktopTarget::matrix(slot.project)).mark();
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

        Ok(ChangeOutput::default())
    }

    /// Builds and inserts the presenter of `content` under the matrix of `parent`, or under the
    /// desktop's location for the root project, which has no parent.
    fn insert_slot_presenter(
        &mut self,
        parent: Option<ProjectId>,
        content: SlotContent,
    ) -> Result<()> {
        match content {
            SlotContent::Launcher(id) => {
                let parent = parent.expect("a launcher sits in the slot of a project");
                let name = self.aggregates.configuration[id].name.clone();
                self.insert_launcher_presenter(parent, id, name)
            }
            SlotContent::Project(id) => self.insert_project_presenter(parent, id),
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
    ) -> Result<ChangeOutput> {
        let (changes, pacing) = submission.into_parts();
        let mut output = ChangeOutput::default();

        for change in changes.release() {
            output.combine(self.apply_instance_change(instance, change)?);
        }

        self.set_instance_pacing(instance, pacing);
        Ok(output)
    }

    fn apply_instance_change(
        &mut self,
        instance: InstanceId,
        change: InstanceChange,
    ) -> Result<ChangeOutput> {
        match change {
            InstanceChange::Scene(change) => {
                submit(change);
                Ok(ChangeOutput::default())
            }
            InstanceChange::CreateView(creation_info) => {
                let mut output = self.present_view(instance, &creation_info)?;
                DesktopEffect::Measure(instance.into()).mark();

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
                self.hide_view(view_path)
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
        if let Some(instance) = self.aggregates.instances.get_mut(&view_path.instance) {
            match change {
                ViewChange::Resize(_extends) => {
                    // Resize isn't supported yet.
                    todo!("View Resizes aren't supported yet");
                }
                ViewChange::SetTitle(title) => {
                    debug!("Setting title: {title}");
                    instance.set_view_title(view_path.view, title)?;
                }
                ViewChange::SetCursor(cursor) => {
                    debug!("Setting cursor: {cursor}");
                    instance.set_view_cursor(view_path.view, cursor)?;
                }
                ViewChange::SetImeArea(area) => {
                    instance.set_view_ime_area(view_path.view, area)?;
                }
            }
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
            .hierarchy
            .project_of_target(&instance.into());
        let command = match &request {
            ConfigurationRequest::Add { target, name } => {
                let Some(anchor) = self
                    .aggregates
                    .hierarchy
                    .slot_content_of_target(&instance.into())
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
                            None => self.aggregates.hierarchy.launcher_of_instance(instance),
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
                let launcher = self.aggregates.hierarchy.launcher_of_instance(instance);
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
                let launcher = self.aggregates.hierarchy.launcher_of_instance(instance);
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
        let focused = self.focused_target()?;
        let project = self.aggregates.hierarchy.project_of_target(&focused);
        self.aggregates
            .configuration
            .project(project)
            .map(|_| project)
    }

    fn focused_launcher(&self) -> Option<LaunchProfileId> {
        let focused = self.focused_target()?;
        let launcher = self.aggregates.hierarchy.launcher_of_target(&focused)?;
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
            .get(&instance)
            .and_then(|presenter| presenter.primary_view_id())
        {
            targets.push(DesktopTarget::view(instance, view));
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
