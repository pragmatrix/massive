use massive_applications::{AccessScope, McpConfiguration, ToolArguments, ToolError};
use massive_protocol::Target;
use massive_protocol::tools::v1::ToolOutcome;

use super::*;
use crate::desktop_system::change::DesktopSystemEffect;
use crate::desktop_system::selection::Selection;
use crate::tools::{DesktopTools, ToolCallPlan, error_code};

use self::tool_client::{connect, receive, send};

/// Makes the project `path` an MCP root that grants `access_scopes`, and returns the transaction's
/// system effects.
pub fn configure_mcp(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    path: &str,
    access_scopes: &[AccessScope],
) -> Result<Vec<DesktopSystemEffect>> {
    let project = system
        .aggregates
        .configuration
        .resolve_project_path(ProjectId::ROOT, path)
        .expect("the project resolves");
    let changes = system.plan(
        ConfigurationCommand::ConfigureMcp {
            project,
            mcp: Some(McpConfiguration {
                access_scopes: access_scopes.iter().copied().collect(),
            }),
        }
        .into(),
    )?;
    Ok(system
        .transact(changes, instance_manager, TransactionEffectsMode::Setup)?
        .effects)
}

/// A tool connection binds to the MCP root that covers its target. A target outside every MCP root
/// is declined like one that does not exist, and a call needs the access scope of its tool
/// (ADR 0036).
#[tokio::test]
async fn a_tool_connection_reaches_only_the_mcp_root_that_covers_its_target() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        let effects = configure_mcp(&mut system, &mut instance_manager, "/labs-a", &[])?;
        assert!(matches!(
            effects.as_slice(),
            [DesktopSystemEffect::McpRootsChanged(_)]
        ));

        let inside = Target::Instance(instance_a.to_string());
        let outside = Target::Instance(instance_b.to_string());
        let missing = Target::Path("/nowhere".into());
        let bound = DesktopTools::new(&system)
            .bind_connection(&inside)
            .expect("labs-a covers instance a");
        assert!(bound.tools.is_empty(), "nothing is granted yet");
        assert!(
            DesktopTools::new(&system)
                .bind_connection(&outside)
                .is_none()
        );
        assert!(
            DesktopTools::new(&system)
                .bind_connection(&missing)
                .is_none()
        );
        assert_eq!(
            DesktopTools::new(&system)
                .bind_connection(&Target::Path("/labs-a/shell-a".into()))
                .map(|bound| bound.root),
            Some(bound.root)
        );

        let refused =
            DesktopTools::new(&system).call(bound.root, "desktop_describe", &ToolArguments::new());
        assert!(matches!(
            refused,
            ToolCallPlan::Answer(Err(ToolError {
                code: error_code::SCOPE_NOT_GRANTED,
                ..
            }))
        ));

        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Observe],
        )?;
        let ToolCallPlan::Answer(Ok(described)) =
            DesktopTools::new(&system).call(bound.root, "desktop_describe", &ToolArguments::new())
        else {
            panic!("observe allows describing");
        };
        let described = described.to_string();
        assert!(described.contains("\"shell-a\""), "{described}");
        assert!(!described.contains("\"shell-b\""), "{described}");

        Ok(())
    })
    .await
}

