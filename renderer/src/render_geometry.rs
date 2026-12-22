//! The full geometry of a renderer.
//!
//! This includes it's surface size up to the pixel view projection.
// Architecture: Might need move this up to the shell where the AsyncWindowRenderer uses it first.
// Architecture: This is slightly over-engineered. Dependency tracking is probably not worth it.
use std::cell::RefCell;

use massive_geometry::{
    Bounds3, DepthRange, Matrix4, PerspectiveDivide, PixelCamera, Plane, Point, Ray, RayHit,
    SizePx, Vector3, Vector4,
};
use massive_scene::LocationSpace;

use crate::{Version, tools::Versioned};

/// The per-space view projections used to render a frame.
///
/// Architecture: The projections are mathematically independent, but resolved as one versioned
/// value: rendering selects per visual every frame, so both are needed together in the only hot
/// path, and one version guarantees a frame's projections share the same camera and surface size.
/// Per-space lazy caching would add invalidation machinery to save ~3 matrix ops per frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewProjections {
    /// Project model (world) space to surface pixels, through the world camera.
    pub world: Matrix4,
    /// Project camera-space model coordinates to surface pixels, ignoring the world camera's
    /// position and target-size mode, but keeping the same perspective (fovy).
    pub camera: Matrix4,
}

#[derive(Debug)]
pub struct RenderGeometry {
    surface_size: SizePx,
    camera: PixelCamera,
    /// Dependencies tree head version.
    version: Version,
    /// Derived values.
    derived: RefCell<DerivedCache>,
}

const CAMERA_CLIP_RANGE: (f64, f64) = (0.1, 100.0);

impl RenderGeometry {
    pub fn new(surface_size: SizePx, camera: PixelCamera) -> Self {
        Self {
            surface_size,
            camera,
            version: 1,
            derived: RefCell::new(DerivedCache::default()),
        }
    }

    pub fn surface_size(&self) -> SizePx {
        self.surface_size
    }

    pub fn ndc_depth_range(&self) -> DepthRange {
        (0.0, 1.0).into()
    }

    pub fn camera(&self) -> &PixelCamera {
        &self.camera
    }

    pub fn set_surface_size(&mut self, surface_size: SizePx) {
        if self.surface_size != surface_size {
            self.surface_size = surface_size;
            self.version += 1;
        }
    }

    pub fn set_camera(&mut self, camera: PixelCamera) {
        if self.camera != camera {
            self.camera = camera;
            self.version += 1;
        }
    }

    /// Compute the final view projection. From pixel (3D) coordinate system to the final surface pixels.
    pub fn view_projection(&self) -> Matrix4 {
        self.view_projections().world
    }

    /// Compute the view projections for all coordinate spaces.
    pub fn view_projections(&self) -> ViewProjections {
        let version = self.version;
        let mut derived = self.derived.borrow_mut();
        *derived.view_projections.resolve(version, || {
            let world = Self::model_to_surface(&self.camera, self.surface_size);
            // Camera space shares the perspective but not the world camera's look-at and
            // target-size mode: camera-space content is positioned relative to the camera.
            let camera = Self::camera_space_projection(&self.camera, self.surface_size);
            ViewProjections { world, camera }
        })
    }

    /// A Matrix that translates from pixels (0,0)-(width,height) to screen space, which is -1.0 to
    /// 1.0 in each axis. Also flips y.
    ///
    /// Precision: When the surface height changes, the whole perspective gets skewed
    fn model_to_ndc(surface_size: SizePx) -> Matrix4 {
        let (_, surface_height) = surface_size.into();
        let scale = 2.0 / surface_height as f64;
        Matrix4::from_scale(Vector3::new(scale, -scale, scale))
    }

    fn model_to_surface(camera: &PixelCamera, surface_size: SizePx) -> Matrix4 {
        let model_to_camera_to_ndc_matrix =
            RenderGeometry::model_to_ndc(surface_size) * camera.model_camera_matrix();

        let view_matrix = camera.ndc_camera_move();
        let perspective_matrix = camera.perspective_matrix(world_clip_range(camera), surface_size);

        perspective_matrix * view_matrix * model_to_camera_to_ndc_matrix
    }

