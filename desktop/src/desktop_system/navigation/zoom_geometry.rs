//! Zoom camera geometry: resolves the camera that frames the focused target at a zoom level
//! from where layout put it, plus the project and slot lookups that decide what is framed.

use massive_applications::InstanceId;
use massive_controls::{CameraContext, ControlBehavior, box_corners};
use massive_geometry::{PixelCamera, Size, SizePx, TransformedBox};

use crate::controls::{
    DesktopControl, DesktopDomain, InstanceParts, LauncherParts, ProjectOperations, ProjectParts,
};
use crate::desktop_system::topology::DesktopTopology;
use crate::desktop_system::{DesktopTarget, ZoomLevel};
use crate::policy::constants::camera;
use crate::projects::{ProjectId, ProjectSlot, SlotContent};

/// Resolves where the camera points for a zoom level, from where layout put the targets.
#[derive(Debug)]
pub struct ZoomGeometry<'a> {
    control: &'a DesktopControl,
    topology: DesktopTopology<'a>,
    window_size: SizePx,
}

impl<'a> ZoomGeometry<'a> {
    pub fn new(
        control: &'a DesktopControl,
        topology: DesktopTopology<'a>,
        window_size: SizePx,
    ) -> Self {
        Self {
            control,
            topology,
            window_size,
        }
    }

    pub fn parent_project_of(&self, project: ProjectId) -> Option<ProjectId> {
        let slot = self.topology.configuration.slot_of_content(project)?;
        Some(slot.project)
    }

    pub fn project_nesting_depth(&self, project: ProjectId) -> usize {
        self.topology.configuration.project_depth(project)
    }

    /// The project whose matrix holds `target`'s slot. A project target is a slot of its parent;
    /// the root project, which no matrix hosts, is its own zoom project.
    pub fn project_of(&self, target: DesktopTarget) -> ProjectId {
        match target.stands_for_project() {
            Some(project) => self.parent_project_of(project).unwrap_or(project),
            None => self.topology.project_of_target(target),
        }
    }

    /// The slot `target` belongs to, together with its content. `None` for the desktop and the root
    /// project, which no slot hosts.
    pub fn slot_of(&self, target: DesktopTarget) -> Option<(SlotContent, ProjectSlot)> {
        self.topology.slot_of_target(target)
    }

    pub fn resolve_camera_for_target(
        &self,
        target: DesktopTarget,
        level: ZoomLevel,
    ) -> PixelCamera {
        let Some((content, slot)) = self.slot_of(target) else {
            return self
                .camera_for_project(self.project_of(target), None, ZoomLevel::Focus)
                .expect("a live project must have a camera");
        };

        let camera = match level.normalized(target.is_instance_target()) {
            ZoomLevel::Focus if target.is_instance_target() => {
                let instance = target
                    .instance()
                    .expect("an instance target belongs to an instance");
                self.camera_for_instance(instance)
            }
            ZoomLevel::Focus | ZoomLevel::Slot => self.camera_for_slot(content),
            level @ (ZoomLevel::Row | ZoomLevel::Project) => {
                self.camera_for_project(slot.project, Some(content), level)
            }
        };
        camera.expect("a focused target has been laid out and has a camera")
    }

    /// The camera that frames an extended selection, its `outline`, with a margin around it (ADR
    /// 0032). It faces the outline. The margin is a fraction of the `slot_extent` in the outline's
    /// own coordinates, so a nested project scales it like its slots (ADR 0015).
    pub fn camera_for_selection(
        &self,
        outline: &TransformedBox,
        slot_extent: SizePx,
    ) -> PixelCamera {
        let margin = Size::from(slot_extent) * camera::SELECTION_MARGIN_FRACTION;
        let corners = box_corners(outline, margin);
        PixelCamera::framing(&corners, outline.transform.rotate, self.window_size)
            .expect("a rect has corners")
    }

    /// The camera that shows what both `a` and `b` show in the window (ADR 0032).
    pub fn joined_camera(&self, a: PixelCamera, b: PixelCamera) -> PixelCamera {
        a.joined(&b, self.window_size)
    }

    /// Computes the camera that `project` answers with at `level`, while `focused_slot`, one of its
    /// slots, or the project itself has the focus.
    fn camera_for_project(
        &self,
        project: ProjectId,
        focused_slot: Option<SlotContent>,
        level: ZoomLevel,
    ) -> Option<PixelCamera> {
        let project = self.control.project(project, self.topology.configuration)?;
        let focused_child = focused_slot.and_then(|content| project.index_of_slot(content));
        ProjectParts::camera(project, focused_child, &self.camera_context(level))
    }

    fn camera_for_instance(&self, instance: InstanceId) -> Option<PixelCamera> {
        let DesktopTopology {
            configuration,
            instances,
        } = self.topology;
        let instance = self.control.instance(instance, configuration, instances)?;
        InstanceParts::camera(instance, None, &self.camera_context(ZoomLevel::Focus))
    }

    fn camera_context(&self, zoom_level: ZoomLevel) -> CameraContext<DesktopDomain> {
        CameraContext {
            zoom_level,
            window_size: self.window_size,
        }
    }

    fn camera_for_slot(&self, content: SlotContent) -> Option<PixelCamera> {
        match content {
            SlotContent::Launcher(launcher) => {
                let launcher = self
                    .control
                    .launcher(launcher, self.topology.configuration)?;
                LauncherParts::camera(launcher, None, &self.camera_context(ZoomLevel::Slot))
            }
            SlotContent::Project(nested) => self.camera_for_project(nested, None, ZoomLevel::Slot),
        }
    }
}
