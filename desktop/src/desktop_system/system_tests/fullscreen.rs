use std::collections::HashMap;
use std::convert::Infallible;

use massive_applications::{
    Application, CreationMode, InstanceEvent, ViewChange, ViewEvent, ViewId,
};
use massive_geometry::Vector3;
use tokio::sync::mpsc::UnboundedSender;

use super::lookups::width_of;
use super::rendered_scene::RenderedScene;
use super::*;

/// Regression (ADR 0014): toggling Full Screen Mode must rescale the focused instance's
/// view in the same transaction, not only after focus moved away and back.
/// The fullscreen scale lives on the instance's view placement, so the
/// toggle must invalidate the whole launcher subtree (views included), not
/// just the launcher's own measurement.
#[tokio::test]
async fn toggling_full_screen_mode_rescales_the_focused_view_in_place() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system();
        let mut instance_manager = instance_manager(&receiver);
        let frame = massive_applications::begin_frame();
        replay_boot(&mut system, &mut instance_manager)?;

        // A native fullscreen 1000×800 window on the 800×600 panel: the fullscreen toggle
        // frames content at the window, so the tests need the larger state
        // committed through its change.
        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(1000, 800), true)),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        let launcher = system
            .aggregates
            .configuration
            .boot_launcher()
            .expect("the test configuration has a startup launcher");
        let instance = uuid::Uuid::new_v4().into();
        let start = system.plan(StartInstance {
            launcher,
            instance,
            root: Some(InstanceRoot::new().0),
            parameters: Default::default(),
            kind: InstanceKind::Primary,
            focus: FocusIntent::Follow,
        }.into())?;
        let mut submission_changes = massive_util::ChangeSet::default();
        submission_changes.push(InstanceChange::CreateView(
            massive_applications::ViewCreationInfo {
                id: uuid::Uuid::new_v4().into(),
                role: ViewRole::Primary,
                extents: massive_geometry::BoxPx::new(
                    massive_geometry::PointPx::new(0, 0),
                    massive_geometry::PointPx::new(800, 600),
                ),
            },
        ));
        let initial_submission = InstanceSubmission::new(
            submission_changes,
            massive_renderer::RenderPacing::default(),
        );
        let mut changes: Changes = start;
        changes <<= DesktopChange::IntegrateInstanceSubmission(instance, initial_submission);
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup
)?;

        let view = system
            .view_of(instance)
            .expect("the initial submission created a primary view");
        let scale_before = system
            .target_box(DesktopTarget::View(instance, view))
            .bounds
            .transform
            .scale;

        // Toggle through the live command path, like the desktop loop does.
        let changes = system.plan(DesktopCommand::ToggleFullScreen)?;
        system.transact(
            changes,
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None
)?;

        let scale_after = system
            .target_box(DesktopTarget::View(instance, view))
            .bounds
            .transform
            .scale;

        assert!(
            system.aggregates.configuration[launcher].full_screen_mode
                == FullScreenMode::FullScreen,
            "the toggle flipped the launcher's Full Screen Mode"
        );
        assert!(
            (scale_after - scale_before).abs() > 0.001,
            "the focused view must rescale in the toggle transaction: before {scale_before:?}, after {scale_after:?}"
        );

        // Toggle back off: the visor layout must collapse back onto panel
        // measurements in the same transaction — not only after the next
        // focus change or arc rotation (regression: stale view measurement).
        let instance_b = uuid::Uuid::new_v4().into();
        let start_b = system.plan(StartInstance {
            launcher,
            instance: instance_b,
            root: Some(InstanceRoot::new().0),
            parameters: Default::default(),
            kind: InstanceKind::Primary,
            focus: FocusIntent::Follow,
        }.into())?;
        let mut submission_b = massive_util::ChangeSet::default();
        submission_b.push(InstanceChange::CreateView(
            massive_applications::ViewCreationInfo {
                id: uuid::Uuid::new_v4().into(),
                role: ViewRole::Primary,
                extents: massive_geometry::BoxPx::new(
                    massive_geometry::PointPx::new(0, 0),
                    massive_geometry::PointPx::new(800, 600),
                ),
            },
        ));
        let mut changes_b: Changes = start_b;
        changes_b <<= DesktopChange::IntegrateInstanceSubmission(
            instance_b,
            InstanceSubmission::new(
                submission_b,
                massive_renderer::RenderPacing::default(),
            ),
        );
        system.transact(
            changes_b,
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;

        let view_b = system
            .view_of(instance_b)
            .expect("the second instance created a primary view");
        let view_b_width_fullscreen =
            width_of(system.target_box(DesktopTarget::View(instance_b, view_b)));

        let changes = system.plan(DesktopCommand::ToggleFullScreen)?;
        system.transact(
            changes,
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None
)?;

        let view_b_width_after =
            width_of(system.target_box(DesktopTarget::View(instance_b, view_b)));
        assert!(
            system.aggregates.configuration[launcher].full_screen_mode
                == FullScreenMode::Regular,
            "the second toggle restored the launcher's Regular mode"
        );
        assert!(
            (view_b_width_after - 800.0).abs() < 0.01
                && view_b_width_fullscreen >= 1000.0,
            "the visor view must be measured back to its panel width in the toggle-off transaction: fullscreen {view_b_width_fullscreen}, after {view_b_width_after}"
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn fullscreen_request_enters_native_fullscreen_before_toggling_instance_mode() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        assert_eq!(system.zoom_level, ZoomLevel::Focus);
        assert_eq!(system.keyboard_focus.focused(), Some(instance.into()));

        let changes = system.plan(DesktopCommand::ToggleFullScreen)?;
        assert!(matches!(
            changes,
            Changes::One(DesktopChange::ToggleWindowFullScreen)
        ), "a windowed native window must enter fullscreen regardless of instance focus: {changes:?}");
        let output = system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        assert!(matches!(
            output.effects.as_slice(),
            [DesktopSystemEffect::SetWindowFullScreen(true)]
        ));

        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(1000, 800), true)),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let changes = system.plan(DesktopCommand::ToggleFullScreen)?;
        assert!(matches!(
            changes,
            Changes::One(DesktopChange::ToggleFullScreenMode(
                ToggleFullScreenModeTarget::Launcher(target)
            )) if target == launcher
        ));
        let output = system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        assert!(matches!(
            output.effects.as_slice(),
            [DesktopSystemEffect::PersistConfiguration]
        ));

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A fullscreen request between the window entering fullscreen and its resize must leave
/// fullscreen, because the host records the live state before every event (ADR 0043).
#[tokio::test]
async fn a_fullscreen_request_decides_from_the_recorded_live_state() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, _launcher) = fullscreen_system(CONFIG)?;
        assert!(!system.window_state.is_fullscreen);

        system.record_window_fullscreen(true);
        let output = system.transact(
            DesktopChange::ToggleWindowFullScreen,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        assert!(matches!(
            output.effects.as_slice(),
            [DesktopSystemEffect::SetWindowFullScreen(false)]
        ));

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn native_fullscreen_resize_keeps_the_presented_camera_on_the_focused_instance() -> Result<()>
{
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        drop(frame.submission::<SceneChange>());
        let focused = system.keyboard_focus.focused();

        for window_state in [
            WindowState::new(SizePx::new(1000, 864), false),
            WindowState::new(SizePx::new(2560, 1440), true),
        ] {
            let frame = massive_applications::begin_frame();
            system.transact(
                DesktopChange::WindowResized(window_state),
                &mut instance_manager,
                Option::<TransactionEffectsMode>::None,
            )?;
            drop(frame.submission::<SceneChange>());
            assert_eq!(system.keyboard_focus.focused(), focused);
            assert_eq!(system.zoom_level, ZoomLevel::Focus);
            let desired = system.desired_camera().expect("the instance is focused");
            assert_eq!(
                system.camera_view(),
                desired.view_transform(),
                "native resize must present the focused camera without an intermediate zoom"
            );
        }

        Ok(())
    })
    .await
}

