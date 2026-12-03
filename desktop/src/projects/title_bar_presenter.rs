use std::any::Any;
use std::iter;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_geometry::{Color, Rect, SizePx, Transform, TransformedRect, Vector3};
use massive_motion::{Animated, RatioSizedRect};
use massive_scene::Id;
use massive_scene::prelude::*;
use massive_shapes::{self as shapes, IntoShape, Shape, Size as SizeExt};

use crate::policy::colors;
use crate::policy::constants::{mcp_indicator, structural_animation};

const TEXT_DECAL_ORDER: usize = 0;
const ELLIPSIS: char = '…';

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBarStyle {
    pub background_color: Color,
    pub font_size: f32,
    /// Horizontal text indent in pixels.
    pub indent: f64,
}

/// A colored bar with a single line of vertically centered text. If the text does not fit, its
/// start is elided. Placement changes are always animated, unless the caller asks to snap.
#[derive(Debug)]
pub struct TitleBarPresenter {
    style: TitleBarStyle,
    content: String,
    available_width: Option<u32>,
    placement_height: f64,
    measured_size: SizePx,
    movement: Movement<TitleBarMovement>,
    text_transform: Handle<Transform>,
    text: Handle<Visual>,
}

impl TitleBarPresenter {
    pub fn new(style: TitleBarStyle, parent_location: Id<Location>) -> Self {
        let (mut scene_transform, mut location) =
            identity_location().relative_to(parent_location).submit();
        let (text_transform, text_location) = identity_location().relative_to(&location).submit();

        let mut background = background_shape(Rect::default(), style.background_color)
            .at(&location)
            .submit();
        let text = Option::<Shape>::None
            .at(&text_location)
            .with_decal_order(TEXT_DECAL_ORDER)
            .submit();

        let initial = TitleBarMovement {
            placement: Animated::default(),
            background_color: style.background_color.into(),
            alpha: 1.0.into(),
        };
        let movement = movement(initial, move |movement, progress| {
            let RatioSizedRect(placement) = *movement.placement.proceed_with(progress);
            let background_color = *movement.background_color.proceed_with(progress);
            location.set_alpha(*movement.alpha.proceed_with(progress));
            scene_transform.update_if_changed(placement.pivoted_at_origin());
            background.set_shapes([background_shape(placement.rect(), background_color)].into());
        })
        .mount();

        Self {
            style,
            content: String::new(),
            available_width: None,
            placement_height: 0.0,
            measured_size: SizePx::default(),
            movement,
            text_transform,
            text,
        }
    }

    /// The size the bar needs to show its whole text.
    pub fn measured_size(&self) -> SizePx {
        self.measured_size
    }

    pub fn set_text(&mut self, text: &str) {
        if self.content == text {
            return;
        }
        self.content = text.to_string();
        self.update_text();
    }

    /// Fades to `color`, for example when an MCP root starts or stops covering the bar (ADR 0036).
    pub fn set_background_color(&mut self, color: Color) {
        if self.style.background_color == color {
            return;
        }
        self.style.background_color = color;
        self.movement.modify(move |movement, context| {
            movement.background_color.animate_if_changed_with(
                context,
                color,
                mcp_indicator::COLOR_DURATION,
                mcp_indicator::COLOR_INTERPOLATION,
            );
        });
    }

    /// Fades in a bar that was never shown, as long as a placement change animates. Its alpha
    /// starts at 0 because nothing of it is on screen yet.
    pub fn fade_in(&self) {
        self.movement.modify(|movement, context| {
            movement.alpha = 0.0.into();
            movement.alpha.animate_with(
                context,
                1.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
    }

    /// Fades the bar out where it is shown, and drops it once the fade has ended.
    ///
    /// `keep` stays alive until then as well. A project passes its own location, so that the bar
    /// keeps moving with it during the fade.
    pub fn fade_out(self, keep: impl Any + Send + Sync) {
        self.movement.modify(|movement, context| {
            movement.alpha.animate_with(
                context,
                0.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
        // The movement owns the bar's other scene objects, so only the text is kept alive here.
        self.movement
            .release_when_settled((self.text_transform, self.text, keep));
    }

    pub fn set_placement(&mut self, placement: TransformedRect, animate: bool) {
        // The available width is known once a placement has been set.
        let has_placement = self.available_width.is_some();
        self.movement.modify(move |movement, context| {
            // The first placement is set without snapping the movement, which would end a fade-in.
            if !has_placement {
                movement.placement = RatioSizedRect(placement).into();
                return;
            }
            movement.placement.animate_if_changed_with(
                context,
                RatioSizedRect(placement),
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
        if !animate {
            self.movement.snap();
        }

        // The text is fitted to the target placement once, not to every animation step.
        let available_width = (placement.size.width - 2.0 * self.style.indent).max(0.0) as u32;
        if self.available_width != Some(available_width)
            || self.placement_height != placement.size.height
        {
            self.available_width = Some(available_width);
            self.placement_height = placement.size.height;
            self.update_text();
        }
    }

    fn update_text(&mut self) {
        let fitted = fitted_text(&self.content, self.available_width, self.style.font_size);
        let full_size = fitted.full_size;
        self.measured_size = SizePx::new(
            full_size.width + (2.0 * self.style.indent) as u32,
            full_size.height,
        );

        let (shape, text_height) = match fitted.text {
            Some((shape, height)) => (Some(shape), height),
            None => (None, 0.0),
        };
        self.text.set_shapes(shape.into_iter().collect());

        // Centered on the shaped line height, not on glyph bounds, and snapped to whole pixels.
        let top = ((self.placement_height - text_height) * 0.5).round();
        self.text_transform
            .update_if_changed(Transform::from_translation(Vector3::new(
                self.style.indent,
                top,
                0.0,
            )));
    }
}

#[derive(Debug)]
struct TitleBarMovement {
    /// The bar's size interpolates by ratio, because a project's header is as wide as its project,
    /// whose scale interpolates by ratio in the structural animator (ADR 0048). A bar's first
    /// placement is set without an animation, so it never animates from the empty default size.
    placement: Animated<RatioSizedRect>,
    /// Lives in the movement, because the movement redraws the background on every step.
    background_color: Animated<Color>,
    alpha: Animated<f32>,
}

struct FittedText {
    /// The shaped text that fits and its line height.
    text: Option<(Shape, f64)>,
    /// The size of the whole, non-elided text.
    full_size: SizePx,
}

/// Elides the start of `text` character by character until it fits. If even a single character
/// does not fit, that is shown anyway.
fn fitted_text(text: &str, available_width: Option<u32>, font_size: f32) -> FittedText {
    let elided = text
        .char_indices()
        .skip(1)
        .map(|(start, _)| format!("{ELLIPSIS}{}", &text[start..]));
    let candidates = iter::once(text.to_string()).chain(elided);

    let mut shaped = None;
    let mut full_size = None;
    for candidate in candidates {
        let run = candidate.size(font_size).shape();
        full_size.get_or_insert_with(|| {
            run.as_ref()
                .map_or(SizePx::default(), |run| run.metrics.size())
        });
        let fits = available_width.is_none_or(|width| {
            run.as_ref()
                .is_none_or(|run| run.metrics.size().width <= width)
        });
        shaped = run;
        if fits {
            break;
        }
    }

    FittedText {
        text: shaped.map(|run| {
            let height = run.metrics.size().height as f64;
            (run.with_color(colors::title_bar::TEXT).into_shape(), height)
        }),
        full_size: full_size.unwrap_or_default(),
    }
}

fn background_shape(rect: Rect, color: Color) -> Shape {
    shapes::Rect::new(rect, color).into()
}
