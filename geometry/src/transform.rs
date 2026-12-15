use std::ops::{Mul, MulAssign};

use crate::{Matrix4, Point, Quaternion, Ray, ToVector3, Vector3};

/// A uniform scale and a rotation around a local point, the pivot, followed by a translation that
/// moves the pivot to `translate`. The transform itself does not record which point is its pivot.
/// The same mapping can be written with different pivots, which changes only `translate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translate: Vector3,
    pub rotate: Quaternion,
    pub scale: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translate: Vector3::ZERO,
        rotate: Quaternion::IDENTITY,
        scale: 1.0,
    };

    pub fn new(translate: impl Into<Vector3>, rotate: Quaternion, scale: f64) -> Self {
        Self {
            translate: translate.into(),
            rotate,
            scale,
        }
    }

    pub fn from_translation(translation: impl Into<Vector3>) -> Self {
        translation.into().into()
    }

    pub fn from_xy(x: f64, y: f64) -> Self {
        Self::from_translation((x, y, 0.0))
    }

    pub fn from_rotation(rotation: Quaternion) -> Self {
        rotation.into()
    }

    pub fn from_scale(scale: f64) -> Self {
        scale.into()
    }

    pub fn to_matrix4(&self) -> Matrix4 {
        // Fast path for translation-only transforms
        if self.is_translation_only() {
            return Matrix4::from_translation(self.translate);
        }
        Matrix4::from_scale_rotation_translation(
            Vector3::splat(self.scale),
            self.rotate,
            self.translate,
        )
    }

    pub fn from_matrix4(matrix: Matrix4) -> Self {
        let (scale_vec, rotate, translate) = matrix.to_scale_rotation_translation();
        // Use average scale if non-uniform
        let scale = (scale_vec.x + scale_vec.y + scale_vec.z) / 3.0;
        Self {
            translate,
            rotate,
            scale,
        }
    }

    pub fn transform_point(&self, point: Vector3) -> Vector3 {
        // Fast path for translation-only transforms
        if self.is_translation_only() {
            return point + self.translate;
        }
        self.rotate * (point * self.scale) + self.translate
    }

    pub fn transform_vector(&self, vector: Vector3) -> Vector3 {
        // Fast path for translation-only transforms
        if self.is_translation_only() {
            return vector;
        }
        self.rotate * (vector * self.scale)
    }

    /// Maps `ray` through this transform without re-normalizing its direction, so the point at
    /// any `t` along the result is the image of the point at the same `t` along `ray`.
    ///
    /// Mapping a ray into a local space through the inverse of that space's transform keeps `t`
    /// the parameter along the original ray, so hits in spaces of different scales compare by `t`
    /// (`hits_in_differently_scaled_boxes_compare_by_t`).
    pub fn transform_ray(&self, ray: &Ray) -> Ray {
        Ray::new(
            self.transform_point(ray.origin),
            self.transform_vector(ray.dir),
        )
    }

    pub fn inverse(&self) -> Self {
        let inv_scale = 1.0 / self.scale;
        let inv_rotate = self.rotate.inverse();
        let inv_translate = inv_rotate * (-self.translate * inv_scale);

        Self {
            translate: inv_translate,
            rotate: inv_rotate,
            scale: inv_scale,
        }
    }

    /// This transform raised to the power `t`, the part `t` of the way from the identity to it by
    /// screw interpolation in `Sim(3)`, the group of 3D similarity transforms.
    ///
    /// Along the rotation axis, the transform scales by ratio about its fixed point, as a pure 2D
    /// zoom does (`a_zoom_keeps_its_fixed_point_in_place`). In the plane perpendicular to the axis,
    /// the Lie-group exponential reduces to a single complex ratio. That ratio is written with
    /// `exp_m1` and `sin(theta / 2)^2`, so scales near 1 and tiny angles stay precise without
    /// cancellation. Precision matters near a scale of 1, because the fixed point of such a zoom
    /// lies far away. Without rotation, a scale of exactly 1 moves linearly.
    pub fn powf(self, t: f64) -> Self {
        debug_assert!(
            self.scale.is_finite() && self.scale > 0.0,
            "a similarity transform scales by a finite positive factor: {}",
            self.scale
        );

        let log_scale = self.scale.ln();
        let scale_m1 = log_scale.exp_m1();
        let scale_t_m1 = (t * log_scale).exp_m1();
        let scale_t = scale_t_m1 + 1.0;
        let parallel_share = if scale_m1 == 0.0 {
            t
        } else {
            scale_t_m1 / scale_m1
        };

        // Flip to the positive hemisphere so the screw path always takes the shortest rotation arc
        // (`a_negated_quaternion_still_turns_the_short_way`).
        let q = if self.rotate.w < 0.0 {
            -self.rotate
        } else {
            self.rotate
        }
        .normalize();
        let q_vec = Vector3::new(q.x, q.y, q.z);
        let sin_half = q_vec.length();

        // Below this, the axis is rounding noise, so the transform counts as unrotated. The
        // rotation dropped is under 2e-12 rad.
        if sin_half <= 1e-12 {
            return Self::new(
                self.translate * parallel_share,
                Quaternion::IDENTITY,
                scale_t,
            );
        }

        let axis = q_vec / sin_half;
        let theta = 2.0 * sin_half.atan2(q.w);
        let (sin_half_t, cos_half_t) = (0.5 * t * theta).sin_cos();
        let rotate_t = Quaternion::from_xyzw(
            axis.x * sin_half_t,
            axis.y * sin_half_t,
            axis.z * sin_half_t,
            cos_half_t,
        );

        // Compute (e^{t(sigma + i*theta)} - 1) / (e^{sigma + i*theta} - 1) in the plane orthogonal
        // to `axis`, where sigma is `log_scale`. With `q.w >= 0` and `sin_half > 1e-12`, the
        // denominator is strictly non-zero.
        let re_den = scale_m1 - 2.0 * self.scale * sin_half * sin_half;
        let im_den = 2.0 * self.scale * q.w * sin_half;
        let re_num = scale_t_m1 - 2.0 * scale_t * sin_half_t * sin_half_t;
        let im_num = 2.0 * scale_t * cos_half_t * sin_half_t;
        let den_norm_sq = re_den * re_den + im_den * im_den;
        let a = (re_num * re_den + im_num * im_den) / den_norm_sq;
        let b = (im_num * re_den - re_num * im_den) / den_norm_sq;

        let parallel = axis * self.translate.dot(axis);
        let perp = self.translate - parallel;
        let translate_t = parallel * parallel_share + perp * a + axis.cross(perp) * b;

        Self::new(translate_t, rotate_t, scale_t)
    }

    pub fn is_translation_only(&self) -> bool {
        self.rotate == Quaternion::IDENTITY && self.scale == 1.0
    }

    pub fn with_z(self, z: f64) -> Self {
        Self::new(
            Vector3::new(self.translate.x, self.translate.y, z),
            self.rotate,
            self.scale,
        )
    }

    /// The same mapping as this transform, which is pivoted at `pivot`, but pivoted at the local
    /// origin. The returned `translate` is the image of the origin.
    pub fn pivoted_at_origin(self, pivot: impl Into<Vector3>) -> Self {
        let pivot = pivot.into();
        let origin_translation = self.translate + self.rotate * (-pivot * self.scale);
        Self::new(origin_translation, self.rotate, self.scale)
    }

    /// The same mapping as this transform, which is pivoted at the local origin, but pivoted at
    /// `pivot`. The returned `translate` is the image of `pivot`.
    pub fn pivoted_at(self, pivot: impl Into<Vector3>) -> Self {
        let pivot = pivot.into();
        let pivot_translation = self.translate + self.rotate * (pivot * self.scale);
        Self::new(pivot_translation, self.rotate, self.scale)
    }
}

