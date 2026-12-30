use std::fmt;

use anyhow::{Context, Result};
use log::{debug, error, warn};
use serde_json::json;

use super::change::set_focus;
use super::change::{
    Changes, ConfigurationChange, DesktopChange, InstancePresentation, ToggleFullScreenModeTarget,
};
use super::effects::DesktopEffect;
use super::selection::Selection;
use super::{
    ConfigurationCommand, DesktopCommand, DesktopSystem, DesktopTarget, FocusIntent,
    InstanceOrigin, KeyboardFocusReason, McpActivation, Planned, RunningInstances,
    SelectionOperation, StartInstance, ZoomLevel, view_size,
};
use crate::controls::{
    InstanceOperations, LauncherParts, ProjectOperations, ProjectParts, SlotControl, slot_content,
};
use crate::instance_store::InstanceKind;
use crate::policy::when::{self, ResizingWindow, TogglingFullScreen, Ungrouping};
use crate::projects::{
    DEFAULT_NEW_LAUNCHER_NAME, DEFAULT_NEW_PROJECT_NAME, LaunchProfile, LaunchProfileId,
    NamedProject, ProjectId, ProjectSlot, RuntimeConfiguration, SlotAssignment, SlotContent,
    SlotPosition,
};
use crate::security::{self, ConfiguringMcp, ResizingPanels};

