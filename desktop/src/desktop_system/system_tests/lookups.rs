//! What system tests ask the desktop by target, so a test does not depend on how the controls store
//! the answer (ADR 0052).

use massive_applications::ViewId;
use massive_geometry::TransformedBox;
use massive_scene::{Id, Location};

use super::*;
use crate::controls::{Control, LayoutItem, LayoutItemRef, TargetBox};
use crate::desktop_controls::{InstanceControl, LauncherControl};

impl DesktopSystem {
    /// Returns where layout last placed `target`.
    pub fn target_box(&self, target: DesktopTarget) -> TargetBox {
        let topology = self.aggregates.topology();
        let item = self.control.layout_item_of(target, topology);
        target_box(item.expect("the target is on the desktop"))
    }

    /// Returns where layout last placed the title bar of `instance`, a part that no
    /// [`DesktopTarget`] names.
    pub fn title_bar_box(&self, instance: InstanceId) -> TargetBox {
        target_box(self.instance_control(instance).title_bar_item().to_ref())
    }

    /// Returns the box of `launcher` relative to the project that contains it, which stays the same
    /// when only its project moves.
    pub fn box_in_project(&self, launcher: LaunchProfileId) -> TransformedBox {
        let project = self
            .project_hosting(launcher)
            .expect("the launcher is on the desktop");
        let project = self.target_box(project.into()).bounds;
        let launcher = self.target_box(launcher.into()).bounds;
        TransformedBox::new(
            project.pivoted_at_origin().inverse() * launcher.transform,
            launcher.size,
        )
    }

    /// Returns the view `instance` shows, or `None` before its application created one.
    pub fn view_of(&self, instance: InstanceId) -> Option<ViewId> {
        Some(self.aggregates.instances[instance].view.as_ref()?.id())
    }

    /// Returns the text in the title bar of `instance`.
    pub fn title_of(&self, instance: InstanceId) -> &str {
        self.instance_control(instance).title()
    }

    /// Returns the scene location that shows `target`.
    pub fn location_of(&self, target: DesktopTarget) -> Id<Location> {
        let configuration = &self.aggregates.configuration;
        let item: &LayoutItem = match target {
            DesktopTarget::Project(project) => self
                .control
                .project(project, configuration)
                .expect("the project is on the desktop")
                .layout_item(),
            DesktopTarget::Launcher(launcher) => self.launcher_control(launcher).layout_item(),
            DesktopTarget::Instance(instance) => self.instance_control(instance).layout_item(),
            DesktopTarget::Desktop | DesktopTarget::View(..) => {
                panic!("no test needs the location of {target:?}")
            }
        };
        item.location()
    }

    pub fn launcher_control(&self, launcher: LaunchProfileId) -> &LauncherControl {
        self.control
            .launcher(launcher, &self.aggregates.configuration)
            .expect("the launcher is on the desktop")
    }

    fn instance_control(&self, instance: InstanceId) -> &InstanceControl {
        let Aggregates {
            configuration,
            instances,
            ..
        } = &self.aggregates;
        self.control
            .instance(instance, configuration, instances)
            .expect("the instance runs")
    }

    /// Returns the launcher that `instance` belongs to.
    pub fn launcher_of(&self, instance: InstanceId) -> LaunchProfileId {
        self.aggregates.instances[instance].launcher()
    }

    /// Returns the project that has `content` in one of its slots, or `None` for the root project
    /// and for content that is not on the desktop.
    pub fn project_hosting(&self, content: impl Into<SlotContent>) -> Option<ProjectId> {
        let slot = self.aggregates.configuration.slot_of_content(content)?;
        Some(slot.project)
    }

    /// Returns whether `target` is on the desktop.
    pub fn has_target(&self, target: DesktopTarget) -> bool {
        self.aggregates.topology().exists(target)
    }
}

/// Returns the width of `target_box` in its own coordinates, which no transform scales.
pub fn width_of(target_box: TargetBox) -> f64 {
    target_box.bounds.bounds().max.x
}

fn target_box(item: LayoutItemRef) -> TargetBox {
    item.target_box().expect("layout has placed the item")
}
