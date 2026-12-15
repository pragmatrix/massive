use crate::{Bounds3, Size3, Transform, Vector3};

/// A 3D box of `size` in local `(0, 0, 0)..size` coordinates and the transform that places it.
///
/// It carries the depth that [`TransformedRect`](crate::TransformedRect) lacks, so planar and 3D
/// boxes are placed through one type (ADR 0052).
///
/// `transform` is pivoted at the box's center (`size.center()`). Planar 2D boxes have
/// `size.z == 0.0`, placing their center at `(width / 2, height / 2, 0)`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransformedBox {
    pub transform: Transform,
    pub size: Size3,
}

impl TransformedBox {
    /// Creates a box of `size` placed by `transform`, which is pivoted at the box's center.
    pub fn new(transform: Transform, size: impl Into<Size3>) -> Self {
        Self {
            transform,
            size: size.into(),
        }
    }

    /// Returns the box in its local coordinates, `(0, 0, 0)..size`.
    pub fn bounds(self) -> Bounds3 {
        Bounds3::new(Vector3::ZERO, self.size)
    }

    /// Returns the transform pivoted at the box's local origin `(0, 0, 0)` instead of its center.
    pub fn pivoted_at_origin(self) -> Transform {
        self.transform.pivoted_at_origin(self.size.center())
    }
}
