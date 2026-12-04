use std::sync::Arc;

use anyhow::{Context, Result, bail};

use uuid::Uuid;
use winit::keyboard::ModifiersState;
use winit::window::CursorIcon;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_applications::{InstanceId, InstanceParameters, ViewCreationInfo, ViewId, ViewRole};
use massive_geometry::{Quaternion, Rect, SizePx, Transform, TransformedRect, Vector3};
use massive_layout::{
    ChildPlacement, LayoutAxis, MeasuredLayout, Offset, Placement, Size as LayoutSize,
};
use massive_motion::{Animated, AnimationProgress};
use massive_renderer::RenderPacing;
use massive_scene::prelude::*;
use massive_scene::{Id, Presence};
use massive_shapes::{self as shapes, Shape};

use crate::desktop_system::McpActivation;
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    AppliedPlacement, DesktopCommand, FocusIntent, InstancePart, KeyContext, KeyHandler, KeyInput,
    KeyOutcome, LayoutContext, Shortcut, StartInstance, TargetLayout, fullscreen_scale,
    place_container_children, view_size,
};
use crate::policy::colors;
use crate::policy::constants::{instance_title_bar, structural_animation};
use crate::policy::when::{self, PressingCommandEnter};
use crate::projects::{FullScreenMode, TitleBarPresenter, TitleBarStyle};
use crate::structural_location::StructuralLocation;
use crate::view_presenter::ViewPresenter;

/// What an instance was started as (ADR 0014). A `Primary` instance presents in
/// its launcher's persisted Full Screen Mode; an `Assistant` instance carries
/// its own temporary mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstanceKind {
    #[default]
    Primary,
    Assistant,
}

impl InstanceKind {
    /// Shift starts an assistant (ADR 0014).
    pub fn from_modifiers(modifiers: ModifiersState) -> Self {
        if modifiers.shift_key() {
            Self::Assistant
        } else {
            Self::Primary
        }
    }

    /// The Full Screen Mode a new instance of this kind starts in: an
    /// assistant's temporary mode starts regular; a primary instance presents in
    /// the launcher's mode.
    pub fn initial_full_screen_mode(self, launcher_mode: FullScreenMode) -> FullScreenMode {
        match self {
            Self::Primary => launcher_mode,
            Self::Assistant => FullScreenMode::Regular,
        }
    }
}

/// The Full Screen Mode state of an instance (ADR 0014), combining the two
/// instance kinds with how each one's mode is determined: a `Primary` instance
/// presents in its launcher's persisted mode, an `Assistant` owns a temporary
/// mode of its own. Folding the kinds together keeps a primary instance with its
/// own mode unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceFullScreen {
    Primary,
    Assistant(FullScreenMode),
}

#[derive(Debug)]
pub struct InstanceRoot {
    // The placement location positions the instance in its launcher. The presenter takes both
    // handles over as its structural location at construction (ADR 0050).
    placement_transform: Handle<Transform>,
    placement_location: Handle<Location>,
    // Holds the title bar, view, and background, and carries the view's fade-in alpha inside
    // `InstanceMovement`. Placement visibility fades the placement location above it
    // (ADR 0050).
    content_location: Handle<Location>,

    locations: InstanceLocations,
}

/// The content transform, the view transform, and the background location of an instance. The
/// instance presenter keeps and updates them itself.
#[derive(Debug)]
struct InstanceLocations {
    // The content origin: The top-left corner of the instance's extent (ADR 0019). The title bar
    // and the view are placed relative to it, with the same coordinates layout uses.
    content_transform: Handle<Transform>,

    // The view's own placement inside the content: centered, scaled smaller in full-screen mode.
    // The view location itself belongs to the instance, which places its views relative to it.
    view_transform: Handle<Transform>,

    // Where the desktop draws behind the view. It shares the view transform with the view
    // location, so it sits where the view sits, but it does not refer to the location the instance
    // owns (ADR 0040).
    background_location: Handle<Location>,
}