    /// The projection for camera-space coordinates: same perspective and pixel-to-NDC mapping as
    /// world space, but without the world camera's look-at, and at the fixed pixel-perfect distance
    /// so camera-space content (e.g. overlays) stays on-screen regardless of world zoom.
    fn camera_space_projection(camera: &PixelCamera, surface_size: SizePx) -> Matrix4 {
        let view_matrix = camera.pixel_perfect_ndc_camera_move();
        let perspective_matrix = camera.perspective_matrix(CAMERA_CLIP_RANGE, surface_size);
        let model_to_ndc = RenderGeometry::model_to_ndc(surface_size);

        perspective_matrix * view_matrix * model_to_ndc
    }

    /// Un-projects a screen-space pixel position into model space at z==0 (the matrix describing a
    /// plane to hit).
    ///
    /// Returns the hit point in model-local coordinates or None if the ray is parallel or
    /// numerically unstable.
    ///
    /// It inverts `projection * model` as one matrix instead of mapping `screen_ray` into the
    /// model, because the coordinates of `space` in between lose precision at deep nesting
    /// (0.1 px at scale 1e-8).
    pub fn unproject_to_model_z0(
        &self,
        pos_px: Point,
        model: &Matrix4,
        space: LocationSpace,
    ) -> Option<Vector3> {
        let mvp = self.projection(space) * *model;
        // Note: The determinant can be very small (e.g., 1e-10) due to the coordinate system
        // scaling, but the matrix is still invertible. We rely on downstream checks
        // (perspective_divide, intersect_plane) to handle degenerate cases.
        let inverted_mvp = mvp.inverse();

        let ray = self.unproject_ray(pos_px, &inverted_mvp)?;
        let plane = Plane::new((0.0, 0.0, 0.0), (0.0, 0.0, 1.0));
        ray.intersect_plane(&plane)
    }

    /// Computes where the ray under the surface pixel `pos_px` first meets `bounds`, a box in the
    /// local coordinates of `model`. Returns `None` when it misses the box or meets it beyond the
    /// far plane.
    ///
    /// The hit's `t` runs from 0 on the near plane to 1 on the far plane, so it is comparable
    /// between models of one `space` whatever their scale. It unprojects into the model directly,
    /// as `unproject_to_model_z0` does, to stay precise at deep nesting.
    pub fn intersect_model_box(
        &self,
        pos_px: Point,
        model: &Matrix4,
        bounds: Bounds3,
        space: LocationSpace,
    ) -> Option<RayHit> {
        let inverted_mvp = (self.projection(space) * *model).inverse();
        let hit = self
            .unproject_ray(pos_px, &inverted_mvp)?
            .intersect_box(bounds)?;
        (hit.t <= 1.0).then_some(hit)
    }

    /// Computes the ray that starts on the near plane and passes through the surface pixel
    /// `pos_px`, in the coordinates of `space`.
    ///
    /// Its direction is normalized, so a `t` along it is a distance in `space`. Returns `None` if
    /// the pixel does not unproject to a ray.
    pub fn screen_ray(&self, pos_px: Point, space: LocationSpace) -> Option<Ray> {
        let ray = self.unproject_ray(pos_px, &self.projection(space).inverse())?;
        Ray::from_points(ray.origin, ray.origin + ray.dir)
    }

    /// Unprojects the surface pixel `pos_px` through `inverted_projection` and returns the ray from
    /// the near to the far plane.
    ///
    /// Its direction is not normalized, so `t` is 0 on the near plane and 1 on the far plane
    /// whatever the scale of the model. Returns `None` if one of the two points does not unproject.
    fn unproject_ray(&self, pos_px: Point, inverted_projection: &Matrix4) -> Option<Ray> {
        let depth_range = self.ndc_depth_range();

        // Screen -> NDC (flip Y)
        let (ndc_x, ndc_y) = self.screen_to_ndc(pos_px).into();

        let clip_near = Vector4::new(ndc_x, ndc_y, depth_range.near, 1.0);
        let clip_far = Vector4::new(ndc_x, ndc_y, depth_range.far, 1.0);
        let near_h = *inverted_projection * clip_near;
        let far_h = *inverted_projection * clip_far;
        let near = near_h.perspective_divide()?;
        let far = far_h.perspective_divide()?;

        Some(Ray::new(near, far - near))
    }

