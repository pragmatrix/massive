use massive_applications::InstanceId;
use massive_controls::prelude::*;
use massive_controls::{Badge, BadgeStyle, HoverOutline, HoverOutlineStyle};
use massive_geometry::TransformedBox;
use massive_layout::VStack;
use massive_scene::LocationSpace;

use super::{InstanceControl, LauncherControl, ProjectControl, SlotControl};
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    DesktopCommand, DesktopTarget, DesktopTopology, KeyContext, KeyHandler, KeyInput, KeyOutcome,
    SelectionOperation, Shortcut, ZoomLevel,
};
use crate::instance_store::InstanceStore;
use crate::policy::colors;
use crate::policy::constants::{hover_outline, zoom_level_indicator};
use crate::policy::when::{self, PressingEscape};
use crate::projects::{LaunchProfileId, ProjectId, RuntimeConfiguration, SlotContent};

/// Shows the desktop: the root project, and what lies over the whole window.
#[derive(Debug)]
pub struct DesktopControl {
    /// Holds the root project.
    item: Arrangement<VStack>,
    /// The window in front of the camera. What keeps its place in the window is anchored to it.
    viewport: Leaf,
    root: ProjectControl,
    badge: Badge,
    hover_outline: HoverOutline,
}

impl DesktopControl {
    pub fn new(mut root: ProjectControl, window_size: SizePx) -> Self {
        assert_eq!(root.id(), ProjectId::ROOT);
        let mut item = Arrangement::new(VStack::default());
        item.anchor_to(
            LocationSpace::World,
            Anchoring {
                anchor_point: Vector3::ZERO,
                item_point: Vector3::ZERO,
                transform: Transform::IDENTITY,
                visible: true,
            },
        );
        item.insert_at(0.into(), root.layout_item_mut(), ());

        let mut viewport = Leaf::new(LayoutSize::from(window_size));
        viewport.anchor_outpost(
            LocationSpace::Camera,
            Anchoring {
                anchor_point: Vector3::ZERO,
                item_point: Vector3::new(0.5, 0.5, 0.0),
                transform: Transform::IDENTITY,
                visible: true,
            },
            &item,
        );
        let badge = Badge::new(viewport.to_ref(), badge_style());

        Self {
            item,
            viewport,
            root,
            badge,
            hover_outline: HoverOutline::new(hover_outline_style()),
        }
    }

    /// Returns the control of the root project.
    pub fn root(&self) -> &ProjectControl {
        &self.root
    }

    pub fn project(
        &self,
        project: ProjectId,
        configuration: &RuntimeConfiguration,
    ) -> Option<&ProjectControl> {
        if project == ProjectId::ROOT {
            return Some(&self.root);
        }
        match self.slot(project.into(), configuration)? {
            SlotControl::Project(project) => Some(project),
            SlotControl::Launcher(_) => unreachable!("a project's slot holds a project"),
        }
    }

    pub fn project_mut(
        &mut self,
        project: ProjectId,
        configuration: &RuntimeConfiguration,
    ) -> Option<&mut ProjectControl> {
        if project == ProjectId::ROOT {
            return Some(&mut self.root);
        }
        match self.slot_mut(project.into(), configuration)? {
            SlotControl::Project(project) => Some(project),
            SlotControl::Launcher(_) => unreachable!("a project's slot holds a project"),
        }
    }

    /// Keeps the headers of `project` and of the projects around it with `slot`, as far out as each
    /// project holds nothing else. See [`ProjectControl::move_header_on`].
    pub fn move_headers_on(
        &mut self,
        project: ProjectId,
        slot: LayoutItemRef,
        configuration: &RuntimeConfiguration,
    ) {
        let mut next = Some(project);
        while let Some(project) = next
            && configuration.ordered_slots_of(project).nth(1).is_none()
        {
            self.project_mut(project, configuration)
                .expect("a project around a shown slot has a control")
                .move_header_on(slot);
            next = configuration
                .slot_of_content(project)
                .map(|slot| slot.project);
        }
    }

    pub fn launcher(
        &self,
        launcher: LaunchProfileId,
        configuration: &RuntimeConfiguration,
    ) -> Option<&LauncherControl> {
        match self.slot(launcher.into(), configuration)? {
            SlotControl::Launcher(launcher) => Some(launcher),
            SlotControl::Project(_) => unreachable!("a launcher's slot holds a launcher"),
        }
    }

    pub fn launcher_mut(
        &mut self,
        launcher: LaunchProfileId,
        configuration: &RuntimeConfiguration,
    ) -> Option<&mut LauncherControl> {
        match self.slot_mut(launcher.into(), configuration)? {
            SlotControl::Launcher(launcher) => Some(launcher),
            SlotControl::Project(_) => unreachable!("a launcher's slot holds a launcher"),
        }
    }

    pub fn instance(
        &self,
        instance: InstanceId,
        configuration: &RuntimeConfiguration,
        instances: &InstanceStore,
    ) -> Option<&InstanceControl> {
        let launcher = instances.get(instance)?.launcher();
        self.launcher(launcher, configuration)?.instance(instance)
    }

    pub fn instance_mut(
        &mut self,
        instance: InstanceId,
        configuration: &RuntimeConfiguration,
        instances: &InstanceStore,
    ) -> Option<&mut InstanceControl> {
        let launcher = instances.get(instance)?.launcher();
        self.launcher_mut(launcher, configuration)?
            .instance_mut(instance)
    }