/// The whole path of a tool connection over a real desktop socket: the connecting, a call answered
/// from the desktop's state, and the closing when the MCP root changes. A target outside every MCP
/// root is declined (ADR 0036).
#[tokio::test]
async fn a_tool_connection_calls_through_the_desktop_socket_and_closes_when_its_root_changes()
-> Result<()> {
    use std::time::Duration;

    use tokio::time;

    use massive_protocol::tools::v1::{ClientMessage, ConnectReply, HostMessage};

    use crate::tools::ToolHost;

    /// Answers the tool host's requests from `system` until `client` is done.
    async fn serve_until<T>(
        tool_host: &mut ToolHost,
        system: &DesktopSystem,
        instances: &InstanceManager,
        client: impl Future<Output = T>,
    ) -> T {
        tokio::pin!(client);
        loop {
            tokio::select! {
                result = &mut client => return result,
                Some(request) = tool_host.next_request() => {
                    let issued = tool_host.answer(request, system, instances);
                    assert!(issued.is_none(), "describing issues no command");
                }
            }
        }
    }

    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Observe],
        )?;
        let directory = tempfile::tempdir()?;
        let socket = directory.path().join("run").join("desktop.sock");
        let mut tool_host = ToolHost::listen(socket.clone())?;

        let (_, declined) = serve_until(
            &mut tool_host,
            &system,
            &instance_manager,
            connect(&socket, "/labs-b"),
        )
        .await;
        assert!(matches!(declined, ConnectReply::Declined { .. }));

        let (mut frames, described) =
            serve_until(&mut tool_host, &system, &instance_manager, async {
                let (mut frames, connected) = connect(&socket, "/labs-a").await;
                let ConnectReply::Connected { tools } = connected else {
                    panic!("labs-a is an MCP root");
                };
                assert_eq!(tools.len(), 1);
                let call = ClientMessage::CallTool {
                    call_id: 7,
                    tool: tools[0].name.clone(),
                    arguments: "{}".into(),
                };
                send(&mut frames, &call).await;
                let result = receive(&mut frames).await;
                (frames, result)
            })
            .await;
        let HostMessage::ToolResult {
            call_id: 7,
            outcome: ToolOutcome::Ok(described),
        } = described
        else {
            panic!("the call succeeds: {described:?}");
        };
        assert!(described.contains("\"shell-a\""), "{described}");

        let effects = configure_mcp(&mut system, &mut instance_manager, "/labs-a", &[])?;
        let [DesktopSystemEffect::McpRootsChanged(changed)] = effects.as_slice() else {
            panic!("reconfiguring an MCP root changes it: {effects:?}");
        };
        tool_host.mcp_roots_changed(changed, &instance_manager);
        // A connection that is not closed would wait forever, so the wait is bounded.
        let closing = time::timeout(Duration::from_secs(5), receive::<HostMessage>(&mut frames))
            .await
            .expect("the desktop closes the connection");
        assert!(matches!(closing, HostMessage::Closing { .. }));

        Ok(())
    })
    .await
}

/// Removing a project that is an MCP root ends the root's tool connections, so the transaction
/// reports the root as changed (ADR 0036).
#[tokio::test]
async fn clearing_a_slot_that_holds_an_mcp_root_reports_the_root_as_changed() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        configure_mcp(&mut system, &mut instance_manager, "/labs-a", &[])?;
        // A removal never quits running processes, so the instance in labs-a stops first.
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::StopInstance(instance_a),
        )?;
        let configuration = &system.aggregates.configuration;
        let labs_a = configuration
            .resolve_project_path(ProjectId::ROOT, "/labs-a")
            .expect("labs-a resolves");
        let (parent, slot) = configuration
            .slot_of_content(labs_a)
            .expect("labs-a sits in a slot");

        let changes = system.plan(
            ConfigurationCommand::ClearSlot {
                parent,
                slot,
                shift: SlotShift::Keep,
                instances: RunningInstances::Refuse,
            }
            .into(),
        )?;
        let effects = system
            .transact(
                changes,
                &mut instance_manager,
                TransactionEffectsMode::Setup,
            )?
            .effects;

        let [DesktopSystemEffect::McpRootsChanged(changed)] = effects.as_slice() else {
            panic!("removing an MCP root changes it: {effects:?}");
        };
        assert!(changed.contains(&labs_a));
        Ok(())
    })
    .await
}