/// Regression (ADR 0014, ADR 0019): in Full Screen Mode the view and the title bar are measured at
/// window resolution, so a native window resize must remeasure both. A stale view keeps the
/// instance framed at the windowed size, and a stale title bar spans only part of the view once a
/// later focus change remeasures the view alone.
#[tokio::test]
async fn native_window_resize_remeasures_a_fullscreen_instance_at_window_resolution() -> Result<()>
{
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view = system
            .view_of(instance)
            .expect("the delivered view is the primary view");

        let window_size = SizePx::new(2560, 1440);
        system.transact(
            DesktopChange::WindowResized(WindowState::new(window_size, true)),
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;

        let window_width = f64::from(window_size.width);
        assert_eq!(
            width_of(system.target_box(DesktopTarget::View(instance, view))),
            window_width,
            "the view must be measured at the resized window's width"
        );
        assert_eq!(
            width_of(system.title_bar_box(instance)),
            window_width,
            "the title bar must be measured at the resized window's width"
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// Only instances in Full Screen Mode depend on the window size, so a window resize changes no
/// other instance.
#[tokio::test]
async fn native_window_resize_resizes_only_fullscreen_instances() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let fullscreen = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let regular = start_assistant(&mut system, &mut instance_manager, launcher)?;
        let size_of = |system: &DesktopSystem, instance: InstanceId| {
            system.target_box(instance.into()).bounds.size
        };
        let fullscreen_size = size_of(&system, fullscreen);
        let regular_size = size_of(&system, regular);

        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(2560, 1440), true)),
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;
        assert_ne!(size_of(&system, fullscreen), fullscreen_size);
        assert_eq!(size_of(&system, regular), regular_size);

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// The size of a view in Full Screen Mode depends on the window alone, so a new panel size must not
/// reach its application.
#[tokio::test]
async fn resizing_all_panels_resizes_only_the_views_outside_full_screen_mode() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let fullscreen = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let regular = start_assistant(&mut system, &mut instance_manager, launcher)?;
        let (resizes_tx, mut resizes_rx) = unbounded_channel();
        for instance in [fullscreen, regular] {
            instance_manager.spawn(
                instance,
                &resize_reporting_application(resizes_tx.clone()),
                CreationMode::Restore,
                InstanceRoot::new().1,
            )?;
            deliver_view(&mut system, &mut instance_manager, instance)?;
        }
        drop(resizes_tx);

        let panel_size = SizePx::new(640, 480);
        system.transact(
            DesktopChange::ResizeAll(panel_size),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        instance_manager.request_shutdown_all()?;
        let mut last_sizes = HashMap::new();
        while let Some((view, size)) = resizes_rx.recv().await {
            last_sizes.insert(view, size);
        }

        let last_size_of = |instance| last_sizes[&system.view_of(instance).unwrap()];
        let title_bar_height = system.aggregates.instance_title_bar_metrics.height;
        assert_eq!(
            last_size_of(fullscreen),
            SizePx::new(1000, 800 - title_bar_height)
        );
        assert_eq!(last_size_of(regular), panel_size);

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A primary instance created in a Full Screen launcher spawns at window
/// resolution and frames fullscreen from its view-less first commit;
/// framing it at the panel distance dollies the camera out and back in when
/// the view arrives (the `Cmd+T` zoom-out bounce).
#[tokio::test]
async fn a_new_base_instance_in_a_fullscreen_launcher_frames_fullscreen_from_its_first_commit()
-> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;

        // A real spawn: root None, so plan emits SpawnInstance with the
        // seed parameters whose `size_px` this test pins.
        let start = system.plan(StartInstance {
            launcher,
            instance: uuid::Uuid::new_v4().into(),
            root: None,
            parameters: Default::default(),
            kind: InstanceKind::Primary,
            focus: FocusIntent::Follow,
        }.into())?;
        let seed = start
            .iter()
            .find_map(|change| match change {
                DesktopChange::SpawnInstance { parameters, .. } => {
                    parameters.get("size_px").cloned()
                }
                _ => None,
            })
            .expect("SpawnInstance seeds the application canvas size");
        assert_eq!(
            seed,
            serde_json::json!([1000, 800 - system.aggregates.instance_title_bar_metrics.height]),
            "a fullscreen launcher's spawned instance must start at window resolution below the title bar, not panel"
        );

        // The plan's SpawnInstance would hit the (empty) test application
        // registry, so the instance is presented directly.
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;

        let panel_distance = massive_geometry::PixelCamera::pixel_perfect_distance(
            massive_geometry::PixelCamera::DEFAULT_FOVY,
        );
        // The window-resolution stack (title bar and view) fits the instance extent: panel and bar.
        let fullscreen_distance = panel_distance
            * (800.0_f64 / 1000.0).min((600.0 + system.aggregates.instance_title_bar_metrics.height as f64) / 800.0);
        let view_less_distance = camera_distance(&system);
        assert!(
            (view_less_distance - fullscreen_distance).abs() < 1e-6,
            "a view-less fullscreen instance must frame at the fullscreen distance: expected {fullscreen_distance}, got {view_less_distance}"
        );

        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view_distance = camera_distance(&system);
        assert!(
            (view_distance - fullscreen_distance).abs() < 1e-6,
            "the fullscreen instance keeps the fullscreen distance once its view arrives: expected {fullscreen_distance}, got {view_distance}"
        );

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}

/// A size without height cannot animate, so toggling would panic.
#[tokio::test]
async fn full_screen_mode_toggles_in_a_window_no_higher_than_the_title_bar() -> Result<()> {
    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let title_bar_height = system.aggregates.instance_title_bar_metrics.height;
        system.transact(
            DesktopChange::WindowResized(WindowState::new(
                SizePx::new(1000, title_bar_height),
                true,
            )),
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        scene.submit(&mut system, frame);

        let frame = massive_applications::begin_frame();
        system.transact(
            DesktopChange::ToggleFullScreenMode(ToggleFullScreenModeTarget::Launcher(launcher)),
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        let start_time = task_context::animation_time();
        scene.submit(&mut system, frame);

        task_context::with_animation_and_movement(|animation, movements| {
            animation.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION / 4);
            movements.apply_animations(animation.animation_time());
        });
        Ok(())
    })
    .await
}

