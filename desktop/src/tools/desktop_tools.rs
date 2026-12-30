//! The desktop as a tool provider (ADR 0036).
//!
//! It binds a tool connection to the MCP root that covers its target, carries out the desktop's
//! tools, and checks the calls the tool host forwards to instances. `docs/mcp-desktop-tools.md`
//! specifies every tool, and [`schema`] holds the types an agent sees.

mod schema;

use std::sync::LazyLock;

use log::{info, warn};
use serde::Serialize;
use serde_json::Value;

use massive_applications::{
    AccessScope, AccessScopes, InstanceId, McpId, ToolArguments, ToolDeclaration, ToolError,
    ToolErrorCode, ToolName, decode_arguments, encode_result, mcp_id,
};
use massive_protocol::Target;
use massive_protocol::tools::v1::ToolDescription;

use self::schema::*;
use super::{ApplicationTool, error_code};
use crate::desktop_system::{
    ConfigurationCommand, DesktopCommand, DesktopSystem, FocusIntent, InstanceOrigin,
    RunningInstances, StartInstance,
};
use crate::instance_store::InstanceKind;
use crate::projects::{
    FullScreenMode, LaunchProfile, LaunchProfileId, NamedProject, ProjectId, ProjectSlot,
    ProjectSlots, SlotAssignment, SlotContent, SlotPosition,
};
use crate::security::{
    self, CallingTool, ConnectingToTarget, CreatingLauncher, ForwardingCall, NamingSlot,
    NamingTarget,
};

/// The MCP root a tool connection is bound to, and the tools its access scopes grant.
#[derive(Debug)]
pub struct ToolConnectionRoot {
    pub root: ProjectId,
    pub tools: Vec<ToolDescription>,
}

/// How the desktop carries out a tool call: answered from its state, or by a command that the
/// desktop loop runs before it answers.
#[derive(Debug)]
pub enum ToolCallPlan {
    /// The call is answered from the desktop's state.
    Answer(Result<Value, ToolError>),
    /// The desktop loop issues `command` like a key press would, and then answers the call with
    /// `result`.
    Issue {
        command: DesktopCommand,
        result: Value,
    },
}

/// A checked call of an application's tool, which goes to `instance`. `arguments` lack the
/// `instance_id` that routed it.
#[derive(Debug)]
pub struct InstanceCall {
    pub instance: InstanceId,
    pub tool: McpId,
    pub arguments: ToolArguments,
}

/// The desktop's tools over the desktop state they read. The desktop system plans and carries out
/// the commands a tool issues, so this view only reads.
#[derive(Debug)]
pub struct DesktopTools<'a> {
    system: &'a DesktopSystem,
}

impl<'a> DesktopTools<'a> {
    pub fn new(system: &'a DesktopSystem) -> Self {
        Self { system }
    }

    /// Binds a tool connection to the MCP root that covers `target`, or `None` to decline it.
    pub fn bind_connection(&self, target: &Target) -> Option<ToolConnectionRoot> {
        let configuration = self.system.configuration();
        let target_project = self.target_project(target);
        let covering_mcp_root =
            target_project.and_then(|project| configuration.mcp_root_of(project));
        match security::connecting_to_target(covering_mcp_root.is_some()) {
            ConnectingToTarget::Bind => {}
            ConnectingToTarget::Decline => {
                // The client gets the same answer in both cases, so only the log tells the user
                // which one it was. `{:?}` escapes line breaks in the client's text.
                match target_project {
                    Some(project) => info!(
                        "Declined a tool connection: no MCP root covers {target:?} in the project \
                         {:?}",
                        configuration[project].name
                    ),
                    None => warn!(
                        "Declined a tool connection: {target:?} names nothing on this desktop"
                    ),
                }
                return None;
            }
        }
        let root = covering_mcp_root.expect("a bound target lies in an MCP root");
        Some(ToolConnectionRoot {
            root,
            tools: self
                .system
                .environment()
                .tool_catalog
                .granted(self.granted_access_scopes(root)),
        })
    }

