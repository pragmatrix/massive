use massive_applications::{AccessScope, McpConfiguration};

use super::rendered_scene::RenderedScene;
use super::*;

#[tokio::test]
async fn a_second_parentless_assign_slot_is_rejected() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system();
        let mut instance_manager = instance_manager(&receiver);

        let changes = system.plan(
            ConfigurationCommand::AssignSlot {
                parent: None,
                slot: SlotPosition::new(0, 0),
                content: SlotAssignment::Project(NamedProject::new(
                    ProjectId::ROOT,
                    projects::ROOT_PROJECT_NAME,
                )),
                shift: SlotShift::default(),
            }
            .into(),
        )?;
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        for id in [ProjectId::ROOT, ProjectId::new()] {
            assert!(
                system
                    .plan(
                        ConfigurationCommand::AssignSlot {
                            parent: None,
                            slot: SlotPosition::new(0, 0),
                            content: SlotAssignment::Project(NamedProject::new(id, "again")),
                            shift: SlotShift::default(),
                        }
                        .into()
                    )
                    .is_err(),
                "a second parentless AssignSlot must be rejected"
            );
        }

        Ok(())
    })
    .await
}

/// Cmd+N inserts between the focused launcher and its right neighbour, which shifts on, and the
/// new launcher takes the focus.
#[tokio::test]
async fn add_launcher_inserts_right_of_the_focused_slot_and_focuses_it() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system_from(
            r#"
                startup "/a"
                launcher a at="0,0"
                launcher b at="1,0"
            "#,
        );
        let mut instance_manager = instance_manager(&receiver);
        for command in projects::to_commands(&system.aggregates.configuration) {
            run(&mut system, &mut instance_manager, command.into())?;
        }
        let at = |column| SlotPosition::new(column, 0);
        let a = system.aggregates.configuration.boot_launcher().unwrap();
        let b = system
            .aggregates
            .configuration
            .content_at((ProjectId::ROOT, at(1)))
            .unwrap();
        system.transact(
            set_focus(
                Some(FocusableTarget::Launcher(a)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::AddLauncher),
        )?;

        let configuration = &system.aggregates.configuration;
        let Some(SlotContent::Launcher(added)) = configuration.content_at((ProjectId::ROOT, at(1)))
        else {
            panic!("a launcher is added right of the focused one");
        };
        assert_ne!(SlotContent::Launcher(added), b);
        assert_eq!(configuration.content_at((ProjectId::ROOT, at(2))), Some(b));
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Launcher(added))
        );

        Ok(())
    })
    .await
}

/// A slot that moves to another project keeps its running instances and the keyboard focus. The
/// launcher is re-parented together with everything below it, not removed and assigned again.
#[tokio::test]
async fn move_slot_across_projects_keeps_instances_and_focus() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let ProjectSlot {
            project: project_a,
            position: slot_a,
        } = system
            .aggregates
            .configuration
            .slot_of_content(launcher_a)
            .unwrap();
        let project_b = system
            .aggregates
            .configuration
            .ordered_slots_of(ProjectId::ROOT)
            .find_map(|(_, content)| match content {
                SlotContent::Project(project) if project != project_a => Some(project),
                _ => None,
            })
            .unwrap();
        let dest = SlotPosition::new(1, 0);

        run(
            &mut system,
            &mut instance_manager,
            ConfigurationCommand::MoveSlot {
                source: ProjectSlot::new(project_a, slot_a),
                dest: ProjectSlot::new(project_b, dest),
            }
            .into(),
        )?;

        assert_eq!(
            system.aggregates.configuration.slot_of_content(launcher_a),
            Some(ProjectSlot::new(project_b, dest))
        );
        assert_eq!(
            system
                .aggregates
                .hierarchy
                .parent(&DesktopTarget::Launcher(launcher_a)),
            Some(&DesktopTarget::matrix(project_b))
        );
        assert_eq!(
            system.aggregates.hierarchy.launcher_of_instance(instance_a),
            launcher_a
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Instance(instance_a))
        );

        Ok(())
    })
    .await
}

