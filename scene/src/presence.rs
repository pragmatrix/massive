use std::ops::Mul;

use massive_geometry::Transform;
use massive_motion::Interpolatable;

/// A location's transform and visibility alpha, which animations move together (ADR 0049,
/// ADR 0050).
///
/// The scene composes both along the location tree, a parent's presence times a child's. An
/// animating location leaves that composition, so it moves the product itself, and the alpha of
/// its ancestors stays in what it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Presence {
    pub transform: Transform,
    pub alpha: f32,
}

impl Presence {
    /// A visible location is opaque, and a hidden one fully transparent (placement visibility).
    pub fn new(transform: Transform, visible: bool) -> Self {
        let alpha = if visible { 1.0 } else { 0.0 };
        Self { transform, alpha }
    }
}

/// The camera's view carries no alpha, so viewing a presence changes only its transform.
impl From<Transform> for Presence {
    fn from(transform: Transform) -> Self {
        Self {
            transform,
            alpha: 1.0,
        }
    }
}

/// Composes a parent's presence with a child's local presence, as the scene does.
impl Mul for Presence {
    type Output = Self;

    fn mul(self, local: Self) -> Self {
        Self {
            transform: self.transform * local.transform,
            alpha: self.alpha * local.alpha,
        }
    }
}

/// The alpha interpolates linearly, which commutes with multiplying by a constant local alpha like
/// the transform's screw does with a constant local transform. A child whose local presence stays
/// the same therefore follows its parent's animation rigidly in both (ADR 0048).
impl Interpolatable for Presence {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        Self {
            transform: Interpolatable::interpolate(&from.transform, &to.transform, t),
            alpha: Interpolatable::interpolate(&from.alpha, &to.alpha, t),
        }
    }
}
