use std::sync::Arc;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_geometry::{Rect, Transform, TransformedBox, TransformedRect};
use massive_motion::{Animated, AnimationAllocator, AnimationProgress};
use massive_scene::prelude::*;
use massive_shapes::{IntoShape, Shape, StrokeRect};

use crate::policy::colors;
use crate::policy::constants::hover_outline;

const OUTLINE_DECAL_ORDER: usize = 5;

/// The outline around the hovered or focused target, or around the selection (ADR 0025).
///
/// It is no layout item, because it moves from target to target on its own and takes no space.
#[derive(Debug)]
pub struct HoverOutline {
    movement: Movement<HoverMovement>,
}

impl HoverOutline {
    pub fn new() -> Self {
        let (mut transform, location) = identity_location().submit();
        let mut visual = outline_shapes(None)
            .into_visual()
            .at(&location)
            .with_decal_order(OUTLINE_DECAL_ORDER)
            .submit();
        let movement = movement(HoverMovement::default(), move |movement, progress| {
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

#[derive(Debug, Default)]
struct HoverMovement {
    alpha: Animated<f32>,
    outline: Animated<TransformedRect>,
}

impl HoverMovement {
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

        visual.set_shapes(outline_shapes(rect_alpha));
    }

    fn set_outlined(
        &mut self,
        context: &mut dyn AnimationAllocator,
        outlined: Option<TransformedBox>,
    ) {
        match outlined {
            Some(outlined) => {
                let outline = TransformedRect::new(outlined.transform, outlined.size.xy());
                self.alpha.animate_with(
                    context,
                    1.0,
                    hover_outline::ANIMATION_DURATION,
                    hover_outline::INTERPOLATION,
                );
                if *self.alpha.latest() == 0.0 {
                    self.outline.snap(outline);
                } else {
                    self.outline.animate_with(
                        context,
                        outline,
                        hover_outline::ANIMATION_DURATION,
                        hover_outline::INTERPOLATION,
                    );
                }
            }
            None => self.alpha.animate_with(
                context,
                0.0,
                hover_outline::ANIMATION_DURATION,
                hover_outline::INTERPOLATION,
            ),
        }
    }
}

fn outline_shapes(rect_alpha: Option<(Rect, f32)>) -> Arc<[Shape]> {
    rect_alpha
        .map(|(rect, alpha)| StrokeRect {
            rect: rect.with_outset(hover_outline::STROKE),
            stroke: hover_outline::STROKE.into(),
            color: colors::hover_outline::OUTLINE.with_alpha(alpha),
        })
        .map(IntoShape::into_shape)
        .into_iter()
        .collect()
}