impl InstanceRoot {
    /// A new root, and the view location to hand over to the instance with its spawn.
    ///
    /// The instance owns the view location from then on (ADR 0040). The root keeps the transform
    /// that places it.
    pub fn new() -> (Self, Handle<Location>) {
        let (placement_transform, placement_location) = identity_location().submit();
        let (content_transform, content_location) = identity_location()
            .relative_to(&placement_location)
            .submit();

        let (view_transform, view_location) =
            identity_location().relative_to(&content_location).submit();
        let background_location = view_transform
            .to_location()
            .relative_to(&content_location)
            .submit();

        let root = Self {
            placement_transform,
            placement_location,
            content_location,
            locations: InstanceLocations {
                content_transform,
                view_transform,
                background_location,
            },
        };
        (root, view_location)
    }
}

/// A view change arriving before the primary view appears or after the instance began to
/// disappear.
const NOT_PRESENTING: &str = "Instance presenter is not presenting a view";

#[derive(Debug)]
pub struct InstancePresenter {
    id: InstanceId,
    state: InstancePresenterState,
    parameters: InstanceParameters,
    /// The instance's Full Screen presentation (ADR 0014).
    full_screen: InstanceFullScreen,
    /// The instance's placement location, which animates in the renderer when it moves (ADR 0050).
    location: StructuralLocation,
    movement: Movement<InstanceMovement>,
    /// These hang under the placement location. Background and view move with that one location,
    /// so they cannot drift apart during an animation.
    locations: InstanceLocations,
    /// Cached because origination details need the synchronous target while movement updates are
    /// queued.
    target_transform: Transform,
    /// The originating instance's center translation for a newly opened sibling instance. Its
    /// first placement animates in from there.
    entering_from: Option<Vector3>,
    pub pacing: RenderPacing,
    background: InstanceBackground,
    /// ADR 0019: Exists from construction on, so the instance's extent includes it from its first
    /// commit.
    title_bar: TitleBarPresenter,
    /// The launcher's name, marked for an assistant, shown after the view's title.
    launcher_title: String,
}

#[derive(Debug)]
struct InstanceBackground {
    visual: Handle<Visual>,
    local_rect: Rect,
}

#[derive(Debug)]
enum InstancePresenterState {
    /// No view yet, animating in.
    WaitingForPrimaryView,
    Presenting {
        view: ViewPresenter,
    },
    Disappearing,
}

