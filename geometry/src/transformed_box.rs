use crate::{Bounds3, Size3, Transform, Vector3};

/// A 3D box and the transform that places it. A box without depth is a plane.
///
/// `transform` is pivoted at the center of the box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransformedBox {
    pub transform: Transform,
    pub size: Size3,
}

impl TransformedBox {
    pub fn new(transform: Transform, size: impl Into<Size3>) -> Self {
        Self {
            transform,
            size: size.into(),
        }
    }

    /// Returns the box in its own coordinates, from `(0, 0, 0)` to `size`.
    pub fn bounds(self) -> Bounds3 {
        Bounds3::new(Vector3::ZERO, self.size)
    }

    /// Returns the transform pivoted at the origin of the box instead of its center.
    pub fn pivoted_at_origin(self) -> Transform {
        self.transform.pivoted_at_origin(self.size.center())
    }
}