/// A slot tool acts only inside the connection's MCP root. A project outside it is unknown, and a
/// slot far outside a covered matrix is an invalid argument. A call inside it changes the
/// configuration without moving the user's focus (ADR 0036).
#[tokio::test]
async fn a_slot_tool_acts_only_inside_its_mcp_root() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let labs_b = project_at(&system, "/labs-b");
        let assign = |system: &DesktopSystem, project: ProjectId, column: u32| {
            let arguments = serde_json::json!({
                "slot": {
                    "project_id": uuid::Uuid::from(project).to_string(),
                    "position": { "column": column, "row": 0 }
                },
                "content": { "project": "added" }
            });
            DesktopTools::new(system).call(
                labs_a,
                "desktop_assign_slot",
                &tool_arguments(arguments),
            )
        };

        assert_eq!(
            error_code(&system, assign(&system, labs_b, 1)),
            "unknown_id"
        );
        assert_eq!(
            error_code(&system, assign(&system, labs_a, 1000)),
            "invalid_argument"
        );
        let ToolCallPlan::Issue { command, .. } = assign(&system, labs_a, 1) else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;

        assert!(
            system
                .aggregates
                .configuration
                .content_at(labs_a, SlotPosition { column: 1, row: 0 })
                .is_some()
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Instance(instance_a))
        );
        Ok(())
    })
    .await
}

/// A removal never quits running processes, not even with `act`. An agent stops the instances
/// below the content first, and then the removal goes through (ADR 0036).
#[tokio::test]
async fn clearing_a_slot_waits_until_its_instances_are_stopped() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize, AccessScope::Act],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let clear_shell_a = |system: &DesktopSystem| {
            let arguments = serde_json::json!({
                "slot": {
                    "project_id": uuid::Uuid::from(labs_a).to_string(),
                    "position": { "column": 0, "row": 0 }
                }
            });
            DesktopTools::new(system).call(labs_a, "desktop_clear_slot", &tool_arguments(arguments))
        };

        assert_eq!(error_code(&system, clear_shell_a(&system)), "refused");
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::StopInstance(instance_a),
        )?;
        assert!(outcome(&system, clear_shell_a(&system)).is_ok());
        Ok(())
    })
    .await
}

/// Moving onto an assigned slot exchanges the two contents when both lie in one project, so an agent
/// only names where content goes. Contents of two projects are never exchanged (ADR 0036).
#[tokio::test]
async fn moving_onto_an_assigned_slot_swaps_only_within_one_project() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let slot = |project: ProjectId, column: u32| {
            serde_json::json!({
                "project_id": uuid::Uuid::from(project).to_string(),
                "position": { "column": column, "row": 0 }
            })
        };
        let assign =
            serde_json::json!({ "slot": slot(labs_a, 1), "content": { "project": "inner" } });
        let ToolCallPlan::Issue { command, .. } =
            DesktopTools::new(&system).call(labs_a, "desktop_assign_slot", &tool_arguments(assign))
        else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;
        let Some(SlotContent::Project(inner)) = system
            .aggregates
            .configuration
            .content_at(labs_a, SlotPosition { column: 1, row: 0 })
        else {
            panic!("the assigned project sits in the slot");
        };
        let move_slot = |system: &DesktopSystem, from, to| {
            let arguments = serde_json::json!({ "from": from, "to": to });
            DesktopTools::new(system).call(labs_a, "desktop_move_slot", &tool_arguments(arguments))
        };

        let ToolCallPlan::Issue { command, .. } =
            move_slot(&system, slot(labs_a, 0), slot(labs_a, 1))
        else {
            panic!("moving onto an assigned slot of the same project issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;
        assert_eq!(
            system
                .aggregates
                .configuration
                .content_at(labs_a, SlotPosition { column: 0, row: 0 }),
            Some(SlotContent::Project(inner)),
            "the two contents are exchanged"
        );
        let assign_nested =
            serde_json::json!({ "slot": slot(inner, 0), "content": { "project": "nested" } });
        let ToolCallPlan::Issue { command, .. } = DesktopTools::new(&system).call(
            labs_a,
            "desktop_assign_slot",
            &tool_arguments(assign_nested),
        ) else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;
        assert_eq!(
            error_code(&system, move_slot(&system, slot(labs_a, 0), slot(inner, 0))),
            "refused"
        );
        Ok(())
    })
    .await
}