#[derive(Debug)]
struct InstanceMovement {
    view_alpha: Animated<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct ViewWindowState {
    pub title: String,
    pub cursor: CursorIcon,
    /// View-local text input area; `Some` enables the IME while the view is focused.
    pub ime_area: Option<Rect>,
}

impl InstancePresenter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: InstanceId,
        initial_center_translation: Option<Vector3>,
        root: InstanceRoot,
        parameters: InstanceParameters,
        parent: &StructuralLocation,
        kind: InstanceKind,
        launcher_name: &str,
        mcp_activation: McpActivation,
        title_bar_metrics: InstanceTitleBarMetrics,
    ) -> Self {
        let InstanceRoot {
            placement_transform,
            placement_location,
            mut content_location,
            locations,
        } = root;

        let location = parent.insert_child_from(placement_location, placement_transform);
        content_location.set_alpha(0.0);

        let background = InstanceBackground {
            visual: InstanceBackground::shapes(Rect::ZERO)
                .at(&locations.background_location)
                .submit(),
            local_rect: Rect::ZERO,
        };

        let launcher_title = launcher_title(launcher_name, kind);
        let title_bar = new_title_bar(
            kind,
            mcp_activation,
            title_bar_metrics,
            &launcher_title,
            content_location.id(),
        );

        let movement = movement(InstanceMovement::new(), move |movement, context| {
            movement.apply_animations(context, &mut content_location);
        })
        .mount();

        let full_screen = match kind {
            InstanceKind::Primary => InstanceFullScreen::Primary,
            InstanceKind::Assistant => InstanceFullScreen::Assistant(FullScreenMode::Regular),
        };

        let target_transform =
            Transform::from_translation(initial_center_translation.unwrap_or_default());

        Self {
            id,
            state: InstancePresenterState::WaitingForPrimaryView,
            parameters,
            location,
            movement,
            locations,
            target_transform,
            entering_from: initial_center_translation,
            pacing: RenderPacing::default(),
            background,
            title_bar,
            launcher_title,
            full_screen,
        }
    }

    pub fn parameters(&self) -> &InstanceParameters {
        &self.parameters
    }

    /// Shows a changed MCP activation (ADR 0036).
    pub fn set_mcp_activation(&mut self, mcp_activation: McpActivation) {
        self.title_bar
            .set_background_color(mcp_activation.instance_title_bar_background(self.kind()));
    }

    /// The instance's kind (ADR 0014): an assistant carries its own temporary
    /// mode, a primary instance presents in its launcher's mode.
    pub fn kind(&self) -> InstanceKind {
        match self.full_screen {
            InstanceFullScreen::Primary => InstanceKind::Primary,
            InstanceFullScreen::Assistant(_) => InstanceKind::Assistant,
        }
    }

    /// The instance's temporary Full Screen Mode, `None` for a primary instance
    /// (a primary instance presents in its launcher's mode instead).
    pub fn full_screen_mode(&self) -> Option<FullScreenMode> {
        match self.full_screen {
            InstanceFullScreen::Primary => None,
            InstanceFullScreen::Assistant(mode) => Some(mode),
        }
    }

    /// Flips the assistant's temporary Full Screen Mode. Panics for a base
    /// instance, which presents in its launcher's mode and carries none.
    pub fn toggle_full_screen_mode(&mut self) {
        let InstanceFullScreen::Assistant(mode) = self.full_screen else {
            panic!("a toggled instance is an assistant carrying a temporary mode");
        };
        self.full_screen = InstanceFullScreen::Assistant(mode.toggled());
    }

    /// The placement transform the instance is moving to, or rests at.
    ///
    /// The movement owns the transform it draws, so the presenter answers with its target. Both
    /// differ only while a placement animation runs (ADR 0040).
    pub fn target_transform(&self) -> Transform {
        self.target_transform
    }

    pub fn present_view(&mut self, view_creation_info: &ViewCreationInfo) -> Result<()> {
        if view_creation_info.role != ViewRole::Primary {
            bail!("Only primary views are supported yet");
        }

        match self.state {
            InstancePresenterState::WaitingForPrimaryView => {}
            InstancePresenterState::Presenting { .. } | InstancePresenterState::Disappearing => {
                bail!("Primary view is already presenting");
            }
        }

        // Blend in.
        self.movement.modify(move |movement, context| {
            // Architecture: Snapping and animating the placement location's alpha here looks weird,
            // maybe nest another location below it?
            movement.view_alpha.snap(0.0);
            movement.view_alpha.animate_with(
                context,
                1.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });

        let view_size = view_creation_info.size();

        self.state = InstancePresenterState::Presenting {
            view: ViewPresenter::new(view_creation_info),
        };

        self.background.update_rect(Rect::from_size(view_size));

        Ok(())
    }

    pub fn hide_view(&mut self, view_id: ViewId) -> Result<()> {
        match &self.state {
            InstancePresenterState::WaitingForPrimaryView => {
                bail!(
                    "A view needs to be hidden, but instance presenter waits for a view with a primary role."
                )
            }
            InstancePresenterState::Presenting { view } => {
                if view.creation_info.id == view_id {
                    // Feature: this should initiate a disappearing animation?
                    self.state = InstancePresenterState::Disappearing;
                    Ok(())
                } else {
                    bail!("Invalid view: It's not related to anything we present");
                }
            }
            InstancePresenterState::Disappearing => {
                // Ignored, we are already disappearing.
                Ok(())
            }
        }
    }

    pub fn set_view_title(&mut self, view_id: ViewId, title: String) -> Result<()> {
        let view = self.presented_view_mut(view_id).context(NOT_PRESENTING)?;
        view.window_state.title = title.clone();
        self.title_bar
            .set_text(&title_bar_text(&title, &self.launcher_title));
        Ok(())
    }

    pub fn set_view_cursor(&mut self, view_id: ViewId, cursor: CursorIcon) -> Result<()> {
        let view = self.presented_view_mut(view_id).context(NOT_PRESENTING)?;
        view.window_state.cursor = cursor;
        Ok(())
    }

    pub fn set_view_ime_area(&mut self, view_id: ViewId, area: Option<Rect>) -> Result<()> {
        let view = self.presented_view_mut(view_id).context(NOT_PRESENTING)?;
        view.window_state.ime_area = area;
        Ok(())
    }

    /// This fails if the view is not presented.
    pub fn view_window_state(&self, view_id: ViewId) -> Result<&ViewWindowState> {
        self.presented_view(view_id)
            .map(|view| &view.window_state)
            .context(NOT_PRESENTING)
    }

    pub fn primary_view_id(&self) -> Option<ViewId> {
        Some(self.state.view()?.id())
    }

    /// `None` while the instance presents no view, before it appears or while it disappears. An
    /// instance presents at most one view, so asking for another one is a bug.
    pub fn presented_view_mut(&mut self, view_id: ViewId) -> Option<&mut ViewPresenter> {
        let view = self.state.view_mut()?;
        assert_eq!(view.id(), view_id, "The instance presents another view");
        Some(view)
    }

    pub fn set_view_placement(
        &mut self,
        view_id: ViewId,
        placement: TransformedRect,
    ) -> Result<Option<SizePx>> {
        let view = self.presented_view_mut(view_id).context(NOT_PRESENTING)?;
        let new_size = SizePx::new(placement.size.width as u32, placement.size.height as u32);
        let resize = (view.view_size != new_size).then_some(new_size);
        view.view_size = new_size;

        self.locations
            .view_transform
            .update_if_changed(placement.transform);

        self.background.update_rect(placement.rect());

        Ok(resize)
    }

    pub fn set_title_bar_placement(&mut self, placement: TransformedRect, animate: bool) {
        self.title_bar.set_placement(placement, animate);
    }

    pub fn set_instance_placement(
        &mut self,
        placement: TransformedRect,
        visible: bool,
        animate: bool,
    ) {
        // The content origin is the top-left corner of the extent, while the placement transform is
        // centered on it.
        self.locations
            .content_transform
            .update_if_changed(Transform::from_translation(Vector3::new(
                -placement.size.width * 0.5,
                -placement.size.height * 0.5,
                0.0,
            )));

        let placement_transform = if visible {
            placement.transform
        } else {
            // Keep panel x/y pose but pull hidden instances back to baseline depth.
            placement.transform.with_z(0.0)
        };
        self.target_transform = placement_transform;

        let presence = Presence::new(placement_transform, visible);
        match self.entering_from.take() {
            Some(origin) if animate => self
                .location
                .animate_in_from(Transform::from_translation(origin), presence),
            _ => self.location.set_presence(presence, animate),
        }
    }

    fn presented_view(&self, view_id: ViewId) -> Option<&ViewPresenter> {
        let view = self.state.view()?;
        assert_eq!(view.id(), view_id, "The instance presents another view");
        Some(view)
    }
}

