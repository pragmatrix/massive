use massive_applications::{AccessScope, McpConfiguration};

use super::lookups::width_of;
use super::rendered_scene::RenderedScene;
use super::snap_scopes::drawn_title_bar_color;
use super::tools::configure_mcp;
use super::*;
use crate::controls::ProjectControl;
use crate::policy::colors;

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
        replay_boot(&mut system, &mut instance_manager)?;
        let at = |column| SlotPosition::new(column, 0);
        let a = system.aggregates.configuration.boot_launcher().unwrap();
        let b = system
            .aggregates
            .configuration
            .content_at((ProjectId::ROOT, at(1)))
            .unwrap();
        system.transact(
            set_focus(
                Some(DesktopTarget::Launcher(a)),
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
            Some(DesktopTarget::Launcher(added))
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
        let launcher_a = system.launcher_of(instance_a);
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
        assert_eq!(system.project_hosting(launcher_a), Some(project_b));
        assert_eq!(system.launcher_of(instance_a), launcher_a);
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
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
        let project_of = |instance| {
            system
                .project_hosting(system.launcher_of(instance))
                .expect("a project hosts the instance's launcher")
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

        assert_eq!(system.project_hosting(project_b), Some(project_a));
        assert_eq!(
            system.project_hosting(system.launcher_of(instance_b)),
            Some(project_b)
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
        );

        Ok(())
    })
    .await
}

/// Cmd+G wraps the content of the focused slot into a new project in the content's slot.
/// The content moves into the project together with its running instance. Afterwards, the parent
/// holds only the new project, and the focus stays on the instance.
#[tokio::test]
async fn group_wraps_the_focused_slot_in_a_new_project_in_its_slot() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.launcher_of(instance_a);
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
        assert_eq!(system.launcher_of(instance_a), launcher_a);
        assert_eq!(system.project_hosting(launcher_a), Some(group));
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
        );

        Ok(())
    })
    .await
}

/// Grouping a project's first slot leaves the slot's placement relative to its matrix as it was,
/// so only its parent changes. The scene still shows the slot in the group, because layout moves
/// its location under the group's matrix, and a setup transaction shows it there at once.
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
        let launcher_a = system.launcher_of(instance_a);
        let box_in_project = system.box_in_project(launcher_a);

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        let moved_by = system.box_in_project(launcher_a).transform.translate
            - box_in_project.transform.translate;
        assert!(
            moved_by.length() < 1e-6,
            "the test needs a slot whose placement in its matrix stays the same"
        );

        let mut scene = RenderedScene::default();
        scene.submit(&mut system, frame);
        let shown = scene.world_matrix(system.location_of(DesktopTarget::Launcher(launcher_a)));
        let placed = system
            .target_box(DesktopTarget::Launcher(launcher_a))
            .bounds
            .pivoted_at_origin()
            .to_matrix4();
        assert!(
            shown.abs_diff_eq(placed, 0.001),
            "the scene shows the launcher at {shown:?}, but layout places it at {placed:?}"
        );
        Ok(())
    })
    .await
}

/// Cmd+Shift+G on a project that Cmd+G created gives back exactly what was grouped. The content
/// returns to its slot with its running instance, its launcher takes the focus, and the project is
/// gone.
#[tokio::test]
async fn ungroup_reverses_group() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.launcher_of(instance_a);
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
        let Some(ProjectSlot { project: group, .. }) =
            system.aggregates.configuration.slot_of_content(launcher_a)
        else {
            panic!("grouping keeps the launcher in a slot");
        };

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(configuration.slot_of_content(launcher_a), Some(slot_a));
        assert!(configuration.project(group).is_none());
        assert!(!system.has_target(DesktopTarget::Project(group)));
        assert_eq!(system.launcher_of(instance_a), launcher_a);
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(launcher_a))
        );

        Ok(())
    })
    .await
}

