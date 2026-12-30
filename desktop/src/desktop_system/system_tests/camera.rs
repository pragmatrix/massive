use super::*;

#[tokio::test]
async fn startup_setup_snaps_camera_to_the_focused_instance() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system();
        let mut instance_manager = instance_manager(&receiver);
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let frame = massive_applications::begin_frame();
        replay_boot(&mut system, &mut instance_manager)?;

        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;

        let expected = system
            .desired_camera()
            .expect("a focused target must have a camera");
        drop(frame.submission::<SceneChange>());
        assert_eq!(
            system.camera_view(),
            expected.view_transform(),
            "setup should snap to the focused instance camera without an initial transition"
        );
        Ok(())
    })
    .await
}

/// The camera and the hover read a target's absolute placement, so the scene must
/// resolve that target to the same transform — a project nested in a parent slot
/// included.
#[tokio::test]
async fn nested_project_launcher_scene_transform_matches_its_placement() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system_from(NESTED_PROJECT_CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        let frame = massive_applications::begin_frame();
        replay_boot(&mut system, &mut instance_manager)?;

        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        // Submitting the frame runs the queued movements that move the launcher's scene transform.
        let mut scene = super::rendered_scene::RenderedScene::default();
        scene.submit(&mut system, frame);
        let location = system.location_of(DesktopTarget::Launcher(launcher));
        let resolved = scene.world_matrix(location);

        let expected = system
            .target_box(DesktopTarget::Launcher(launcher))
            .bounds
            .pivoted_at_origin()
            .to_matrix4();

        assert!(
            resolved.abs_diff_eq(expected, 0.001),
            "the scene draws the launcher at {resolved:?}, but the model places it at {expected:?}"
        );

        Ok(())
    })
    .await
}

/// The same while the launcher sits in a nested project's scaled slot.
#[tokio::test]
async fn cmd_t_in_a_nested_slot_keeps_camera_stable() -> Result<()> {
    cmd_t_keeps_camera_stable(NESTED_PROJECT_CONFIG).await
}

/// The startup launcher nested in a project, so it sits inside a project slot.
const NESTED_PROJECT_CONFIG: &str = r#"
    startup "/labs/shell"
    project labs at="0,0" {
        launcher shell at="0,0"
    }
"#;