    /// Plans a call of the tool named `tool` on the MCP root `root`. Every id and slot the call
    /// names is checked before anything happens.
    pub fn call(&self, root: ProjectId, tool: &str, arguments: &ToolArguments) -> ToolCallPlan {
        self.try_call_tool(root, tool, arguments)
            .unwrap_or_else(|error| ToolCallPlan::Answer(Err(error)))
    }

    /// Checks a call of an application's tool on the MCP root `root`. The call may reach the
    /// instance its `instance_id` names, if the MCP root covers it and it runs the application that
    /// declares the tool.
    pub fn forward_call(
        &self,
        root: ProjectId,
        tool: &ApplicationTool,
        mut arguments: ToolArguments,
    ) -> Result<InstanceCall, ToolError> {
        self.allow_scope(root, tool.access_scope, "the tool needs it")?;
        let Some(Value::String(instance_id)) = arguments.remove("instance_id") else {
            return Err(invalid_argument(
                "The argument 'instance_id' names the instance to call.",
            ));
        };
        let instance = self.covered_instance(root, &instance_id)?;
        let runs_declaring_application =
            self.system.instance_application(instance) == tool.application;
        match security::forwarding_call(runs_declaring_application) {
            ForwardingCall::Forward => Ok(InstanceCall {
                instance,
                tool: tool.name.tool(),
                arguments,
            }),
            ForwardingCall::RefuseOtherApplication => Err(invalid_argument(&format!(
                "The instance '{instance_id}' does not provide the tool '{}'.",
                tool.name
            ))),
        }
    }

    fn try_call_tool(
        &self,
        root: ProjectId,
        tool: &str,
        arguments: &ToolArguments,
    ) -> Result<ToolCallPlan, ToolError> {
        let Some((desktop_tool, _, declaration)) =
            DESKTOP_TOOLS.iter().find(|(_, name, _)| name.is(tool))
        else {
            return Err(ToolError {
                code: error_code::UNKNOWN_ID,
                message: format!("No tool is named '{tool}'."),
            });
        };
        self.allow_scope(root, declaration.access_scope, "the tool needs it")?;
        match desktop_tool {
            DesktopTool::Describe => {
                let DescribeParams {} = decode_arguments(arguments)?;
                let description = encode_result(&self.describe_project(root));
                Ok(ToolCallPlan::Answer(Ok(description)))
            }
            DesktopTool::AssignSlot => self.assign_slot(root, decode_arguments(arguments)?),
            DesktopTool::ClearSlot => self.clear_slot(root, decode_arguments(arguments)?),
            DesktopTool::MoveSlot => self.move_slot(root, decode_arguments(arguments)?),
            DesktopTool::PushSlot => self.push_slot(root, decode_arguments(arguments)?),
            DesktopTool::Group => self.group(root, decode_arguments(arguments)?),
            DesktopTool::Ungroup => self.ungroup(root, decode_arguments(arguments)?),
            DesktopTool::StartInstance => self.start_instance(root, decode_arguments(arguments)?),
            DesktopTool::StopInstance => self.stop_instance(root, decode_arguments(arguments)?),
        }
    }

    fn assign_slot(
        &self,
        root: ProjectId,
        params: AssignSlotParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let slot = self.covered_slot(root, &params.slot)?;
        if let ContentSpec::Launcher(spec) = &params.content {
            let sets_params = spec
                .params
                .as_ref()
                .is_some_and(|params| !params.is_empty());
            match security::creating_launcher(sets_params, self.granted_access_scopes(root)) {
                CreatingLauncher::Allow => {}
                CreatingLauncher::RefuseParamsWithoutAct => {
                    return Err(scope_not_granted(
                        AccessScope::Act,
                        "a launcher's params decide what its instances run",
                    ));
                }
            }
        }
        let content = slot_assignment(params.content);
        let id = match content.content() {
            SlotContent::Launcher(launcher) => uuid::Uuid::from(launcher),
            SlotContent::Project(project) => uuid::Uuid::from(project),
        };
        let command = ConfigurationCommand::AssignSlot {
            parent: slot.project,
            slot: slot.position,
            content,
            shift: params.shift.into(),
        };
        Ok(issue(command, &CreatedContent { id: id.to_string() }))
    }

