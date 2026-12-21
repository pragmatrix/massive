use massive_applications::Frame;
use massive_geometry::{Color, Size};
use massive_scene::{Change, TransitionKind};
use massive_shapes::{self as shapes, Shape};

use super::rendered_scene::RenderedScene;
use super::*;
use crate::desktop_system::mcp_indicator::McpActivation;
use crate::policy::colors;
use crate::policy::constants::{mcp_indicator, structural_animation};

/// A window resize re-places the title bar of an instance in Full Screen Mode, which is measured at
/// window resolution (ADR 0014, ADR 0019). The placement snaps, so it must allocate no animation
/// time. Otherwise every step of a resize keeps the desktop in refresh cycles for the duration of
/// a structural animation (ADR 0052).
#[tokio::test]
async fn a_window_resize_allocates_no_animation_time() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        drop(frame.submission::<SceneChange>());

        let frame = massive_applications::begin_frame();
        let title_bar = DesktopTarget::title_bar(instance);
        let rect_before_resize = system.placement(&title_bar).rect;
        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(1200, 900), false)),
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;
        assert_ne!(
            system.placement(&title_bar).rect,
            rect_before_resize,
            "the resize re-places the title bar"
        );

        let (_, pacing) = frame.submission::<SceneChange>().into_parts();
        assert_eq!(pacing, RenderPacing::Fast);
        Ok(())
    })
    .await
}

/// A window resize snaps only what it sets. It shows the title bar of an instance in Full Screen
/// Mode at its new placement at once, while the fade of the bar's color, which the resize does not
/// set, keeps running (ADR 0052).
#[tokio::test]
async fn a_window_resize_leaves_a_fade_it_does_not_set_running() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;
        drop(frame.submission::<SceneChange>());
        let title_bar = DesktopTarget::title_bar(instance);
        let size_before_resize = title_bar_size(&system, &title_bar);

        // An MCP root that starts covering the instance fades the bar's color.
        let frame = massive_applications::begin_frame();
        system
            .aggregates
            .instances
            .get_mut(&instance)
            .expect("the instance runs")
            .set_mcp_activation(McpActivation::Active);
        let start = task_context::animation_time();
        drop(frame.submission::<SceneChange>());

        // The desktop's task advances its movements for a display refresh before it opens the
        // frame of that refresh cycle.
        task_context::with_animation_and_movement(|animation, movements| {
            animation.upgrade_to_refresh_cycle(start + mcp_indicator::COLOR_DURATION / 2);
            movements.apply_animations(animation.animation_time());
        });
        let frame = massive_applications::begin_frame();
        let halfway_color = drawn_title_bar_color(frame, size_before_resize)
            .expect("the refresh cycle draws the bar");
        assert!(
            halfway_color != colors::instance::PRIMARY_TITLE_BAR_BACKGROUND
                && halfway_color != colors::mcp::PRIMARY_TITLE_BAR_BACKGROUND,
            "the color is on its way: {halfway_color:?}"
        );

        let frame = massive_applications::begin_frame();
        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(1200, 900), false)),
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;
        let resized = title_bar_size(&system, &title_bar);
        assert_ne!(resized, size_before_resize, "the resize re-places the bar");
        assert_eq!(
            drawn_title_bar_color(frame, resized),
            Some(halfway_color),
            "the bar shows its new placement with the color still on its way"
        );
        Ok(())
    })
    .await
}

/// A window resize ends no structural animation of a location it does not write. Content that an
/// ungrouping moves keeps moving when a resize arrives on its way, and arrives at its placement
/// (ADR 0052).
#[tokio::test]
async fn a_window_resize_leaves_a_structural_animation_it_does_not_set_running() -> Result<()> {
    with_desktop_context(async {
        let mut scene = RenderedScene::default();
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_b,
            ..
        } = nested_siblings()?;
        scene.submit(&mut system, frame);
        let launcher_b = system.aggregates.hierarchy.launcher_of_instance(instance_b);
        let content = DesktopTarget::Launcher(launcher_b);
        let project = system.aggregates.hierarchy.project_of_target(&content);
        let location = system.aggregates.launchers[&launcher_b].location().id();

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
        let start_time = task_context::animation_time();
        scene.submit(&mut system, frame);
        let placement = system.placement(&content);
        let placed = DesktopLayoutState::origin_transform(&placement).to_matrix4();

        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION / 4);
        system.transact(
            DesktopChange::WindowResized(WindowState::new(SizePx::new(1300, 700), false)),
            &mut instance_manager,
            Option::<TransactionEffectsMode>::None,
        )?;
        assert_eq!(
            system.placement(&content),
            placement,
            "the test needs a resize that leaves the content's placement"
        );
        scene.submit(&mut system, frame);
        assert!(
            !scene.world_matrix(location).abs_diff_eq(placed, 0.001),
            "the resize ended the content's animation"
        );

        let mut frame = massive_applications::begin_frame();
        frame.upgrade_to_refresh_cycle(start_time + structural_animation::DURATION);
        scene.submit(&mut system, frame);
        let shown = scene.world_matrix(location);
        assert!(
            shown.abs_diff_eq(placed, 0.001),
            "the content ends at {shown:?}, but layout places it at {placed:?}"
        );
        Ok(())
    })
    .await
}