/// A move into another project from an unassigned slot is refused. The planner checks the nesting
/// depth before its refusals, and an agent names the slots, so that check cannot assume an assigned
/// source.
#[tokio::test]
async fn moving_from_an_unassigned_slot_into_another_project_is_refused() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let slot = |project: ProjectId, column: u32| {
            serde_json::json!({
                "project_id": uuid::Uuid::from(project).to_string(),
                "position": { "column": column, "row": 0 }
            })
        };
        let assign =
            serde_json::json!({ "slot": slot(labs_a, 1), "content": { "project": "inner" } });
        let ToolCallPlan::Issue { command, .. } =
            DesktopTools::new(&system).call(labs_a, "desktop_assign_slot", &tool_arguments(assign))
        else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;
        let Some(SlotContent::Project(inner)) = system
            .aggregates
            .configuration
            .content_at(labs_a, SlotPosition { column: 1, row: 0 })
        else {
            panic!("the assigned project sits in the slot");
        };

        let arguments = serde_json::json!({ "from": slot(labs_a, 2), "to": slot(inner, 0) });
        let plan = DesktopTools::new(&system).call(
            labs_a,
            "desktop_move_slot",
            &tool_arguments(arguments),
        );
        assert_eq!(error_code(&system, plan), "refused");
        Ok(())
    })
    .await
}

/// A slot tool changes nothing outside the projects it edits. The user's selection in another
/// project survives, because the change leaves its slots where they are (ADR 0036).
#[tokio::test]
async fn a_slot_tool_leaves_a_selection_in_another_project_alone() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        system.transact(
            set_focus(
                Some(FocusableTarget::Project(labs_a)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ExtendSelection(Direction::Right),
        )?;
        let selected = Selection::from_diagonal(euclid::vec2(1, 0));
        assert_eq!(system.selection, selected, "the selection covers both labs");

        let ToolCallPlan::Issue { command, .. } = assign_project(&system, labs_a, labs_a, 1) else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;

        assert_eq!(system.selection, selected);
        Ok(())
    })
    .await
}