/// The level above the application: instance shortcuts stop here, every other key reaches the
/// application.
impl KeyHandler for InstancePresenter {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome {
        match Shortcut::from_input(input) {
            Some(Shortcut::CommandEnter) => {
                match when::pressing_command_enter(context.fully_zoomed_in) {
                    PressingCommandEnter::Act => {}
                    PressingCommandEnter::ZoomFirst => {
                        return KeyOutcome::Consumed(DesktopCommand::Zoom(Zoom::Enter).into());
                    }
                }
            }
            Some(Shortcut::StartInstance) => {
                return KeyOutcome::Consumed(self.start_instance(input, context).into());
            }
            Some(Shortcut::CloseInstance) => {
                return KeyOutcome::Consumed(self.stop_instance().into());
            }
            _ => {}
        }

        KeyOutcome::Pass
    }
}

/// The instance's extent holds the title bar above the view (ADR 0019); in Full Screen Mode both
/// are laid out at window resolution and scaled into it (ADR 0014).
impl TargetLayout for InstancePresenter {
    type Part = InstancePart;

    fn measure(
        &self,
        part: InstancePart,
        context: &LayoutContext,
        _children: &[MeasuredLayout<2>],
    ) -> MeasuredLayout<2> {
        let size: LayoutSize<2> = match part {
            InstancePart::Instance => {
                instance_extent(context.default_panel_size, context.title_bar_metrics.height).into()
            }
            // The bar spans the view and keeps its regular height on screen, because Full Screen
            // Mode scales it together with the view (ADR 0019).
            InstancePart::TitleBar => SizePx::new(
                self.view_size(context).width,
                context.title_bar_metrics.height,
            )
            .into(),
            InstancePart::View(_) => self.view_size(context).into(),
        };
        size.into()
    }

