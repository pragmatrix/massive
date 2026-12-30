use derive_more::From;

use massive_controls::prelude::*;

use super::{LauncherControl, ProjectControl};
use crate::projects::SlotContent;

/// Shows what a slot holds.
#[derive(Debug, From)]
pub enum SlotControl {
    Project(Box<ProjectControl>),
    Launcher(Box<LauncherControl>),
}

impl SlotControl {
    pub fn content(&self) -> SlotContent {
        match self {
            Self::Project(project) => project.id().into(),
            Self::Launcher(launcher) => launcher.content.id().into(),
        }
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        match self {
            Self::Project(project) => project.set_slot_extent(slot_extent),
            Self::Launcher(launcher) => launcher.content.set_slot_extent(slot_extent),
        }
    }
}

impl ControlPart for SlotControl {
    fn layout_item(&self) -> LayoutItemRef {
        match self {
            Self::Project(project) => project.layout_item(),
            Self::Launcher(launcher) => launcher.layout_item(),
        }
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        match self {
            Self::Project(project) => project.layout_item_mut(),
            Self::Launcher(launcher) => launcher.layout_item_mut(),
        }
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        match self {
            Self::Project(project) => project.apply_layout(resizes),
            Self::Launcher(launcher) => launcher.apply_layout(resizes),
        }
    }
}