/// A project slot that moves into another project carries its own slots and their instances along.
#[tokio::test]
async fn move_slot_across_projects_carries_a_nested_project() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        let hierarchy = &system.aggregates.hierarchy;
        let project_of = |instance| {
            hierarchy.project_of_target(&DesktopTarget::Launcher(
                hierarchy.launcher_of_instance(instance),
            ))
        };
        let (project_a, project_b) = (project_of(instance_a), project_of(instance_b));
        let ProjectSlot {
            project: _,
            position: slot_b,
        } = system
            .aggregates
            .configuration
            .slot_of_content(project_b)
            .unwrap();
        let dest = SlotPosition::new(1, 0);

        run(
            &mut system,
            &mut instance_manager,
            ConfigurationCommand::MoveSlot {
                source: ProjectSlot::new(ProjectId::ROOT, slot_b),
                dest: ProjectSlot::new(project_a, dest),
            }
            .into(),
        )?;

        let hierarchy = &system.aggregates.hierarchy;
        assert_eq!(
            hierarchy.parent(&DesktopTarget::Project(project_b, ProjectPart::Project)),
            Some(&DesktopTarget::matrix(project_a))
        );
        assert_eq!(hierarchy.parent_project_of(project_b), Some(project_a));
        assert_eq!(
            hierarchy.project_of_target(&DesktopTarget::Launcher(
                hierarchy.launcher_of_instance(instance_b)
            )),
            project_b
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Instance(instance_a))
        );

        Ok(())
    })
    .await
}

/// Cmd+G wraps the content of the focused slot into a new project in the content's slot.
/// The content moves into the project together with its running instance. Afterwards, the parent
/// holds only the new project, and the new project has the focus.
#[tokio::test]
async fn group_wraps_the_focused_slot_in_a_new_project_in_its_slot() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let ProjectSlot {
            project: project_a,
            position: slot_a,
        } = system
            .aggregates
            .configuration
            .slot_of_content(launcher_a)
            .unwrap();

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;

        let configuration = &system.aggregates.configuration;
        let Some(SlotContent::Project(group)) = configuration.content_at((project_a, slot_a))
        else {
            panic!("a project takes the grouped content's slot");
        };
        assert_eq!(
            configuration.slot_of_content(launcher_a),
            Some(ProjectSlot::new(group, SlotPosition::new(0, 0)))
        );
        assert_eq!(configuration.ordered_slots_of(project_a).count(), 1);
        assert_eq!(
            system.aggregates.hierarchy.launcher_of_instance(instance_a),
            launcher_a
        );
        assert_eq!(
            system
                .aggregates
                .hierarchy
                .parent(&DesktopTarget::Launcher(launcher_a)),
            Some(&DesktopTarget::matrix(group))
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Project(group))
        );

        Ok(())
    })
    .await
}

/// Grouping a project's first slot leaves the slot's placement relative to its matrix as it was,
/// so layout marks no placement to apply for it. The scene still shows the slot in the group,
/// because the re-parent moves the slot's presenter under the group's matrix, and a setup
/// transaction shows it there at once.
#[tokio::test]
async fn a_grouped_slot_that_keeps_its_placement_is_shown_in_the_group() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let target = DesktopTarget::Launcher(launcher_a);
        let placement_in_matrix = system.layout_state.local_placement(&target);

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        assert_eq!(
            system.layout_state.local_placement(&target),
            placement_in_matrix,
            "the test needs a slot whose placement in its matrix stays the same"
        );

        let mut scene = RenderedScene::default();
        scene.submit(&mut system, frame);
        let shown = scene.world_matrix(system.aggregates.launchers[&launcher_a].location().id());
        let placed = DesktopLayoutState::origin_transform(&system.placement(&target)).to_matrix4();
        assert!(
            shown.abs_diff_eq(placed, 0.001),
            "the scene shows the launcher at {shown:?}, but layout places it at {placed:?}"
        );
        Ok(())
    })
    .await
}

/// Cmd+Shift+G on a project that Cmd+G created gives back exactly what was grouped. The content
/// returns to its slot with its running instance and takes the focus, and the project is gone.
#[tokio::test]
async fn ungroup_reverses_group() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let slot_a = system
            .aggregates
            .configuration
            .slot_of_content(launcher_a)
            .unwrap();
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        let Some(FocusableTarget::Project(group)) = system.keyboard_focus.focused() else {
            panic!("grouping focuses the new project");
        };

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(configuration.slot_of_content(launcher_a), Some(slot_a));
        assert!(configuration.project(group).is_none());
        assert!(
            !system
                .aggregates
                .hierarchy
                .exists(&DesktopTarget::Project(group, ProjectPart::Project))
        );
        assert_eq!(
            system.aggregates.hierarchy.launcher_of_instance(instance_a),
            launcher_a
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(FocusableTarget::Launcher(launcher_a))
        );

        Ok(())
    })
    .await
}

