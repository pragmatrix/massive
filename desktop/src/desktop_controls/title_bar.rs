use std::iter;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_geometry::{Color, Size, Transform, Vector3};
use massive_layout::MeasuredLayout;
use massive_motion::{Animated, RatioSize};
use massive_scene::prelude::*;
use massive_shapes::{self as shapes, IntoShape, Shape, Size as SizeExt};

use crate::controls::{Control, LayoutItem, Leaf, Resizes};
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
    pub height: TitleBarHeight,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TitleBarHeight {
    Fixed(u32),
    /// As high as the text, but at least this high.
    AtLeast(u32),
}

/// A colored bar with a single line of vertically centered text.
///
/// It asks for no width, because its text must not make its project or instance wider (ADR 0034),
/// and stretches to the width it is given. If the text does not fit, its start is elided.
#[derive(Debug)]
pub struct TitleBar {
    item: Leaf,
    style: TitleBarStyle,
    text: String,
    /// The size the text is fitted to. `None` until the first layout.
    size: Option<Size>,
    movement: Movement<TitleBarMovement>,
    text_transform: Handle<Transform>,
    text_visual: Handle<Visual>,
}

impl TitleBar {
    pub fn new(style: TitleBarStyle, text: &str) -> Self {
        let item = Leaf::new(measured(&style, &fitted_text(text, None, style.font_size)));
        // The layout run writes the alpha of the item's own location, so the bar fades one below.
        let (_, mut fade_location) = identity_location().relative_to(item.location()).submit();
        let (text_transform, text_location) =
            identity_location().relative_to(&fade_location).submit();

        // Both visuals start without shapes, because the size is known only after the layout.
        let mut background = Visual::new(&fade_location, []).submit();
        let text_visual = Visual::new(&text_location, [])
            .with_decal_order(TEXT_DECAL_ORDER)
            .submit();

        let initial = TitleBarMovement {
            size: RatioSize::default().into(),
            background_color: style.background_color.into(),
            alpha: 1.0.into(),
        };
        let movement = movement(initial, move |movement, progress| {
            let background_color = *movement.background_color.proceed_with(progress);
            let RatioSize(size) = *movement.size.proceed_with(progress);
            fade_location.set_alpha(*movement.alpha.proceed_with(progress));
            background.set_shapes([background_shape(size, background_color)].into());
        })
        .mount();

        Self {
            item,
            style,
            text: text.to_string(),
            size: None,
            movement,
            text_transform,
            text_visual,
        }
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    /// Returns the whole text, also where the bar shows it elided.
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: &str) {
        if self.text == text {
            return;
        }
        self.text = text.to_string();
        let fitted = self.show_text();
        self.item.set_measured(measured(&self.style, &fitted));
    }

    /// Fades to `color`, for example when an MCP root starts or stops covering the bar (ADR 0036).
    pub fn set_background_color(&mut self, color: Color) {
        if self.style.background_color == color {
            return;
        }
        self.style.background_color = color;
        self.movement
            .queue_modification(self.item.animation_mode(), move |movement, context| {
                movement.background_color.animate_with(
                    context,
                    color,
                    mcp_indicator::COLOR_DURATION,
                    mcp_indicator::COLOR_INTERPOLATION,
                );
            });
    }

    /// Fades in a bar that was never shown.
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

    fn set_size(&mut self, size: Size) {
        self.movement.modify(move |movement, context| {
            movement.size.animate_with(
                context,
                RatioSize(size),
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
        // The text is fitted to the final size once, not to every step of the animation.
        self.size = Some(size);
        self.show_text();
    }

    /// Shows as much of the text as fits.
    fn show_text(&mut self) -> FittedText {
        let available_width = self
            .size
            .map(|size| (size.width - 2.0 * self.style.indent).max(0.0) as u32);
        let mut fitted = fitted_text(&self.text, available_width, self.style.font_size);
        if let Some(size) = self.size {
            let (shape, text_height) = fitted.shown.take().unzip();
            self.text_visual.set_shapes(shape.into_iter().collect());

            // Centered on the shaped line height, not on glyph bounds, and snapped to whole pixels.
            let top = ((size.height - text_height.unwrap_or_default()) * 0.5).round();
            self.text_transform
                .update_if_changed(Transform::from_translation(Vector3::new(
                    self.style.indent,
                    top,
                    0.0,
                )));
        }
        fitted
    }
}

impl Control for TitleBar {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            resize.apply(|size| self.set_size(size.xy()));
        }
    }
}

#[derive(Debug)]
struct TitleBarMovement {
    /// The size interpolates by ratio, because a project's header is as wide as its project, whose
    /// scale interpolates by ratio too (ADR 0048).
    size: Animated<RatioSize>,
    /// Lives in the movement, because the movement redraws the background on every step.
    background_color: Animated<Color>,
    alpha: Animated<f32>,
}

/// Returns the size a bar of `style` asks for to show `text`.
fn measured(style: &TitleBarStyle, text: &FittedText) -> MeasuredLayout<3> {
    let height = match style.height {
        TitleBarHeight::Fixed(height) => height,
        TitleBarHeight::AtLeast(height) => height.max(text.full_height),
    };
    MeasuredLayout::new([0, height, 0].into(), [true, false, false])
}

struct FittedText {
    /// The shaped text that fits and its line height.
    shown: Option<(Shape, f64)>,
    /// The line height of the whole text.
    full_height: u32,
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
    let mut full_height = None;
    for candidate in candidates {
        let run = candidate.size(font_size).shape();
        full_height.get_or_insert_with(|| run.as_ref().map_or(0, |run| run.metrics.size().height));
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
        shown: shaped.map(|run| {
            let height = run.metrics.size().height as f64;
            (run.with_color(colors::title_bar::TEXT).into_shape(), height)
        }),
        full_height: full_height.unwrap_or_default(),
    }
}

fn background_shape(size: Size, color: Color) -> Shape {
    shapes::Rect::new(size.to_rect(), color).into()
}
