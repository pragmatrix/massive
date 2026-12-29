//! Zoom camera geometry: resolves the camera that frames the focused target at a zoom level
//! from where layout put it, plus the project and slot lookups that decide what is framed.

use massive_applications::InstanceId;
use massive_controls::{OverviewBounds, pixel_perfect_camera};
use massive_geometry::{PixelCamera, Size, SizePx, Transform, TransformedBox};

use crate::controls::DesktopControl;
use crate::desktop_system::topology::DesktopTopology;
use crate::desktop_system::{DesktopTarget, ZoomLevel};
use crate::policy::constants::camera;
use crate::projects::{LaunchProfileId, ProjectId, ProjectSlot, SlotContent};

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
            return self.camera_for_project(self.project_of(target));
        };

        match level.normalized(target.is_instance_target()) {
            ZoomLevel::Focus if target.is_instance_target() => {
                let instance = target
                    .instance()
                    .expect("an instance target belongs to an instance");
                self.camera_for_instance(instance)
            }
            ZoomLevel::Focus | ZoomLevel::Slot => self
                .camera_for_slot(content)
                .expect("a configured project slot must have a camera"),
            ZoomLevel::Row => {
                let bounds = self
                    .matrix_row_bounds_for_project(slot.project, slot.position.row)
                    .expect("a row containing the focused target must have bounds");
                bounds
                    .camera(self.window_size)
                    .expect("a row containing the focused target must have a camera")
            }
            ZoomLevel::Project => self.camera_for_project(slot.project),
        }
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
        let bounds = OverviewBounds::of(outline, margin);
        PixelCamera::framing(bounds.corners(), outline.transform.rotate, self.window_size)
            .expect("a rect has corners")
    }

    /// The camera that shows what both `a` and `b` show in the window (ADR 0032).
    pub fn joined_camera(&self, a: PixelCamera, b: PixelCamera) -> PixelCamera {
        a.joined(&b, self.window_size)
    }

    fn camera_for_project(&self, project: ProjectId) -> PixelCamera {
        self.project_bounds(project)
            .camera(self.window_size)
            .expect("a live project must have camera bounds")
    }

    fn camera_for_instance(&self, instance: InstanceId) -> PixelCamera {
        // In Full Screen Mode (ADR 0014), an instance is as large as the window and scaled down to
        // fit its slot. The camera comes closer by the same scale, so the instance fills the window
        // pixel by pixel.
        pixel_perfect_camera(self.target_box(instance).transform)
    }

    fn camera_for_launcher(&self, launcher: LaunchProfileId) -> PixelCamera {
        pixel_perfect_camera(self.target_box(launcher).transform)
    }

    fn camera_for_slot(&self, content: SlotContent) -> Option<PixelCamera> {
        match content {
            SlotContent::Launcher(launcher) => self.camera_for_launcher_focus(launcher),
            SlotContent::Project(nested) => {
                // Parent slots contain the project's full presented subtree.
                self.project_bounds(nested).camera(self.window_size)
            }
        }
    }

    fn camera_for_launcher_focus(&self, launcher: LaunchProfileId) -> Option<PixelCamera> {
        let instances = self.topology.instances.of_launcher(launcher);
        if instances.len() <= 1 {
            // A launcher with zero or one visor has no arc to union — frame the launcher itself.
            return Some(self.camera_for_launcher(launcher));
        }

        self.camera_for_visor_arc(instances)
    }

    // Orient toward the arc's asymmetric mass: the arc is re-centered on the focused panel, so
    // an off-center focus fans the other panels to one side and their panel yaws average to a
    // nonzero angle. Use that mean yaw (≈0 when focus is centered) to rotate the camera toward
    // the bulk, keeping the fit centered on the union of all visors.
    fn camera_for_visor_arc(&self, instances: &[InstanceId]) -> Option<PixelCamera> {
        let transforms: Vec<Transform> = instances
            .iter()
            .map(|&instance| self.target_box(instance).transform)
            .collect();
        let mean_yaw = transforms
            .iter()
            // Panels are pure Y-rotations (`from_rotation_y`), so yaw is recoverable from the
            // quaternion's y/w components without an euler-rotation dependency.
            .map(|t| 2.0 * t.rotate.y.atan2(t.rotate.w))
            .sum::<f64>()
            / transforms.len() as f64;

        self.fold_instance_bounds(instances)
            .camera_turned_by(mean_yaw, self.window_size)
    }

    // Frame only the instance panels, excluding the launcher's own background rect so the
    // overview doesn't span further left/right than the visible panels.
    fn fold_instance_bounds(&self, instances: &[InstanceId]) -> OverviewBounds {
        let bounds = instances
            .iter()
            .map(|&instance| self.target_bounds(instance))
            .reduce(OverviewBounds::joined);
        bounds.expect("Internal error: a launcher with visors must yield bounds")
    }

    /// The bounds of the matrix row, every assigned slot of that row included — a project-assigned
    /// slot widens it like a launcher does.
    fn matrix_row_bounds_for_project(
        &self,
        project_id: ProjectId,
        row: u32,
    ) -> Option<OverviewBounds> {
        self.topology
            .configuration
            .ordered_slots_of(project_id)
            .filter(|(position, _)| position.row == row)
            .map(|(_, content)| self.target_bounds(content.target()))
            .reduce(OverviewBounds::joined)
    }

    /// Returns the bounds of a project with everything in it. Instances on an expanded visor reach
    /// beyond it.
    fn project_bounds(&self, project: ProjectId) -> OverviewBounds {
        self.topology
            .configuration
            .ordered_slots_of(project)
            .map(|(_, content)| match content {
                SlotContent::Project(nested) => self.project_bounds(nested),
                SlotContent::Launcher(launcher) => self.launcher_bounds(launcher),
            })
            .fold(self.target_bounds(project), OverviewBounds::joined)
    }

    fn launcher_bounds(&self, launcher: LaunchProfileId) -> OverviewBounds {
        self.topology
            .instances
            .of_launcher(launcher)
            .iter()
            .map(|&instance| self.target_bounds(instance))
            .fold(self.target_bounds(launcher), OverviewBounds::joined)
    }

    fn target_bounds(&self, target: impl Into<DesktopTarget>) -> OverviewBounds {
        OverviewBounds::of(&self.target_box(target), Size::default())
    }

    /// Returns where `target` is once its animations have ended.
    fn target_box(&self, target: impl Into<DesktopTarget>) -> TransformedBox {
        self.control
            .layout_item_of(target.into(), self.topology)
            .and_then(|item| item.target_box())
            .expect("the camera frames only what has been laid out")
            .bounds
    }
}