async fn cmd_t_keeps_camera_stable(config: &str) -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(config)?;

        // Instance A's framing is the baseline: in a nested slot it carries
        // the slot scale.
        let instance_a = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance_a)?;
        let distance = camera_distance(&system);

        // `Cmd+T`: instance B is focused one commit before its view exists.
        let instance_b = start_instance(&mut system, &mut instance_manager, launcher, 1)?;
        let view_less_distance = camera_distance(&system);
        assert!(
            (view_less_distance - distance).abs() < 1e-6,
            "the camera must not zoom out while the new instance is view-less: expected {distance}, got {view_less_distance}"
        );

        deliver_view(&mut system, &mut instance_manager, instance_b)?;
        let view_distance = camera_distance(&system);
        assert!(
            (view_distance - distance).abs() < 1e-6,
            "the camera must not move once the view arrives: expected {distance}, got {view_distance}"
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A press freezes the camera while the focus moves, and the release lets it catch up, even when
/// the release itself changes nothing (ADR 0043).
#[tokio::test]
async fn the_camera_catches_up_with_the_focus_after_a_gesture() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_b,
            ..
        } = nested_siblings()?;
        let before = *system.camera.target();

        system.transact(
            set_focus(
                Some(DesktopTarget::Instance(instance_b)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::UserGestureActive,
        )?;
        assert_eq!(
            *system.camera.target(),
            before,
            "the press must not move the camera"
        );

        system.transact(
            Changes::Empty,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        let desired = system
            .desired_camera()
            .expect("a focused target has a camera");
        assert_ne!(desired, before);
        assert_eq!(*system.camera.target(), desired);

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// Grouping `a1` and `a2` inside a nested project while `x`'s instance stays focused rescales the
/// project and moves the camera at the same time. `x` stays still on screen, because the camera
/// and the project move along the same `Sim(3)` screw with the same timing (ADR 0050).
#[tokio::test]
async fn grouping_while_camera_tracks_focused_sibling_keeps_framed_content_still() -> Result<()> {
    use super::rendered_scene::RenderedScene;
    use crate::policy::constants::structural_animation;

    const GROUPING_CONFIG: &str = r#"
        startup "/labs/x"
        project labs at="0,0" {
            launcher x at="0,0"
            launcher a1 at="1,0"
            launcher a2 at="2,0"
        }
    "#;

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let (mut system, receiver) = system_from(GROUPING_CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        let frame = massive_applications::begin_frame();
        replay_boot(&mut system, &mut instance_manager)?;
        let labs = system
            .aggregates
            .configuration
            .ordered_slots_of(ProjectId::ROOT)
            .find_map(|(_, content)| match content {
                SlotContent::Project(id) => Some(id),
                SlotContent::Launcher(_) => None,
            })
            .expect("the test configuration has a nested project");
        let launcher_at = |system: &DesktopSystem, col: u32| match system
            .aggregates
            .configuration
            .content_at((labs, SlotPosition::new(col, 0)))
        {
            Some(SlotContent::Launcher(id)) => id,
            other => panic!("expected launcher at ({col}, 0), got {other:?}"),
        };
        let x = launcher_at(&system, 0);
        let a1 = launcher_at(&system, 1);

        let instance = start_instance(&mut system, &mut instance_manager, x, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let camera_0 = scene.submit(&mut system, frame);
        let a1_start_world = system
            .target_box(DesktopTarget::Launcher(a1))
            .bounds
            .pivoted_at_origin();

        let x_loc = system.location_of(DesktopTarget::Launcher(x));
        let a1_loc = system.location_of(DesktopTarget::Launcher(a1));
        let [x_screen_0, a1_screen_0] = scene.screens([x_loc, a1_loc]);
        let a1_start_screen = camera_0 * a1_start_world;
        assert!(a1_screen_0.abs_diff_eq(a1_start_screen.to_matrix4(), 1e-6));

        // Group `a1` and `a2` while keeping focus on `x`'s instance, as `desktop_group` does.
        let frame = massive_applications::begin_frame();
        let group = system.plan(
            ConfigurationCommand::Group {
                slots: ProjectSlots {
                    project: labs,
                    positions: vec![SlotPosition::new(1, 0), SlotPosition::new(2, 0)],
                },
                into_project: NamedProject::new(ProjectId::new(), "g"),
                focus: FocusIntent::Keep,
            }
            .into(),
        )?;
        system.transact(group, &mut instance_manager, TransactionEffectsMode::Normal)?;
        let start_time = task_context::animation_time();
        scene.submit(&mut system, frame);

        let desired_camera = system
            .desired_camera()
            .expect("focused instance has a camera");
        let a1_end_world = system
            .target_box(DesktopTarget::Launcher(a1))
            .bounds
            .pivoted_at_origin();
        let a1_screen_end = (desired_camera.view_transform() * a1_end_world).to_matrix4();

        // Halfway through the transition, `x` is still at its screen transform from before the
        // grouping.
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::PROFILE.duration / 2);
        scene.submit(&mut system, frame);

        let [x_screen_mid] = scene.screens([x_loc]);
        assert!(
            x_screen_mid.abs_diff_eq(x_screen_0, 1e-6),
            "framed launcher x drifted on screen: before={x_screen_0:?}, mid={x_screen_mid:?}"
        );
        // Once the transition finishes, both launchers are shown at their placements.
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::PROFILE.duration);
        let camera_end = scene.submit(&mut system, frame);

        let [x_screen_end, a1_screen_actual_end] = scene.screens([x_loc, a1_loc]);
        assert_eq!(camera_end, desired_camera.view_transform());
        assert!(x_screen_end.abs_diff_eq(x_screen_0, 1e-6));
        assert!(a1_screen_actual_end.abs_diff_eq(a1_screen_end, 1e-6));

        Ok(())
    })
    .await
}

/// An instance whose first placement is hidden fans out and fades in from where it was hidden once
/// it becomes visible. A press holds the collapsed visor back while the instance opens into it, and
/// the release expands the visor once the opening's animations have ended. If the renderer took
/// the hidden placement for no placement at all, the instance would snap to its expanded placement
/// (ADR 0052).
#[tokio::test]
async fn an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands() -> Result<()> {
    use massive_applications::Frame;
    use massive_motion::Instant;

    use super::rendered_scene::RenderedScene;
    use crate::policy::constants::structural_animation;

    fn refresh_cycle_at(time: Instant) -> Frame {
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(time);
        frame
    }

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        // Focusing `instance_b` collapses the visor of `instance_a`'s launcher.
        system.transact(
            set_focus(
                Some(DesktopTarget::Instance(instance_b)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let launcher_a = system.launcher_of(instance_a);
        scene.submit(&mut system, frame);

        // The instance opens and takes the focus during the press, so layout keeps the visor
        // collapsed and places the instance hidden.
        let frame = massive_applications::begin_frame();
        let instance: InstanceId = uuid::Uuid::new_v4().into();
        let (root, _view_location) = InstanceRoot::new();
        let start = system.plan(
            StartInstance {
                origin: InstanceOrigin::Launcher(launcher_a),
                instance,
                root: Some(root),
                kind: InstanceKind::Primary,
                focus: FocusIntent::Follow,
            }
            .into(),
        )?;
        system.transact(
            start,
            &mut instance_manager,
            TransactionEffectsMode::UserGestureActive,
        )?;
        let location = system.location_of(DesktopTarget::Instance(instance));
        let release = task_context::animation_time() + structural_animation::PROFILE.duration;
        scene.submit(&mut system, frame);

        scene.submit(&mut system, refresh_cycle_at(release));
        let [hidden_screen] = scene.screens([location]);
        assert_eq!(scene.alpha(location), 0.0, "the press must keep it hidden");

        // The release lets layout catch up with the focus, which expands the visor.
        let frame = refresh_cycle_at(release);
        system.transact(
            Changes::Empty,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        scene.submit(&mut system, frame);
        let [released_screen] = scene.screens([location]);
        assert_eq!(scene.alpha(location), 0.0, "it must not pop up at the release");
        assert!(
            released_screen.abs_diff_eq(hidden_screen, 1e-6),
            "it must start where it was hidden: hidden={hidden_screen:?}, released={released_screen:?}"
        );

        scene.submit(
            &mut system,
            refresh_cycle_at(release + structural_animation::PROFILE.duration / 2),
        );
        let halfway_alpha = scene.alpha(location);
        assert!(
            0.0 < halfway_alpha && halfway_alpha < 1.0,
            "it must fade in, but halfway its alpha is {halfway_alpha}"
        );

        scene.submit(
            &mut system,
            refresh_cycle_at(release + structural_animation::PROFILE.duration),
        );
        let expanded = system
            .target_box(DesktopTarget::Instance(instance))
            .bounds
            .pivoted_at_origin();
        assert_eq!(scene.alpha(location), 1.0);
        assert!(
            scene
                .world_matrix(location)
                .abs_diff_eq(expanded.to_matrix4(), 1e-6)
        );

        Ok(())
    })
    .await
}

/// The camera on a project moves back for the instances of an expanded visor that reach beyond the
/// project.
#[tokio::test]
async fn the_camera_on_a_project_moves_back_for_the_instances_beyond_it() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let camera_distance_with = |instance_count| -> Result<f64> {
            let (mut system, receiver) = system_from(
                r#"
                    startup "/upper"
                    launcher upper at="0,0"
                    launcher lower at="0,1"
                "#,
            );
            let mut instance_manager = instance_manager(&receiver);
            replay_boot(&mut system, &mut instance_manager)?;
            let launcher = system
                .aggregates
                .configuration
                .boot_launcher()
                .expect("the test configuration has a startup launcher");
            for position in 0..instance_count {
                start_instance(&mut system, &mut instance_manager, launcher, position)?;
            }
            while system.zoom_level != ZoomLevel::Project {
                run(
                    &mut system,
                    &mut instance_manager,
                    DesktopCommand::Zoom(Zoom::Out),
                )?;
            }
            Ok(camera_distance(&system))
        };
        assert!(camera_distance_with(5)? > camera_distance_with(1)?);
        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// Three projects stacked vertically, each with one launcher.
const STACKED_PROJECTS_CONFIG: &str = r#"
    startup "/upper/u"
    project upper at="0,0" {
        launcher u at="0,0"
    }
    project middle at="0,1" {
        launcher m at="0,0"
    }
    project lower at="0,2" {
        launcher l at="0,0"
    }
"#;

/// A visor that starts to expand or collapse while the camera is still moving stays on its
/// launcher's row on screen. Navigating down twice in quick succession retargets the moving camera
/// and starts the lower visor's animations at the same time. Every instance of a visor stands at
/// the same height within its launcher, so its screen offset from the launcher, in the launcher's
/// scale, must not change while the animations run (ADR 0050).
#[tokio::test]
async fn a_visor_stays_on_its_row_while_the_camera_is_retargeted() -> Result<()> {
    use std::array;
    use std::time::Duration;

    use massive_geometry::Matrix4;

    use super::rendered_scene::RenderedScene;
    use crate::policy::constants::structural_animation;

    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let (mut system, receiver) = system_from(STACKED_PROJECTS_CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        let frame = massive_applications::begin_frame();
        replay_boot(&mut system, &mut instance_manager)?;
        let launchers: Vec<LaunchProfileId> = system
            .aggregates
            .configuration
            .ordered_slots_of(ProjectId::ROOT)
            .filter_map(|(_, content)| match content {
                SlotContent::Project(project) => system
                    .aggregates
                    .configuration
                    .ordered_slots_of(project)
                    .find_map(|(_, content)| match content {
                        SlotContent::Launcher(launcher) => Some(launcher),
                        SlotContent::Project(_) => None,
                    }),
                SlotContent::Launcher(_) => None,
            })
            .collect();
        assert_eq!(launchers.len(), 3);

        let mut instances = Vec::new();
        for &launcher in &launchers {
            for index in 0..3 {
                let instance = start_instance(&mut system, &mut instance_manager, launcher, index)?;
                deliver_view(&mut system, &mut instance_manager, instance)?;
                instances.push((launcher, instance));
            }
        }
        system.transact(
            set_focus(
                Some(DesktopTarget::Instance(instances[1].1)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        scene.submit(&mut system, frame);

        // Each instance with its launcher's location.
        let pairs: [_; 9] = array::from_fn(|n| {
            let (launcher, instance) = instances[n];
            (
                system.location_of(DesktopTarget::Instance(instance)),
                system.location_of(DesktopTarget::Launcher(launcher)),
            )
        });
        // Each instance's matrix relative to its launcher on screen. Its height is the instance's
        // row, and the rest changes while its visor expands or collapses.
        let relative_matrices = |scene: &mut RenderedScene| -> [Matrix4; 9] {
            let locations: [_; 18] =
                array::from_fn(|n| if n < 9 { pairs[n].0 } else { pairs[n - 9].1 });
            let screens = scene.screens(locations);
            array::from_fn(|n| screens[n + 9].inverse() * screens[n])
        };
        let settled = relative_matrices(&mut scene);
        // The frames in which a visor moved an instance, so the test cannot pass with visors that
        // never animate.
        let mut moving_frames = 0;
        let mut previous = settled;
        let mut check_frame = |scene: &mut RenderedScene, phase: &str| {
            let current = relative_matrices(scene);
            for (n, matrix) in current.iter().enumerate() {
                let row_offset = matrix.w_axis.y - settled[n].w_axis.y;
                assert!(
                    row_offset.abs() < 1.0,
                    "{phase}: instance {n} left its launcher's row by {row_offset:.1} px"
                );
            }
            if current
                .iter()
                .zip(&previous)
                .any(|(matrix, previous)| !matrix.abs_diff_eq(*previous, 1e-6))
            {
                moving_frames += 1;
            }
            previous = current;
        };

        let navigate_down = |system: &mut DesktopSystem, instance_manager: &mut InstanceManager| {
            let changes = system.plan(DesktopCommand::Navigate(Direction::Down))?;
            system.transact(changes, instance_manager, TransactionEffectsMode::Normal)
        };

        // The first navigation starts from rest. The second one comes while the camera is still
        // on its way to the middle project.
        let frame = massive_applications::begin_frame();
        navigate_down(&mut system, &mut instance_manager)?;
        let mut time = task_context::animation_time();
        scene.submit(&mut system, frame);
        let refresh = |scene: &mut RenderedScene, system: &mut DesktopSystem, time| {
            let mut frame = massive_applications::begin_frame();
            frame.upgrade_to_refresh_cycle(time);
            scene.submit(system, frame);
        };
        for _ in 0..8 {
            time += Duration::from_millis(16);
            refresh(&mut scene, &mut system, time);
            check_frame(&mut scene, "from rest");
        }
        let frame = massive_applications::begin_frame();
        navigate_down(&mut system, &mut instance_manager)?;
        scene.submit(&mut system, frame);

        let end = time + 2 * structural_animation::PROFILE.duration;
        while time < end {
            time += Duration::from_millis(16);
            refresh(&mut scene, &mut system, time);
            check_frame(&mut scene, "retargeted");
        }
        assert!(moving_frames > 1, "the visors must animate");
        Ok(())
    })
    .await
}