    /// Projects a model-local point to surface pixels.
    ///
    /// Returns `None` for points on the camera plane, which have no projection.
    pub fn project_to_surface(
        &self,
        model_pos: Vector3,
        model: &Matrix4,
        space: LocationSpace,
    ) -> Option<Point> {
        let clip = self.projection(space) * *model * model_pos.extend(1.0);
        let ndc = clip.perspective_divide()?;
        Some(self.ndc_to_screen((ndc.x, ndc.y).into()))
    }

    /// Returns the projection from `space` to the surface.
    fn projection(&self, space: LocationSpace) -> Matrix4 {
        let projections = self.view_projections();
        match space {
            LocationSpace::World => projections.world,
            LocationSpace::Camera => projections.camera,
        }
    }

    /// Map normalized WGPU device coordinates to screen pixel coordinates.
    fn ndc_to_screen(&self, ndc: Point) -> Point {
        let surface_size = self.surface_size();

        // NDC -> Screen (flip Y)
        let x = (ndc.x + 1.0) / 2.0 * surface_size.width as f64;
        let y = (1.0 - ndc.y) / 2.0 * surface_size.height as f64;
        (x, y).into()
    }

    /// Map screen pixel coordinates to normalized WGPU device coordinates.
    fn screen_to_ndc(&self, pos_px: Point) -> Point {
        let surface_size = self.surface_size();

        // Screen -> NDC (flip Y)
        let ndc_x = (pos_px.x / surface_size.width as f64) * 2.0 - 1.0;
        let ndc_y = 1.0 - (pos_px.y / surface_size.height as f64) * 2.0;
        (ndc_x, ndc_y).into()
    }
}

#[derive(Debug, Default)]
struct DerivedCache {
    view_projections: Versioned<ViewProjections>,
}

impl Default for Versioned<ViewProjections> {
    fn default() -> Self {
        Self::new(
            ViewProjections {
                world: Matrix4::IDENTITY,
                camera: Matrix4::IDENTITY,
            },
            0,
        )
    }
}

