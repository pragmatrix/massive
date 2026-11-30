use std::time::Instant;

use massive_geometry::{
    Color, PixelCamera, Point, Quaternion, Rect, Size, Transform, TransformedRect, Vector3,
};

/// For now we have to support `Clone`.
///
/// Other options: We pass 1.0 here and expect `Self` to return a clone for `to`, but can then never
/// be sure that it's exactly == `to`.`
pub trait Interpolatable: Clone {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self;
}

impl Interpolatable for f32 {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        (to - from) * (t as f32) + from
    }
}

impl Interpolatable for f64 {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        (to - from) * t + from
    }
}

impl Interpolatable for Instant {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        if to >= from {
            return *from + to.duration_since(*from).mul_f64(t);
        }
        *to + from.duration_since(*to).mul_f64(t)
    }
}

// 3D Geometry

impl Interpolatable for Vector3 {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        let x = interpolate(&from.x, &to.x, t);
        let y = interpolate(&from.y, &to.y, t);
        let z = interpolate(&from.z, &to.z, t);
        (x, y, z).into()
    }
}

/// Interpolates along the 3D similarity geodesic (`Sim(3)`), combining screw-motion rotation,
/// translation, and ratio scaling.
///
/// Any child whose local transform `L` stays constant then follows a moving, scaling, or 3D
/// rotating parent along the exact same trajectory in absolute space, because `Sim(3)` commutes
/// with conjugation (ADR 0048, `a_child_follows_a_rotating_and_scaling_3d_parent_rigidly`).
impl Interpolatable for Transform {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        *from * step_toward(from.inverse() * *to, t)
    }
}

/// Interpolates the transforms pivoted at their origins, because the pivot at the center moves when
/// the size changes. The zoom about a fixed point needs both ends in the same coordinates.
impl Interpolatable for TransformedRect {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        let size = interpolate(&from.size, &to.size, t);
        let origin = interpolate(&from.pivoted_at_origin(), &to.pivoted_at_origin(), t);
        TransformedRect::new(origin.pivoted_at(size.center()), size)
    }
}

impl Interpolatable for PixelCamera {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        PixelCamera {
            look_at: interpolate(&from.look_at, &to.look_at, t),
            distance: interpolate(&from.distance, &to.distance, t),
            fovy: interpolate(&from.fovy, &to.fovy, t),
        }
    }
}

impl Interpolatable for Size {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        let width = interpolate(&from.width, &to.width, t);
        let height = interpolate(&from.height, &to.height, t);
        Size::new(width, height)
    }
}

/// Interpolates each component in sRGB. A short fade between two colors does not need a perceptual
/// color space.
impl Interpolatable for Color {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        Color {
            red: interpolate(&from.red, &to.red, t),
            green: interpolate(&from.green, &to.green, t),
            blue: interpolate(&from.blue, &to.blue, t),
            alpha: interpolate(&from.alpha, &to.alpha, t),
        }
    }
}

// 2D Geometry

impl Interpolatable for Point {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        let x = f64::interpolate(&from.x, &to.x, t);
        let y = f64::interpolate(&from.y, &to.y, t);
        (x, y).into()
    }
}

impl Interpolatable for Rect {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        let (f_min, f_max) = (*from).into();
        let (t_min, t_max) = (*to).into();
        let min = Point::interpolate(&f_min, &t_min, t);
        let max = Point::interpolate(&f_max, &t_max, t);
        (min, max).into()
    }
}

pub fn interpolate<T>(from: &T, to: &T, t: f64) -> T
where
    T: Interpolatable,
{
    T::interpolate(from, to, t)
}

