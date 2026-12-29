use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use massive_applications::{
    InstanceId, InstanceMessage, InstanceParameters, ViewChange, ViewCreationInfo, ViewEvent,
};
use massive_controls::prelude::*;
use massive_controls::{Control, TitleBar, TitleBarHeight, TitleBarStyle};
use massive_instances::{HostedView, HostedViewStyle, InstanceRoot};
use massive_layout::VStack;

use super::DesktopDomain;
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    DesktopCommand, DesktopTarget, FocusIntent, KeyContext, KeyHandler, KeyInput, KeyOutcome,
    McpActivation, Shortcut, StartInstance,
};
use crate::instance_store::InstanceKind;
use crate::policy::colors;
use crate::policy::constants::{instance_title_bar, mcp_indicator};
use crate::policy::when::{self, PressingCommandEnter};

/// Separates the parts of a title, in the title bar as well as in the window title.
pub const TITLE_SEPARATOR: &str = "  ·  ";

/// Shows a running instance: its title bar above its view (ADR 0019).
#[derive(Debug)]
pub struct InstanceControl {
    id: InstanceId,
    /// The title bar above the view.
    item: Arrangement<VStack>,
    title_bar: TitleBar,
    view: Control<HostedView, DesktopDomain>,
    /// The launcher's name, marked for an assistant, shown after the view's title.
    launcher_title: String,
}

impl InstanceControl {
    pub fn new(
        id: InstanceId,
        root: InstanceRoot,
        kind: InstanceKind,
        launcher_name: &str,
        mcp_activation: McpActivation,
        title_bar_metrics: InstanceTitleBarMetrics,
        view_size: SizePx,
    ) -> Self {
        let launcher_title = launcher_title(launcher_name, kind);
        let style = TitleBarStyle {
            background_color: mcp_activation.instance_title_bar_background(kind),
            text_color: colors::title_bar::TEXT,
            font_size: title_bar_metrics.font_size,
            indent: title_bar_metrics.indent,
            height: TitleBarHeight::Fixed(title_bar_metrics.height),
            color_motion_profile: mcp_indicator::COLOR_PROFILE,
        };
        let mut title_bar = TitleBar::new(style, &title_bar_text("", &launcher_title));
        title_bar
            .layout_item_mut()
            .set_hit_target(DesktopTarget::Instance(id));
        let view_style = HostedViewStyle {
            background_color: colors::instance::BACKGROUND,
        };
        let mut view = HostedView::assemble(view_size, root, view_style);
        view.layout_item_mut()
            .set_hit_target(DesktopTarget::Instance(id));

        let mut item = Arrangement::new(VStack::default());
        item.insert_at(0.into(), title_bar.layout_item_mut(), ());
        item.insert_at(1.into(), view.layout_item_mut(), ());

        Self {
            id,
            item,
            title_bar,
            view,
            launcher_title,
        }
    }

    /// Returns the control that shows the application's view.
    pub fn view(&self) -> &Control<HostedView, DesktopDomain> {
        &self.view
    }

    /// Sets the size the view gets.
    pub fn set_view_size(&mut self, view_size: SizePx) {
        self.view.content.set_view_size(view_size);
    }

    /// Fades in the view the application created, and sends its events to `events`.
    pub fn show_view(&mut self, view: &ViewCreationInfo, events: UnboundedSender<InstanceMessage>) {
        let target = DesktopTarget::View(self.id, view.id);
        self.view.layout_item_mut().set_hit_target(target);
        self.view.content.show(view, events);
    }

    /// Hides the view the application destroyed, and its title.
    pub fn remove_view(&mut self) {
        self.view
            .layout_item_mut()
            .set_hit_target(DesktopTarget::Instance(self.id));
        self.view.content.hide();
        self.set_view_title("");
    }

    /// Applies what the application changed about the shown view, also to the title bar.
    pub fn apply_view_change(&mut self, change: ViewChange) {
        if let ViewChange::SetTitle(title) = &change {
            self.set_view_title(title);
        }
        self.view.content.apply_change(change);
    }

    /// Sends an event to the shown view, or drops it while no view is shown.
    pub fn send_view_event(&mut self, event: ViewEvent) {
        self.view.content.send_event(event);
    }

    /// Shows the title of the instance's view in the title bar.
    fn set_view_title(&mut self, title: &str) {
        self.title_bar
            .set_text(&title_bar_text(title, &self.launcher_title));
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

    fn start_instance(&self, input: &KeyInput, context: &KeyContext<'_>) -> DesktopCommand {
        let instance = &context.topology.instances[self.id];
        let kind = InstanceKind::from_modifiers(input.modifiers);
        let parameters = match kind {
            InstanceKind::Primary => instance.parameters.clone(),
            InstanceKind::Assistant => InstanceParameters::default(),
        };

        StartInstance {
            launcher: instance.launcher(),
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

impl ControlPart for InstanceControl {
    fn layout_item(&self) -> LayoutItemRef {
        self.item.to_ref()
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if !resizes.affects(&self.item) {
            return;
        }
        self.title_bar.apply_layout(resizes);
        self.view.apply_layout(resizes);
    }
}

/// The level above the application: instance shortcuts stop here, every other key reaches the
/// application.
impl KeyHandler for InstanceControl {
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

/// The last level of the focus path: the application receives every key that reaches it.
impl KeyHandler for HostedView {
    fn handle_key(&self, input: &KeyInput, _context: &KeyContext<'_>) -> KeyOutcome {
        KeyOutcome::Forward(input.view_event().clone())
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
