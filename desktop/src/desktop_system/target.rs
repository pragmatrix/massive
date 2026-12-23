use massive_applications::{InstanceId, ViewId};

use crate::projects::{LaunchProfileId, ProjectId};

/// What the keyboard focus and the pointer can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DesktopTarget {
    Desktop,
    Project(ProjectId),
    Launcher(LaunchProfileId),
    /// Its title bar belongs to it, and so does its view until the application shows one.
    Instance(InstanceId),
    /// The view of an application, together with the instance that shows it.
    View(InstanceId, ViewId),
}

impl DesktopTarget {
    /// Returns whether the target is an instance or its view.
    pub fn is_instance_target(&self) -> bool {
        matches!(self, Self::Instance(_) | Self::View(..))
    }

    /// Returns the instance the target is or belongs to: `Some` for an instance and its view.
    pub fn instance(&self) -> Option<InstanceId> {
        match *self {
            Self::Instance(instance) | Self::View(instance, _) => Some(instance),
            Self::Desktop | Self::Project(_) | Self::Launcher(_) => None,
        }
    }

    /// The project the target stands for; `Desktop` stands for the root project.
    pub fn stands_for_project(&self) -> Option<ProjectId> {
        match *self {
            Self::Project(project) => Some(project),
            Self::Desktop => Some(ProjectId::ROOT),
            Self::Launcher(_) | Self::Instance(_) | Self::View(..) => None,
        }
    }
}

impl From<ProjectId> for DesktopTarget {
    fn from(project: ProjectId) -> Self {
        Self::Project(project)
    }
}

impl From<LaunchProfileId> for DesktopTarget {
    fn from(launcher: LaunchProfileId) -> Self {
        Self::Launcher(launcher)
    }
}

impl From<InstanceId> for DesktopTarget {
    fn from(instance: InstanceId) -> Self {
        Self::Instance(instance)
    }
}
