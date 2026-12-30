use std::borrow::BorrowMut;

use anyhow::Result;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use massive_applications::{InstanceId, InstanceMessage, ViewChange, ViewCreationInfo, ViewId};
use massive_controls::layouter::SingleChild;
use massive_controls::prelude::*;
use massive_controls::{
    CameraContext, Control, ControlBehavior, ControlLayout, ControlLayoutMember, FocusReason,
    KeyOutcome, OfferedKeyInput, TitleBar, TitleBarHeight, TitleBarStyle, assemble_control,
    pixel_perfect_camera,
};
use massive_geometry::PixelCamera;
use massive_instances::{HostedView, HostedViewStyle, InstanceRoot};
use massive_layout::{ChildIndex, VStack};

use super::{DesktopDomain, DesktopKeyFacts};
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    self, DesktopCommand, DesktopTarget, FocusIntent, InstanceOrigin, KeyContext, KeyHandler,
    KeyInput, McpActivation, Shortcut, StartInstance, ZoomLevel,
};
use crate::instance_store::InstanceKind;
use crate::policy::colors;
use crate::policy::constants::{instance_title_bar, mcp_indicator};
use crate::policy::when::{self, PressingCommandEnter};

/// Separates the parts of a title, in the title bar as well as in the window title.
pub const TITLE_SEPARATOR: &str = "  ·  ";

/// A running instance: its title bar above its view (ADR 0019).
///
/// The hosted view is its only child, so that the walks through the control tree reach it.
pub type InstanceControl = Control<InstanceParts, DesktopDomain>;

/// What an instance shows besides its view.
#[derive(Debug)]
pub struct InstanceParts {
    id: InstanceId,
    title_bar: TitleBar,
    /// The launcher's name, marked for an assistant, shown after the view's title.
    launcher_title: String,
}

impl InstanceParts {
    /// Creates the control of an instance that shows no view yet.
    pub fn assemble(
        id: InstanceId,
        root: InstanceRoot,
        kind: InstanceKind,
        launcher_name: &str,
        mcp_activation: McpActivation,
        title_bar_metrics: InstanceTitleBarMetrics,
        view_size: SizePx,
    ) -> InstanceControl {
        let launcher_title = launcher_title(launcher_name, kind);
        let style = TitleBarStyle {
            background_color: mcp_activation.instance_title_bar_background(kind),
            text_color: colors::title_bar::TEXT,
            font_size: title_bar_metrics.font_size,
            indent: title_bar_metrics.indent,
            height: TitleBarHeight::Fixed(title_bar_metrics.height),
            color_motion_profile: mcp_indicator::COLOR_PROFILE,
        };
        let parts = Self {
            id,
            title_bar: TitleBar::new(style, &title_bar_text("", &launcher_title)),
            launcher_title,
        };
        let layout = ControlLayout::stacked(
            VStack::default(),
            [
                ControlLayoutMember::part(Self::title_bar),
                ControlLayoutMember::children(SingleChild),
            ],
        );
        let mut instance = assemble_control(parts, (), layout);
        instance
            .layout_item_mut()
            .set_hit_target(DesktopTarget::Instance(id));

        let view_style = HostedViewStyle {
            background_color: colors::instance::BACKGROUND,
        };
        let mut view = HostedView::assemble(view_size, root, view_style);
        // A control starts with its `ControlId` as hit target, but the desktop's hit test expects a
        // `DesktopTarget` and panics otherwise, until step 6 of ADR 0055. Without a target, a ray
        // passes through to the instance.
        view.layout_item_mut().clear_hit_target();
        instance.children.insert_at(0.into(), (), view);
        instance
    }

    /// Shows a changed MCP activation of an instance of this `kind` (ADR 0036).
    pub fn set_mcp_activation(&mut self, mcp_activation: McpActivation, kind: InstanceKind) {
        self.title_bar
            .set_background_color(mcp_activation.instance_title_bar_background(kind));
    }

    /// Returns the layout item of the title bar.
    #[cfg(test)]
    pub fn title_bar_item(&self) -> LayoutItemRef {
        self.title_bar.layout_item()
    }