/// An agent that ungroups the project holding the user's selection moves the selected slots, so
/// the selection collapses, even though the agent keeps the focus where it is.
#[tokio::test]
async fn ungrouping_the_project_that_holds_the_selection_collapses_it() -> Result<()> {
    with_desktop_context(async {
        // Re-parenting flies the slot content, which allocates animation time from a frame.
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let ToolCallPlan::Issue { command, result } = assign_project(&system, labs_a, labs_a, 1)
        else {
            panic!("assigning inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;
        let inner = created_project(&result);
        for column in [0, 1] {
            let arguments = serde_json::json!({
                "slot": {
                    "project_id": uuid::Uuid::from(inner).to_string(),
                    "position": { "column": column, "row": 0 }
                },
                "content": { "launcher": { "name": "shell" } }
            });
            let ToolCallPlan::Issue { command, .. } = DesktopTools::new(&system).call(
                labs_a,
                "desktop_assign_slot",
                &tool_arguments(arguments),
            ) else {
                panic!("assigning a launcher inside the MCP root issues a command");
            };
            run(&mut system, &mut instance_manager, command)?;
        }
        let Some(SlotContent::Launcher(first)) = system
            .aggregates
            .configuration
            .content_at(inner, SlotPosition { column: 0, row: 0 })
        else {
            panic!("the first launcher sits in the inner project");
        };
        system.transact(
            set_focus(
                Some(FocusableTarget::Launcher(first)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ExtendSelection(Direction::Right),
        )?;
        assert_eq!(
            system.selection,
            Selection::from_diagonal(euclid::vec2(1, 0)),
            "the selection covers both launchers"
        );

        let arguments = serde_json::json!({ "project_id": uuid::Uuid::from(inner).to_string() });
        let ToolCallPlan::Issue { command, .. } =
            DesktopTools::new(&system).call(labs_a, "desktop_ungroup", &tool_arguments(arguments))
        else {
            panic!("ungrouping inside the MCP root issues a command");
        };
        run(&mut system, &mut instance_manager, command)?;

        assert_eq!(system.selection, Selection::default());
        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A slot tool refuses a call that would change nothing, so an agent never takes a no-op for a
/// success: clearing an unassigned slot, and pushing past the matrix's edge.
#[tokio::test]
async fn a_slot_tool_refuses_a_call_that_would_change_nothing() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let slot = |column: u32| {
            serde_json::json!({
                "project_id": uuid::Uuid::from(labs_a).to_string(),
                "position": { "column": column, "row": 0 }
            })
        };
        let call = |tool: &str, arguments: serde_json::Value| {
            DesktopTools::new(&system).call(labs_a, tool, &tool_arguments(arguments))
        };

        let clear = call("desktop_clear_slot", serde_json::json!({ "slot": slot(1) }));
        assert_eq!(error_code(&system, clear), "refused");
        let push = call(
            "desktop_push_slot",
            serde_json::json!({ "slot": slot(0), "direction": "left" }),
        );
        assert_eq!(error_code(&system, push), "refused");
        Ok(())
    })
    .await
}

/// A launcher's params decide what its instances run, so creating a launcher with params needs
/// `act`. A launcher without params needs only `organize` (ADR 0036).
#[tokio::test]
async fn creating_a_launcher_with_params_needs_act() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let assign_launcher = |launcher: serde_json::Value| {
            let arguments = serde_json::json!({
                "slot": {
                    "project_id": uuid::Uuid::from(labs_a).to_string(),
                    "position": { "column": 1, "row": 0 }
                },
                "content": { "launcher": launcher }
            });
            DesktopTools::new(&system).call(
                labs_a,
                "desktop_assign_slot",
                &tool_arguments(arguments),
            )
        };

        let with_params = assign_launcher(serde_json::json!({
            "name": "shell",
            "params": { "command": "true" }
        }));
        assert_eq!(error_code(&system, with_params), "scope_not_granted");
        assert!(matches!(
            assign_launcher(serde_json::json!({ "name": "shell" })),
            ToolCallPlan::Issue { .. }
        ));
        Ok(())
    })
    .await
}

/// No tool nests projects deeper than the limit, counting what a moved project brings along, so
/// every configuration the desktop saves loads again.
#[tokio::test]
async fn a_slot_tool_refuses_to_nest_projects_beyond_the_limit() -> Result<()> {
    use crate::policy::constants::configuration::MAX_PROJECT_DEPTH;

    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let first = SlotPosition { column: 0, row: 0 };
        let configuration = &mut system.aggregates.configuration;
        // A chain of nested projects below labs-a, down to the deepest allowed level.
        let mut chain = vec![labs_a];
        while configuration.project_depth(*chain.last().unwrap()) < MAX_PROJECT_DEPTH {
            let nested = ProjectId::new();
            let host = *chain.last().unwrap();
            let slot = if host == labs_a {
                SlotPosition { column: 1, row: 0 }
            } else {
                first
            };
            configuration.assign_slot(
                Some(host),
                slot,
                SlotAssignment::Project {
                    id: nested,
                    name: "nested".into(),
                },
            );
            chain.push(nested);
        }
        // A project of height 2 in labs-a, to move into the chain.
        let (outer, inner) = (ProjectId::new(), ProjectId::new());
        let free = SlotPosition { column: 2, row: 0 };
        configuration.assign_slot(
            Some(labs_a),
            free,
            SlotAssignment::Project {
                id: outer,
                name: "outer".into(),
            },
        );
        configuration.assign_slot(
            Some(outer),
            first,
            SlotAssignment::Project {
                id: inner,
                name: "inner".into(),
            },
        );
        let slot = |project: ProjectId, position: SlotPosition| {
            serde_json::json!({
                "project_id": uuid::Uuid::from(project).to_string(),
                "position": { "column": position.column, "row": position.row }
            })
        };
        let move_outer_into = |project: ProjectId| {
            let beside = SlotPosition { column: 1, row: 0 };
            let arguments =
                serde_json::json!({ "from": slot(labs_a, free), "to": slot(project, beside) });
            DesktopTools::new(&system).call(labs_a, "desktop_move_slot", &tool_arguments(arguments))
        };
        let deepest = chain[chain.len() - 1];
        let below_deepest = chain[chain.len() - 2];

        assert_eq!(
            error_code(&system, assign_project(&system, labs_a, deepest, 0)),
            "refused"
        );
        assert!(outcome(&system, assign_project(&system, labs_a, below_deepest, 1)).is_ok());
        // Moved below a project at the limit minus one, `outer` and `inner` would reach one level
        // past it. One level higher, they fit.
        assert_eq!(
            error_code(&system, move_outer_into(below_deepest)),
            "refused"
        );
        assert!(outcome(&system, move_outer_into(chain[chain.len() - 3])).is_ok());
        Ok(())
    })
    .await
}