/// A toggle changes the size of a view and the scale it is shown at, and the application draws at
/// the new size only later. If one of them came alone, the view would jump to another size.
#[tokio::test]
async fn a_full_screen_mode_toggle_keeps_a_view_where_it_is_shown() -> Result<()> {
    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let (root, view_location) = InstanceRoot::new();
        let instance = uuid::Uuid::new_v4().into();
        let start = system.plan(
            StartInstance {
                launcher,
                instance,
                root: Some(root),
                parameters: Default::default(),
                kind: InstanceKind::Primary,
                focus: FocusIntent::Follow,
            }
            .into(),
        )?;
        system.transact(start, &mut instance_manager, TransactionEffectsMode::Setup)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view = system.view_of(instance).unwrap();
        let view_size = |system: &DesktopSystem| {
            let size = system
                .target_box(DesktopTarget::View(instance, view))
                .bounds
                .size
                .xy();
            SizePx::new(size.width as u32, size.height as u32)
        };
        let draw_at = |extent| InstanceChange::View(view, ViewChange::SetExtent(extent));
        // The width and the center of what the application drew at `extent`.
        let shown = |scene: &mut RenderedScene, extent: SizePx| {
            let matrix = scene.world_matrix(view_location.id());
            (
                f64::from(extent.width) * matrix.x_axis.x,
                matrix.w_axis.truncate(),
            )
        };
        let assert_same = |(width, center): (f64, Vector3),
                           (was_width, was_center): (f64, Vector3)| {
            assert!((width - was_width).abs() < 1e-6, "{was_width} -> {width}");
            assert!(
                center.abs_diff_eq(was_center, 1e-6),
                "{was_center} -> {center}"
            );
        };

        let old_extent = view_size(&system);
        submit(
            &mut system,
            &mut instance_manager,
            instance,
            draw_at(old_extent),
        )?;
        scene.submit(&mut system, frame);
        let before = shown(&mut scene, old_extent);

        let frame = massive_applications::begin_frame();
        system.transact(
            DesktopChange::ToggleFullScreenMode(ToggleFullScreenModeTarget::Launcher(launcher)),
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;
        let start_time = task_context::animation_time();
        scene.submit(&mut system, frame);
        assert_same(shown(&mut scene, old_extent), before);

        let frame = massive_applications::begin_frame();
        let extent = view_size(&system);
        assert_ne!(extent, old_extent);
        submit(
            &mut system,
            &mut instance_manager,
            instance,
            draw_at(extent),
        )?;
        scene.submit(&mut system, frame);
        // The new extent has other proportions, so only the center stays exactly.
        let (width, center) = shown(&mut scene, extent);
        assert!(
            (width / before.0 - 1.0).abs() < 0.05,
            "{} -> {width}",
            before.0
        );
        assert!(
            center.abs_diff_eq(before.1, 1e-6),
            "{} -> {center}",
            before.1
        );

        task_context::with_animation_and_movement(|animation, movements| {
            animation.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION);
            movements.apply_animations(animation.animation_time());
        });
        scene.submit(&mut system, massive_applications::begin_frame());
        let placed = system
            .target_box(DesktopTarget::View(instance, view))
            .bounds;
        assert_same(
            shown(&mut scene, extent),
            (placed.size.xy().width, placed.transform.translate),
        );
        Ok(())
    })
    .await
}

/// Starts an assistant instance.
fn start_assistant(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    launcher: LaunchProfileId,
) -> Result<InstanceId> {
    let instance = uuid::Uuid::new_v4().into();
    let start = system.plan(
        StartInstance {
            launcher,
            instance,
            root: Some(InstanceRoot::new().0),
            parameters: Default::default(),
            kind: InstanceKind::Assistant,
            focus: FocusIntent::Follow,
        }
        .into(),
    )?;
    system.transact(start, instance_manager, TransactionEffectsMode::Setup)?;
    Ok(instance)
}

/// Creates an application that reports every size its views get, until it is shut down.
fn resize_reporting_application(resizes: UnboundedSender<(ViewId, SizePx)>) -> Application {
    Application::new("reports-resizes", move |mut context| {
        let resizes = resizes.clone();
        async move {
            loop {
                for event in context.wait_for_events::<Infallible>().await? {
                    match event {
                        InstanceEvent::View(view, ViewEvent::Resized(size)) => {
                            resizes.send((view, size))?;
                        }
                        InstanceEvent::Shutdown(_) => return Ok(()),
                        _ => {}
                    }
                }
            }
        }
    })
}