use massive_applications::prelude::*;
use massive_applications::{
    ConfigurationRequest, ConfigurationTarget, CreationMode, InstanceChange, InstanceId,
    InstanceParameters, InstanceSubmission, SlotShift, ViewChange, ViewCreationInfo, ViewRole,
};
use massive_geometry::SizePx;
use massive_instances::{InstanceManager, InstanceRoot, ViewPath};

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
                    origin,
                    instance,
                    root,
                    kind,
                    focus,
                } = *start;
                let (launcher, parameters, originator) = match origin {
                    // An instance an agent starts names its launcher, so it does not appear next
                    // to, or animate out of, the instance the user works in, which may lie outside
                    // the agent's MCP root.
                    InstanceOrigin::Launcher(launcher) => {
                        let parameters = &self.aggregates.configuration[launcher].params;
                        (launcher, parameters, None)
                    }
                    InstanceOrigin::Instance(originator) => {
                        let state = &self.aggregates.instances[originator];
                        (state.launcher(), &state.parameters, Some(originator))
                    }
                };
                let parameters = match kind {
                    InstanceKind::Primary => parameters.clone(),
                    InstanceKind::Assistant => InstanceParameters::default(),
                };
                // It stands right of the originator.
                let siblings = self.aggregates.instances.of_launcher(launcher);
                let position = originator.map_or(0, |originator| {
                    let index = siblings.iter().position(|&sibling| sibling == originator);
                    index.expect("an instance is among those of its launcher") + 1
                });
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
                    // title bar, not at the default size, so it must start at that size or
                    // its first frames render panel-sized and reflow on Resized
                    // (ADR 0014, ADR 0019).
                    let initial_size_px = view_size(
                        kind.initial_full_screen_mode(
                            self.aggregates.configuration[launcher].full_screen_mode,
                        ),
                        self.default_view_size,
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
                        position,
                        originator,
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
                        Some(DesktopTarget::Instance(instance)),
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
            Some(DesktopTarget::Project(project)) => Some(project),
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
            Some(DesktopTarget::Launcher(launcher))
                if !self.aggregates.instances.of_launcher(launcher).is_empty() =>
            {
                changes <<= DesktopChange::ToggleFullScreenMode(
                    ToggleFullScreenModeTarget::Launcher(launcher),
                );
            }
            Some(DesktopTarget::Instance(instance) | DesktopTarget::View(instance, _)) => {
                // An assistant toggles its own temporary mode; a base
                // instance toggles its launcher's mode (ADR 0014).
                let state = &self.aggregates.instances[instance];
                let toggle = match state.kind() {
                    InstanceKind::Assistant => {
                        ToggleFullScreenModeTarget::AssistantInstance(instance)
                    }
                    InstanceKind::Primary => ToggleFullScreenModeTarget::Launcher(state.launcher()),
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
                self.present_instance(*presentation);
            }
            DesktopChange::HideInstance(instance) => {
                self.hide_instance(instance)?;
            }
            DesktopChange::SetFocus { target } => {
                self.focus(target)?;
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
                match target {
                    ToggleFullScreenModeTarget::Launcher(launcher) => {
                        self.toggle_launcher_full_screen_mode(launcher);
                    }
                    ToggleFullScreenModeTarget::AssistantInstance(instance) => {
                        self.toggle_assistant_full_screen_mode(instance);
                    }
                }
                // The live mode toggle is a configuration change the caller
                // persists (ADR 0013; 0014).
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
                self.control.set_window_size(window_state.inner_size);
                // Only instances in Full Screen Mode follow the window size (ADR 0014, ADR 0019).
                //
                // Looking at every instance to find them is an accepted exception to the incremental
                // work AGENTS.md asks for. Avoiding it needs a stored set of these instances.
                self.update_all_view_sizes();
                DesktopEffect::UpdateDesiredCamera.mark();
            }
            DesktopChange::ToggleWindowFullScreen => {
                // The handling decides the requested state from the recorded live state. The window
                // reports its new state only after the host set it, so a second toggle in the same
                // transaction marks the same effect and asks for the same state.
                DesktopEffect::SetWindowFullScreen.mark();
            }
            DesktopChange::ResizeAll(size_px) => {
                self.default_view_size = size_px;
                self.control.set_slot_extent(self.slot_extent());
                self.update_all_view_sizes();
            }
            DesktopChange::ForwardEvents(transitions) => {
                // The forwarded transitions may move the pointer focus, which the hover outline
                // marks.
                DesktopEffect::UpdateHover.mark();
                let commands = self.forward_event_transitions(transitions)?;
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
                let in_focused_matrix = self.project_holding_selection().is_some_and(|holding| {
                    project_change.touched_projects().contains(&holding)
                        || ungrouped == Some(SlotContent::Project(holding))
                });
                if in_focused_matrix {
                    // Navigation remembers a column of the focused slot's matrix for vertical
                    // steps. The change may move the focused slot, so the column is forgotten.
                    self.navigation_state.commit_column_affinity(None);
                    if !project_change.keeps_selection() {
                        self.set_selection(Selection::default());
                    }
                }
                DesktopEffect::PersistConfiguration.mark();
                return self.apply_project_change(project_change);
            }
        }

        Ok(ChangeOutput::default())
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
        self.apply_configuration_change(change)?;
        Ok(ChangeOutput::default())
    }

    /// Applies `change` to the configuration, and with it to the controls.
    fn apply_configuration_change(&mut self, change: ConfigurationChange) -> Result<()> {
        match change {
            ConfigurationChange::AssignSlot {
                parent,
                slot,
                assignment,
            } => {
                let target = assignment.content();
                self.aggregates
                    .configuration
                    .assign_slot(parent, slot, assignment);
                self.add_slot_content(target);
            }
            ConfigurationChange::ClearSlot { slot } => {
                if let Some(content) = self.aggregates.configuration.content_at(slot) {
                    self.move_focus_out_of(content.target(), slot.project.into())?;
                    self.check_not_focused(content.target())?;
                    // Everything below the content goes with its control.
                    drop(self.project_control_mut(slot.project).take_slot(content));
                }
                let removed = self.aggregates.configuration.clear_slot(slot);
                for content in removed.content {
                    match content {
                        SlotContent::Launcher(_) => {}
                        SlotContent::Project(project) => {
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
                    let content = self
                        .aggregates
                        .configuration
                        .content_at(dest)
                        .expect("the moved content sits in the destination slot");
                    if source.project == dest.project {
                        self.sync_slot_position(content);
                    } else {
                        let moved = self.project_control_mut(source.project).take_slot(content);
                        self.project_control_mut(dest.project)
                            .insert_slot(dest.position, moved);
                    }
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
                let mut group = self
                    .aggregates
                    .new_project_control(project, self.slot_extent());
                let configuration = &self.aggregates.configuration;
                let (_, first_content) = configuration
                    .first_slot(project)
                    .expect("a grouping takes slots");
                let first_slot = self
                    .control
                    .project(slots.project, configuration)
                    .and_then(|parent| parent.slot(first_content))
                    .expect("the parent still shows the grouped slots")
                    .layout_item();
                self.control
                    .move_headers_on(slots.project, first_slot, configuration);
                let parent = self
                    .control
                    .project_mut(slots.project, configuration)
                    .expect("the project of grouped slots has a control");
                for (position, content) in configuration.ordered_slots_of(project) {
                    group.insert_slot(position, parent.take_slot(content));
                }
                group.animate_in_with(first_slot);
                parent.insert_slot(position_of(project, configuration), group);
            }
            ConfigurationChange::Ungroup { slot } => {
                let project = self
                    .aggregates
                    .configuration
                    .child_project_at(slot.project, slot.position)
                    .expect("an ungrouped slot holds a project");
                let (_, first_content) = self
                    .aggregates
                    .configuration
                    .first_slot(project)
                    .expect("an ungrouped project holds slots");
                let first_slot = self
                    .control
                    .project(project, &self.aggregates.configuration)
                    .and_then(|ungrouped| ungrouped.slot(first_content))
                    .expect("the ungrouped project still shows its slots")
                    .layout_item();
                // Before the configuration changes, because the ungrouped slots would then count as
                // other content of the parent, and its header would not move.
                self.control.move_headers_on(
                    slot.project,
                    first_slot,
                    &self.aggregates.configuration,
                );
                self.aggregates.configuration.ungroup_slot(slot);
                let configuration = &self.aggregates.configuration;
                let parent = self
                    .control
                    .project_mut(slot.project, configuration)
                    .expect("the project of an ungrouped slot has a control");
                let mut ungrouped = parent
                    .take_slot(project.into())
                    .downcast::<ProjectParts>()
                    .expect("an ungrouped slot holds a project");
                // Ungrouping runs from the inside out. The header of a deeper project then covers
                // those of the projects around it, so each fade goes on when the next one starts.
                let nesting_depth = configuration.project_depth(slot.project) + 1;
                ungrouped
                    .content
                    .fade_out_header_on(first_slot, nesting_depth);
                // From the last one, because taking a slot renumbers those behind it.
                while let Some(last) = ungrouped.children.len().checked_sub(1) {
                    let slot = ungrouped.children.take(last.into());
                    let position = position_of(slot_content(&*slot), configuration);
                    parent.insert_slot(position, slot);
                }
                self.move_focus_out_of(project.into(), slot.project.into())?;
                self.check_not_focused(project.into())?;
                self.navigation_state.forget_focus_slot(project);
                DesktopEffect::RefreshColumnCount(project).mark();
            }
            ConfigurationChange::SwapSlots { parent, a, b } => {
                self.aggregates.configuration.swap_slots(parent, a, b);
                self.sync_slot_positions(parent, [a, b]);
            }
            ConfigurationChange::RelocateSlots { parent, moves } => {
                self.aggregates.configuration.relocate_slots(parent, &moves);
                self.sync_slot_positions(parent, moves.iter().map(|slot_move| slot_move.to));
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

    /// Shows `content` where the configuration places it now. It stays in its project.
    fn sync_slot_position(&mut self, content: SlotContent) {
        let slot = self
            .aggregates
            .configuration
            .slot_of_content(content)
            .expect("moved content sits in a slot");
        self.project_control_mut(slot.project)
            .set_slot_position(content, slot.position);
    }

    /// Shows the contents that the configuration now has at `positions` of `project` there.
    fn sync_slot_positions(
        &mut self,
        project: ProjectId,
        positions: impl IntoIterator<Item = SlotPosition>,
    ) {
        let configuration = &self.aggregates.configuration;
        let control = self
            .control
            .project_mut(project, configuration)
            .expect("a project whose slots move has a control");
        for position in positions {
            if let Some(content) = configuration.content_at((project, position)) {
                control.set_slot_position(content, position);
            }
        }
    }

    /// Adds the control of `content`, which was assigned to a slot, to the project of that slot.
    fn add_slot_content(&mut self, content: SlotContent) {
        let slot_extent = self.slot_extent();
        let configuration = &self.aggregates.configuration;
        let slot = configuration
            .slot_of_content(content)
            .expect("added content sits in a slot");
        let control: Box<SlotControl> = match content {
            SlotContent::Launcher(launcher) => LauncherParts::assemble(
                launcher,
                &configuration[launcher].name,
                McpActivation::of(slot.project, configuration),
                slot_extent,
            )
            .into(),
            SlotContent::Project(project) => self
                .aggregates
                .new_project_control(project, slot_extent)
                .into(),
        };
        self.project_control_mut(slot.project)
            .insert_slot(slot.position, control);
    }

    /// Applies what an instance submitted.
    ///
    /// Stops the instance when it asks for a view that the desktop does not support, or names one
    /// that is not shown, so that a faulty application cannot end the others.
    fn apply_instance_submission(
        &mut self,
        instance: InstanceId,
        submission: InstanceSubmission,
        instance_manager: &InstanceManager,
    ) -> Result<ChangeOutput> {
        let (changes, pacing) = submission.into_parts();
        let mut output = ChangeOutput::default();
        // An application may still ask for a view after its instance was stopped.
        let is_present = self.is_present(&instance);
        let mut view_refusal = None;

        for change in changes.release() {
            match change {
                InstanceChange::Scene(change) => submit(change),
                InstanceChange::Configuration(request) => {
                    output.combine(self.apply_configuration_request(instance, request)?);
                }
                // The instance is gone or stops, so what it wants from its views does not matter.
                InstanceChange::CreateView(_)
                | InstanceChange::DestroyView(_)
                | InstanceChange::View(..)
                    if !is_present || view_refusal.is_some() => {}
                InstanceChange::CreateView(creation_info) => {
                    match self.present_view(instance, &creation_info, instance_manager) {
                        Ok(()) => {
                            output.changes +=
                                self.focus_change_for_new_view(instance, &creation_info)
                        }
                        Err(refusal) => view_refusal = Some(refusal),
                    }
                }
                InstanceChange::DestroyView(view) => {
                    let target = DesktopTarget::View(instance, view);
                    self.move_focus_out_of(target, instance.into())?;
                    self.check_not_focused(target)?;
                    view_refusal = self.hide_view((instance, view).into()).err();
                }
                InstanceChange::View(view, change) => {
                    view_refusal = self
                        .apply_view_change((instance, view).into(), change)
                        .err();
                }
            }
        }

        if let Some(refusal) = view_refusal {
            error!("Stopping {instance:?}, because its view request was refused: {refusal:#}");
            output.changes += self.plan(DesktopCommand::StopInstance(instance))?;
        }
        self.set_instance_pacing(instance, pacing);
        Ok(output)
    }

    /// Returns the change that moves the focus from an instance to its new primary view, if the
    /// instance has the focus itself.
    ///
    /// It is a follow-up change, so that the focus transition (and its navigation-affinity reset)
    /// flows through change application like every other focus change.
    fn focus_change_for_new_view(&self, instance: InstanceId, view: &ViewCreationInfo) -> Changes {
        match (self.keyboard_focus.focused(), &view.role) {
            (Some(DesktopTarget::Instance(focused)), ViewRole::Primary) if focused == instance => {
                set_focus(
                    Some(DesktopTarget::View(instance, view.id)),
                    KeyboardFocusReason::PromotePrimaryView,
                )
            }
            _ => Changes::Empty,
        }
    }

    /// Applies what an application changed about its view.
    ///
    /// Fails when the instance does not show the view.
    fn apply_view_change(&mut self, view_path: ViewPath, change: ViewChange) -> Result<()> {
        let ViewPath { instance, view } = view_path;
        self.instance_control_mut(instance)
            .apply_view_change(view, change)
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
                    parent,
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
                            None => self.aggregates.instances[instance].launcher(),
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
                let launcher = self.aggregates.instances[instance].launcher();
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
                let launcher = self.aggregates.instances[instance].launcher();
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
}

fn position_of(
    content: impl Into<SlotContent>,
    configuration: &RuntimeConfiguration,
) -> SlotPosition {
    configuration
        .slot_of_content(content)
        .expect("content that is shown sits in a slot")
        .position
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