    fn clear_slot(
        &self,
        root: ProjectId,
        params: ClearSlotParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let slot = self.covered_slot(root, &params.slot)?;
        let command = ConfigurationCommand::ClearSlot {
            slot,
            shift: params.shift.into(),
            instances: RunningInstances::Refuse,
        };
        Ok(issue(command, &NoResult {}))
    }

    /// Both slots lie inside one MCP root, and MCP roots never nest, so the moved content holds no
    /// MCP root, and the move cannot nest one inside another.
    fn move_slot(
        &self,
        root: ProjectId,
        params: MoveSlotParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let source = self.covered_slot(root, &params.from)?;
        let dest = self.covered_slot(root, &params.to)?;
        let command = ConfigurationCommand::MoveSlot { source, dest };
        Ok(issue(command, &NoResult {}))
    }

    fn push_slot(
        &self,
        root: ProjectId,
        params: PushSlotParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let slot = self.covered_slot(root, &params.slot)?;
        let command = ConfigurationCommand::PushSlot {
            slot,
            direction: params.direction.into(),
        };
        Ok(issue(command, &NoResult {}))
    }

    /// The planner groups only the assigned slots among the positions, and refuses when none is.
    fn group(&self, root: ProjectId, params: GroupParams) -> Result<ToolCallPlan, ToolError> {
        let project = self.covered_project(root, &params.project_id)?;
        let positions = params
            .positions
            .into_iter()
            .map(|position| self.matrix_slot(project, position))
            .collect::<Result<Vec<_>, _>>()?;
        let new_project = ProjectId::new();
        let command = ConfigurationCommand::Group {
            slots: ProjectSlots { project, positions },
            into_project: NamedProject::new(new_project, params.name),
            focus: FocusIntent::Keep,
        };
        let id = uuid::Uuid::from(new_project).to_string();
        Ok(issue(command, &CreatedContent { id }))
    }

    /// The planner refuses to ungroup the MCP root itself, whose slots would leave the covered
    /// subtree.
    fn ungroup(&self, root: ProjectId, params: UngroupParams) -> Result<ToolCallPlan, ToolError> {
        let project = self.covered_project(root, &params.project_id)?;
        let command = ConfigurationCommand::Ungroup {
            project,
            focus: FocusIntent::Keep,
        };
        Ok(issue(command, &NoResult {}))
    }

    fn start_instance(
        &self,
        root: ProjectId,
        params: StartInstanceParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let launcher = self.covered_launcher(root, &params.launcher_id)?;
        let instance: InstanceId = uuid::Uuid::new_v4().into();
        let command: DesktopCommand = StartInstance {
            origin: InstanceOrigin::Launcher(launcher),
            instance,
            root: None,
            kind: InstanceKind::Primary,
            focus: FocusIntent::Keep,
        }
        .into();
        let id = instance.to_string();
        Ok(issue(command, &CreatedContent { id }))
    }

    fn stop_instance(
        &self,
        root: ProjectId,
        params: StopInstanceParams,
    ) -> Result<ToolCallPlan, ToolError> {
        let instance = self.covered_instance(root, &params.instance_id)?;
        Ok(issue(DesktopCommand::StopInstance(instance), &NoResult {}))
    }

    /// The project that `id` names, when the MCP root `root` covers it.
    fn covered_project(&self, root: ProjectId, id: &str) -> Result<ProjectId, ToolError> {
        let configuration = self.system.configuration();
        let project = uuid::Uuid::parse_str(id)
            .ok()
            .map(ProjectId::from)
            .filter(|&project| configuration.project(project).is_some());
        let covering_mcp_root = project.and_then(|project| configuration.mcp_root_of(project));
        match security::naming_target(covering_mcp_root, root) {
            NamingTarget::Allow => Ok(project.expect("a covered project exists")),
            NamingTarget::RefuseUnknown => Err(unknown_id("project", id)),
        }
    }

