use std::sync::Arc;
use std::time::Duration;

use massive_geometry::{Color, Rect, TransformedBox, TransformedRect};
use massive_motion::{AnimationAllocator, Interpolation, MotionProfile};
use massive_shapes::StrokeRect;

use crate::decal_orders;
use crate::prelude::*;

/// How a hover outline looks and moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverOutlineStyle {
    pub color: Color,
    /// The width of the stroke in pixels, at the sides and at the top and the bottom. The stroke
    /// lies outside the outlined box.
    pub stroke: (f64, f64),
    /// How the outline fades, and moves to another box.
    pub motion_profile: MotionProfile,
}

impl Default for HoverOutlineStyle {
    fn default() -> Self {
        Self {
            color: Color::rgb_u32(0xff0000),
            stroke: (10.0, 10.0),
            motion_profile: MotionProfile::new(Duration::from_millis(250), Interpolation::CubicOut),
        }
    }
}

/// An outline around one box, such as the one that the pointer hovers over.
///
/// It is no layout item, because it moves from box to box on its own and takes no space.
#[derive(Debug)]
pub struct HoverOutline {
    movement: Movement<HoverMovement>,
}

impl HoverOutline {
    /// Creates an outline that surrounds nothing yet.
    pub fn new(style: HoverOutlineStyle) -> Self {
        let (mut transform, location) = identity_location().submit();
        let mut visual = outline_shapes(None, &style)
            .into_visual()
            .at(&location)
            .with_decal_order(decal_orders::HOVER_OUTLINE)
            .submit();
        let movement = movement(HoverMovement::new(style), move |movement, progress| {
            movement.apply(progress, &mut transform, &mut visual);
        })
        .mount();

        Self { movement }
    }

    /// Moves the outline around `outlined`, a box in world space, or fades it out for `None`.
    pub fn set_outlined(&self, outlined: Option<TransformedBox>) {
        self.movement.modify(move |movement, context| {
            movement.set_outlined(context, outlined);
        });
    }
}

#[derive(Debug)]
struct HoverMovement {
    style: HoverOutlineStyle,
    alpha: Animated<f32>,
    outline: Animated<TransformedRect>,
}

impl HoverMovement {
    fn new(style: HoverOutlineStyle) -> Self {
        Self {
            style,
            alpha: Animated::default(),
            outline: Animated::default(),
        }
    }

    fn apply(
        &mut self,
        progress: AnimationProgress,
        transform: &mut Handle<Transform>,
        visual: &mut Handle<Visual>,
    ) {
        let alpha = *self.alpha.proceed_with(progress);
        let outline = *self.outline.proceed_with(progress);
        let local_rect = outline.rect();
        let rect_alpha = (alpha != 0.0).then_some((local_rect, alpha));
        transform.update_if_changed(outline.pivoted_at_origin());

        visual.set_shapes(outline_shapes(rect_alpha, &self.style));
    }

    fn set_outlined(
        &mut self,
        context: &mut dyn AnimationAllocator,
        outlined: Option<TransformedBox>,
    ) {
        let motion_profile = self.style.motion_profile;
        match outlined {
            Some(outlined) => {
                let outline = TransformedRect::new(outlined.transform, outlined.size.xy());
                self.alpha.animate_with(context, 1.0, motion_profile);
                if *self.alpha.latest() == 0.0 {
                    self.outline.snap(outline);
                } else {
                    self.outline.animate_with(context, outline, motion_profile);
                }
            }
            None => self.alpha.animate_with(context, 0.0, motion_profile),
        }
    }
}

fn outline_shapes(rect_alpha: Option<(Rect, f32)>, style: &HoverOutlineStyle) -> Arc<[Shape]> {
    rect_alpha
        .map(|(rect, alpha)| StrokeRect {
            rect: rect.with_outset(style.stroke),
            stroke: style.stroke.into(),
            color: style.color.with_alpha(style.color.alpha * alpha),
        })
        .map(IntoShape::into_shape)
        .into_iter()
        .collect()
}
