use crate::{Bounds3, EPSILON, Plane, Vector3};

// Ray in 3D space.
#[derive(Debug, Clone)]
pub struct Ray {
    pub origin: Vector3,
    pub dir: Vector3,
}

impl Ray {
    pub fn new(origin: impl Into<Vector3>, dir: impl Into<Vector3>) -> Self {
        Self {
            origin: origin.into(),
            dir: dir.into(),
        }
    }

    pub fn from_points(origin: impl Into<Vector3>, target: impl Into<Vector3>) -> Option<Self> {
        let origin = origin.into();
        let target = target.into();

        let mut dir = target - origin;
        if dir.length_squared() < EPSILON * 1e-6 {
            return None;
        }
        dir = dir.normalize();
        Some(Self::new(origin, dir))
    }

    pub fn intersect_plane(&self, plane: &Plane) -> Option<Vector3> {
        let denom = plane.normal.dot(self.dir);
        if denom.abs() < EPSILON {
            return None;
        }
        let t = plane.normal.dot(plane.point - self.origin) / denom;
        if t < 0.0 {
            return None;
        }
        Some(self.origin + self.dir * t)
    }

    /// Computes where the ray first meets `bounds` at or after its origin.
    ///
    /// A ray that starts inside the box hits it at its origin (`t == 0`). A planar box
    /// (`bounds.min.z == bounds.max.z`) is a rectangle in the plane at `z = bounds.min.z`, which
    /// a ray parallel to that plane never hits.
    pub fn intersect_box(&self, bounds: Bounds3) -> Option<RayHit> {
        // A ray mapped through a degenerate transform, such as one of scale 0, is not finite and
        // has no point to report.
        if !(self.origin.is_finite() && self.dir.is_finite()) {
            return None;
        }
        if bounds.min.z == bounds.max.z {
            return self.intersect_rect_at_z(bounds);
        }

        // The ray is inside the box where it is inside the slab between `min` and `max` of every
        // axis at once.
        let mut t_enter: f64 = 0.0;
        let mut t_exit = f64::INFINITY;
        for axis in 0..3 {
            let (origin, dir) = (self.origin[axis], self.dir[axis]);
            let (min, max) = (bounds.min[axis], bounds.max[axis]);
            if dir == 0.0 {
                if !(min..=max).contains(&origin) {
                    return None;
                }
                continue;
            }
            let t_at_min = (min - origin) / dir;
            let t_at_max = (max - origin) / dir;
            t_enter = t_enter.max(t_at_min.min(t_at_max));
            t_exit = t_exit.min(t_at_min.max(t_at_max));
            if t_enter > t_exit {
                return None;
            }
        }

        Some(RayHit {
            t: t_enter,
            local_pos: self.origin + self.dir * t_enter,
        })
    }

    /// Computes where the ray meets the rectangle that the planar `bounds` span at
    /// `z = bounds.min.z`.
    ///
    /// The hit's `z` is set to the plane's `z`, because `origin.z + dir.z * t` can miss it by a
    /// rounding error.
    fn intersect_rect_at_z(&self, bounds: Bounds3) -> Option<RayHit> {
        let z = bounds.min.z;
        if self.dir.z == 0.0 {
            return None;
        }
        let t = (z - self.origin.z) / self.dir.z;
        if t < 0.0 {
            return None;
        }
        let pos = self.origin + self.dir * t;
        let inside = (bounds.min.x..=bounds.max.x).contains(&pos.x)
            && (bounds.min.y..=bounds.max.y).contains(&pos.y);
        inside.then_some(RayHit {
            t,
            local_pos: Vector3::new(pos.x, pos.y, z),
        })
    }
}

/// The point where a [`Ray`] meets a box or a surface inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Parameter along the ray, so `local_pos` is `ray.origin + ray.dir * t` up to rounding.
    /// When the ray was transformed from world or camera space without re-normalizing `dir`,
    /// `t` is directly comparable across spaces of different scales.
    pub t: f64,
    /// Hit position in the coordinates of the ray, the local coordinates of the box.
    pub local_pos: Vector3,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_starting_inside_a_box_hits_at_its_origin() {
        let ray = Ray::new((4.0, 6.0, 2.0), (0.0, 0.0, -1.0));
        let hit = ray.intersect_box(BOX).unwrap();
        assert_eq!(hit.t, 0.0);
        assert_eq!(hit.local_pos, ray.origin);
    }

    /// The ray crosses the `x` slab for `t` in `5..15` and the `y` slab for `t` in `25..35`, so it
    /// is never inside both at once.
    #[test]
    fn a_ray_crossing_each_slab_at_a_different_time_misses() {
        let ray = Ray::new((-5.0, 35.0, 2.0), (1.0, -1.0, 0.0));
        assert_eq!(ray.intersect_box(BOX), None);
    }

    /// A ray mapped through a transform of scale 0 is all NaN. It must not hit at `t = 0`, and a
    /// NaN in one axis must not let a ray hit outside that axis's slab.
    #[test]
    fn a_non_finite_ray_misses() {
        let all_nan = Ray::new(Vector3::NAN, Vector3::NAN);
        let nan_x = Ray::new((1000.0, 5.0, 100.0), (f64::NAN, 0.0, -1.0));
        for ray in [all_nan, nan_x] {
            assert_eq!(ray.intersect_box(BOX), None, "{ray:?}");
            assert_eq!(ray.intersect_box(RECT), None, "{ray:?}");
        }
    }

    #[test]
    fn a_planar_box_is_hit_exactly_on_its_plane_within_its_rect() {
        let dir = Vector3::new(0.25, -0.5, -1.0).normalize();

        let hit = Ray::new((1.0, 7.0, 7.0), dir).intersect_box(RECT).unwrap();
        assert_eq!(hit.local_pos.z, 0.0);
        assert!((hit.local_pos - Vector3::new(2.75, 3.5, 0.0)).length() < 1e-12);

        assert_eq!(Ray::new((9.5, 7.0, 7.0), dir).intersect_box(RECT), None);
    }

    /// A ray in the plane of a planar box runs along its surface without a single point to
    /// report, although the slab test would count it as inside.
    #[test]
    fn a_ray_parallel_to_a_planar_box_misses() {
        let ray = Ray::new((-5.0, 5.0, 0.0), (1.0, 0.0, 0.0));
        assert_eq!(ray.intersect_box(RECT), None);
    }

    const BOX: Bounds3 = Bounds3 {
        min: Vector3::ZERO,
        max: Vector3::new(10.0, 10.0, 5.0),
    };

    const RECT: Bounds3 = Bounds3 {
        min: Vector3::ZERO,
        max: Vector3::new(10.0, 10.0, 0.0),
    };
}