impl Mul for Transform {
    type Output = Transform;

    fn mul(self, rhs: Transform) -> Self::Output {
        Transform {
            translate: self.translate + self.rotate * (rhs.translate * self.scale),
            rotate: self.rotate * rhs.rotate,
            scale: self.scale * rhs.scale,
        }
    }
}

impl MulAssign for Transform {
    fn mul_assign(&mut self, rhs: Transform) {
        *self = *self * rhs;
    }
}

impl From<(f64, f64, f64)> for Transform {
    fn from(value: (f64, f64, f64)) -> Self {
        Self::from(Vector3::from(value))
    }
}

impl From<Vector3> for Transform {
    fn from(translate: Vector3) -> Self {
        Self {
            translate,
            ..Default::default()
        }
    }
}

impl From<Point> for Transform {
    fn from(point: Point) -> Self {
        Self::from_xy(point.x, point.y)
    }
}

impl<U> From<euclid::Vector3D<f64, U>> for Transform {
    fn from(value: euclid::Vector3D<f64, U>) -> Self {
        value.to_vector3().into()
    }
}

impl From<Quaternion> for Transform {
    fn from(rotate: Quaternion) -> Self {
        Self {
            rotate,
            ..Default::default()
        }
    }
}

impl From<f64> for Transform {
    fn from(scale: f64) -> Self {
        Self {
            scale,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    use super::*;
    use crate::{Size, Size3, TransformedBox};

    /// A transform that halves its scale and moves zooms about the point it keeps in place, so a
    /// child laid out in it does not drift away from that point on the way.
    #[test]
    fn a_zoom_keeps_its_fixed_point_in_place() {
        let zoom = Transform::new((50.0, 0.0, 0.0), Quaternion::IDENTITY, 0.5);
        let fixed_point = Vector3::new(100.0, 0.0, 0.0);
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let mapped = zoom.powf(t).transform_point(fixed_point);
            assert!((mapped - fixed_point).length() < 1e-9, "{mapped:?} at {t}");
        }
    }

    /// A quaternion and its negation are the same rotation, so the power takes the short way round
    /// for both.
    #[test]
    fn a_negated_quaternion_still_turns_the_short_way() {
        let turn = Transform::from_rotation(-Quaternion::from_axis_angle(Vector3::Y, FRAC_PI_2));
        let half = turn.powf(0.5);
        let expected = Quaternion::from_axis_angle(Vector3::Y, FRAC_PI_4);
        assert!(
            (1.0 - half.rotate.dot(expected).abs()) < 1e-12,
            "{:?}",
            half.rotate
        );
    }

    /// A small box near the camera and a large box far away compare by their distance along the
    /// world ray. Re-normalizing the local direction would measure `t` in each box's own units and
    /// put the far box in front.
    #[test]
    fn hits_in_differently_scaled_boxes_compare_by_t() {
        let world_ray = Ray::new(
            (30.0, -20.0, 1000.0),
            Vector3::new(0.1, 0.2, -1.0).normalize(),
        );
        let at = |t: f64| world_ray.origin + world_ray.dir * t;
        let far = TransformedBox::new(
            Transform::new(at(900.0), Quaternion::from_rotation_z(0.3), 4.0),
            Size3::planar(Size::new(100.0, 100.0)),
        );
        let near = TransformedBox::new(
            Transform::new(at(400.0), Quaternion::from_rotation_x(0.2), 0.25),
            (40.0, 40.0, 20.0),
        );

        let hit_in = |placed_box: TransformedBox| {
            let transform = placed_box.pivoted_at_origin();
            let local_ray = transform.inverse().transform_ray(&world_ray);
            let hit = local_ray.intersect_box(placed_box.bounds()).unwrap();
            let world_pos = transform.transform_point(hit.local_pos);
            assert!((world_pos - at(hit.t)).length() < 1e-9, "{hit:?}");
            hit
        };

        let far_hit = hit_in(far);
        let near_hit = hit_in(near);
        assert!((far_hit.t - 900.0).abs() < 1e-9, "{far_hit:?}");
        assert!(near_hit.t < far_hit.t, "{near_hit:?}");
    }
}
