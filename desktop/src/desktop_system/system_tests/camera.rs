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
        // Submitting the frame commits the structural animator so the snapped camera takes effect.
        drop(frame.submission::<SceneChange>());
        assert_eq!(
            system.camera(),
            expected,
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
        let (changes, _) = frame.submission::<SceneChange>().into_parts();
        let changes = changes.release();
        let location = system.aggregates.launchers[&launcher].location().id();
        let resolved = super::transform_resolver::TransformResolver::new(&changes)
            .resolve(location)
            .transform;

        let placement = system.placement(&DesktopTarget::Launcher(launcher));
        let rect_px: RectPx = placement.rect.into();
        let local_center = Rect::from(rect_px).size().to_rect().center();
        let expected = placement.transform.pivoted_at_origin(local_center);

        assert_eq!(resolved.scale, expected.scale);
        let offset = resolved.translate - expected.translate;
        assert!(
            offset.x.abs() < 0.001 && offset.y.abs() < 0.001 && offset.z.abs() < 0.001,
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
/// project and moves the camera at the same time. `x` stays pinned on screen, `a1` lifts into
/// `LocationSpace::Camera` along one `Sim(3)` screw without swinging, and both land back in
/// `LocationSpace::World` once settled (ADR 0049).
#[tokio::test]
async fn grouping_while_camera_tracks_focused_sibling_keeps_framed_content_still_and_lands_in_world()
-> Result<()> {
    use massive_animation::{Ease, interpolate};
    use massive_scene::LocationSpace;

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
        let mut all_changes = Vec::new();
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
            .slots_ordered(ProjectId::ROOT)
            .find_map(|(_, content)| match content {
                SlotContent::Project(id) => Some(id),
                SlotContent::Launcher(_) => None,
            })
            .expect("the test configuration has a nested project");
        let launcher_at = |system: &DesktopSystem, col: u32| match system
            .aggregates
            .configuration
            .content_at(labs, SlotPosition { column: col, row: 0 })
        {
            Some(SlotContent::Launcher(id)) => id,
            other => panic!("expected launcher at ({col}, 0), got {other:?}"),
        };
        let x = launcher_at(&system, 0);
        let a1 = launcher_at(&system, 1);

        let instance = start_instance(&mut system, &mut instance_manager, x, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        all_changes.extend(frame.submission::<SceneChange>().into_parts().0.release());

        let screen_of = |changes: &[SceneChange], camera: PixelCamera, id| {
            let resolved = super::transform_resolver::TransformResolver::new(changes).resolve(id);
            let screen = match resolved.space {
                LocationSpace::World => camera.view_transform() * resolved.transform,
                LocationSpace::Camera => resolved.transform,
            };
            (resolved.space, screen)
        };

        let x_loc = system.aggregates.launchers[&x].location().id();
        let a1_loc = system.aggregates.launchers[&a1].location().id();
        let (x_space_0, x_screen_0) = screen_of(&all_changes, system.camera(), x_loc);
        let (a1_space_0, a1_screen_0) = screen_of(&all_changes, system.camera(), a1_loc);
        assert_eq!(x_space_0, LocationSpace::World);
        assert_eq!(a1_space_0, LocationSpace::World);

        // Group `a1` and `a2` while keeping focus on `x`'s instance, as `desktop_group` does.
        let frame = massive_applications::begin_frame();
        let group = system.plan(
            ConfigurationCommand::Group {
                parent: labs,
                slots: vec![
                    SlotPosition { column: 1, row: 0 },
                    SlotPosition { column: 2, row: 0 },
                ],
                project: ProjectId::new(),
                name: "g".into(),
                focus: FocusIntent::Keep,
            }
            .into(),
        )?;
        system.transact(group, &mut instance_manager, TransactionEffectsMode::Normal)?;
        let start_time = task_context::animation_time();
        all_changes.extend(frame.submission::<SceneChange>().into_parts().0.release());

        let desired_camera = system
            .camera_framing()
            .desired_camera()
            .expect("focused instance has a camera");
        let a1_end_world = {
            let placement = system.placement(&DesktopTarget::Launcher(a1));
            DesktopLayoutState::origin_transform(&placement)
        };
        let a1_screen_end = desired_camera.view_transform() * a1_end_world;

        // Halfway through the transition: `a1` flies in `LocationSpace::Camera` along one screw,
        // and `x` stays pinned at its pre-group screen transform.
        let mid_time = start_time + structural_animation::DURATION / 2;
        task_context::with_animation_and_movement(|animation, movement| {
            animation.upgrade_to_apply_animations_cycle(mid_time);
            movement.apply_animations(animation.animation_time());
        });
        let frame = massive_applications::begin_frame();
        all_changes.extend(frame.submission::<SceneChange>().into_parts().0.release());

        let (_, x_screen_mid) = screen_of(&all_changes, system.camera(), x_loc);
        let (a1_space_mid, a1_screen_mid) = screen_of(&all_changes, system.camera(), a1_loc);
        assert_eq!(a1_space_mid, LocationSpace::Camera);
        assert!(
            x_screen_mid
                .to_matrix4()
                .abs_diff_eq(x_screen_0.to_matrix4(), 1e-6),
            "framed launcher x drifted on screen: before={x_screen_0:?}, mid={x_screen_mid:?}"
        );
        let eased = Ease::interpolate(0.5, structural_animation::INTERPOLATION);
        let expected_a1_mid = interpolate(&a1_screen_0, &a1_screen_end, eased);
        assert!(
            a1_screen_mid
                .to_matrix4()
                .abs_diff_eq(expected_a1_mid.to_matrix4(), 1e-6),
            "grouped launcher a1 swung off its screw: actual={a1_screen_mid:?}, expected={expected_a1_mid:?}"
        );

        // Once the transition finishes, both launchers land back in `LocationSpace::World`.
        let end_time = start_time + structural_animation::DURATION;
        task_context::with_animation_and_movement(|animation, movement| {
            animation.upgrade_to_apply_animations_cycle(end_time);
            movement.apply_animations(animation.animation_time());
        });
        let frame = massive_applications::begin_frame();
        all_changes.extend(frame.submission::<SceneChange>().into_parts().0.release());

        let (x_space_end, x_screen_end) = screen_of(&all_changes, system.camera(), x_loc);
        let (a1_space_end, a1_screen_actual_end) = screen_of(&all_changes, system.camera(), a1_loc);
        assert_eq!(system.camera(), desired_camera);
        assert_eq!(x_space_end, LocationSpace::World);
        assert_eq!(a1_space_end, LocationSpace::World);
        assert!(
            x_screen_end
                .to_matrix4()
                .abs_diff_eq(x_screen_0.to_matrix4(), 1e-6)
        );
        assert!(
            a1_screen_actual_end
                .to_matrix4()
                .abs_diff_eq(a1_screen_end.to_matrix4(), 1e-6)
        );

        Ok(())
    })
    .await
}
