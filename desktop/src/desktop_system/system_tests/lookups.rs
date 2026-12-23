//! What system tests ask the desktop, by target instead of through the layout state, the hierarchy,
//! or the presenters, so a test does not depend on how the desktop stores its answer (ADR 0052).

use massive_applications::ViewId;
use massive_geometry::{Size3, TransformedBox};
use massive_scene::{Id, Location, LocationSpace};

use super::*;
use crate::controls::TargetBox;

impl DesktopSystem {
    /// Returns where layout last placed `target`.
    pub fn target_box(&self, target: FocusableTarget) -> TargetBox {
        target_box(self.placement(&target.into()))
    }

    /// Returns where layout last placed the title bar of `instance`, a part that no
    /// [`FocusableTarget`] names.
    pub fn title_bar_box(&self, instance: InstanceId) -> TargetBox {
        target_box(self.placement(&DesktopTarget::title_bar(instance)))
    }

    /// Returns the box the hover outline surrounds, or `None` while it is not shown.
    pub fn hover_outline_box(&self) -> Option<TargetBox> {
        self.hover_placement().map(target_box)
    }

    /// Returns the box of `launcher` relative to the matrix that contains it, which stays the same
    /// when only its project moves.
    pub fn placement_in_matrix(&self, launcher: LaunchProfileId) -> TransformedBox {
        transformed_box(self.layout_state.local_placement(&launcher.into()))
    }

    /// Returns the view `instance` shows, or `None` before its application created one.
    pub fn view_of(&self, instance: InstanceId) -> Option<ViewId> {
        Some(self.aggregates.instances[instance].view.as_ref()?.id())
    }

    /// Returns the text in the title bar of `instance`.
    pub fn title_of(&self, instance: InstanceId) -> &str {
        self.aggregates.instance_presenters[&instance].title()
    }

    /// Returns the scene location that shows `target`.
    pub fn location_of(&self, target: FocusableTarget) -> Id<Location> {
        match target {
            FocusableTarget::Project(project) => self.aggregates.projects[&project].location().id(),
            FocusableTarget::Launcher(launcher) => {
                self.aggregates.launchers[&launcher].location().id()
            }
            FocusableTarget::Instance(instance) => self.aggregates.instance_presenters[&instance]
                .location()
                .id(),
            FocusableTarget::Desktop | FocusableTarget::View(..) => {
                panic!("no presenter gives access to a location of {target:?}")
            }
        }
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
    pub fn has_target(&self, target: FocusableTarget) -> bool {
        self.aggregates.topology().exists(target)
    }
}

/// Returns the width of `target_box` in its own coordinates, which no transform scales.
pub fn width_of(target_box: TargetBox) -> f64 {
    target_box.bounds.bounds().max.x
}

fn target_box(placement: Placement<Transform, 2>) -> TargetBox {
    TargetBox {
        bounds: transformed_box(placement),
        space: LocationSpace::World,
        visible: placement.visible,
    }
}

fn transformed_box(placement: Placement<Transform, 2>) -> TransformedBox {
    let rect = DesktopLayoutState::transformed_rect(&placement);
    TransformedBox::new(rect.transform, Size3::planar(rect.size))
}