/// The header of the next outer project moves to the place of the ungrouped one, right above the
/// slots. It starts where it was shown, enlarged, and shrinks on its way, also when the next
/// ungrouping comes before the last one has ended. It stays opaque, because it is the same header.
/// The header of the ungrouped project fades out over it, below those that fade out there already.
#[tokio::test]
async fn the_header_of_the_outer_project_takes_the_place_of_the_ungrouped_one() -> Result<()> {
    const NESTED: &str = r#"
        startup "/outer/middle/inner/left"
        project outer at="0,0" {
            project middle at="0,0" {
                project inner at="0,0" {
                    launcher left at="0,0"
                    launcher right at="1,0"
                }
            }
        }
    "#;
    // Fewer than an animation takes, so every ungrouping interrupts the one before it.
    const FRAMES_PER_UNGROUPING: u32 = 2;
    const FRAMES_PER_ANIMATION: u32 = 8;

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system_from(NESTED);
        let mut instance_manager = instance_manager(&receiver);
        replay_boot(&mut system, &mut instance_manager)?;
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        system.transact(
            set_focus(
                Some(DesktopTarget::Launcher(launcher)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let project_around = |project: ProjectId| {
            system
                .aggregates
                .configuration
                .slot_of_content(SlotContent::Project(project))
                .expect("the project is nested")
                .project
        };
        let inner = system
            .project_hosting(launcher)
            .expect("a project hosts the launcher");
        let middle = project_around(inner);
        let projects = [inner, middle, project_around(middle), ProjectId::ROOT];
        let header_texts = projects.map(|project| {
            project_control(&system, project)
                .content
                .header_text_shapes()
        });
        // Later than now, because a frame in which nothing animates yet starts no earlier than now.
        let start_time = task_context::animation_time() + structural_animation::PROFILE.duration;
        scene.submit(&mut system, frame);
        let header_texts = scene
            .visuals_showing(&header_texts)
            .map(|text| text.location);
        let inner_text = header_texts[0];
        // The camera keeps the slots where they are in the window. The place above them is the one
        // of the inner header.
        let mut texts_before = scene.screens(header_texts);
        let place_above_slots = texts_before[0];
        let mut fading_alpha = 1.0;
        let mut fading_order = None;

        for frame_index in 0..3 * FRAMES_PER_UNGROUPING {
            let time = start_time
                + structural_animation::PROFILE.duration * frame_index / FRAMES_PER_ANIMATION;
            task_context::with_animation_and_movement(|animation, movements| {
                animation.upgrade_to_refresh_cycle(time);
                movements.apply_animations(animation.animation_time());
            });
            let frame = massive_applications::begin_frame();
            let mut fading_text = None;
            if frame_index % FRAMES_PER_UNGROUPING == 0 {
                let project = system
                    .project_hosting(launcher)
                    .expect("a project hosts the launcher");
                fading_text = Some(
                    project_control(&system, project)
                        .content
                        .header_text_shapes(),
                );
                let ungroup = ConfigurationCommand::Ungroup {
                    project,
                    focus: FocusIntent::Keep,
                };
                let changes = system.plan(ungroup.into())?;
                system.transact(
                    changes,
                    &mut instance_manager,
                    TransactionEffectsMode::Normal,
                )?;
            }
            scene.submit(&mut system, frame);
            if let Some(text) = fading_text {
                let [ungrouped] = scene.visuals_showing(&[text]);
                assert!(
                    fading_order.is_none() || ungrouped.decal_order < fading_order,
                    "frame {frame_index}: the header covers one that fades out already"
                );
                fading_order = ungrouped.decal_order;
            }
            let texts_shown = scene.screens(header_texts);
            assert!(
                texts_shown[0].abs_diff_eq(place_above_slots, 1e-6),
                "frame {frame_index}: the header that fades out left its place"
            );
            // The header of the project that the latest ungrouping moved the slots into.
            let outer = (frame_index / FRAMES_PER_UNGROUPING + 1) as usize;
            let [outer_before, outer_shown] = [texts_before, texts_shown].map(|texts| texts[outer]);
            let outer_alpha = scene.alpha(header_texts[outer]);
            assert!(
                outer_alpha == 1.0,
                "frame {frame_index}: the outer header has an alpha of {outer_alpha}"
            );
            if frame_index == 0 {
                assert!(
                    outer_shown.abs_diff_eq(outer_before, 1e-6),
                    "the outer header does not start where it was shown"
                );
            } else {
                // An animation starts slowly, so a header that covers half its way jumps.
                let left = (place_above_slots.w_axis - outer_before.w_axis).length();
                let moved = (outer_shown.w_axis - outer_before.w_axis).length();
                assert!(
                    moved < 0.5 * left,
                    "frame {frame_index}: the outer header jumps {moved:.0} of {left:.0} pixels"
                );
                let [before, scale] =
                    [outer_before, outer_shown].map(|shown| shown.y_axis.length());
                assert!(
                    place_above_slots.y_axis.length() < scale && scale < before,
                    "frame {frame_index}: the outer header goes from {before} to {scale}"
                );
            }
            texts_before = texts_shown;
            let inner_alpha = scene.alpha(inner_text);
            assert!(
                0.0 < inner_alpha && (inner_alpha < fading_alpha || frame_index == 0),
                "frame {frame_index}: the alpha goes from {fading_alpha} to {inner_alpha}"
            );
            fading_alpha = inner_alpha;
        }
        assert_eq!(system.project_hosting(launcher), Some(ProjectId::ROOT));

        task_context::with_animation_and_movement(|animation, movements| {
            animation
                .upgrade_to_refresh_cycle(start_time + 2 * structural_animation::PROFILE.duration);
            movements.apply_animations(animation.animation_time());
        });
        let frame = massive_applications::begin_frame();
        scene.submit(&mut system, frame);
        let [root_shown] = scene.screens([header_texts[3]]);
        assert!(
            root_shown.abs_diff_eq(place_above_slots, 1e-6),
            "the outermost header ends {:.0} pixels away from the slots",
            (root_shown.w_axis - place_above_slots.w_axis).length()
        );
        Ok(())
    })
    .await
}

/// The header of a project always covers the width of its slots while they get grouped, also when
/// the next grouping comes before the last one has ended.
///
/// Grouping two launchers changes a header's proportions. A header whose size and scale animate
/// apart gets narrower than the slots on its way.
#[tokio::test]
async fn quick_grouping_keeps_the_header_as_wide_as_the_slots() -> Result<()> {
    const CONFIGURATION: &str = r#"
        startup "/project/left"
        project project at="0,0" {
            launcher left at="0,0"
            launcher right at="1,0"
        }
    "#;
    // Fewer than an animation takes, so every grouping interrupts the one before it.
    const FRAMES_PER_GROUPING: u32 = 5;
    const FRAMES_PER_ANIMATION: u32 = 16;

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system_from(CONFIGURATION);
        let mut instance_manager = instance_manager(&receiver);
        replay_boot(&mut system, &mut instance_manager)?;
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let project = system
            .project_hosting(launcher)
            .expect("a project hosts the launcher");
        let [first_slot, last_slot] = system
            .aggregates
            .configuration
            .ordered_slots_of(project)
            .map(|(_, content)| content.target())
            .collect::<Vec<_>>()
            .try_into()
            .expect("the project holds two launchers");
        let slot_width = width_of(system.target_box(last_slot));
        system.transact(
            set_focus(
                Some(DesktopTarget::Launcher(launcher)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let select_both = system.plan(DesktopCommand::ExtendSelection(Direction::Right))?;
        system.transact(
            select_both,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        // Later than now, because a frame in which nothing animates yet starts no earlier than now.
        let start_time = task_context::animation_time() + structural_animation::PROFILE.duration;
        scene.submit(&mut system, frame);
        let header_text = project_control(&system, project)
            .content
            .header_text_shapes();
        let [header] = scene
            .visuals_showing(&[header_text])
            .map(|text| text.location);

        for frame_index in 0..3 * FRAMES_PER_GROUPING {
            let time = start_time
                + structural_animation::PROFILE.duration * frame_index / FRAMES_PER_ANIMATION;
            task_context::with_animation_and_movement(|animation, movements| {
                animation.upgrade_to_refresh_cycle(time);
                movements.apply_animations(animation.animation_time());
            });
            let frame = massive_applications::begin_frame();
            if frame_index % FRAMES_PER_GROUPING == 0 {
                let changes = system.plan(DesktopCommand::ConfigureSelection(
                    SelectionOperation::Group,
                ))?;
                system.transact(
                    changes,
                    &mut instance_manager,
                    TransactionEffectsMode::Normal,
                )?;
            }
            scene.submit(&mut system, frame);
            let [first, last, header_shown] = scene.screens([
                system.location_of(first_slot),
                system.location_of(last_slot),
                header,
            ]);
            let slots_start = first.w_axis.x;
            let slots_end = last.w_axis.x + slot_width * last.x_axis.length();
            let header_start = header_shown.w_axis.x;
            let header_end =
                header_start + scene.background_width(header) * header_shown.x_axis.length();
            assert!(
                header_start <= slots_start + 0.01 && slots_end <= header_end + 0.01,
                "frame {frame_index}: the header goes from {header_start:.1} to {header_end:.1}, \
                 but the slots from {slots_start:.1} to {slots_end:.1}"
            );
        }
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
        let launcher_a = system.launcher_of(instance_a);
        let project_a = system
            .project_hosting(launcher_a)
            .expect("a project hosts the launcher");

        system.transact(
            set_focus(
                Some(DesktopTarget::Project(project_a)),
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
                Some(DesktopTarget::Launcher(launcher_a)),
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
        let Some(DesktopTarget::Launcher(idle)) = system.keyboard_focus.focused() else {
            panic!("the added launcher takes the focus");
        };
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        let Some(ProjectSlot {
            project: idle_project,
            ..
        }) = system.aggregates.configuration.slot_of_content(idle)
        else {
            panic!("grouping keeps the launcher in a slot");
        };
        system.transact(
            set_focus(
                Some(DesktopTarget::Project(idle_project)),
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

        assert!(
            system
                .aggregates
                .configuration
                .slot_of_content(idle_project)
                .is_none()
        );
        // The removed project and its launcher leave the configuration, and their controls go too.
        assert!(
            system
                .aggregates
                .configuration
                .project(idle_project)
                .is_none()
        );
        assert!(system.aggregates.configuration.launcher(idle).is_none());
        assert!(!system.has_target(DesktopTarget::Project(idle_project)));
        assert!(!system.has_target(DesktopTarget::Launcher(idle)));
        assert_eq!(system.launcher_of(instance_a), launcher_a);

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
        let launcher_a = system.launcher_of(instance_a);
        let project_a = system
            .project_hosting(launcher_a)
            .expect("a project hosts the launcher");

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
        assert!(!system.has_target(DesktopTarget::Instance(instance_a)));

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
        let launcher_a = system.launcher_of(instance_a);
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

/// A project that becomes an MCP root shows it on the title bars of the instances that already run
/// inside it, so that the user sees where agents can act (ADR 0036).
#[tokio::test]
async fn enabling_mcp_on_a_project_colors_its_running_instances() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        drop(frame.submission::<SceneChange>());
        let title_bar_size = system.title_bar_box(instance_a).bounds.size;

        let frame = massive_applications::begin_frame();
        configure_mcp(&mut system, &mut instance_manager, "/labs-a", &[])?;
        assert_eq!(
            drawn_title_bar_color(frame, title_bar_size),
            Some(colors::mcp::PRIMARY_TITLE_BAR_BACKGROUND)
        );
        Ok(())
    })
    .await
}

fn project_control(system: &DesktopSystem, project: ProjectId) -> &ProjectControl {
    system
        .control
        .project(project, &system.aggregates.configuration)
        .expect("the project is on the desktop")
}
