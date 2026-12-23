use derive_more::From;

use massive_geometry::SizePx;

use super::{LauncherControl, ProjectControl};
use crate::controls::{Control, LayoutItem, Resizes};
use crate::projects::SlotContent;

/// Shows what a slot holds.
#[derive(Debug, From)]
pub enum SlotControl {
    Project(ProjectControl),
    Launcher(LauncherControl),
}

impl SlotControl {
    pub fn content(&self) -> SlotContent {
        match self {
            Self::Project(project) => project.id().into(),
            Self::Launcher(launcher) => launcher.id().into(),
        }
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        match self {
            Self::Project(project) => project.layout_item_mut(),
            Self::Launcher(launcher) => launcher.layout_item_mut(),
        }
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        match self {
            Self::Project(project) => project.set_slot_extent(slot_extent),
            Self::Launcher(launcher) => launcher.set_slot_extent(slot_extent),
        }
    }
}

impl Control for SlotControl {
    fn layout_item(&self) -> &LayoutItem {
        match self {
            Self::Project(project) => project.layout_item(),
            Self::Launcher(launcher) => launcher.layout_item(),
        }
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        match self {
            Self::Project(project) => project.apply_layout(resizes),
            Self::Launcher(launcher) => launcher.apply_layout(resizes),
        }
    }
}