    /// Returns the text of the title bar.
    #[cfg(test)]
    pub fn title(&self) -> &str {
        self.title_bar.text()
    }

    /// Returns the title bar for the layout to place.
    fn title_bar(&mut self) -> &mut dyn ControlPart {
        &mut self.title_bar
    }

    /// Shows the title of the instance's view in the title bar.
    fn set_view_title(&mut self, title: &str) {
        self.title_bar
            .set_text(&title_bar_text(title, &self.launcher_title));
    }

    /// Returns the command that starts another instance from this one.
    fn start_instance(&self, kind: InstanceKind) -> DesktopCommand {
        StartInstance {
            origin: InstanceOrigin::Instance(self.id),
            instance: Uuid::new_v4().into(),
            root: None,
            kind,
            focus: FocusIntent::Follow,
        }
        .into()
    }
}

/// The operations of an instance that reach its view, which is a child and not one of its parts.
///
/// It is a trait, because only `massive-controls` can add methods to [`Control`]. The bodies are
/// its defaults, so that each signature is written once.
pub trait InstanceOperations: BorrowMut<InstanceControl> {
    /// Returns the control that shows the application's view.
    fn view(&self) -> &Control<HostedView, DesktopDomain> {
        self.borrow().children[0.into()]
            .get()
            .expect("the child of an instance is its hosted view")
    }

    /// Returns the control that shows the application's view, for changing its size or sending it
    /// an event.
    ///
    /// What also changes the title bar or the hit target goes through [`Self::show_view`],
    /// [`Self::remove_view`], and [`Self::apply_view_change`].
    fn view_mut(&mut self) -> &mut Control<HostedView, DesktopDomain> {
        self.borrow_mut().children[0.into()]
            .get_mut()
            .expect("the child of an instance is its hosted view")
    }

    /// Fades in the view the application created, and sends its events to `event_sender`.
    ///
    /// Fails when the instance shows a view already.
    fn show_view(
        &mut self,
        view: &ViewCreationInfo,
        event_sender: UnboundedSender<InstanceMessage>,
    ) -> Result<()> {
        let target = DesktopTarget::View(self.borrow().content.id, view.id);
        let hosted_view = self.view_mut();
        hosted_view.content.show(view, event_sender)?;
        hosted_view.layout_item_mut().set_hit_target(target);
        Ok(())
    }

    /// Hides the view the application destroyed, and its title.
    ///
    /// Fails when the instance does not show `view`.
    fn remove_view(&mut self, view: ViewId) -> Result<()> {
        let hosted_view = self.view_mut();
        hosted_view.content.hide(view)?;
        hosted_view.layout_item_mut().clear_hit_target();
        self.borrow_mut().content.set_view_title("");
        Ok(())
    }

    /// Applies what the application changed about its view, also to the title bar.
    ///
    /// Fails when the instance does not show `view`.
    fn apply_view_change(&mut self, view: ViewId, change: ViewChange) -> Result<()> {
        let is_new_title = matches!(change, ViewChange::SetTitle(_));
        let Control {
            content: parts,
            children,
            ..
        } = self.borrow_mut();
        let hosted_view = &mut children[0.into()]
            .get_mut::<HostedView>()
            .expect("the child of an instance is its hosted view")
            .content;
        hosted_view.apply_change(view, change)?;
        if is_new_title && let Some(window_state) = hosted_view.window_state() {
            parts.set_view_title(&window_state.title);
        }
        Ok(())
    }
}

impl InstanceOperations for InstanceControl {}

impl ControlBehavior<DesktopDomain> for InstanceParts {
    type ChildLayouter = SingleChild;