/// Grouping and starting an instance through a tool leave the user's focus where it is, and each
/// answers with the id of what it created (ADR 0036).
#[tokio::test]
async fn group_and_start_instance_keep_the_users_focus() -> Result<()> {
    with_desktop_context(async {
        // Re-parenting flies the slot content, which allocates animation time from a frame.
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize, AccessScope::Act],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let shell_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let focused = Some(FocusableTarget::Instance(instance_a));

        let start = serde_json::json!({ "launcher_id": uuid::Uuid::from(shell_a).to_string() });
        let ToolCallPlan::Issue {
            command: DesktopCommand::StartInstance(start_instance),
            result,
        } = DesktopTools::new(&system).call(
            labs_a,
            "desktop_start_instance",
            &tool_arguments(start),
        )
        else {
            panic!("starting an instance issues StartInstance");
        };
        let StartInstance {
            launcher,
            instance,
            parameters,
            kind,
            focus,
            ..
        } = *start_instance;
        assert_eq!(created_instance(&result), instance);
        // The tests register no application to spawn, so the instance counts as spawned already.
        let spawned = StartInstance {
            launcher,
            instance,
            root: Some(InstanceRoot::new().0),
            parameters,
            kind,
            focus,
        }
        .into();
        let Planned::Changes(changes) = system.plan_or_refuse(spawned)? else {
            panic!("starting an instance is planned");
        };
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        assert!(system.aggregates.instances.contains_key(&instance));
        assert_eq!(system.keyboard_focus.focused(), focused);

        let group = serde_json::json!({
            "project_id": uuid::Uuid::from(labs_a).to_string(),
            "positions": [{ "column": 0, "row": 0 }],
            "name": "grouped"
        });
        let grouped = carry_out(
            &mut system,
            &mut instance_manager,
            labs_a,
            "desktop_group",
            group,
        )?;
        assert_eq!(
            system
                .aggregates
                .configuration
                .content_at(labs_a, SlotPosition { column: 0, row: 0 }),
            Some(SlotContent::Project(created_project(&grouped)))
        );
        assert_eq!(system.keyboard_focus.focused(), focused);
        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A tool that names an instance reaches only the instances its MCP root covers, and the MCP root
/// itself cannot be ungrouped, because its slots would leave the covered subtree (ADR 0036).
#[tokio::test]
async fn a_tool_that_names_an_instance_reaches_only_covered_instances() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        configure_mcp(
            &mut system,
            &mut instance_manager,
            "/labs-a",
            &[AccessScope::Organize, AccessScope::Act],
        )?;
        let labs_a = project_at(&system, "/labs-a");
        let stop = |instance: InstanceId| {
            let arguments = serde_json::json!({ "instance_id": instance.to_string() });
            DesktopTools::new(&system).call(
                labs_a,
                "desktop_stop_instance",
                &tool_arguments(arguments),
            )
        };
        let ungroup_root =
            serde_json::json!({ "project_id": uuid::Uuid::from(labs_a).to_string() });

        assert_eq!(error_code(&system, stop(instance_b)), "unknown_id");
        assert!(outcome(&system, stop(instance_a)).is_ok());
        let ungroup = DesktopTools::new(&system).call(
            labs_a,
            "desktop_ungroup",
            &tool_arguments(ungroup_root),
        );
        assert_eq!(error_code(&system, ungroup), "refused");
        Ok(())
    })
    .await
}

