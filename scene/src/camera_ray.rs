use massive_geometry::{Bounds3, Plane, Ray, RayHit, Transform, Vector3};

use crate::LocationSpace;

/// The ray under a point of the window, from the near to the far plane of the camera.
///
/// It keeps what is the same for every model, so testing many models computes that once.
#[derive(Debug, Clone)]
pub struct CameraRay {
    /// In camera space, and not normalized, so `t` is 0 on the near plane and 1 on the far plane.
    ray: Ray,
    /// Maps world space into camera space.
    view: Transform,
}

impl CameraRay {
    /// Creates the ray from `near`, its point on the near plane, to `far`, its point on the far
    /// plane, both in camera space. `view` maps world space into camera space.
    ///
    /// Returns `None` when a coordinate is infinite or not a number.
    pub fn new(near: Vector3, far: Vector3, view: Transform) -> Option<Self> {
        Some(Self {
            ray: finite(Ray::new(near, far - near))?,
            view,
        })
    }

    /// Computes where the ray first meets `bounds`, a box in the local coordinates of `model`.
    /// Returns `None` when it misses the box or meets it beyond the far plane.
    ///
    /// The hit's `t` runs from 0 on the near plane to 1 on the far plane, so it is comparable
    /// between models whatever their scale.
    pub fn intersect_model_box(
        &self,
        model: Transform,
        bounds: Bounds3,
        space: LocationSpace,
    ) -> Option<RayHit> {
        let hit = self.in_model(model, space)?.intersect_box(bounds)?;
        (hit.t <= 1.0).then_some(hit)
    }

    /// Computes where the ray meets the plane at z 0 of `model`, in the local coordinates of
    /// `model`, also when that is beyond the far plane.
    ///
    /// Returns `None` when the plane lies before the near plane or is parallel to the ray, and when
    /// `model` has scale 0.
    pub fn intersect_model_z0(&self, model: Transform, space: LocationSpace) -> Option<Vector3> {
        let plane = Plane::new((0.0, 0.0, 0.0), (0.0, 0.0, 1.0));
        self.in_model(model, space)?.intersect_plane(&plane)
    }

    /// Maps the ray into the local coordinates of `model`. Returns `None` for a model of scale 0.
    ///
    /// The mapping goes through camera space, because world coordinates lose 0.1 px at a scale of
    /// 1e-8.
    fn in_model(&self, model: Transform, space: LocationSpace) -> Option<Ray> {
        let model = match space {
            LocationSpace::World => self.view * model,
            LocationSpace::Camera => model,
        };
        finite(model.inverse().transform_ray(&self.ray))
    }
}

/// Returns `ray`, or `None` when it has a coordinate that is infinite or not a number.
fn finite(ray: Ray) -> Option<Ray> {
    (ray.origin.is_finite() && ray.dir.is_finite()).then_some(ray)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pointer over an item animating in from scale 0 must not get a position that is not a
    /// number.
    #[test]
    fn a_model_of_scale_0_has_no_point_under_the_ray() {
        let near = Vector3::new(0.0, 0.0, 1.0);
        let ray = CameraRay::new(near, -near, Transform::IDENTITY).unwrap();
        for space in [LocationSpace::World, LocationSpace::Camera] {
            let is_met = |scale| {
                let model = Transform::from_scale(scale);
                ray.intersect_model_z0(model, space).is_some()
            };
            assert!(is_met(1.0));
            assert!(!is_met(0.0));
        }
    }
}
