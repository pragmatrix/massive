use std::time::Instant;

use massive_controls::{EventTransition, HitTest, KeyOutcome, OfferedKeyInput, TargetBox};
use massive_renderer::RenderGeometry;
use winit::event::DeviceId;

use super::*;
use crate::controls::DesktopKeyFacts;
use crate::desktop_system::commands::SelectionOperation;
use crate::hit_tester::HitTester;

#[tokio::test]
async fn cmd_enter_on_a_launcher_zooms_first_and_starts_once_fully_in() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system_from(CONFIG);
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

        let cmd_enter = key_input(
            Key::Named(NamedKey::Enter),
            ElementState::Pressed,
            false,
            ModifiersState::SUPER,
        );
        let consumed_command = |fully_zoomed_in| {
            let key = OfferedKeyInput {
                input: &cmd_enter,
                facts: &DesktopKeyFacts {
                    shortcut: Shortcut::from_input(&cmd_enter),
                    fully_zoomed_in,
                    selection_is_extended: false,
                },
            };
            let handler = system.launcher_control(launcher);
            match handler.handle_key(&key) {
                KeyOutcome::Consumed(command) => Some(command),
                KeyOutcome::Pass | KeyOutcome::Forward(_) => None,
            }
        };

        assert!(matches!(
            consumed_command(false),
            Some(DesktopCommand::Zoom(Zoom::Enter))
        ));
        assert!(matches!(
            consumed_command(true),
            Some(DesktopCommand::StartInstance(_))
        ));

        drop(frame);
        Ok(())
    })
    .await
}

/// A pointer over the title bar finds the instance, while a pointer over the view finds the view,
/// which receives the pointer events (ADR 0019).
#[tokio::test]
async fn the_pointer_finds_a_view_but_the_instance_behind_its_title_bar() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view = system.view_of(instance).expect("the view was delivered");

        let view = DesktopTarget::View(instance, view);
        assert_eq!(
            target_at_center_of(&system, system.target_box(view)),
            Some(view)
        );
        assert_eq!(
            target_at_center_of(&system, system.title_bar_box(instance)),
            Some(DesktopTarget::Instance(instance))
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A click on the space that an instance keeps for its view selects the instance, before the
/// application created the view and after it destroyed it.
#[tokio::test]
async fn the_pointer_finds_the_instance_while_no_view_is_shown() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let target_at_view = |system: &DesktopSystem| {
            let view_box = system
                .instance_control(instance)
                .view()
                .id()
                .layout_item()
                .target_box()
                .expect("the hosted view is placed");
            target_at_center_of(system, view_box)
        };
        assert_eq!(
            target_at_view(&system),
            Some(DesktopTarget::Instance(instance))
        );

        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view = system.view_of(instance).expect("the view was delivered");
        assert_eq!(
            target_at_view(&system),
            Some(DesktopTarget::View(instance, view))
        );

        submit(
            &mut system,
            &mut instance_manager,
            instance,
            InstanceChange::DestroyView(view),
        )?;
        assert_eq!(
            target_at_view(&system),
            Some(DesktopTarget::Instance(instance))
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn a_click_on_an_empty_matrix_focuses_its_project_and_navigation_continues() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        let project = system
            .project_of_instance(instance_a)
            .expect("the focused instance is inside a project");

        system.transact(
            pointer_press_focus(Some(project.into())),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Project(project))
        );

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::Navigate(Direction::Right),
        )?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_b))
        );

        drop(frame);
        Ok(())
    })
    .await
}

#[tokio::test]
async fn regaining_the_window_focus_after_the_focused_instance_stopped_focuses_a_live_target()
-> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;

        change_window_focus(&mut system, &mut instance_manager, false)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::StopInstance(instance),
        )?;
        change_window_focus(&mut system, &mut instance_manager, true)?;

        let focused = system
            .keyboard_focus
            .focused()
            .expect("regaining the window focus focuses a target");
        assert!(
            system.has_target(focused),
            "{focused:?} is not on the desktop"
        );

        drop(frame);
        Ok(())
    })
    .await
}

#[tokio::test]
async fn a_view_destroyed_while_the_window_is_unfocused_is_not_restored() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let Some(DesktopTarget::View(_, view)) = system.keyboard_focus.focused() else {
            panic!("the delivered primary view is focused");
        };

        change_window_focus(&mut system, &mut instance_manager, false)?;
        let mut submission = massive_util::ChangeSet::default();
        submission.push(InstanceChange::DestroyView(view));
        system.transact(
            DesktopChange::IntegrateInstanceSubmission(
                instance,
                InstanceSubmission::new(submission, massive_renderer::RenderPacing::default()),
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        change_window_focus(&mut system, &mut instance_manager, true)?;

        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance))
        );

        drop(frame);
        Ok(())
    })
    .await
}

/// Routes a window focus change through input processing, as the window delivers it.
fn change_window_focus(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    focused: bool,
) -> Result<()> {
    let mut events = massive_input::EventManager::<massive_applications::ViewEvent>::default();
    let event = events
        .add_event(
            massive_applications::ViewEvent::Focused(focused),
            Instant::now(),
        )
        .expect("a window focus change is not redundant");
    let geometry = massive_renderer::RenderGeometry::new(
        SizePx::new(1000, 800),
        massive_geometry::PixelCamera::default(),
    );
    let changes = system.process_input_event(&event, &geometry)?;
    system.transact(changes, instance_manager, TransactionEffectsMode::Setup)?;
    Ok(())
}

