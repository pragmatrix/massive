use massive_geometry::{
    Centroid, PixelCamera, Quaternion, Rect, Size, SizePx, Transform, TransformedBox, Vector3,
};
use massive_scene::prelude::ToCamera;

/// The rectangle around one or more boxes that a camera shows together.
///
/// Without it, a camera that shows several boxes, such as all slots of a project, could not tell
/// how far it has to move away.
#[derive(Debug, Clone, Copy)]
pub struct OverviewBounds {
    /// Leaves out the depth of the boxes.
    rect: Rect,
}

impl OverviewBounds {
    /// Computes the bounds of `target`.
    pub fn of(target: &TransformedBox) -> Self {
        let [first, others @ ..] = box_corners(target, Size::default());
        let (min, max) = others.iter().fold((first, first), |(min, max), &corner| {
            (min.min(corner), max.max(corner))
        });
        Self {
            rect: (min.x, min.y, max.x, max.y).into(),
        }
    }

    /// Joins two bounds, so that one camera shows both.
    pub fn joined(self, other: Self) -> Self {
        Self {
            rect: self.rect.joined(other.rect),
        }
    }

    /// Computes the camera that fits the rectangle around all boxes into the window.
    ///
    /// Returns `None` when the rectangle is empty.
    pub fn camera(&self, window_size: SizePx) -> Option<PixelCamera> {
        if self.rect.is_empty() {
            return None;
        }
        let (center, size) = (self.rect.center(), self.rect.size());
        let window_size = Size::from(window_size);
        let fit_scale = (window_size.width / size.width)
            .min(window_size.height / size.height)
            // A window without a size would put the camera at an infinite distance.
            .max(f64::MIN_POSITIVE);
        let distance = PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) / fit_scale;
        let look_at: Transform = (center.x, center.y, 0.0).into();
        Some(look_at.to_camera().with_distance(distance))
    }
}

/// Computes the four corners of `target`, grown by `margin` on every side.
///
/// A camera that shows turned boxes has to fit their corners, because [`OverviewBounds`] leaves out
/// their depth.
///
/// The margin keeps the box away from the edges of the window. It is in the coordinates of the box,
/// so it scales with the box.
pub fn box_corners(target: &TransformedBox, margin: Size) -> [Vector3; 4] {
    let own_rect = target.size.xy().to_rect();
    let grown = own_rect.with_outset((margin.width, margin.height));
    let place = target.pivoted_at_origin();
    grown
        .to_quad()
        .map(|corner| place.transform_point(corner.with_z(0.0)))
}

/// Computes the camera that is turned by `yaw` and fits `corners`, those of all boxes it shows.
///
/// Without the turn, the camera would look at the turned boxes of a visor at an angle.
///
/// Returns `None` when there are no corners.
pub fn turned_camera(corners: &[Vector3], yaw: f64, window_size: SizePx) -> Option<PixelCamera> {
    // The centroid keeps the depth of turned boxes.
    let centroid = corners.centroid()?;
    let camera = Transform::new(centroid, Quaternion::from_rotation_y(yaw), 1.0).to_camera();
    let distance = camera.fit_distance_for_points(corners, window_size)?;
    Some(camera.with_distance(distance))
}

/// Computes the camera that shows what `transform` places pixel by pixel.
///
/// From any other distance, text would be blurred. The camera faces what `transform` places.
pub fn pixel_perfect_camera(transform: Transform) -> PixelCamera {
    let look_at = Transform::new(transform.translate, transform.rotate, 1.0);
    look_at.to_camera().with_distance(
        PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) * transform.scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_content_keeps_its_own_pixel_scale() {
        let scale = 0.25;
        let camera = pixel_perfect_camera(Transform::from_scale(scale));

        assert_eq!(
            camera.distance,
            PixelCamera::pixel_perfect_distance(PixelCamera::DEFAULT_FOVY) * scale
        );
    }
}
