use std::sync::Arc;

use anyhow::Result;
use uuid::Uuid;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_applications::{InstanceId, InstanceParameters};
use massive_geometry::{Quaternion, Rect, Size, SizePx, Transform, TransformedRect, Vector3};
use massive_layout::{
    ChildPlacement, LayoutAxis, MeasuredLayout, Offset, Placement, Size as LayoutSize,
};
use massive_motion::Animated;
use massive_scene::prelude::*;
use massive_scene::{Id, Presence};
use massive_shapes::{self as shapes, Shape};

use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    AppliedPlacement, DesktopCommand, FocusIntent, InstancePart, KeyContext, KeyHandler, KeyInput,
    KeyOutcome, LayoutContext, McpActivation, Shortcut, StartInstance, TargetLayout,
    fullscreen_scale, place_container_children, view_size,
};
use crate::instance_store::{InstanceFullScreen, InstanceKind};
use crate::policy::colors;
use crate::policy::constants::{instance_title_bar, structural_animation};
use crate::policy::when::{self, PressingCommandEnter};
use crate::projects::{FullScreenMode, TitleBarPresenter, TitleBarStyle};
use crate::structural_location::{Entry, StructuralLocation};

#[derive(Debug)]
pub struct InstanceRoot {
    // The placement location positions the instance in its launcher. The presenter takes both
    // handles over as its structural location at construction (ADR 0050).
    placement_transform: Handle<Transform>,
    placement_location: Handle<Location>,
    // Holds the title bar, view, and background, and carries the view's fade-in alpha, which the
    // presenter animates. Placement visibility fades the placement location above it (ADR 0050).
    content_location: Handle<Location>,
    // Where the desktop draws behind the view. It shares the view transform with the view
    // location, so it sits where the view sits, but it does not refer to the location the instance
    // owns (ADR 0040). The presenter attaches the background to it, which keeps it alive.
    background_location: Handle<Location>,

    locations: InstanceLocations,
}

/// The content transform and the view transform of an instance. The instance presenter keeps and
/// updates them itself.
#[derive(Debug)]
struct InstanceLocations {
    // The content origin: The top-left corner of the instance's extent (ADR 0019). The title bar
    // and the view are placed relative to it, with the same coordinates layout uses.
    content_transform: Handle<Transform>,

    // The view's own placement inside the content: centered, scaled smaller in full-screen mode.
    // The view location itself belongs to the instance, which places its views relative to it.
    view_transform: Handle<Transform>,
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
            background_location,
            locations: InstanceLocations {
                content_transform,
                view_transform,
            },
        };
        (root, view_location)
    }
}

#[derive(Debug)]
pub struct InstancePresenter {
    id: InstanceId,
    /// The instance's placement location, which animates in the renderer when it moves (ADR 0050).
    location: StructuralLocation,
    /// Fades the view in once it appears, through the alpha of the content location.
    view_alpha: Movement<Animated<f32>>,
    /// These hang under the placement location. Background and view move with that one location,
    /// so they cannot drift apart during an animation.
    locations: InstanceLocations,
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

impl InstancePresenter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: InstanceId,
        initial_center_translation: Option<Vector3>,
        root: InstanceRoot,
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
            background_location,
            locations,
        } = root;

        let mut location = parent.insert_child_from(placement_location, placement_transform);
        // A sibling that another instance opened animates in from the originating instance's
        // center.
        if let Some(origin) = initial_center_translation {
            location.set_entry(Entry::From(Transform::from_translation(origin)));
        }
        content_location.set_alpha(0.0);

        let background = InstanceBackground {
            visual: InstanceBackground::shapes(Rect::ZERO)
                .at(&background_location)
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

        let view_alpha = movement(Animated::new(0.0), move |view_alpha, progress| {
            content_location.set_alpha(*view_alpha.proceed_with(progress));
        })
        .mount();

        Self {
            id,
            location,
            view_alpha,
            locations,
            background,
            title_bar,
            launcher_title,
        }
    }

    /// Shows a changed MCP activation of an instance of this `kind` (ADR 0036).
    pub fn set_mcp_activation(&mut self, mcp_activation: McpActivation, kind: InstanceKind) {
        self.title_bar
            .set_background_color(mcp_activation.instance_title_bar_background(kind));
    }

    /// Returns the instance's structural location, so system tests can find where the renderer
    /// shows it.
    #[cfg(test)]
    pub fn location(&self) -> &StructuralLocation {
        &self.location
    }

    /// The placement transform layout last gave the instance. The renderer may still animate
    /// toward it (ADR 0050).
    pub fn target_transform(&self) -> Transform {
        self.location.local_transform()
    }

    /// Fades in a view the application created with `view_size`.
    pub fn present_view(&mut self, view_size: SizePx) {
        self.view_alpha.modify(move |view_alpha, context| {
            view_alpha.snap(0.0);
            view_alpha.animate_with(
                context,
                1.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });

        self.background.update_rect(Rect::from_size(view_size));
    }

    /// Shows the title of the instance's view in the title bar.
    pub fn set_view_title(&mut self, title: &str) {
        self.title_bar
            .set_text(&title_bar_text(title, &self.launcher_title));
    }

    /// Places the view, and returns its new size when that changed.
    pub fn set_view_placement(&mut self, placement: TransformedRect) -> Option<SizePx> {
        // The background always covers exactly the view.
        let previous_size = pixel_size(self.background.local_rect.size());
        let size = pixel_size(placement.size);

        self.locations
            .view_transform
            .update_if_changed(placement.transform);
        self.background.update_rect(placement.rect());

        (size != previous_size).then_some(size)
    }

    pub fn set_title_bar_placement(&mut self, placement: TransformedRect) {
        self.title_bar.set_placement(placement);
    }

    pub fn set_instance_placement(&mut self, placement: TransformedRect, visible: bool) {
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
        self.location
            .set_presence(Presence::new(placement_transform, visible));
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
    ) -> Result<AppliedPlacement> {
        match part {
            InstancePart::Instance => self.set_instance_placement(placement, visible),
            InstancePart::TitleBar => self.set_title_bar_placement(placement),
            InstancePart::View(view) => {
                return Ok(match self.set_view_placement(placement) {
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
        let instance = &context.instances[self.id];
        match instance.full_screen {
            InstanceFullScreen::Primary => {
                context.configuration[instance.launcher].full_screen_mode
            }
            InstanceFullScreen::Assistant(mode) => mode,
        }
    }

    fn start_instance(&self, input: &KeyInput, context: &KeyContext<'_>) -> DesktopCommand {
        let instance = &context.topology.instances[self.id];
        let kind = InstanceKind::from_modifiers(input.modifiers);
        let parameters = match kind {
            InstanceKind::Primary => instance.parameters.clone(),
            InstanceKind::Assistant => InstanceParameters::default(),
        };

        StartInstance {
            launcher: instance.launcher,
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

fn pixel_size(size: Size) -> SizePx {
    SizePx::new(size.width as u32, size.height as u32)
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
