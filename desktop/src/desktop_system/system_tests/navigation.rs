use super::*;

#[tokio::test]
async fn navigation_escapes_to_the_parent_and_restores_focus_on_return() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
            ..
        } = nested_siblings()?;

        for _ in 0..2 {
            run(
                &mut system,
                &mut instance_manager,
                DesktopCommand::Zoom(Zoom::Out),
            )?;
        }
        assert_eq!(
            system.zoom_navigation().focused_zoom_level(),
            Some((ZoomLevel::Row, 1))
        );

        // `labs-a` holds a single slot, so there is nothing to its right inside it: the
        // navigation escapes to the sibling project, which was visited and so is re-entered
        // at its focus leaf. Navigating back restores the original focus.
        let navigate = |system: &mut DesktopSystem, manager: &mut InstanceManager, direction| {
            run(system, manager, DesktopCommand::Navigate(direction))
        };
        navigate(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_b))
        );
        assert_eq!(
            system
                .zoom_navigation()
                .focused_zoom_level()
                .map(|(level, _)| level),
            Some(ZoomLevel::Row)
        );

        navigate(&mut system, &mut instance_manager, Direction::Left)?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn zooming_out_in_the_root_keeps_focus_on_the_root_slot() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system();
        let mut instance_manager = instance_manager(&receiver);
        replay_boot(&mut system, &mut instance_manager)?;
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;

        for expected in [ZoomLevel::Slot, ZoomLevel::Row, ZoomLevel::Project] {
            run(
                &mut system,
                &mut instance_manager,
                DesktopCommand::Zoom(Zoom::Out),
            )?;
            assert_eq!(
                system.zoom_navigation().focused_zoom_level(),
                Some((expected, 0))
            );
            assert_eq!(
                system.keyboard_focus.focused(),
                Some(DesktopTarget::Instance(instance))
            );
        }
        assert!(system.plan(DesktopCommand::Zoom(Zoom::Out))?.is_empty());

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// Esc and Cmd+Esc escape one level at a time (ADR 0031). Plain Esc stays with an instance's
/// application, and Cmd+Esc escapes the instance to its launcher at the same zoom level. Esc then
/// escapes the nested project, which takes the focus, and in the root project it frames the whole
/// root, where it stops.
#[tokio::test]
async fn esc_escapes_from_an_instance_to_the_root_frame() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let launcher_a = system.launcher_of(instance_a);
        let labs_a = system
            .project_hosting(launcher_a)
            .expect("a project hosts the launcher");
        let press = |system: &mut DesktopSystem,
                     instance_manager: &mut InstanceManager,
                     modifiers: ModifiersState| {
            let esc = key_input(
                Key::Named(NamedKey::Escape),
                ElementState::Pressed,
                false,
                modifiers,
            );
            let changes = system.deliver_key_along_focus_path(&esc)?;
            system.transact(changes, instance_manager, TransactionEffectsMode::Setup)
        };
        let focused = |system: &DesktopSystem| system.keyboard_focus.focused();
        let zoom_level = system.zoom_level;

        press(&mut system, &mut instance_manager, ModifiersState::empty())?;
        assert_eq!(focused(&system), Some(DesktopTarget::Instance(instance_a)));

        press(&mut system, &mut instance_manager, ModifiersState::SUPER)?;
        assert_eq!(focused(&system), Some(DesktopTarget::Launcher(launcher_a)));
        assert_eq!(system.zoom_level, zoom_level);

        press(&mut system, &mut instance_manager, ModifiersState::empty())?;
        assert_eq!(focused(&system), Some(DesktopTarget::Project(labs_a)));
        assert_eq!(system.zoom_level, ZoomLevel::Focus);

        press(&mut system, &mut instance_manager, ModifiersState::empty())?;
        assert_eq!(focused(&system), Some(DesktopTarget::Project(labs_a)));
        assert_eq!(system.zoom_level, ZoomLevel::Project);

        press(&mut system, &mut instance_manager, ModifiersState::empty())?;
        assert_eq!(focused(&system), Some(DesktopTarget::Project(labs_a)));
        assert_eq!(system.zoom_level, ZoomLevel::Project);

        drop(frame);
        Ok(())
    })
    .await
}

/// An arrow key enters a visor at the edge the focus comes from while no instance is at the center,
/// which is so after the center instance has stopped.
#[tokio::test]
async fn an_arrow_key_enters_a_visor_without_a_center_at_the_near_edge() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let first = 0;
        let last = 1;
        for (from, direction, expected) in [
            ("left", Direction::Right, first),
            ("right", Direction::Left, last),
        ] {
            let (mut system, receiver) = system_from(LAUNCHER_ROW_CONFIG);
            let mut instance_manager = instance_manager(&receiver);
            replay_boot(&mut system, &mut instance_manager)?;
            let middle = launcher_named(&system, "middle");
            let remaining = [
                start_instance(&mut system, &mut instance_manager, middle, 0)?,
                start_instance(&mut system, &mut instance_manager, middle, 1)?,
            ];
            let center = start_instance(&mut system, &mut instance_manager, middle, 1)?;

            system.transact(
                set_focus(
                    Some(launcher_named(&system, from).into()),
                    KeyboardFocusReason::InputTransition,
                ),
                &mut instance_manager,
                TransactionEffectsMode::Setup,
            )?;
            for command in [
                DesktopCommand::StopInstance(center),
                DesktopCommand::Navigate(direction),
            ] {
                run(&mut system, &mut instance_manager, command)?;
            }
            assert_eq!(
                system.keyboard_focus.focused(),
                Some(DesktopTarget::Instance(remaining[expected])),
                "from {from}"
            );
        }

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// An arrow key enters a visor at its center instance, whichever side the focus comes from. Another
/// instance that stops doesn't change that.
#[tokio::test]
async fn an_arrow_key_enters_a_visor_at_its_center_instance() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        for (from, direction) in [("left", Direction::Right), ("right", Direction::Left)] {
            let (mut system, receiver) = system_from(LAUNCHER_ROW_CONFIG);
            let mut instance_manager = instance_manager(&receiver);
            replay_boot(&mut system, &mut instance_manager)?;
            let middle = launcher_named(&system, "middle");
            let mut instances = Vec::new();
            for position in 0..4 {
                instances.push(start_instance(
                    &mut system,
                    &mut instance_manager,
                    middle,
                    position,
                )?);
            }
            let center = DesktopTarget::Instance(instances[1]);

            for target in [center, launcher_named(&system, from).into()] {
                system.transact(
                    set_focus(Some(target), KeyboardFocusReason::InputTransition),
                    &mut instance_manager,
                    TransactionEffectsMode::Setup,
                )?;
            }
            for command in [
                DesktopCommand::StopInstance(instances[3]),
                DesktopCommand::Navigate(direction),
            ] {
                run(&mut system, &mut instance_manager, command)?;
            }
            assert_eq!(system.keyboard_focus.focused(), Some(center), "from {from}");
        }

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

const LAUNCHER_ROW_CONFIG: &str = r#"
    startup "/left"
    launcher left at="0,0"
    launcher middle at="1,0"
    launcher right at="2,0"
"#;

fn launcher_named(system: &DesktopSystem, name: &str) -> LaunchProfileId {
    let configuration = &system.aggregates.configuration;
    configuration
        .ordered_slots_of(ProjectId::ROOT)
        .find_map(|(_, content)| match content {
            SlotContent::Launcher(launcher) if configuration[launcher].name == name => {
                Some(launcher)
            }
            _ => None,
        })
        .expect("the root has a launcher with this name")
}
