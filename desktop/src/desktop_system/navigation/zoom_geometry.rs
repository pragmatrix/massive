//! Zoom camera geometry: resolves the camera that frames the focused target at a zoom level
//! from where layout put it, plus the project and slot lookups that decide what is framed.

use massive_applications::InstanceId;
use massive_geometry::{
    Centroid, PixelCamera, Quaternion, Rect, Size, SizePx, Transform, TransformedBox, Vector3,
};
use massive_scene::prelude::*;

use crate::desktop_controls::DesktopControl;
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
                let rect = self
                    .matrix_row_rect_for_project(slot.project, slot.position.row)
                    .expect("a row containing the focused target must have bounds");
                self.camera_for_rect(rect)
                    .expect("a row containing the focused target must have a camera")
            }
            ZoomLevel::Project => self.camera_for_project(slot.project),
        }
    }

    /// The camera that frames an extended selection, its `outline`, with a margin around it (ADR
    /// 0032). It faces the outline. The margin is a fraction of the
    /// `slot_extent` in the outline's own coordinates, so a nested project scales it like its slots
    /// (ADR 0015).
    pub fn camera_for_selection(
        &self,
        outline: &TransformedBox,
        slot_extent: SizePx,
    ) -> PixelCamera {
        let margin = Size::from(slot_extent) * camera::SELECTION_MARGIN_FRACTION;
        let points = Self::box_bounds(outline, margin).points;
        PixelCamera::framing(&points, outline.transform.rotate, self.window_size)
            .expect("a rect has corners")
    }

    /// The camera that shows what both `a` and `b` show in the window (ADR 0032).
    pub fn joined_camera(&self, a: PixelCamera, b: PixelCamera) -> PixelCamera {
        a.joined(&b, self.window_size)
    }

    fn camera_for_project(&self, project: ProjectId) -> PixelCamera {
        self.camera_for_rect(self.project_rect(project))
            .expect("a live project must have camera bounds")
    }

    fn camera_for_instance(&self, instance: InstanceId) -> PixelCamera {
        // In Full Screen Mode (ADR 0014), an instance is as large as the window and scaled down to
        // fit its slot. The camera comes closer by the same scale, so the instance fills the window
        // pixel by pixel.
        Self::pixel_perfect_camera(self.target_box(instance).transform)
    }

    fn camera_for_launcher(&self, launcher: LaunchProfileId) -> PixelCamera {
        Self::pixel_perfect_camera(self.target_box(launcher).transform)
    }

    fn camera_for_slot(&self, content: SlotContent) -> Option<PixelCamera> {
        match content {
            SlotContent::Launcher(launcher) => self.camera_for_launcher_focus(launcher),
            SlotContent::Project(nested) => {
                // Parent slots contain the project's full presented subtree.
                self.camera_for_rect(self.project_rect(nested))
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

        let bounds = self.fold_instance_bounds(instances);
        self.camera_for_bounds(bounds, mean_yaw)
    }

    fn camera_for_bounds(&self, bounds: OverviewBounds, mean_yaw: f64) -> Option<PixelCamera> {
        // Point the camera at the 3D centroid of the visor corners (which carries the arc's z
        // offset, not the flat z=0 plane), rotated by the panels' mean yaw so it looks toward the
        // arc's bulk. The whole-set fit then measures projected extent around that center. An
        // empty point set yields None, letting the depth resolver fall back to an ancestor.
        let centroid = bounds.points.centroid()?;
        let look_at = Transform::new(centroid, Quaternion::from_rotation_y(mean_yaw), 1.0);
        let camera = look_at.to_camera();
        let distance = camera.fit_distance_for_points(&bounds.points, self.window_size)?;
        Some(camera.with_distance(distance))
    }

    // Frame only the instance panels, excluding the launcher's own background rect so the
    // overview doesn't span further left/right than the visible panels.
    fn fold_instance_bounds(&self, instances: &[InstanceId]) -> OverviewBounds {
        let mut bounds: Option<OverviewBounds> = None;
        for &instance in instances {
            let instance_bounds = Self::box_bounds(&self.target_box(instance), Size::default());
            bounds = Some(match bounds {
                Some(existing) => existing.joined(instance_bounds),
                None => instance_bounds,
            });
        }
        bounds.expect("Internal error: a launcher with visors must yield bounds")
    }

    /// The bounds of the matrix row, every assigned slot of that row included — a project-assigned
    /// slot widens it like a launcher does.
    fn matrix_row_rect_for_project(&self, project_id: ProjectId, row: u32) -> Option<Rect> {
        let mut rect: Option<Rect> = None;

        for (position, content) in self.topology.configuration.ordered_slots_of(project_id) {
            if position.row != row {
                continue;
            }

            let slot_rect = self.target_rect(content.target());

            rect = Some(match rect {
                Some(existing) => existing.joined(slot_rect),
                None => slot_rect,
            });
        }

        rect
    }

    fn camera_for_rect(&self, rect: Rect) -> Option<PixelCamera> {
        if rect.is_empty() {
            return None;
        }

        let center = rect.center();
        let center: Transform = (center.x, center.y, 0.0).into();
        let distance = Self::fit_letterbox_distance(rect.size(), self.window_size);
        Some(center.to_camera().with_distance(distance))
    }

    /// The letterboxing camera distance that fits `size` within the window.
    fn fit_letterbox_distance(size: Size, window_size: SizePx) -> f64 {
        let (surface_width, surface_height) = window_size.into();
        let scale_x = surface_width as f64 / size.width;
        let scale_y = surface_height as f64 / size.height;
        let fit_scale = scale_x.min(scale_y).max(f64::MIN_POSITIVE);
        PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) / fit_scale
    }

    /// Returns the bounds of a project with everything in it. Instances on an expanded visor reach
    /// beyond it.
    fn project_rect(&self, project: ProjectId) -> Rect {
        self.topology
            .configuration
            .ordered_slots_of(project)
            .map(|(_, content)| match content {
                SlotContent::Project(nested) => self.project_rect(nested),
                SlotContent::Launcher(launcher) => self.launcher_rect(launcher),
            })
            .fold(self.target_rect(project), |joined, rect| {
                joined.joined(rect)
            })
    }

    fn launcher_rect(&self, launcher: LaunchProfileId) -> Rect {
        self.topology
            .instances
            .of_launcher(launcher)
            .iter()
            .map(|&instance| self.target_rect(instance))
            .fold(self.target_rect(launcher), |joined, rect| {
                joined.joined(rect)
            })
    }

    fn target_rect(&self, target: impl Into<DesktopTarget>) -> Rect {
        Self::box_bounds(&self.target_box(target), Size::default()).rect
    }

    /// Returns the bounds of a box without depth, grown by `margin` on every side. `margin` is in
    /// the box's own coordinates, so it scales with the box.
    fn box_bounds(target: &TransformedBox, margin: Size) -> OverviewBounds {
        let local_rect = target.size.xy().to_rect();
        let grown = Rect {
            left: local_rect.left - margin.width,
            top: local_rect.top - margin.height,
            right: local_rect.right + margin.width,
            bottom: local_rect.bottom + margin.height,
        };
        Self::transform_rect(grown, target.pivoted_at_origin())
    }

    fn transform_rect(rect: Rect, transform: Transform) -> OverviewBounds {
        let quad = rect.to_quad();

        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut points = Vec::with_capacity(4);

        for point in quad {
            let transformed = transform.transform_point((point.x, point.y, 0.0).into());
            min_x = min_x.min(transformed.x);
            min_y = min_y.min(transformed.y);
            max_x = max_x.max(transformed.x);
            max_y = max_y.max(transformed.y);
            points.push(transformed);
        }

        OverviewBounds {
            rect: (min_x, min_y, max_x, max_y).into(),
            points,
        }
    }

    /// Builds a camera that faces what `transform` places, at the distance where one of its pixels
    /// covers one pixel of the window.
    fn pixel_perfect_camera(transform: Transform) -> PixelCamera {
        let look_at = Transform::new(transform.translate, transform.rotate, 1.0);
        look_at.to_camera().with_distance(
            PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) * transform.scale,
        )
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

/// The extent of one or more placed targets: the axis-aligned `rect`, and the transformed corner
/// `points` the visor arc camera needs to fit rotated panels.
#[derive(Debug, Clone)]
struct OverviewBounds {
    rect: Rect,
    points: Vec<Vector3>,
}

impl OverviewBounds {
    fn joined(mut self, mut other: Self) -> Self {
        self.rect = self.rect.joined(other.rect);
        self.points.append(&mut other.points);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focused_scaled_content_keeps_its_local_pixel_scale() {
        let scale = 0.25;
        let camera = ZoomGeometry::pixel_perfect_camera(Transform::from_scale(scale));

        assert_eq!(
            camera.distance,
            PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) * scale
        );
    }
}
