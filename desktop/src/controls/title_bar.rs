use std::iter;
#[cfg(test)]
use std::sync::Arc;

use massive_geometry::Color;
use massive_layout::MeasuredLayout;
use massive_motion::RatioSize;

use crate::controls::prelude::*;
use crate::policy::colors;
use crate::policy::constants::{mcp_indicator, structural_animation};

const TEXT_DECAL_ORDER: usize = 0;
/// The lowest decal order of the bars that fade out. They cover a bar that is shown at the same
/// place, with its text.
const FIRST_FADING_DECAL_ORDER: usize = TEXT_DECAL_ORDER + 1;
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

    pub fn style(&self) -> TitleBarStyle {
        self.style
    }

    /// Returns the whole text, also where the bar shows it elided.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the shapes of the text, which a bar that fades out still shows.
    #[cfg(test)]
    pub fn text_shapes(&self) -> Arc<[Shape]> {
        self.text_visual.value().shapes.clone()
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

    /// Fades the bar out at its place on `carrier`, and drops it when the fade ends.
    ///
    /// The bar moves and scales along with `carrier`. When it is still animating, it jumps to its
    /// final place, size, and colors first.
    ///
    /// It covers a bar that is shown at the same place. Of several bars that fade out there, the
    /// one with the highest `nesting_depth` covers the others.
    ///
    /// It is dropped at once when it or `carrier` is not visible, when one of them got a new parent
    /// or anchor since the last layout run, or when the transaction snaps.
    pub fn fade_out_on(self, carrier: &LayoutItem, nesting_depth: usize) {
        let Some(place) = self.place_on(carrier) else {
            return;
        };
        let size = self.placed_size();
        self.fade_out(carrier, place, place, size, nesting_depth);
    }

    /// Fades the bar out while it moves from its place on `carrier` to that of `destination`, and
    /// drops it when the fade ends.
    ///
    /// It also takes the size of `destination`. Everything else is as for [`Self::fade_out_on`].
    pub fn fade_out_toward(
        self,
        destination: &TitleBar,
        carrier: &LayoutItem,
        nesting_depth: usize,
    ) {
        let (Some(place), Some(destination_place)) =
            (self.place_on(carrier), destination.place_on(carrier))
        else {
            return;
        };
        let final_size = destination.placed_size();
        self.fade_out(carrier, place, destination_place, final_size, nesting_depth);
    }

    /// Returns where the bar is on `carrier` once both have stopped animating.
    ///
    /// Returns `None` when one of them is not visible, or got a new parent or anchor since the last
    /// layout run.
    fn place_on(&self, carrier: &LayoutItem) -> Option<Transform> {
        let visible_box =
            |item: &LayoutItem| item.to_ref().target_box().filter(|item| item.visible);
        let bar_box = visible_box(&self.item)?.bounds;
        let carrier_box = visible_box(carrier)?.bounds;
        Some(carrier_box.pivoted_at_origin().inverse() * bar_box.pivoted_at_origin())
    }

    /// Returns the size of a bar that a layout run placed.
    fn placed_size(&self) -> Size {
        self.size
            .expect("a placed bar took its size in the transaction that placed it")
    }

    /// Fades out a copy of the bar, while it moves from `place` on `carrier` to `final_place` and
    /// takes `final_size`.
    ///
    /// The bar itself ends at once, and its layout item with it.
    fn fade_out(
        self,
        carrier: &LayoutItem,
        place: Transform,
        final_place: Transform,
        final_size: Size,
        nesting_depth: usize,
    ) {
        // On screen, the copy is as large as its size times its scale. Both therefore animate in
        // one movement, on `carrier`. A renderer animation of the scale would ease differently as
        // soon as one of them gets interrupted, and the copy would swell or shrink in between.
        let mut transform = place.submit();
        let mut location = transform
            .to_location()
            .relative_to(carrier.location())
            .submit();
        let text_location = self
            .text_transform
            .to_location()
            .relative_to(&location)
            .submit();
        // Each bar takes two decal orders, so its background also covers the texts of lower bars.
        let background_order = FIRST_FADING_DECAL_ORDER + 2 * nesting_depth;
        let background_color = self.style.background_color;
        let mut background = Visual::new(&location, [])
            .with_decal_order(background_order)
            .submit();
        let text = Visual::new(&text_location, self.text_visual.value().shapes.clone())
            .with_decal_order(background_order + 1)
            .submit();

        let initial = FadeOutMovement {
            place: place.into(),
            size: RatioSize(self.placed_size()).into(),
            alpha: 1.0.into(),
        };
        let fade = movement(initial, move |movement, progress| {
            transform.update_if_changed(*movement.place.proceed_with(progress));
            let RatioSize(size) = *movement.size.proceed_with(progress);
            background.set_shapes([background_shape(size, background_color)].into());
            location.set_alpha(*movement.alpha.proceed_with(progress));
        })
        .mount();
        fade.modify(move |movement, context| {
            movement.place.animate_with(
                context,
                final_place,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
            movement.size.animate_with(
                context,
                RatioSize(final_size),
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
            movement.alpha.animate_with(
                context,
                0.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
        fade.release_when_settled(text);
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

/// Moves the copy of a bar that fades out.
#[derive(Debug)]
struct FadeOutMovement {
    place: Animated<Transform>,
    /// Interpolates by ratio, as the scale of `place` does.
    size: Animated<RatioSize>,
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