    /// The launcher that `id` names, when the MCP root `root` covers it.
    fn covered_launcher(&self, root: ProjectId, id: &str) -> Result<LaunchProfileId, ToolError> {
        let configuration = self.system.configuration();
        let launcher = uuid::Uuid::parse_str(id)
            .ok()
            .map(LaunchProfileId::from)
            .filter(|&launcher| configuration.launcher(launcher).is_some());
        let covering_mcp_root = launcher
            .and_then(|launcher| configuration.project_of_launcher(launcher))
            .and_then(|project| configuration.mcp_root_of(project.id));
        match security::naming_target(covering_mcp_root, root) {
            NamingTarget::Allow => Ok(launcher.expect("a covered launcher exists")),
            NamingTarget::RefuseUnknown => Err(unknown_id("launcher", id)),
        }
    }

    /// The running instance that `id` names, when the MCP root `root` covers it.
    fn covered_instance(&self, root: ProjectId, id: &str) -> Result<InstanceId, ToolError> {
        let instance = uuid::Uuid::parse_str(id).ok().map(InstanceId::from);
        let covering_mcp_root = instance
            .and_then(|instance| self.system.project_of_instance(instance))
            .and_then(|project| self.system.configuration().mcp_root_of(project));
        match security::naming_target(covering_mcp_root, root) {
            NamingTarget::Allow => Ok(instance.expect("a covered instance exists")),
            NamingTarget::RefuseUnknown => Err(unknown_id("instance", id)),
        }
    }

    /// The slot that `slot` names, when the MCP root `root` covers its project.
    fn covered_slot(&self, root: ProjectId, slot: &SlotRef) -> Result<ProjectSlot, ToolError> {
        let project = self.covered_project(root, &slot.project_id)?;
        Ok(ProjectSlot::new(
            project,
            self.matrix_slot(project, slot.position)?,
        ))
    }

    /// `position` as a slot of `project`'s matrix, when it lies inside the matrix.
    fn matrix_slot(
        &self,
        project: ProjectId,
        position: SlotPositionValue,
    ) -> Result<SlotPosition, ToolError> {
        let slot = SlotPosition::new(position.column, position.row);
        let matrix = self.system.configuration()[project].matrix_bounds();
        match security::naming_slot(slot.into(), matrix) {
            NamingSlot::Allow => Ok(slot),
            NamingSlot::RefuseOutsideMatrix => Err(invalid_argument(&format!(
                "The slot ({}, {}) lies outside the project's matrix. A slot lies at most one \
                 column right of and one row below the assigned slots.",
                slot.column, slot.row
            ))),
        }
    }

    fn allow_scope(
        &self,
        root: ProjectId,
        needed: AccessScope,
        because: &str,
    ) -> Result<(), ToolError> {
        match security::calling_tool(self.granted_access_scopes(root), needed) {
            CallingTool::Allow => Ok(()),
            CallingTool::RefuseScopeNotGranted => Err(scope_not_granted(needed, because)),
        }
    }

    /// The project that holds `target`, or `None` when it names nothing.
    fn target_project(&self, target: &Target) -> Option<ProjectId> {
        let configuration = self.system.configuration();
        match target {
            Target::Instance(id) => {
                let instance: InstanceId = uuid::Uuid::parse_str(id).ok()?.into();
                self.system.project_of_instance(instance)
            }
            Target::Path(path) => configuration
                .resolve_launcher_path(ProjectId::ROOT, path)
                .and_then(|launcher| configuration.project_of_launcher(launcher))
                .map(|project| project.id)
                .or_else(|| configuration.resolve_project_path(ProjectId::ROOT, path)),
        }
    }

    fn granted_access_scopes(&self, root: ProjectId) -> &AccessScopes {
        &self.system.configuration()[root]
            .mcp
            .as_ref()
            .expect("a bound tool connection's root is an MCP root")
            .access_scopes
    }

