use anyhow::Result;
use anyhow::bail;
use log::warn;

use massive_applications::{InstanceId, ViewCreationInfo, ViewRole};
use massive_geometry::{Transform, Vector3};
use massive_layout::Placement;
use massive_renderer::RenderPacing;

use super::change::InstancePresentation;
use super::effects::DesktopEffect;
use super::selection::Selection;
use super::{DesktopLayoutState, DesktopTarget, FocusableTarget, LayoutContext};
use crate::instance_manager::{InstanceManager, ViewPath};
use crate::instance_presenter::InstancePresenter;
use crate::instance_store::InstanceState;
use crate::projects::{LaunchProfileId, matrix_area_placement};
use crate::view_state::ViewState;

use super::DesktopSystem;

#[derive(Debug)]
pub struct OriginationDetails {
    pub insertion_pos: usize,
    pub initial_center_translation: Option<Vector3>,
}

impl DesktopSystem {
    /// Adds a started instance to its launcher, which fades out behind it.
    pub fn present_instance(&mut self, presentation: InstancePresentation) -> Result<()> {
        let InstancePresentation {
            launcher: launcher_id,
            position,
            initial_center_translation,
            instance,
            root,
            parameters,
            kind,
        } = presentation;
        let mcp_activation = self.mcp_activation(
            self.aggregates
                .topology()
                .project_of_target(FocusableTarget::Launcher(launcher_id)),
        );
        let launcher = self
            .aggregates
            .launchers
            .get(&launcher_id)
            .expect("Launcher not found");
        let launcher_name = self
            .aggregates
            .configuration
            .launcher(launcher_id)
            .expect("Launcher not found")
            .name
            .clone();

        let presenter = InstancePresenter::new(
            instance,
            initial_center_translation,
            root,
            launcher.location(),
            kind,
            &launcher_name,
            mcp_activation,
            self.aggregates.instance_title_bar_metrics,
        );

        self.aggregates
            .instance_presenters
            .insert(instance, presenter)?;
        self.aggregates.instances.insert(
            instance,
            position,
            InstanceState {
                launcher: launcher_id,
                parameters,
                full_screen: kind.into(),
                pacing: RenderPacing::default(),
                view: None,
            },
        );
        let hierarchy = &mut self.aggregates.hierarchy;
        hierarchy.insert_at(launcher_id.into(), position, instance.into())?;
        // ADR 0019: The title bar exists with the instance, ahead of its view.
        hierarchy.add(instance.into(), DesktopTarget::title_bar(instance))?;
        DesktopEffect::Measure(launcher_id.into()).mark();

        // Architecture: This should be a kind of rule applied implicitly.
        // Inform the launcher to fade out.
        self.aggregates
            .launchers
            .get_mut(&launcher_id)
            .expect("Launcher not found")
            .fade_out();

        self.aggregates.debug_assert_structure_matches();
        Ok(())
    }

    pub fn get_origination_details(
        &self,
        launcher: LaunchProfileId,
        originator: InstanceId,
    ) -> OriginationDetails {
        let originating_presenter = self.aggregates.instance_presenters.get(&originator);

        let initial_center_translation =
            originating_presenter.map(|presenter| presenter.target_transform().translate);

        let instances = self.aggregates.instances.of_launcher(launcher);

        let insertion_pos = instances
            .iter()
            .position(|i| *i == originator)
            .map(|i| i + 1)
            .unwrap_or(instances.len());

        OriginationDetails {
            insertion_pos,
            initial_center_translation,
        }
    }

    /// Removes a stopped instance. Its launcher fades back in when it was the last one there.
    pub fn hide_instance(
        &mut self,
        instance: InstanceId,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        let launcher = self.aggregates.instances[instance].launcher;
        self.move_focus_out_of(
            instance.into(),
            FocusableTarget::Launcher(launcher),
            instance_manager,
        )?;
        self.remove_target(&instance.into())?;
        self.aggregates.instance_presenters.remove(&instance)?;
        self.aggregates.instances.remove(instance);

        if self.aggregates.instances.of_launcher(launcher).is_empty() {
            self.aggregates
                .launchers
                .get_mut(&launcher)
                .expect("Launcher not found")
                .fade_in();
        }

        self.aggregates.debug_assert_structure_matches();
        Ok(())
    }

    /// Shows the view the application of `instance` created. It fails when the instance shows one
    /// already.
    pub fn present_view(
        &mut self,
        instance: InstanceId,
        view_creation_info: &ViewCreationInfo,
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
        self.aggregates
            .instance_presenters
            .get_mut(&instance)
            .expect("a running instance has a presenter")
            .present_view(view_creation_info.size());
        self.aggregates
            .hierarchy
            .add(instance.into(), DesktopTarget::view(instance, view))?;
        DesktopEffect::Measure(instance.into()).mark();

        self.aggregates.debug_assert_structure_matches();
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
        let target = FocusableTarget::View(instance, view);
        if !self.aggregates.topology().exists(target) {
            bail!("Invalid view: The instance does not show it");
        }

        // Feature: this should initiate a disappearing animation?
        self.move_focus_out_of(target, instance.into(), instance_manager)?;
        self.remove_target(&target.into())?;
        self.aggregates
            .instances
            .get_mut(instance)
            .expect("the instance was found above")
            .view = None;
        self.aggregates
            .instance_presenters
            .get_mut(&instance)
            .expect("a running instance has a presenter")
            .set_view_title("");

        self.aggregates.debug_assert_structure_matches();
        Ok(())
    }

    /// The hover outline follows pointer focus, or keyboard focus during keyboard navigation. A
    /// selection beyond the focused slot widens the keyboard focus's outline to the selection
    /// (ADR 0025).
    pub fn hover_placement(&self) -> Option<Placement<Transform, 2>> {
        if self.event_router.pointer_focus().is_none()
            && let Some(focused) = self.keyboard_focus.hover_outline_focus()
            && let Some(placement) = selection_outline(
                &self.selection,
                &self.layout_state,
                focused,
                &self.aggregates.layout_context(self.layout_inputs()),
            )
        {
            return Some(placement);
        }
        let target = self.hover_target()?;
        match &target {
            DesktopTarget::Project(..)
            | DesktopTarget::Launcher(_)
            | DesktopTarget::Instance(..) => Some(self.placement(&target)),
            DesktopTarget::Desktop => None,
        }
    }

    fn hover_target(&self) -> Option<DesktopTarget> {
        let target = self.event_router.pointer_focus().cloned().or_else(|| {
            self.keyboard_focus
                .hover_outline_focus()
                .map(DesktopTarget::from)
        })?;

        // The outline marks what a click selects; a view outlines its whole instance (ADR 0019).
        Some(match target.selected_target() {
            FocusableTarget::View(instance, _) => instance.into(),
            target => target.into(),
        })
    }
}

/// Where the outline of the selection around the `focused` target goes, in the coordinates of the
/// layout root. `None` when only the focused slot is selected, so the outline marks the focused
/// target as usual. The hover outline and the camera's framing both read it (ADR 0025, ADR 0032).
pub fn selection_outline(
    selection: &Selection,
    layout_state: &DesktopLayoutState,
    focused: FocusableTarget,
    context: &LayoutContext,
) -> Option<Placement<Transform, 2>> {
    if !selection.is_extended() {
        return None;
    }
    let (project, rect) = selection.selected_rect(focused, &context.into())?;
    matrix_area_placement(project, rect, layout_state, context)
}