/// An ungrouped project fades out on the content of one of its slots, where it was shown before
/// the ungrouping.
///
/// Its transform relative to that content is captured at the `Ungroup` change. Captured after the
/// placements are applied, which move the content, it would make the project jump off its slots.
#[tokio::test]
async fn an_ungrouped_project_stays_on_its_content_while_it_fades_out() -> Result<()> {
    use crate::policy::constants::structural_animation;

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_b,
            ..
        } = nested_siblings()?;
        let launcher_b = system.aggregates.hierarchy.launcher_of_instance(instance_b);
        let content = DesktopTarget::Launcher(launcher_b);
        let project = system.aggregates.hierarchy.project_of_target(&content);
        let locations = [
            system.aggregates.projects[&project].location().id(),
            system.aggregates.launchers[&launcher_b].location().id(),
        ];
        let placement_in_project = system.layout_state.local_placement(&content);
        // Submits `frame` and returns the project's world matrix and its matrix relative to its
        // content, as the scene shows them.
        let mut shown = |system: &mut DesktopSystem, frame| {
            let view = scene.submit(system, frame).to_matrix4();
            let [project, content] = scene.screens(locations);
            (view.inverse() * project, content.inverse() * project)
        };
        let (world_before, _) = shown(&mut system, frame);

        let frame = massive_applications::begin_frame();
        let changes = system.plan(
            ConfigurationCommand::Ungroup {
                project,
                focus: FocusIntent::Keep,
            }
            .into(),
        )?;
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        assert_ne!(
            system.layout_state.local_placement(&content),
            placement_in_project,
            "the test needs content whose placement the ungrouping changes"
        );
        let start_time = task_context::animation_time();
        let (world_at_start, in_content_at_start) = shown(&mut system, frame);
        assert!(
            world_at_start.abs_diff_eq(world_before, 1e-6),
            "the project jumped from {world_before:?} to {world_at_start:?}"
        );

        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION / 4);
        let (_, in_content_moving) = shown(&mut system, frame);
        assert!(
            in_content_moving.abs_diff_eq(in_content_at_start, 1e-6),
            "the project left its content: {in_content_at_start:?} became {in_content_moving:?}"
        );
        Ok(())
    })
    .await
}

/// Cmd+Shift+W removes a project only if no instance runs anywhere below it. A project whose
/// launcher runs an instance is kept, while a project with an idle launcher is removed together
/// with that launcher.
#[tokio::test]
async fn remove_slot_keeps_projects_with_instances_at_any_depth() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let project_a = system
            .aggregates
            .hierarchy
            .project_of_target(&DesktopTarget::Launcher(launcher_a));

        system.transact(
            set_focus(
                Some(FocusableTarget::Project(project_a)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Remove),
        )?;
        assert!(system.aggregates.configuration.project(project_a).is_some());

        // An idle launcher, grouped into a project of its own.
        system.transact(
            set_focus(
                Some(FocusableTarget::Launcher(launcher_a)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::AddLauncher),
        )?;
        let Some(FocusableTarget::Launcher(idle)) = system.keyboard_focus.focused() else {
            panic!("the added launcher takes the focus");
        };
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        let Some(FocusableTarget::Project(idle_project)) = system.keyboard_focus.focused() else {
            panic!("grouping focuses the new project");
        };

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Remove),
        )?;

        assert!(
            system
                .aggregates
                .configuration
                .slot_of_content(idle_project)
                .is_none()
        );
        // The removed project and its launcher leave the configuration, and their presenters go too.
        assert!(
            system
                .aggregates
                .configuration
                .project(idle_project)
                .is_none()
        );
        assert!(system.aggregates.configuration.launcher(idle).is_none());
        assert!(system.aggregates.projects.get(&idle_project).is_none());
        assert!(system.aggregates.launchers.get(&idle).is_none());
        let hierarchy = &system.aggregates.hierarchy;
        assert!(!hierarchy.exists(&DesktopTarget::Project(idle_project, ProjectPart::Project)));
        assert!(!hierarchy.exists(&DesktopTarget::Launcher(idle)));
        assert_eq!(
            system.aggregates.hierarchy.launcher_of_instance(instance_a),
            launcher_a
        );

        Ok(())
    })
    .await
}