/// A transaction that resizes the window shows all it sets at once, including content that it
/// re-parents before the resize. The re-parent runs at its change, so whether the transaction
/// animates must be known before its first change (ADR 0052).
#[tokio::test]
async fn a_transaction_that_resizes_after_a_reparent_reparents_without_animation() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_b,
            ..
        } = nested_siblings()?;
        drop(frame.submission::<SceneChange>());
        let launcher_b = system.aggregates.hierarchy.launcher_of_instance(instance_b);
        let content = DesktopTarget::Launcher(launcher_b);
        let project = system.aggregates.hierarchy.project_of_target(&content);
        let location = system.aggregates.launchers[&launcher_b].location().id();

        let frame = massive_applications::begin_frame();
        let mut changes = system.plan(
            ConfigurationCommand::Ungroup {
                project,
                focus: FocusIntent::Keep,
            }
            .into(),
        )?;
        changes <<= DesktopChange::WindowResized(WindowState::new(SizePx::new(1300, 700), false));
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Normal,
        )?;

        let (submitted, pacing) = frame.submission::<SceneChange>().into_parts();
        let content_transition = submitted
            .release()
            .into_iter()
            .find_map(|change| match change {
                SceneChange::LocationTransition(transition) if transition.id == location => {
                    Some(transition.kind)
                }
                _ => None,
            });
        assert_eq!(
            content_transition,
            Some(TransitionKind::AtOnce),
            "the re-parent shows the content at once"
        );
        assert_eq!(pacing, RenderPacing::Fast);
        Ok(())
    })
    .await
}

/// A setup transaction shows its state at once, so the fades it starts must allocate no animation
/// time, such as a launcher's fade when its first instance is presented (ADR 0052).
#[tokio::test]
async fn a_setup_transaction_allocates_no_animation_time() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        deliver_view(&mut system, &mut instance_manager, instance)?;

        let (_, pacing) = frame.submission::<SceneChange>().into_parts();
        assert_eq!(pacing, RenderPacing::Fast);
        Ok(())
    })
    .await
}

/// A setup transaction that re-parents slot content, such as a grouping, shows the content in its
/// new matrix at once, so the re-parent must allocate no animation time (ADR 0052).
#[tokio::test]
async fn a_setup_transaction_that_reparents_allocates_no_animation_time() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            ..
        } = nested_siblings()?;
        drop(frame.submission::<SceneChange>());

        let frame = massive_applications::begin_frame();
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;

        let (_, pacing) = frame.submission::<SceneChange>().into_parts();
        assert_eq!(pacing, RenderPacing::Fast);
        Ok(())
    })
    .await
}

/// Returns the size of `title_bar`'s placement.
fn title_bar_size(system: &DesktopSystem, title_bar: &DesktopTarget) -> Size {
    DesktopLayoutState::transformed_rect(&system.placement(title_bar)).size
}

/// Submits `frame` and returns the color its submission last draws a background of `size` with,
/// or `None` if the submission draws no such background.
fn drawn_title_bar_color(frame: Frame, size: Size) -> Option<Color> {
    drawn_backgrounds(frame)
        .filter_map(|rect| (rect.rect.size() == size).then_some(rect.color))
        .next_back()
}

/// Submits `frame` and returns the backgrounds its submission draws, the visuals that consist of
/// a single rectangle.
fn drawn_backgrounds(frame: Frame) -> impl DoubleEndedIterator<Item = shapes::Rect> {
    let (changes, _) = frame.submission::<SceneChange>().into_parts();
    changes
        .release()
        .into_iter()
        .filter_map(|change| match change {
            SceneChange::Visual(Change::Create(_, visual) | Change::Update(_, visual)) => {
                Some(visual.shapes)
            }
            _ => None,
        })
        .filter_map(|shapes| match &*shapes {
            [Shape::Rect(rect)] => Some(rect.clone()),
            _ => None,
        })
}