    fn describe_project(&self, project: ProjectId) -> ProjectDescription {
        let configuration = self.system.configuration();
        ProjectDescription {
            id: uuid::Uuid::from(project).to_string(),
            name: configuration[project].name.clone(),
            slots: configuration
                .ordered_slots_of(project)
                .map(|(position, content)| SlotDescription {
                    position: SlotPositionValue {
                        column: position.column,
                        row: position.row,
                    },
                    launcher: match content {
                        SlotContent::Launcher(launcher) => Some(self.describe_launcher(launcher)),
                        SlotContent::Project(_) => None,
                    },
                    project: match content {
                        SlotContent::Project(nested) => Some(self.describe_project(nested)),
                        SlotContent::Launcher(_) => None,
                    },
                })
                .collect(),
        }
    }

    fn describe_launcher(&self, id: LaunchProfileId) -> LauncherDescription {
        let launcher = &self.system.configuration()[id];
        LauncherDescription {
            id: uuid::Uuid::from(id).to_string(),
            name: launcher.name.clone(),
            params: launcher.params.clone(),
            full_screen_mode: launcher.full_screen_mode.into(),
            instances: self
                .system
                .launcher_instances(id)
                .map(|instance| self.describe_instance(instance))
                .collect(),
        }
    }

    fn describe_instance(&self, instance: InstanceId) -> InstanceDescription {
        InstanceDescription {
            id: instance.to_string(),
            kind: match self.system.instance_kind(instance) {
                InstanceKind::Primary => InstanceKindDescription::Primary,
                InstanceKind::Assistant => InstanceKindDescription::Assistant,
            },
            title: self.system.instance_title(instance),
        }
    }
}

/// The new content a `desktop_assign_slot` call describes, with a new id.
fn slot_assignment(content: ContentSpec) -> SlotAssignment {
    match content {
        ContentSpec::Launcher(spec) => SlotAssignment::Launcher {
            id: LaunchProfileId::new(),
            profile: LaunchProfile {
                name: spec.name.into(),
                params: spec.params.map(Into::into).unwrap_or_default(),
                full_screen_mode: spec
                    .full_screen_mode
                    .map_or(FullScreenMode::Regular, Into::into),
            },
        },
        ContentSpec::Project(name) => {
            SlotAssignment::Project(NamedProject::new(ProjectId::new(), name))
        }
    }
}

/// Plans a call whose `command` the desktop loop carries out before it answers with `result` (see
/// `tool_host::IssuedCommand`).
fn issue(command: impl Into<DesktopCommand>, result: &impl Serialize) -> ToolCallPlan {
    ToolCallPlan::Issue {
        command: command.into(),
        result: encode_result(result),
    }
}

/// The answer for an id that names nothing the MCP root covers. It reads the same whether the
/// target does not exist or lies outside the root.
fn unknown_id(kind: &str, id: &str) -> ToolError {
    ToolError {
        code: error_code::UNKNOWN_ID,
        message: format!("No {kind} in the MCP root has the id '{id}'."),
    }
}

fn scope_not_granted(needed: AccessScope, because: &str) -> ToolError {
    ToolError {
        code: error_code::SCOPE_NOT_GRANTED,
        message: format!(
            "The MCP root does not grant the access scope '{}', and {because}.",
            needed.name()
        ),
    }
}

fn invalid_argument(message: &str) -> ToolError {
    ToolError {
        code: ToolErrorCode::INVALID_ARGUMENT,
        message: message.into(),
    }
}

/// The desktop's tools with their names, for the [`ToolCatalog`](super::ToolCatalog).
pub fn declarations() -> impl Iterator<Item = (ToolName, &'static ToolDeclaration)> {
    DESKTOP_TOOLS
        .iter()
        .map(|(_, name, declaration)| (*name, declaration))
}

/// The desktop's tools, declared once, because their schemas never change.
static DESKTOP_TOOLS: LazyLock<Vec<(DesktopTool, ToolName, ToolDeclaration)>> =
    LazyLock::new(desktop_tools);