/// The clip range for the world projection, scaled with the camera distance.
///
/// Deeply nested content is presented at a tiny scale, so the camera that frames it sits very close
/// to the focal plane. A fixed range would clip the scene there, and would lose depth precision
/// further out. Scaling both planes by the distance relative to the pixel-perfect distance keeps the
/// range identical at pixel-perfect zoom (where the decal depth bias is tuned) and the near/far
/// ratio constant everywhere else.
fn world_clip_range(camera: &PixelCamera) -> (f64, f64) {
    let (near, far) = CAMERA_CLIP_RANGE;
    let scale = camera.distance / PixelCamera::pixel_perfect_distance(camera.fovy);
    (near * scale, far * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use massive_geometry::{Transform, Vector4};

    /// Whether the model origin (a point on the focal plane) survives depth clipping.
    fn origin_is_inside_depth_range(distance: f64) -> bool {
        let camera = PixelCamera::look_at(Transform::IDENTITY, distance, PixelCamera::DEFAULT_FOVY);
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), camera);
        let clip = geometry.view_projection() * Vector4::new(0.0, 0.0, 0.0, 1.0);
        (0.0..=clip.w).contains(&clip.z)
    }

    /// A deeply nested project is presented at a tiny scale, so the camera that frames it sits
    /// very close to the focal plane. The focal plane must stay inside the clip range.
    #[test]
    fn focal_plane_is_not_clipped_at_small_camera_distances() {
        for distance in [500.0, 2.4, 0.5, 0.1, 0.05, 0.01, 0.001] {
            assert!(
                origin_is_inside_depth_range(distance),
                "focal plane clipped at camera distance {distance}"
            );
        }
    }

    #[test]
    fn clip_range_is_unchanged_at_the_pixel_perfect_distance() {
        let fovy = PixelCamera::DEFAULT_FOVY;
        let camera = PixelCamera::look_at(
            Transform::IDENTITY,
            PixelCamera::pixel_perfect_distance(fovy),
            fovy,
        );
        let (near, far) = world_clip_range(&camera);
        assert!((near - CAMERA_CLIP_RANGE.0).abs() < 1e-12);
        assert!((far - CAMERA_CLIP_RANGE.1).abs() < 1e-9);
    }

    #[test]
    fn clip_range_ratio_is_constant_across_distances() {
        let ratio = |distance: f64| {
            let camera =
                PixelCamera::look_at(Transform::IDENTITY, distance, PixelCamera::DEFAULT_FOVY);
            let (near, far) = world_clip_range(&camera);
            far / near
        };
        let reference = ratio(2.4);
        for distance in [0.001, 0.05, 10.0, 500.0] {
            assert!((ratio(distance) / reference - 1.0).abs() < 1e-9);
        }
    }

    /// The IME candidate window is placed through `project_to_surface`, the pointer is hit-tested
    /// through `unproject_to_model_z0`; both must agree on the Y flip and the surface scaling.
    #[test]
    fn projection_inverts_unprojection() {
        let fovy = PixelCamera::DEFAULT_FOVY;
        let camera = PixelCamera::look_at(
            Transform::from_xy(120.0, -40.0),
            PixelCamera::pixel_perfect_distance(fovy) * 1.7,
            fovy,
        );
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), camera);
        let model = Transform::from_xy(-300.0, 200.0).to_matrix4();

        let screen_pos = Point::new(130.0, 610.0);
        let model_pos = geometry
            .unproject_to_model_z0(screen_pos, &model, LocationSpace::World)
            .unwrap();
        let projected = geometry
            .project_to_surface(model_pos, &model, LocationSpace::World)
            .unwrap();

        assert!((projected - screen_pos).length() < 1e-6);
    }

    /// A `screen_ray` mapped into a model through `Transform::transform_ray` meets the model's
    /// plane at the point `unproject_to_model_z0` returns for the same pixel, and that point
    /// projects back onto the pixel in both spaces.
    #[test]
    fn screen_ray_hits_where_unprojection_lands() {
        use massive_geometry::{Bounds3, Quaternion};

        let fovy = PixelCamera::DEFAULT_FOVY;
        let camera = PixelCamera::look_at(
            Transform::new((120.0, -40.0, 30.0), Quaternion::from_rotation_y(0.2), 1.0),
            PixelCamera::pixel_perfect_distance(fovy) * 1.7,
            fovy,
        );
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), camera);
        let model = Transform::new(
            (-300.0, 200.0, -50.0),
            Quaternion::from_rotation_x(0.3) * Quaternion::from_rotation_y(-0.2),
            0.5,
        );
        let plane = Bounds3::new((-1e6, -1e6, 0.0), (1e6, 1e6, 0.0));

        for space in [LocationSpace::World, LocationSpace::Camera] {
            for screen_pos in [(130.0, 610.0), (500.0, 350.0), (990.0, 5.0)].map(Point::from) {
                let ray = geometry.screen_ray(screen_pos, space).unwrap();
                let hit = model
                    .inverse()
                    .transform_ray(&ray)
                    .intersect_box(plane)
                    .unwrap();

                let projected = geometry
                    .project_to_surface(hit.local_pos, &model.to_matrix4(), space)
                    .unwrap();
                assert!(
                    (projected - screen_pos).length() < 1e-6,
                    "{space:?} at {screen_pos:?} projects to {projected:?}"
                );

                let unprojected = geometry
                    .unproject_to_model_z0(screen_pos, &model.to_matrix4(), space)
                    .unwrap();
                assert!(
                    (hit.local_pos - unprojected).length() < 1e-6,
                    "{space:?} at {screen_pos:?}: {hit:?} vs {unprojected:?}"
                );
            }
        }
    }

    /// The camera is as close as one that frames content nested down to a scale of 1e-8.
    #[test]
    fn a_box_hit_is_as_precise_at_deep_nesting_and_its_t_does_not_depend_on_the_scale() {
        use massive_geometry::Quaternion;

        const DEEP: f64 = 1e-8;
        let fovy = PixelCamera::DEFAULT_FOVY;
        let place = |scale| {
            let rotation = Quaternion::from_rotation_y(0.3);
            Transform::new((300.0, -200.0, 0.0), rotation, scale).to_matrix4()
        };
        let camera = PixelCamera::look_at(
            Transform::from_xy(300.0, -200.0),
            PixelCamera::pixel_perfect_distance(fovy) * DEEP,
            fovy,
        );
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), camera);
        let pos_px = Point::new(620.0, 410.0);
        let plane = Bounds3::new((-1e6, -1e6, 0.0), (1e6, 1e6, 0.0));
        let hit = |scale| {
            geometry
                .intersect_model_box(pos_px, &place(scale), plane, LocationSpace::World)
                .unwrap()
        };

        let deep_hit = hit(DEEP);

        assert!((deep_hit.t - hit(1.0).t).abs() < 1e-9);
        let unprojected = geometry
            .unproject_to_model_z0(pos_px, &place(DEEP), LocationSpace::World)
            .unwrap();
        assert!((deep_hit.local_pos - unprojected).length() < 1e-3);
    }

    #[test]
    fn a_box_beyond_the_far_plane_is_not_hit() {
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), PixelCamera::default());
        let far_z = -CAMERA_CLIP_RANGE.1 * 350.0;
        let bounds = Bounds3::new((-1e6, -1e6, 0.0), (1e6, 1e6, 0.0));
        let is_hit = |z: f64| {
            let model = Transform::from_translation((0.0, 0.0, z)).to_matrix4();
            geometry
                .intersect_model_box((500.0, 350.0).into(), &model, bounds, LocationSpace::World)
                .is_some()
        };

        assert!(is_hit(far_z * 0.9));
        assert!(!is_hit(far_z * 1.1));
    }

    /// A world point placed in `LocationSpace::Camera` through `PixelCamera::view_transform`
    /// projects to the same clip-space depth and surface coordinates as the world projection
    /// (ADR 0049).
    #[test]
    fn camera_space_view_transform_matches_world_projection_in_3d() {
        use std::f64::consts::FRAC_PI_6;

        use massive_geometry::{Quaternion, Vector3};

        let fovy = PixelCamera::DEFAULT_FOVY;
        let camera = PixelCamera::look_at(
            Transform::new(
                (240.0, -130.0, 45.0),
                Quaternion::from_rotation_y(FRAC_PI_6),
                1.0,
            ),
            PixelCamera::pixel_perfect_distance(fovy) * 2.3,
            fovy,
        );
        let geometry = RenderGeometry::new(SizePx::new(1440, 900), camera);
        let projections = geometry.view_projections();
        let world_model = Transform::new(
            (-180.0, 95.0, -60.0),
            Quaternion::from_rotation_y(-FRAC_PI_6 * 0.5),
            0.5,
        );
        let camera_space_model = camera.view_transform() * world_model;

        for local in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(320.0, -140.0, 80.0),
            Vector3::new(-210.0, 260.0, -90.0),
        ] {
            let world_ndc = (projections.world * world_model.to_matrix4() * local.extend(1.0))
                .perspective_divide()
                .unwrap();
            let camera_ndc =
                (projections.camera * camera_space_model.to_matrix4() * local.extend(1.0))
                    .perspective_divide()
                    .unwrap();
            assert!(
                (world_ndc - camera_ndc).length() < 1e-9,
                "NDC mismatch for {local:?}: world={world_ndc:?}, camera={camera_ndc:?}"
            );
        }

        let round_tripped = PixelCamera::from_view_transform(camera.view_transform(), fovy);
        assert!((round_tripped.distance - camera.distance).abs() < 1e-12);
        assert!((round_tripped.look_at.translate - camera.look_at.translate).length() < 1e-12);
        assert!(
            (1.0 - round_tripped
                .look_at
                .rotate
                .dot(camera.look_at.rotate)
                .abs())
                < 1e-12
        );
    }
}