/// Cmd+Shift+W and the tools keep a project while an instance runs below it, but the CLI's `remove`
/// stops the instance first and then removes the project (ADR 0024).
#[tokio::test]
async fn a_removal_request_stops_the_instances_below() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let project_a = system
            .aggregates
            .hierarchy
            .project_of_target(&DesktopTarget::Launcher(launcher_a));

        request(
            &mut system,
            &mut instance_manager,
            instance_b,
            massive_applications::ConfigurationRequest::Remove {
                target: massive_applications::ConfigurationTarget::Project,
                name: Some("labs-a".into()),
            },
        )?;

        assert!(system.aggregates.configuration.project(project_a).is_none());
        assert!(!system.aggregates.hierarchy.exists(&instance_a.into()));

        Ok(())
    })
    .await
}

/// The CLI's `move` onto an assigned neighbor swaps the two, so the launcher still moves by one
/// slot.
#[tokio::test]
async fn a_move_request_onto_an_assigned_neighbor_swaps() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        let ProjectSlot {
            project: project_a,
            position: slot_a,
        } = system
            .aggregates
            .configuration
            .slot_of_content(launcher_a)
            .unwrap();
        request(
            &mut system,
            &mut instance_manager,
            instance_a,
            massive_applications::ConfigurationRequest::Add {
                target: massive_applications::ConfigurationTarget::Launcher,
                name: None,
            },
        )?;
        let neighbor_slot = SlotPosition::new(slot_a.column + 1, slot_a.row);
        let neighbor = system
            .aggregates
            .configuration
            .content_at((project_a, neighbor_slot))
            .expect("the added launcher sits right of the instance's launcher");

        request(
            &mut system,
            &mut instance_manager,
            instance_a,
            massive_applications::ConfigurationRequest::MoveLauncher {
                direction: Direction::Right,
            },
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(
            configuration.slot_of_content(launcher_a),
            Some(ProjectSlot::new(project_a, neighbor_slot))
        );
        assert_eq!(
            configuration.content_at((project_a, slot_a)),
            Some(neighbor)
        );

        Ok(())
    })
    .await
}

/// The root project is never an MCP root, MCP roots never nest, and a process inside an MCP root
/// cannot configure MCP, not even for an MCP root that does not cover it (ADR 0036).
#[tokio::test]
async fn mcp_is_configured_only_from_outside_every_mcp_root_and_roots_never_nest() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        let configure_mcp = |path: &str, mcp: Option<McpConfiguration>| {
            massive_applications::ConfigurationRequest::ConfigureMcp {
                path: Some(path.into()),
                mcp,
            }
        };
        let observe = McpConfiguration {
            access_scopes: [AccessScope::Observe].into(),
        };
        request(
            &mut system,
            &mut instance_manager,
            instance_a,
            massive_applications::ConfigurationRequest::Assign {
                target: massive_applications::ConfigurationTarget::Project,
                name: "inner".into(),
                column: 1,
                row: 0,
                under: None,
                shift: SlotShift::default(),
            },
        )?;
        let configuration = &system.aggregates.configuration;
        let labs_a = configuration
            .resolve_project_path(ProjectId::ROOT, "/labs-a")
            .expect("labs-a resolves");
        let inner = configuration
            .resolve_project_path(ProjectId::ROOT, "/labs-a/inner")
            .expect("inner resolves");
        let labs_b = configuration
            .resolve_project_path(ProjectId::ROOT, "/labs-b")
            .expect("labs-b resolves");

        request(
            &mut system,
            &mut instance_manager,
            instance_b,
            configure_mcp("/labs-a/inner", Some(observe.clone())),
        )?;
        request(
            &mut system,
            &mut instance_manager,
            instance_b,
            configure_mcp(
                "/labs-a",
                Some(McpConfiguration {
                    access_scopes: [AccessScope::Act].into(),
                }),
            ),
        )?;
        request(
            &mut system,
            &mut instance_manager,
            instance_a,
            configure_mcp("/", Some(observe.clone())),
        )?;
        let configuration = &system.aggregates.configuration;
        assert_eq!(configuration[inner].mcp, Some(observe.clone()));
        assert_eq!(configuration[labs_a].mcp, None);
        assert_eq!(configuration[ProjectId::ROOT].mcp, None);

        request(
            &mut system,
            &mut instance_manager,
            instance_a,
            configure_mcp("/labs-b", Some(observe.clone())),
        )?;
        assert_eq!(
            system.aggregates.configuration[labs_b].mcp,
            Some(observe.clone())
        );

        request(
            &mut system,
            &mut instance_manager,
            instance_b,
            configure_mcp("/labs-a/inner", None),
        )?;
        assert_eq!(
            system.aggregates.configuration[inner].mcp,
            Some(observe.clone())
        );

        Ok(())
    })
    .await
}