/// Declares the desktop's tools and joins their names. Their names come from massive itself, so one
/// too long for the limit is a bug of massive.
fn desktop_tools() -> Vec<(DesktopTool, ToolName, ToolDeclaration)> {
    let declarations = [
        (
            DesktopTool::Describe,
            ToolDeclaration::new::<DescribeParams, ProjectDescription>(
                mcp_id!("describe"),
                AccessScope::Observe,
                "Returns the MCP root this connection is bound to and everything it covers: its \
                 slots, nested projects, launchers, and running instances. Ids are valid only \
                 while the desktop runs.",
            ),
        ),
        (
            DesktopTool::AssignSlot,
            ToolDeclaration::new::<AssignSlotParams, CreatedContent>(
                mcp_id!("assign_slot"),
                AccessScope::Organize,
                "Puts a new launcher or a new, empty project into a slot, and returns its id. \
                 Replacing assigned content with shift \"keep\" removes it and its subtree, and is \
                 refused while instances run below it.",
            ),
        ),
        (
            DesktopTool::ClearSlot,
            ToolDeclaration::new::<ClearSlotParams, NoResult>(
                mcp_id!("clear_slot"),
                AccessScope::Organize,
                "Removes a slot's content and its subtree. The slot stays unassigned unless shift \
                 is \"shift\". It is refused while instances run below the content, so stop them \
                 first with desktop_stop_instance.",
            ),
        ),
        (
            DesktopTool::MoveSlot,
            ToolDeclaration::new::<MoveSlotParams, NoResult>(
                mcp_id!("move_slot"),
                AccessScope::Organize,
                "Moves a slot's content to another slot, possibly in another project of the MCP \
                 root. Onto an assigned slot of the same project, it exchanges the two contents.",
            ),
        ),
        (
            DesktopTool::Group,
            ToolDeclaration::new::<GroupParams, CreatedContent>(
                mcp_id!("group"),
                AccessScope::Organize,
                "Wraps assigned slots of one project into a new project, which takes the top-left \
                 slot of their bounding box, and returns its id. Unassigned slots among the \
                 positions are ignored.",
            ),
        ),
        (
            DesktopTool::Ungroup,
            ToolDeclaration::new::<UngroupParams, NoResult>(
                mcp_id!("ungroup"),
                AccessScope::Organize,
                "Moves a nested project's slots into its parent's matrix and removes the project. \
                 An empty project is removed instead. The MCP root itself cannot be ungrouped.",
            ),
        ),
        (
            DesktopTool::StartInstance,
            ToolDeclaration::new::<StartInstanceParams, CreatedContent>(
                mcp_id!("start_instance"),
                AccessScope::Act,
                "Starts a primary instance of a launcher with the launcher's params, and returns \
                 its id. The user's focus stays where it is.",
            ),
        ),
        (
            DesktopTool::StopInstance,
            ToolDeclaration::new::<StopInstanceParams, NoResult>(
                mcp_id!("stop_instance"),
                AccessScope::Act,
                "Stops an instance and ends its application.",
            ),
        ),
        (
            DesktopTool::PushSlot,
            ToolDeclaration::new::<PushSlotParams, NoResult>(
                mcp_id!("push_slot"),
                AccessScope::Organize,
                "Pushes a slot's content one slot in a direction, together with the contents in \
                 its way.",
            ),
        ),
    ];
    declarations
        .into_iter()
        .map(|(tool, declaration)| {
            let name = ToolName::join(McpId::DESKTOP, declaration.tool)
                .expect("the desktop's tool names fit the length limit");
            (tool, name, declaration)
        })
        .collect()
}

/// Which of the desktop's tools a call names, so a call is dispatched by matching it.
#[derive(Debug, Clone, Copy)]
enum DesktopTool {
    Describe,
    AssignSlot,
    ClearSlot,
    MoveSlot,
    PushSlot,
    Group,
    Ungroup,
    StartInstance,
    StopInstance,
}