    /// Takes the shortcuts of an instance, and every other key while it has the focus itself.
    fn handle_key_input(
        instance: &InstanceControl,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand> {
        match key.facts.shortcut {
            Some(Shortcut::CommandEnter) => {
                match when::pressing_command_enter(key.facts.fully_zoomed_in) {
                    PressingCommandEnter::Act => {}
                    PressingCommandEnter::ZoomFirst => {
                        return KeyOutcome::Consumed(DesktopCommand::Zoom(Zoom::Enter));
                    }
                }
            }
            Some(Shortcut::StartInstance) => {
                let kind = InstanceKind::from_modifiers(key.input.modifiers);
                return KeyOutcome::Consumed(instance.content.start_instance(kind));
            }
            Some(Shortcut::CloseInstance) => {
                // Architecture: Shouldn't this just end the current view, and let the
                // instance decide then?
                return KeyOutcome::Consumed(DesktopCommand::StopInstance(instance.content.id));
            }
            _ => {}
        }

        if key.is_focused {
            // Dropped here. Otherwise, Esc would leave an instance whose title bar was clicked, and
            // Cmd+A would select all slots.
            KeyOutcome::Forward(key.input.view_event().clone())
        } else {
            KeyOutcome::Pass
        }
    }

    /// Computes the camera that shows the instance pixel by pixel when fully zoomed in, also while
    /// its view has the focus.
    fn camera(
        instance: &InstanceControl,
        _focused_child: Option<ChildIndex>,
        context: &CameraContext<DesktopDomain>,
    ) -> Option<PixelCamera> {
        if context.zoom_level != ZoomLevel::Focus {
            return None;
        }
        // In Full Screen Mode (ADR 0014), an instance is as large as the window and scaled down to
        // fit its slot. The camera comes closer by the same scale, so the instance fills the window
        // pixel by pixel.
        let target = instance.layout_item().target_box()?;
        Some(pixel_perfect_camera(target.bounds.transform))
    }

    /// Finds the shown view, or returns `None` when there is none or on Zoom In, which ends at the
    /// instance.
    fn find_child_to_focus(instance: &InstanceControl, reason: FocusReason) -> Option<ChildIndex> {
        match reason {
            FocusReason::ZoomingIn => None,
            FocusReason::Moving(_) | FocusReason::Entering | FocusReason::Replacing => instance
                .view()
                .content
                .application_view_id()
                .map(|_| 0.into()),
        }
    }
}

/// Asks the behavior, until keys are offered to the behaviors themselves (step 6 of ADR 0055).
///
/// Passes on a key that the behavior forwards to the instance itself, because the instance is the
/// last level then, and the key is dropped.
impl KeyHandler for InstanceControl {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext) -> desktop_system::KeyOutcome {
        let key = OfferedKeyInput {
            input,
            is_focused: context.is_focused,
            facts: &DesktopKeyFacts {
                shortcut: Shortcut::from_input(input),
                fully_zoomed_in: context.fully_zoomed_in,
            },
        };
        match InstanceParts::handle_key_input(self, &key) {
            KeyOutcome::Consumed(command) => desktop_system::KeyOutcome::Consumed(command.into()),
            KeyOutcome::Pass | KeyOutcome::Forward(_) => desktop_system::KeyOutcome::Pass,
        }
    }
}

/// The last level of the focus path: the application receives every key that reaches it.
impl KeyHandler for HostedView {
    fn handle_key(&self, input: &KeyInput, _context: &KeyContext) -> desktop_system::KeyOutcome {
        desktop_system::KeyOutcome::Forward(input.view_event().clone())
    }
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

/// Returns the extent of an instance for a regular `view_size`: its title bar above the view
/// (ADR 0019).
pub fn instance_extent(view_size: SizePx, title_bar_height: u32) -> SizePx {
    SizePx::new(view_size.width, view_size.height + title_bar_height)
}

/// The launcher's name, marked for an assistant instance, which does not run the launcher's
/// configured parameters (ADR 0019).
fn launcher_title(launcher_name: &str, kind: InstanceKind) -> String {
    match kind {
        InstanceKind::Primary => launcher_name.to_string(),
        InstanceKind::Assistant => format!("{launcher_name} (assistant)"),
    }
}

/// The title bar's text: the view's title followed by the launcher's title.
fn title_bar_text(view_title: &str, launcher_title: &str) -> String {
    if view_title.is_empty() {
        launcher_title.to_string()
    } else {
        format!("{view_title}{TITLE_SEPARATOR}{launcher_title}")
    }
}
