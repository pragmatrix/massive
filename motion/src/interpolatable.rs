use massive_geometry::{
    Color, PixelCamera, Point, Rect, Size, Transform, TransformedRect, Vector3,
};

use crate::Instant;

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
        if to < from {
            return *from - from.duration_since(*to).mul_f64(t);
        }
        *from + to.duration_since(*from).mul_f64(t)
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

/// Uses screw interpolation in `Sim(3)`, the group of 3D similarity transforms, so rotation,
/// translation, and ratio scaling change together along one screw path (`Transform::powf`).
///
/// A child with a constant local transform `L` follows its parent rigidly, because
/// `interpolate(A * L, B * L, t) == interpolate(A, B, t) * L` (ADR 0048,
/// `a_child_follows_a_rotating_and_scaling_3d_parent_rigidly`). An exact half-turn has no defined
/// direction, so parent and child may turn opposite ways.
///
/// Scales interpolate by ratio, so nested opposite scales multiply without overshoot
/// (`opposite_scales_multiply_without_overshoot`).
impl Interpolatable for Transform {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        *from * (from.inverse() * *to).powf(t)
    }
}

impl Interpolatable for TransformedRect {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        interpolate_rect_to_size(from, to, t, interpolate(&from.size, &to.size, t))
    }
}

/// A size that interpolates by ratio ([`interpolate_ratio`]).
///
/// A rectangle drawn under a parent whose scale interpolates by ratio shows on screen at its size
/// times that scale. Its size has to interpolate by ratio, too, so that the product moves evenly
/// (`a_ratio_size_shows_evenly_under_a_scaling_parent`). Both ends have to be above zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RatioSize(pub Size);

impl Interpolatable for RatioSize {
    fn interpolate(Self(from): &Self, Self(to): &Self, t: f64) -> Self {
        Self(Size::new(
            interpolate_ratio(from.width, to.width, t),
            interpolate_ratio(from.height, to.height, t),
        ))
    }
}

/// A [`TransformedRect`] whose size interpolates by ratio ([`interpolate_ratio`]).
///
/// A rectangle drawn under a parent whose scale interpolates by ratio shows on screen at its size
/// times that scale. Its size has to interpolate by ratio, too, so that the product moves evenly
/// (`a_ratio_sized_rect_shows_evenly_under_a_scaling_parent`). Its sizes have to be above zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RatioSizedRect(pub TransformedRect);

impl Interpolatable for RatioSizedRect {
    fn interpolate(Self(from): &Self, Self(to): &Self, t: f64) -> Self {
        let size = Size::new(
            interpolate_ratio(from.size.width, to.size.width, t),
            interpolate_ratio(from.size.height, to.size.height, t),
        );
        Self(interpolate_rect_to_size(from, to, t, size))
    }
}

/// Interpolates the transforms of `from` and `to` pivoted at their origins, and pivots the result
/// at the center of `size`. The pivot at the center moves when the size changes, and the screw
/// interpolation needs both ends pivoted at the same point.
fn interpolate_rect_to_size(
    from: &TransformedRect,
    to: &TransformedRect,
    t: f64,
    size: Size,
) -> TransformedRect {
    let origin = interpolate(&from.pivoted_at_origin(), &to.pivoted_at_origin(), t);
    TransformedRect::new(origin.pivoted_at(size.center()), size)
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

/// Interpolates from `from` to `to`, and returns `from` itself at `t <= 0` and `to` itself at
/// `t >= 1`.
///
/// The exact ends let an animation stop on its target. Interpolating a type at 1 does not guarantee
/// that. A `Transform`, for instance, interpolates as `from * (from⁻¹ * to)^t`, and rounding leaves
/// the result at `t = 1` a few bits off `to`.
pub fn interpolate<T>(from: &T, to: &T, t: f64) -> T
where
    T: Interpolatable,
{
    if t <= 0.0 {
        from.clone()
    } else if t >= 1.0 {
        to.clone()
    } else {
        T::interpolate(from, to, t)
    }
}

/// Interpolates from `from` to `to` by ratio, so that equal steps of `t` multiply by equal factors.
///
/// A length drawn under a parent whose scale interpolates by ratio needs this. Their product then
/// moves evenly between its ends, where a linear length would make it swell in between (ADR 0048).
/// Both ends have to be above zero.
pub fn interpolate_ratio(from: f64, to: f64, t: f64) -> f64 {
    assert!(
        from > 0.0 && to > 0.0,
        "ratio interpolation needs both ends above zero: {from} to {to}"
    );
    from * (to / from).powf(t)
}

/// Asserts that two transforms map alike within `eps`, counting `q` and `-q` as one rotation.
/// Shared with the tests of `blended_animation`.
#[cfg(test)]
pub fn assert_transforms_close(actual: Transform, expected: Transform, eps: f64, step: f64) {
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
    // `q` and `-q` are the same rotation, so `expected` takes the sign of `actual` before the
    // distance is measured. The distance grows linearly with the angle, unlike `1 - |dot|`.
    let aligned = if actual.rotate.dot(expected.rotate) < 0.0 {
        -expected.rotate
    } else {
        expected.rotate
    };
    let rotate_err = (actual.rotate - aligned).length();
    assert!(
        rotate_err < eps,
        "rotate mismatch at {step}: actual={:?}, expected={:?}, err={rotate_err}",
        actual.rotate,
        expected.rotate
    );
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4};
    use std::time::Duration;

    use massive_geometry::Quaternion;

    use super::*;

    /// An instant that interpolates backward still starts at `from`.
    #[test]
    fn a_backward_instant_runs_from_its_start() {
        let base = Instant::now();
        let from = base + Duration::from_secs(4);

        assert_eq!(
            Instant::interpolate(&from, &base, 0.25),
            base + Duration::from_secs(3)
        );
    }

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

    /// A header whose project halves its scale while the header doubles its width shows the same
    /// width on screen throughout the animation.
    #[test]
    fn a_ratio_sized_rect_shows_evenly_under_a_scaling_parent() {
        let parent_from = Transform::from_scale(0.5);
        let parent_to = Transform::from_scale(0.25);
        let rect =
            |width: f64| RatioSizedRect(TransformedRect::new(Transform::IDENTITY, (width, 40.0)));
        let (rect_from, rect_to) = (rect(4000.0), rect(8000.0));

        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let parent = interpolate(&parent_from, &parent_to, t);
            let RatioSizedRect(shown) = interpolate(&rect_from, &rect_to, t);
            let shown_width = parent.scale * shown.size.width;
            assert!((shown_width - 2000.0).abs() < 1e-6, "{shown_width} at {t}");
        }
    }

    /// A child animated independently in absolute space follows a rotating, translating, and
    /// scaling 3D parent along the exact same trajectory as if it moved with the parent (ADR 0048).
    #[test]
    fn a_child_follows_a_rotating_and_scaling_3d_parent_rigidly() {
        let parent_from = Transform::new(
            (40.0, -20.0, 10.0),
            Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), -FRAC_PI_4),
            1.2,
        );
        // The negated quaternion makes the relative rotation's `w` negative, so the hemisphere flip
        // runs.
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
}