/// The part `t` of the way from the identity to `step` along the `Sim(3)` geodesic.
///
/// Along the rotation axis the transform scales by ratio about its fixed point, matching a pure
/// 2D zoom. In the plane perpendicular to the axis the Lie-group exponential reduces to a single
/// complex ratio, written with `exp_m1` and `sin(theta / 2)^2` so small scales and tiny angles
/// stay precise without cancellation.
fn step_toward(step: Transform, t: f64) -> Transform {
    debug_assert!(
        step.scale > 0.0,
        "a similarity transform scales by a positive factor: {}",
        step.scale
    );

    let log_scale = step.scale.ln();
    let scale_t = (t * log_scale).exp();
    let parallel_share = scale_share(log_scale, t);

    // Flip to the positive hemisphere so the geodesic always takes the shortest rotation arc.
    let q = if step.rotate.w < 0.0 {
        -step.rotate
    } else {
        step.rotate
    }
    .normalize();
    let q_vec = Vector3::new(q.x, q.y, q.z);
    let sin_half = q_vec.length();

    if sin_half <= 1e-12 {
        return Transform::new(
            step.translate * parallel_share,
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

    // Compute (e^{t(sigma + i*theta)} - 1) / (e^{sigma + i*theta} - 1) in the plane orthogonal to
    // `axis`. With `q.w >= 0` and `sin_half > 1e-12`, the denominator is strictly non-zero.
    let re_den = log_scale.exp_m1() - 2.0 * step.scale * sin_half * sin_half;
    let im_den = 2.0 * step.scale * q.w * sin_half;
    let re_num = (t * log_scale).exp_m1() - 2.0 * scale_t * sin_half_t * sin_half_t;
    let im_num = 2.0 * scale_t * cos_half_t * sin_half_t;
    let den_norm_sq = re_den * re_den + im_den * im_den;
    let a = (re_num * re_den + im_num * im_den) / den_norm_sq;
    let b = (im_num * re_den - re_num * im_den) / den_norm_sq;

    let parallel = axis * step.translate.dot(axis);
    let perp = step.translate - parallel;
    let translate_t = parallel * parallel_share + perp * a + axis.cross(perp) * b;

    Transform::new(translate_t, rotate_t, scale_t)
}

/// The translational share at `t` for a pure ratio zoom with natural log scale `log_scale`.
///
/// Uses `exp_m1` so a scale near 1, whose fixed point lies far away, stays precise, and a scale of
/// exactly 1 moves linearly.
fn scale_share(log_scale: f64, t: f64) -> f64 {
    if log_scale == 0.0 {
        t
    } else {
        (t * log_scale).exp_m1() / log_scale.exp_m1()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI};
    use std::time::{Duration, Instant};

    use crate::{BlendedAnimation, Interpolation};

    use super::*;

    /// When a group is dissolved, its slots grow from half size to full size while their parent
    /// shrinks from full size to half size. Their size on screen, the product of both scales, stays
    /// between its start and its end throughout.
    #[test]
    fn opposite_scales_multiply_without_overshoot() {
        let child_from = Transform::from_scale(0.5);
        let child_to = Transform::from_scale(1.0);
        let parent_from = Transform::from_scale(1.0);
        let parent_to = Transform::from_scale(0.5);
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let product = interpolate(&child_from, &child_to, t).scale
                * interpolate(&parent_from, &parent_to, t).scale;
            assert!((product - 0.5).abs() < 1e-12, "{product} at {t}");
        }
    }

    /// A transform that halves its scale and moves zooms about the point it keeps in place, so a
    /// child laid out in it does not drift away from that point on the way.
    #[test]
    fn a_scaling_transform_zooms_about_its_fixed_point() {
        let from = Transform::IDENTITY;
        let to = Transform::new((50.0, 0.0, 0.0), Quaternion::IDENTITY, 0.5);
        let fixed_point = Vector3::new(100.0, 0.0, 0.0);
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let mapped = interpolate(&from, &to, t).transform_point(fixed_point);
            assert!((mapped - fixed_point).length() < 1e-9, "{mapped:?} at {t}");
        }
    }

    /// A child animated independently in absolute space follows a rotating, translating, and
    /// scaling 3D parent along the exact same trajectory as if it rode on the parent (ADR 0048).
    #[test]
    fn a_child_follows_a_rotating_and_scaling_3d_parent_rigidly() {
        let parent_from = Transform::new(
            (40.0, -20.0, 10.0),
            Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), -FRAC_PI_4),
            1.2,
        );
        // Negate the quaternion to verify shortest-arc normalization against opposite hemispheres.
        let parent_to = Transform::new(
            (-120.0, 80.0, -60.0),
            -Quaternion::from_axis_angle(Vector3::new(1.0, 2.0, -1.0).normalize(), FRAC_PI_3),
            0.5,
        );
        let local_child = Transform::new(
            (500.0, -150.0, 75.0),
            Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), FRAC_PI_2),
            0.75,
        );

        let child_from = parent_from * local_child;
        let child_to = parent_to * local_child;

        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let via_parent = interpolate(&parent_from, &parent_to, t) * local_child;
            let independent = interpolate(&child_from, &child_to, t);
            assert_transforms_close(independent, via_parent, 1e-9, t);
        }
    }

    /// Interrupted 3D animations that blend several curves still keep a rigid child locked to its
    /// parent at every step, because blending invokes `Transform::interpolate` recursively.
    #[test]
    fn blended_animations_keep_a_child_rigidly_attached_in_3d() {
        let start = Instant::now();
        let duration = Duration::from_millis(500);
        let p0 = Transform::IDENTITY;
        let p1 = Transform::new(
            (200.0, 50.0, -40.0),
            Quaternion::from_axis_angle(Vector3::Y, FRAC_PI_3),
            0.6,
        );
        let p2 = Transform::new(
            (-100.0, 120.0, 30.0),
            Quaternion::from_axis_angle(Vector3::X, -FRAC_PI_4),
            1.1,
        );
        let local_child = Transform::new(
            (300.0, 40.0, -20.0),
            Quaternion::from_axis_angle(Vector3::Z, FRAC_PI_4),
            0.8,
        );

        let mut parent_anim = BlendedAnimation::default();
        let mut child_anim = BlendedAnimation::default();
        parent_anim.animate_to(p0, start, p1, duration, Interpolation::CubicOut);
        child_anim.animate_to(
            p0 * local_child,
            start,
            p1 * local_child,
            duration,
            Interpolation::CubicOut,
        );

        let interrupt = start + Duration::from_millis(150);
        let parent_mid = parent_anim.proceed(interrupt).unwrap();
        let child_mid = child_anim.proceed(interrupt).unwrap();
        parent_anim.animate_to(parent_mid, interrupt, p2, duration, Interpolation::CubicOut);
        child_anim.animate_to(
            child_mid,
            interrupt,
            p2 * local_child,
            duration,
            Interpolation::CubicOut,
        );

        for ms in (175..=650).step_by(50) {
            let instant = start + Duration::from_millis(ms);
            let p = parent_anim.proceed(instant).unwrap();
            let c = child_anim.proceed(instant).unwrap();
            assert_transforms_close(c, p * local_child, 1e-9, ms as f64);
        }
    }

    /// A half-turn (180-degree) rotation around a displaced pivot still traces a circular arc
    /// without singular division.
    #[test]
    fn a_180_degree_rotation_traces_a_circular_arc() {
        let parent_from = Transform::IDENTITY;
        let parent_to = Transform::from_rotation(Quaternion::from_axis_angle(Vector3::Y, PI));
        let local_child = Transform::from_translation((100.0, 0.0, 0.0));

        let mid = interpolate(
            &(parent_from * local_child),
            &(parent_to * local_child),
            0.5,
        );
        assert!(
            (mid.translate.length() - 100.0).abs() < 1e-9,
            "expected radius 100, got {:?}",
            mid.translate
        );
        assert!(mid.translate.x.abs() < 1e-9, "{:?}", mid.translate);
    }

    fn assert_transforms_close(actual: Transform, expected: Transform, eps: f64, step: f64) {
        let translate_err = (actual.translate - expected.translate).length();
        assert!(
            translate_err < eps,
            "translate mismatch at {step}: actual={:?}, expected={:?}, err={translate_err}",
            actual.translate,
            expected.translate
        );
        let scale_err = (actual.scale - expected.scale).abs();
        assert!(
            scale_err < eps,
            "scale mismatch at {step}: actual={}, expected={}, err={scale_err}",
            actual.scale,
            expected.scale
        );
        // Quaternions `q` and `-q` represent the same rotation.
        let rot_dot = actual.rotate.dot(expected.rotate).abs();
        assert!(
            (1.0 - rot_dot) < eps,
            "rotate mismatch at {step}: actual={:?}, expected={:?}, dot={rot_dot}",
            actual.rotate,
            expected.rotate
        );
    }
}
