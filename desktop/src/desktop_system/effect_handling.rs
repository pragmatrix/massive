//! Handles the effects of a running transaction: dispatches each effect to its handler, and holds
//! the handlers that are not about layout (ADR 0043).

use anyhow::Result;

use super::change::DesktopSystemEffect;
use super::effects::DesktopEffect;
use super::{DesktopSystem, TransactionContext, TransactionEffectsMode};
use crate::arrangement_tree::{Control, current_layout};
use crate::projects::ProjectId;

impl DesktopSystem {
    /// Handles one effect of the running transaction (ADR 0043). The handling marks the effects
    /// that read what it changed, and appends what the host has to do to `system_effects`.
    pub(super) fn handle_effect(
        &mut self,
        effect: DesktopEffect,
        context: &TransactionContext,
        system_effects: &mut Vec<DesktopSystemEffect>,
    ) -> Result<()> {
        match effect {
            DesktopEffect::RefreshColumnCount(project) => self.refresh_column_count_effect(project),
            DesktopEffect::RefreshMcpIndicators(project) => {
                self.refresh_mcp_indicators_effect(project)
            }
            DesktopEffect::ShowZoomLevel => self.show_zoom_level_effect(context.effects_mode),
            DesktopEffect::Layout => {
                let control = &mut self.control;
                current_layout::lay_out(&mut self.resizes, |resizes| control.apply_layout(resizes));
            }
            DesktopEffect::UpdateDesiredCamera => {
                let desired = self.desired_camera();
                self.camera.set_desired(desired);
            }
            DesktopEffect::SynchronizeCamera => self.camera.synchronize(context.camera_mode()),
            DesktopEffect::UpdateHover => self.control.set_hover_outline(self.hover_outline()),
            // The host records the live state before every event, and the window changes it only
            // after the transaction, so handling this twice asks for the same state.
            DesktopEffect::SetWindowFullScreen => system_effects.push(
                DesktopSystemEffect::SetWindowFullScreen(!self.window_state.is_fullscreen),
            ),
            // The roots of one transaction reach the host as one set, so that it closes their
            // connections together.
            DesktopEffect::AnnounceMcpRoot(project) => match system_effects.last_mut() {
                Some(DesktopSystemEffect::McpRootsChanged(roots)) => *roots += project,
                _ => system_effects.push(DesktopSystemEffect::McpRootsChanged(project.into())),
            },
            // A setup transaction replays configuration already on disk and never persists it
            // (ADR 0013).
            DesktopEffect::PersistConfiguration => {
                if context.effects_mode != TransactionEffectsMode::Setup {
                    system_effects.push(DesktopSystemEffect::PersistConfiguration);
                }
            }
        }
        Ok(())
    }

    /// Shows the zoom level indicator for the focused target, except in setup transactions, which
    /// replay state the user did not just change.
    fn show_zoom_level_effect(&mut self, effects_mode: TransactionEffectsMode) {
        if effects_mode != TransactionEffectsMode::Setup
            && let Some((zoom_level, project_depth)) = self.zoom_navigation().focused_zoom_level()
        {
            self.control.show_zoom_level(zoom_level, project_depth);
        }
    }

    /// Refreshes the shared column counts around `project`, whose slots changed, and hands each
    /// changed count to its matrix. The configuration already holds the transaction's changes, so
    /// it names the project's current parent. A project the transaction removed loses its counts,
    /// and the refresh of the project that hosted it updates its former siblings (ADR 0035).
    fn refresh_column_count_effect(&mut self, project: ProjectId) {
        let aggregates = &mut self.aggregates;
        if aggregates.configuration.project(project).is_none() {
            aggregates.shared_column_counts.forget(project);
            return;
        }
        let parent = aggregates
            .configuration
            .slot_of_content(project)
            .map(|slot| slot.project);
        assert!(
            parent.is_some() || project == ProjectId::ROOT,
            "every configured project but the root sits in a slot"
        );
        let changed =
            aggregates
                .shared_column_counts
                .refresh(project, parent, &aggregates.configuration);
        for project in changed {
            let column_count = self
                .aggregates
                .shared_column_counts
                .shared_column_count(project);
            self.project_control_mut(project)
                .set_column_count(column_count);
        }
    }
}
