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
        for command in projects::to_commands(&system.aggregates.configuration) {
            let changes = system.plan(command.into())?;
            system.transact(
                changes,
                &mut instance_manager,
                TransactionEffectsMode::Setup,
            )?;
        }

        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;

        let expected = system
            .camera_framing()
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
        for command in projects::to_commands(&system.aggregates.configuration) {
            let changes = system.plan(command.into())?;
            system.transact(
                changes,
                &mut instance_manager,
                TransactionEffectsMode::Setup,
            )?;
        }

        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        // Submitting the frame runs the queued movements that move the launcher's scene transform.
        let mut scene = super::rendered_scene::RenderedScene::default();
        scene.submit(&mut system, frame);
        let location = system.aggregates.launchers[&launcher].location().id();
        let resolved = scene.world_matrix(location);

        let placement = system.placement(&DesktopTarget::Launcher(launcher));
        let rect_px: RectPx = placement.rect.into();
        let local_center = Rect::from(rect_px).size().to_rect().center();
        let expected = placement
            .transform
            .pivoted_at_origin(local_center)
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
                Some(FocusableTarget::Instance(instance_b)),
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
            .camera_framing()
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
/// project and moves the camera at the same time. `x` stays pinned on screen, `a1` animates in
/// `LocationSpace::Camera` along one `Sim(3)` screw without swinging, and both return to
/// `LocationSpace::World` once settled (ADR 0049, ADR 0050).
#[tokio::test]
async fn grouping_while_camera_tracks_focused_sibling_keeps_framed_content_still_and_ends_in_world()
-> Result<()> {
    use massive_motion::{Ease, interpolate};
    use massive_scene::LocationSpace;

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
        for command in projects::to_commands(&system.aggregates.configuration) {
            let changes = system.plan(command.into())?;
            system.transact(
                changes,
                &mut instance_manager,
                TransactionEffectsMode::Setup,
            )?;
        }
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
        let a1_start_world = {
            let placement = system.placement(&DesktopTarget::Launcher(a1));
            DesktopLayoutState::origin_transform(&placement)
        };

        let x_loc = system.aggregates.launchers[&x].location().id();
        let a1_loc = system.aggregates.launchers[&a1].location().id();
        let [(x_space_0, x_screen_0), (a1_space_0, a1_screen_0)] = scene.screens([x_loc, a1_loc]);
        assert_eq!(x_space_0, LocationSpace::World);
        assert_eq!(a1_space_0, LocationSpace::World);
        let a1_start_screen = camera_0 * a1_start_world;
        assert!(a1_screen_0.abs_diff_eq(a1_start_screen.to_matrix4(), 1e-6));

        // Group `a1` and `a2` while keeping focus on `x`'s instance, as `desktop_group` does.
        let frame = massive_applications::begin_frame();
        let group = system.plan(
            ConfigurationCommand::Group {
                slots: ProjectSlots {
                    project: labs,
                    positions: vec![
                        SlotPosition::new(1, 0),
                        SlotPosition::new(2, 0),
                    ],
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
            .camera_framing()
            .desired_camera()
            .expect("focused instance has a camera");
        let a1_end_world = {
            let placement = system.placement(&DesktopTarget::Launcher(a1));
            DesktopLayoutState::origin_transform(&placement)
        };
        let a1_screen_end = (desired_camera.view_transform() * a1_end_world).to_matrix4();

        // Halfway through the transition: `a1` animates in `LocationSpace::Camera` along one screw,
        // and `x` stays pinned at its pre-group screen transform.
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION / 2);
        scene.submit(&mut system, frame);

        let [(_, x_screen_mid), (a1_space_mid, a1_screen_mid)] = scene.screens([x_loc, a1_loc]);
        assert_eq!(a1_space_mid, LocationSpace::Camera);
        assert!(
            x_screen_mid.abs_diff_eq(x_screen_0, 1e-6),
            "framed launcher x drifted on screen: before={x_screen_0:?}, mid={x_screen_mid:?}"
        );
        let eased = Ease::interpolate(0.5, structural_animation::INTERPOLATION);
        let expected_a1_mid = interpolate(
            &a1_start_screen,
            &(desired_camera.view_transform() * a1_end_world),
            eased,
        )
        .to_matrix4();
        assert!(
            a1_screen_mid.abs_diff_eq(expected_a1_mid, 1e-6),
            "grouped launcher a1 swung off its screw: actual={a1_screen_mid:?}, expected={expected_a1_mid:?}"
        );

        // Once the transition finishes, both launchers return to `LocationSpace::World`.
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION);
        let camera_end = scene.submit(&mut system, frame);

        let [(x_space_end, x_screen_end), (a1_space_end, a1_screen_actual_end)] =
            scene.screens([x_loc, a1_loc]);
        assert_eq!(camera_end, desired_camera.view_transform());
        assert_eq!(x_space_end, LocationSpace::World);
        assert_eq!(a1_space_end, LocationSpace::World);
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
    use massive_scene::LocationParent;

    use super::rendered_scene::RenderedScene;
    use crate::policy::constants::structural_animation;

    /// Opens a frame on a refresh cycle at `time` and advances the desktop's movements to it, as
    /// the desktop's task does on each tick, so the view fades in.
    fn refresh_cycle_at(time: Instant) -> Frame {
        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(time);
        task_context::with_animation_and_movement(|animation, movement| {
            movement.apply_animations(animation.animation_time())
        });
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
                Some(FocusableTarget::Instance(instance_b)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let launcher_a = system.aggregates.hierarchy.launcher_of_instance(instance_a);
        scene.submit(&mut system, frame);

        // The instance opens and takes the focus during the press, so layout keeps the visor
        // collapsed and places the instance hidden.
        let frame = massive_applications::begin_frame();
        let instance: InstanceId = uuid::Uuid::new_v4().into();
        let (root, view_location) = InstanceRoot::new();
        // The content location hangs directly below the instance's placement location. Once the
        // view has faded in, it is shown at the placement location's alpha and moves with it.
        let LocationParent::Location(content) = view_location.value().parent else {
            panic!("the view location hangs below the content location");
        };
        let start = system.plan(
            StartInstance {
                launcher: launcher_a,
                instance,
                root: Some(root),
                parameters: Default::default(),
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
        deliver_view_in_mode(
            &mut system,
            &mut instance_manager,
            instance,
            TransactionEffectsMode::UserGestureActive,
        )?;
        let release = task_context::animation_time() + structural_animation::DURATION;
        scene.submit(&mut system, frame);

        scene.submit(&mut system, refresh_cycle_at(release));
        let [(_, hidden_screen)] = scene.screens([content]);
        assert_eq!(scene.alpha(content), 0.0, "the press must keep it hidden");

        // The release lets layout catch up with the focus, which expands the visor.
        let frame = refresh_cycle_at(release);
        system.transact(
            Changes::Empty,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        scene.submit(&mut system, frame);
        let [(_, released_screen)] = scene.screens([content]);
        assert_eq!(scene.alpha(content), 0.0, "it must not pop up at the release");
        assert!(
            released_screen.abs_diff_eq(hidden_screen, 1e-6),
            "it must start where it was hidden: hidden={hidden_screen:?}, released={released_screen:?}"
        );

        scene.submit(
            &mut system,
            refresh_cycle_at(release + structural_animation::DURATION / 2),
        );
        let halfway_alpha = scene.alpha(content);
        assert!(
            0.0 < halfway_alpha && halfway_alpha < 1.0,
            "it must fade in, but halfway its alpha is {halfway_alpha}"
        );

        scene.submit(
            &mut system,
            refresh_cycle_at(release + structural_animation::DURATION),
        );
        let expanded = DesktopLayoutState::origin_transform(
            &system.placement(&DesktopTarget::Instance(instance, InstancePart::Instance)),
        );
        assert_eq!(scene.alpha(content), 1.0);
        assert!(
            scene
                .world_matrix(content)
                .abs_diff_eq(expanded.to_matrix4(), 1e-6)
        );

        Ok(())
    })
    .await
}