/// Calls `tool` through a connection bound to `root` and carries out its command as the desktop
/// loop does, and returns the result.
fn carry_out(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    root: ProjectId,
    tool: &str,
    arguments: serde_json::Value,
) -> Result<serde_json::Value> {
    let ToolCallPlan::Issue { command, result } =
        DesktopTools::new(system).call(root, tool, &tool_arguments(arguments))
    else {
        panic!("{tool} issues a command");
    };
    let Planned::Changes(changes) = system.plan_or_refuse(command)? else {
        panic!("{tool}'s command is planned");
    };
    system.transact(changes, instance_manager, TransactionEffectsMode::Setup)?;
    Ok(result)
}

fn tool_arguments(arguments: serde_json::Value) -> ToolArguments {
    serde_json::from_value(arguments).expect("arguments are a JSON object")
}

fn created_id(result: &serde_json::Value) -> uuid::Uuid {
    uuid::Uuid::parse_str(result["id"].as_str().unwrap()).unwrap()
}

fn created_instance(result: &serde_json::Value) -> InstanceId {
    created_id(result).into()
}

fn created_project(result: &serde_json::Value) -> ProjectId {
    created_id(result).into()
}

/// Plans assigning a new, empty project into slot (`column`, 0) of `project`, through a connection
/// bound to `root`.
fn assign_project(
    system: &DesktopSystem,
    root: ProjectId,
    project: ProjectId,
    column: u32,
) -> ToolCallPlan {
    let arguments = serde_json::json!({
        "slot": {
            "project_id": uuid::Uuid::from(project).to_string(),
            "position": { "column": column, "row": 0 }
        },
        "content": { "project": "added" }
    });
    DesktopTools::new(system).call(root, "desktop_assign_slot", &tool_arguments(arguments))
}

fn project_at(system: &DesktopSystem, path: &str) -> ProjectId {
    system
        .aggregates
        .configuration
        .resolve_project_path(ProjectId::ROOT, path)
        .expect("the project resolves")
}

/// What the desktop loop answers for `plan`, without carrying out an issued command.
fn outcome(system: &DesktopSystem, plan: ToolCallPlan) -> Result<serde_json::Value, ToolError> {
    match plan {
        ToolCallPlan::Answer(outcome) => outcome,
        ToolCallPlan::Issue { command, result } => {
            match system
                .plan_or_refuse(command)
                .expect("an issued command plans")
            {
                Planned::Changes(_) => Ok(result),
                Planned::Refused(refusal) => Err(ToolError {
                    code: error_code::REFUSED,
                    message: refusal.to_string(),
                }),
            }
        }
    }
}

fn error_code(system: &DesktopSystem, plan: ToolCallPlan) -> String {
    match outcome(system, plan) {
        Err(ToolError { code, .. }) => code.name().into(),
        Ok(result) => panic!("expected a tool error, found {result}"),
    }
}

/// A tool client on the desktop socket, as `massive-mcp` is one.
pub mod tool_client {
    use std::path::Path;

    use futures::{SinkExt, StreamExt};
    use serde::de::DeserializeOwned;
    use tokio::net::UnixStream;
    use tokio_util::bytes::Bytes;

    use massive_protocol::tools::v1::{self, ConnectReply};
    use massive_protocol::{Connect, Frames, Target, decode, encode, frames};

    pub async fn send(frames: &mut Frames, message: &impl serde::Serialize) {
        frames
            .send(Bytes::from(encode(message).unwrap()))
            .await
            .unwrap();
    }

    pub async fn receive<T: DeserializeOwned>(frames: &mut Frames) -> T {
        decode(&frames.next().await.unwrap().unwrap()).unwrap()
    }

    pub async fn connect(socket: &Path, target: &str) -> (Frames, ConnectReply) {
        let stream = UnixStream::connect(socket).await.unwrap();
        let mut frames = frames(stream);
        let connect = Connect::Tools {
            version: v1::VERSION,
            target: Target::Path(target.into()),
        };
        send(&mut frames, &connect).await;
        let reply = receive(&mut frames).await;
        (frames, reply)
    }
}