    fn place_children(
        &self,
        part: InstancePart,
        context: &LayoutContext,
        children: ChildPlacement<'_, Transform, 2>,
    ) {
        match part {
            InstancePart::Instance => self.place_title_bar_and_view(
                context,
                children.parent_size,
                children.measurements,
                children.placements,
            ),
            InstancePart::TitleBar | InstancePart::View(_) => {
                assert!(children.placements.is_empty(), "{part:?} is a leaf")
            }
        }
    }

    fn set_placement(
        &mut self,
        part: InstancePart,
        placement: TransformedRect,
        visible: bool,
        animate: bool,
    ) -> Result<AppliedPlacement> {
        match part {
            InstancePart::Instance => self.set_instance_placement(placement, visible, animate),
            InstancePart::TitleBar => self.set_title_bar_placement(placement, animate),
            InstancePart::View(view) => {
                return Ok(match self.set_view_placement(view, placement)? {
                    Some(size) => AppliedPlacement::ViewResized { view, size },
                    None => AppliedPlacement::Applied,
                });
            }
        }
        Ok(AppliedPlacement::Applied)
    }
}

impl InstancePresenter {
    /// Stacks the title bar and the view vertically. In Full Screen Mode the stack is laid out at
    /// window resolution and scaled into the instance extent (ADR 0014, ADR 0019).
    fn place_title_bar_and_view(
        &self,
        context: &LayoutContext,
        parent_size: LayoutSize<2>,
        children: &[MeasuredLayout<2>],
        placements: &mut [Placement<Transform, 2>],
    ) {
        let (scale, stack_size) = match self.presented_full_screen_mode(context) {
            FullScreenMode::FullScreen => {
                let parent_size_px = SizePx::new(parent_size[0], parent_size[1]);
                (
                    fullscreen_scale(parent_size_px, context.window_size),
                    context.window_size.into(),
                )
            }
            FullScreenMode::Regular => (1.0, parent_size),
        };

        // The scaled stack stays centered in the instance.
        let center =
            |size: LayoutSize<2>| Vector3::new(size[0] as f64 * 0.5, size[1] as f64 * 0.5, 0.0);
        let shift = center(parent_size) - center(stack_size) * scale;

        place_container_children(
            LayoutAxis::VERTICAL,
            0,
            Offset::default(),
            children.iter().map(|child| child.size),
            placements,
        );
        for placement in placements {
            placement.transform = Transform::new(
                placement.transform.translate * scale + shift,
                Quaternion::IDENTITY,
                scale,
            );
        }
    }

    /// The size the view presents at (ADR 0014, ADR 0019).
    fn view_size(&self, context: &LayoutContext) -> SizePx {
        view_size(
            self.presented_full_screen_mode(context),
            context.default_panel_size,
            context.window_size,
            context.title_bar_metrics.height,
        )
    }

    /// An assistant presents in its own temporary mode, a primary instance in its launcher's.
    fn presented_full_screen_mode(&self, context: &LayoutContext) -> FullScreenMode {
        self.full_screen_mode().unwrap_or_else(|| {
            let launcher = context.hierarchy.launcher_of_instance(self.id);
            context.configuration[launcher].full_screen_mode
        })
    }
}

impl InstancePresenter {
    /// Starts an instance under the launcher of this one. `Shift` makes it an assistant: it
    /// spawns without the launcher's configured parameters and carries its own temporary Full
    /// Screen Mode (ADR 0014). A primary instance inherits the parameters of this one.
    fn start_instance(&self, input: &KeyInput, context: &KeyContext<'_>) -> DesktopCommand {
        let kind = InstanceKind::from_modifiers(input.modifiers);
        let parameters = match kind {
            InstanceKind::Primary => self.parameters().clone(),
            InstanceKind::Assistant => InstanceParameters::default(),
        };

        StartInstance {
            launcher: context.hierarchy.launcher_of_instance(self.id),
            instance: Uuid::new_v4().into(),
            root: None,
            parameters,
            kind,
            focus: FocusIntent::Follow,
        }
        .into()
    }

