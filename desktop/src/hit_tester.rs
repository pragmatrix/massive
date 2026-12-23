use derive_more::Constructor;

use massive_geometry::{Point, Vector3};
use massive_renderer::RenderGeometry;
use massive_scene::CameraRay;

use crate::arrangement_tree::current_layout;
use crate::controls::DesktopControl;
use crate::desktop_system::DesktopTopology;
use crate::{DesktopTarget, HitTest};

/// Finds what is at a point of the window.
#[derive(Debug, Constructor)]
pub struct HitTester<'a> {
    control: &'a DesktopControl,
    topology: DesktopTopology<'a>,
    geometry: &'a RenderGeometry,
}

impl HitTest<DesktopTarget> for HitTester<'_> {
    fn hit_test(
        &self,
        screen_pos: Point,
        target: Option<&DesktopTarget>,
    ) -> Option<(DesktopTarget, Vector3)> {
        let camera_ray = self.geometry.camera_ray(screen_pos)?;
        match target {
            Some(&target) => self.hit_test_plane(&camera_ray, target),
            None => current_layout::hit_test(&camera_ray)
                .map(|hit| (hit.target, hit.local_pos))
                // Any position inside the window that misses all content maps to the desktop, so
                // the pointer focus is never lost over empty margins. A cleared pointer focus
                // (`None`) then means only that pointer feedback is suppressed (keyboard navigation
                // active), which is what drives cursor visibility.
                .or_else(|| self.hit_test_plane(&camera_ray, DesktopTarget::Desktop)),
        }
    }
}

impl HitTester<'_> {
    fn hit_test_plane(
        &self,
        camera_ray: &CameraRay,
        target: DesktopTarget,
    ) -> Option<(DesktopTarget, Vector3)> {
        let item = self.control.layout_item_of(target, self.topology)?;
        let local_pos = current_layout::hit_test_plane(camera_ray, item)?;
        Some((target, local_pos))
    }
}