/// A command that keeps the focus, as MCP issues it, leaves the user where they are (ADR 0036).
#[tokio::test]
async fn adding_content_with_a_kept_focus_leaves_the_focus_alone() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let labs_b = root_project_at(&system, 1);

        run(
            &mut system,
            &mut instance_manager,
            ConfigurationCommand::AddNextTo {
                anchor: SlotContent::Project(labs_b),
                content: SlotAssignment::Project(NamedProject::new(ProjectId::new(), "added")),
                focus: FocusIntent::Keep,
            }
            .into(),
        )?;

        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
        );
        Ok(())
    })
    .await
}

/// Ungrouping with a kept focus leaves a focus elsewhere alone. A focused project that the
/// ungrouping removes still hands its focus to the ungrouped slots, because the focus cannot stay
/// on it (ADR 0036).
#[tokio::test]
async fn ungrouping_with_a_kept_focus_moves_it_only_off_the_removed_project() -> Result<()> {
    with_desktop_context(async {
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            ..
        } = nested_siblings()?;
        let labs_a = root_project_at(&system, 0);
        let labs_b = root_project_at(&system, 1);
        let ungroup = |project| {
            ConfigurationCommand::Ungroup {
                project,
                focus: FocusIntent::Keep,
            }
            .into()
        };

        run(&mut system, &mut instance_manager, ungroup(labs_b))?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance_a))
        );

        let Some(SlotContent::Launcher(shell_a)) = system
            .aggregates
            .configuration
            .content_at((labs_a, SlotPosition::new(0, 0)))
        else {
            panic!("labs-a holds its launcher");
        };
        system.transact(
            set_focus(
                Some(DesktopTarget::Project(labs_a)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        run(&mut system, &mut instance_manager, ungroup(labs_a))?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(shell_a))
        );
        Ok(())
    })
    .await
}

/// A visor follows a focus change made while a mouse button is pressed only when the button is
/// released, even if something else re-lays it out during the press (ADR 0002).
#[tokio::test]
async fn a_visor_follows_a_focus_change_during_a_press_only_on_release() -> Result<()> {
    with_desktop_context(async {
        // Live transactions animate, which needs a frame.
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system_from(CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        replay_boot(&mut system, &mut instance_manager)?;
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let first = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let second = start_instance(&mut system, &mut instance_manager, launcher, 1)?;
        // Focusing the launcher itself collapses the visor around the second instance.
        system.transact(
            set_focus(
                Some(DesktopTarget::Launcher(launcher)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let first_visible =
            |system: &DesktopSystem| system.target_box(DesktopTarget::Instance(first)).visible;
        let center = |system: &DesktopSystem| {
            system
                .launcher_control(launcher)
                .children
                .control_input()
                .center
        };
        assert!(!first_visible(&system));

        // The press focuses the first instance, and a resize re-lays out the visor meanwhile.
        system.transact(
            set_focus(
                Some(DesktopTarget::Instance(first)),
                KeyboardFocusReason::InputTransition,
            ),
            &mut instance_manager,
            TransactionEffectsMode::UserGestureActive,
        )?;
        system.transact(
            DesktopChange::ResizeAll(SizePx::new(640, 480)),
            &mut instance_manager,
            TransactionEffectsMode::UserGestureActive,
        )?;
        assert!(!first_visible(&system));
        assert_eq!(center(&system), Some(second));

        // The release syncs the layout focus, so the visor expands and centers on the first
        // instance.
        system.transact(
            Changes::Empty,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        assert!(first_visible(&system));
        assert_eq!(center(&system), Some(first));

        drop(frame);
        Ok(())
    })
    .await
}

/// The nested project in the root's slot at `column`, in the first row.
fn root_project_at(system: &DesktopSystem, column: u32) -> ProjectId {
    match system
        .aggregates
        .configuration
        .content_at((ProjectId::ROOT, SlotPosition::new(column, 0)))
    {
        Some(SlotContent::Project(project)) => project,
        other => panic!("expected a project at column {column}, found {other:?}"),
    }
}

/// Closing the focused launcher while the pointer is over it. The key removes the launcher first, and
/// then the event router reports that the pointer has left it.
#[tokio::test]
async fn an_event_for_a_removed_launcher_is_dropped() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, receiver) = system_from(CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        replay_boot(&mut system, &mut instance_manager)?;
        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let target = DesktopTarget::Launcher(launcher);
        system.transact(
            set_focus(Some(target), KeyboardFocusReason::InputTransition),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        let mut changes = system.plan(DesktopCommand::ConfigureSelection(
            SelectionOperation::Remove,
        ))?;
        changes <<= DesktopChange::ForwardEvents(
            EventTransition::ChangePointerFocus {
                from: Some((target, DeviceId::dummy())),
                to: None,
            }
            .into(),
        );
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        assert!(!system.aggregates.topology().exists(target));
        drop(frame);
        Ok(())
    })
    .await
}

/// Returns the target that the pointer finds at the center of `shown`.
fn target_at_center_of(system: &DesktopSystem, shown: TargetBox) -> Option<DesktopTarget> {
    let geometry = RenderGeometry::new(system.window_state.inner_size, *system.camera.target());
    let transform = shown.bounds.pivoted_at_origin().to_matrix4();
    let center = geometry
        .project_to_surface(shown.bounds.size.center(), &transform, shown.space)
        .expect("the camera shows the focused instance");
    let hit_tester = HitTester::new(&system.control, system.aggregates.topology(), &geometry);
    let (target, _) = hit_tester.hit_test(center, None)?;
    Some(target)
}