    fn stop_instance(&self) -> DesktopCommand {
        // Architecture: Shouldn't this just end the current view, and let the
        // instance decide then?
        DesktopCommand::StopInstance(self.id)
    }
}

impl InstanceMovement {
    fn new() -> Self {
        Self {
            view_alpha: 0.0.into(),
        }
    }

    fn apply_animations(&mut self, progress: AnimationProgress, location: &mut Handle<Location>) {
        location.set_alpha(*self.view_alpha.proceed_with(progress));
    }
}

impl InstanceBackground {
    fn update_rect(&mut self, rect: Rect) {
        self.local_rect = rect;
        self.visual.set_shapes(Self::shapes(self.centered_rect()));
    }

    fn centered_rect(&self) -> Rect {
        self.local_rect - self.local_rect.center()
    }

    fn shapes(rect: Rect) -> Arc<[Shape]> {
        (!rect.is_empty())
            .then(|| background_shape(rect))
            .into_iter()
            .collect()
    }
}

impl InstancePresenterState {
    fn view(&self) -> Option<&ViewPresenter> {
        match self {
            Self::WaitingForPrimaryView => None,
            Self::Presenting { view } => Some(view),
            Self::Disappearing => None,
        }
    }

    fn view_mut(&mut self) -> Option<&mut ViewPresenter> {
        match self {
            Self::WaitingForPrimaryView => None,
            Self::Presenting { view } => Some(view),
            Self::Disappearing => None,
        }
    }
}

fn background_shape(rect: Rect) -> Shape {
    shapes::Rect::new(rect, colors::instance::BACKGROUND).into()
}

/// Creates the bar drawn above an instance's view (ADR 0019): the primary view's title followed by
/// the launcher's title. Assistant instances are set apart by their background color.
fn new_title_bar(
    kind: InstanceKind,
    mcp_activation: McpActivation,
    metrics: InstanceTitleBarMetrics,
    launcher_title: &str,
    parent_location: Id<Location>,
) -> TitleBarPresenter {
    let style = TitleBarStyle {
        background_color: mcp_activation.instance_title_bar_background(kind),
        font_size: metrics.font_size,
        indent: metrics.indent,
    };
    let mut title_bar = TitleBarPresenter::new(style, parent_location);
    title_bar.set_text(&title_bar_text("", launcher_title));
    title_bar
}

/// The launcher's name, marked for an assistant instance, which does not run the launcher's
/// configured parameters (ADR 0019).
fn launcher_title(launcher_name: &str, kind: InstanceKind) -> String {
    match kind {
        InstanceKind::Primary => launcher_name.to_string(),
        InstanceKind::Assistant => format!("{launcher_name} (assistant)"),
    }
}

/// The extent of an instance for a regular `panel_size`: its title bar above the panel (ADR 0019).
pub fn instance_extent(panel_size: SizePx, title_bar_height: u32) -> SizePx {
    SizePx::new(panel_size.width, panel_size.height + title_bar_height)
}

/// The bar's sizes in pixels at regular presentation scale (ADR 0019). They follow the monitor's
/// scale factor, like an application's fonts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InstanceTitleBarMetrics {
    pub height: u32,
    font_size: f32,
    indent: f64,
}

impl InstanceTitleBarMetrics {
    pub fn from_scale_factor(scale_factor: f64) -> Self {
        Self {
            height: (instance_title_bar::HEIGHT_AT_1X * scale_factor).round() as u32,
            font_size: (instance_title_bar::FONT_SIZE_AT_1X * scale_factor) as f32,
            indent: (instance_title_bar::INDENT_AT_1X * scale_factor).round(),
        }
    }
}

/// Separates the parts of a title, in the title bar as well as in the window title.
pub const TITLE_SEPARATOR: &str = "  ·  ";

/// The title bar's text: the view's title followed by the launcher's title.
fn title_bar_text(view_title: &str, launcher_title: &str) -> String {
    if view_title.is_empty() {
        launcher_title.to_string()
    } else {
        format!("{view_title}{TITLE_SEPARATOR}{launcher_title}")
    }
}
