use anyhow::{Result, bail};
use log::warn;

use massive_applications::{InstanceId, ViewCreationInfo, ViewRole};
use massive_geometry::TransformedBox;

use super::change::InstancePresentation;
use super::{DesktopSystem, DesktopTarget, McpActivation};
use crate::arrangement_tree::Control;
use crate::controls::{ApplicationView, InstanceControl};
use crate::instance_manager::{InstanceManager, ViewPath};
use crate::instance_store::InstanceState;
use crate::view_state::ViewState;

impl DesktopSystem {
    /// Adds a started instance to its launcher.
    pub fn present_instance(&mut self, presentation: InstancePresentation) {
        let InstancePresentation {
            launcher,
            position,
            originator,
            instance,
            root,
            parameters,
            kind,
        } = presentation;
        self.aggregates.instances.insert(
            instance,
            position,
            InstanceState::new(launcher, parameters, kind),
        );

        let configuration = &self.aggregates.configuration;
        let project = self
            .aggregates
            .topology()
            .project_of_target(launcher.into());
        let control = InstanceControl::new(
            instance,
            root,
            kind,
            &configuration[launcher].name,
            McpActivation::of(project, configuration),
            self.aggregates.instance_title_bar_metrics,
            self.view_size_of(instance),
        );
        let originator = originator
            .and_then(|originator| {
                self.control
                    .instance(originator, configuration, &self.aggregates.instances)
            })
            .map(|originator| originator.layout_item().to_ref());
        self.launcher_control_mut(launcher)
            .insert_instance(position, instance, control, originator);
    }

    /// Removes a stopped instance. Its launcher fades back in when it was the last one there.
    pub fn hide_instance(
        &mut self,
        instance: InstanceId,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        let launcher = self.aggregates.instances[instance].launcher();
        self.move_focus_out_of(
            instance.into(),
            DesktopTarget::Launcher(launcher),
            instance_manager,
        )?;
        self.check_not_focused(instance.into())?;

        let was_focused = self
            .layout_focus
            .take_if(|focused| *focused == instance)
            .is_some();
        let control = self.launcher_control_mut(launcher);
        control.remove_instance(instance);
        if was_focused {
            control.set_expanded(false);
        }
        self.aggregates.instances.remove(instance);
        Ok(())
    }

    /// Shows the view the application of `instance` created. It fails when the instance shows one
    /// already.
    pub fn present_view(
        &mut self,
        instance: InstanceId,
        view_creation_info: &ViewCreationInfo,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        let Some(state) = self.aggregates.instances.get_mut(instance) else {
            bail!("Instance not found (present_view)");
        };
        if view_creation_info.role != ViewRole::Primary {
            bail!("Only primary views are supported yet");
        }
        if state.view.is_some() {
            bail!("The instance already shows a primary view");
        }

        let view = view_creation_info.id;
        state.view = Some(ViewState::new(view));
        let events = instance_manager.event_sender(instance);
        let view = ApplicationView::new(view, events, view_creation_info.size());
        self.instance_control_mut(instance).show_view(view);
        Ok(())
    }

    /// Removes the view the application destroyed. It fails when the instance does not show it.
    pub fn hide_view(&mut self, path: ViewPath, instance_manager: &InstanceManager) -> Result<()> {
        let ViewPath { instance, view } = path;
        if self.aggregates.instances.get(instance).is_none() {
            warn!("Can't hide view: Instance for view not found");
            // Robustness: Decide if this should return an error.
            return Ok(());
        }
        let target = DesktopTarget::View(instance, view);
        if !self.aggregates.topology().exists(target) {
            bail!("Invalid view: The instance does not show it");
        }

        // Feature: this should initiate a disappearing animation?
        self.move_focus_out_of(target, instance.into(), instance_manager)?;
        self.check_not_focused(target)?;
        self.aggregates
            .instances
            .get_mut(instance)
            .expect("the instance was found above")
            .view = None;
        self.instance_control_mut(instance).remove_view();
        Ok(())
    }

    /// Returns the box that the hover outline marks: the pointer focus, or else the keyboard focus
    /// during keyboard navigation. A selection beyond the focused slot widens the keyboard focus's
    /// outline to the selection (ADR 0025).
    pub fn hover_outline(&self) -> Option<TransformedBox> {
        let target = match self.event_router.pointer_focus() {
            Some(&target) => target,
            None => {
                let focused = self.keyboard_focus.hover_outline_focus()?;
                if let Some(outline) = self.selection_outline(focused) {
                    return Some(outline);
                }
                focused
            }
        };
        // A view is outlined together with its title bar (ADR 0019).
        let outlined = match target {
            DesktopTarget::Desktop => return None,
            DesktopTarget::View(instance, _) => instance.into(),
            DesktopTarget::Project(_) | DesktopTarget::Launcher(_) | DesktopTarget::Instance(_) => {
                target
            }
        };
        let item = self
            .control
            .layout_item_of(outlined, self.aggregates.topology())?;
        Some(item.target_box()?.bounds)
    }

    /// Returns the box of the selection around the `focused` target. `None` when only the focused
    /// slot is selected, so the outline marks the focused target as usual.
    ///
    /// The hover outline and the camera both read it (ADR 0025, ADR 0032).
    pub fn selection_outline(&self, focused: DesktopTarget) -> Option<TransformedBox> {
        if !self.selection.is_extended() {
            return None;
        }
        let (project, rect) = self
            .selection
            .selected_rect(focused, &self.selection_context())?;
        self.control
            .project(project, &self.aggregates.configuration)?
            .matrix_area_box(rect)
    }
}
