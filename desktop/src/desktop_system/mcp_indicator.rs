//! The MCP indicators show the user where agents can act through MCP, and what they may do there
//! (ADR 0036). The MCP activation indicator gives every header, launcher, and instance title bar an
//! MCP root covers the colors of [`colors::mcp`]. The MCP access indicator names the access scopes
//! in the MCP root's header.
//!
//! A control takes its indicators when it is created. A configuration change that can change
//! which MCP root covers existing content marks `RefreshMcpIndicators` for a project, and that
//! effect refreshes the indicators of the project's whole subtree.

use massive_geometry::Color;

use crate::controls::{ProjectControl, SlotControl};
use crate::desktop_system::{Aggregates, DesktopSystem};
use crate::instance_store::{InstanceKind, InstanceStore};
use crate::policy::colors;
use crate::projects::{Project, ProjectId, RuntimeConfiguration};

impl DesktopSystem {
    /// Refreshes the indicators of `project` and everything below it. A project the transaction
    /// removed has nothing left to refresh.
    pub(super) fn refresh_mcp_indicators_effect(&mut self, project: ProjectId) {
        if self.aggregates.configuration.project(project).is_none() {
            return;
        }
        let Aggregates {
            configuration,
            instances,
            ..
        } = &self.aggregates;
        let control = self
            .control
            .project_mut(project, configuration)
            .expect("a configured project has a control");
        let mcp_activation = McpActivation::of(project, configuration);
        refresh_project_indicators(control, mcp_activation, configuration, instances);
    }
}

/// Refreshes the indicators of a project and everything below it. `mcp_activation` is the one
/// around the project.
///
/// An MCP root covers its whole subtree, so what holds for a project holds for everything below it.
/// A project that is itself an MCP root activates MCP for its subtree, even when nothing above it
/// does.
fn refresh_project_indicators(
    control: &mut ProjectControl,
    mcp_activation: McpActivation,
    configuration: &RuntimeConfiguration,
    instances: &InstanceStore,
) {
    let project = &configuration[control.id()];
    let mcp_activation = match project.mcp {
        Some(_) => McpActivation::Active,
        None => mcp_activation,
    };
    control.set_header(&project_header_text(project), mcp_activation);
    for slot in control.slots_mut() {
        match slot {
            SlotControl::Project(nested) => {
                refresh_project_indicators(nested, mcp_activation, configuration, instances);
            }
            SlotControl::Launcher(launcher) => {
                launcher.set_mcp_activation(mcp_activation);
                for (instance, control) in launcher.instances_mut() {
                    control
                        .content
                        .set_mcp_activation(mcp_activation, instances[instance].kind());
                }
            }
        }
    }
}

/// Whether MCP is active for a project, a launcher, or an instance, which is the case exactly when
/// an MCP root covers it. Each control picks the colors of its MCP activation indicator from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpActivation {
    Inactive,
    Active,
}

impl McpActivation {
    /// Whether an MCP root covers `project`, and with it everything in its matrix.
    pub fn of(project: ProjectId, configuration: &RuntimeConfiguration) -> Self {
        match configuration.mcp_root_of(project) {
            Some(_) => Self::Active,
            None => Self::Inactive,
        }
    }

    pub fn project_header_background(self) -> Color {
        match self {
            Self::Inactive => colors::project::HEADER_BACKGROUND,
            Self::Active => colors::mcp::PROJECT_HEADER_BACKGROUND,
        }
    }

    pub fn launcher_background(self) -> Color {
        match self {
            Self::Inactive => colors::launcher::BACKGROUND,
            Self::Active => colors::mcp::LAUNCHER_BACKGROUND,
        }
    }

    /// Assistant instances keep a color of their own, inside an MCP root too.
    pub fn instance_title_bar_background(self, kind: InstanceKind) -> Color {
        match (self, kind) {
            (Self::Inactive, InstanceKind::Primary) => {
                colors::instance::PRIMARY_TITLE_BAR_BACKGROUND
            }
            (Self::Inactive, InstanceKind::Assistant) => {
                colors::instance::ASSISTANT_TITLE_BAR_BACKGROUND
            }
            (Self::Active, InstanceKind::Primary) => colors::mcp::PRIMARY_TITLE_BAR_BACKGROUND,
            (Self::Active, InstanceKind::Assistant) => colors::mcp::ASSISTANT_TITLE_BAR_BACKGROUND,
        }
    }
}

/// The text of a project's header: its name, followed by the MCP access indicator when the project
/// is an MCP root, as in `home · MCP observe organize`.
pub fn project_header_text(project: &Project) -> String {
    let name = &project.name;
    let Some(mcp) = &project.mcp else {
        return name.clone();
    };
    let mut text = format!("{name} · MCP");
    for scope in &mcp.access_scopes {
        text.push(' ');
        text.push_str(scope.name());
    }
    text
}