    /// Returns the layout item that shows `target`, or `None` when nothing shows it.
    pub fn layout_item_of(
        &self,
        target: DesktopTarget,
        topology: DesktopTopology<'_>,
    ) -> Option<LayoutItemRef> {
        let DesktopTopology {
            configuration,
            instances,
        } = topology;
        let item = match target {
            DesktopTarget::Desktop => self.layout_item(),
            DesktopTarget::Project(project) => self.project(project, configuration)?.layout_item(),
            DesktopTarget::Launcher(launcher) => {
                self.launcher(launcher, configuration)?.layout_item()
            }
            DesktopTarget::Instance(instance) => self
                .instance(instance, configuration, instances)?
                .layout_item(),
            DesktopTarget::View(instance, _) => self
                .instance(instance, configuration, instances)?
                .view()
                .layout_item(),
        };
        Some(item.to_ref())
    }

    /// Finds the control of `content` by following the configuration from the root project.
    ///
    /// Returns `None` while there is none, such as at startup, when the configuration is complete
    /// but the controls are still added one by one.
    pub fn slot(
        &self,
        content: SlotContent,
        configuration: &RuntimeConfiguration,
    ) -> Option<&SlotControl> {
        let hosting_project = configuration.slot_of_content(content)?.project;
        self.project(hosting_project, configuration)?.slot(content)
    }

    fn slot_mut(
        &mut self,
        content: SlotContent,
        configuration: &RuntimeConfiguration,
    ) -> Option<&mut SlotControl> {
        let hosting_project = configuration.slot_of_content(content)?.project;
        self.project_mut(hosting_project, configuration)?
            .slot_mut(content)
    }

    /// Sets the size of a slot in all projects.
    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.root.set_slot_extent(slot_extent);
    }

    pub fn set_window_size(&mut self, window_size: SizePx) {
        self.viewport.set_measured(LayoutSize::from(window_size));
    }

    /// Shows the framed level and the nesting depth of the zoom project (ADR 0018).
    pub fn show_zoom_level(&mut self, zoom_level: ZoomLevel, project_depth: usize) {
        self.badge.show(&zoom_level_text(zoom_level, project_depth));
    }

    /// Moves the hover outline to `outlined`, or fades it out for `None`.
    pub fn set_hover_outline(&self, outlined: Option<TransformedBox>) {
        self.hover_outline.set_outlined(outlined);
    }
}

impl Control for DesktopControl {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        // The viewport shows nothing itself.
        if let Some(resize) = resizes.take(&self.viewport) {
            resize.apply(|_| {});
        }
        self.badge.apply_layout(resizes);
        self.root.apply_layout(resizes);
    }
}

/// The desktop is the outermost level of key delivery: it owns the shortcuts that act on the
/// desktop as a whole.
impl KeyHandler for DesktopControl {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome {
        let command = match Shortcut::from_input(input) {
            // Projects, launchers, and instances enter themselves; the desktop stands for the
            // root project.
            Some(Shortcut::CommandEnter) if context.is_focused => DesktopCommand::Zoom(Zoom::Enter),
            Some(Shortcut::Navigate(direction)) => DesktopCommand::Navigate(direction),
            Some(Shortcut::ExtendSelection(direction)) => {
                DesktopCommand::ExtendSelection(direction)
            }
            Some(Shortcut::MoveSelection(direction)) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::Move(direction))
            }
            Some(shortcut @ (Shortcut::Escape | Shortcut::CommandEscape)) => {
                match when::pressing_escape(shortcut == Shortcut::CommandEscape, context.focus) {
                    PressingEscape::CollapseSelection => DesktopCommand::CollapseSelection,
                    PressingEscape::Escape => DesktopCommand::Escape,
                    PressingEscape::PassToApplication => return KeyOutcome::Pass,
                }
            }
            Some(Shortcut::ZoomIn) => DesktopCommand::Zoom(Zoom::In),
            Some(Shortcut::ZoomOut) => DesktopCommand::Zoom(Zoom::Out),
            Some(Shortcut::NewLauncher) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::AddLauncher)
            }
            Some(Shortcut::Group) => DesktopCommand::ConfigureSelection(SelectionOperation::Group),
            Some(Shortcut::Ungroup) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup)
            }
            _ => return KeyOutcome::Pass,
        };

        KeyOutcome::Consumed(command.into())
    }
}

/// Returns the text of the zoom level indicator (ADR 0018).
fn zoom_level_text(zoom_level: ZoomLevel, project_depth: usize) -> String {
    let label = match zoom_level {
        ZoomLevel::Project => "Project",
        ZoomLevel::Row => "Row",
        ZoomLevel::Slot => "Slot",
        // `Focus` reaches the indicator only on an instance; other targets read as `Slot`.
        ZoomLevel::Focus => "Instance",
    };
    format!("{label} {project_depth}")
}

fn badge_style() -> BadgeStyle {
    BadgeStyle {
        duration: zoom_level_indicator::DURATION,
        fade_in: zoom_level_indicator::FADE_IN,
        fade_out: zoom_level_indicator::FADE_OUT,
        fade_interpolation: zoom_level_indicator::FADE_INTERPOLATION,
        margin: zoom_level_indicator::MARGIN,
        font_size: zoom_level_indicator::FONT_SIZE,
        padding: zoom_level_indicator::PADDING,
        corner_radius: zoom_level_indicator::CORNER_RADIUS,
        background_color: colors::zoom_level_indicator::BACKGROUND
            .with_alpha(colors::zoom_level_indicator::BACKGROUND_OPACITY),
        text_color: colors::zoom_level_indicator::TEXT,
    }
}

fn hover_outline_style() -> HoverOutlineStyle {
    HoverOutlineStyle {
        color: colors::hover_outline::OUTLINE,
        stroke: hover_outline::STROKE,
        motion_profile: hover_outline::PROFILE,
    }
}
