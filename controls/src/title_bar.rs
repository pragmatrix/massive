use std::iter;
use std::slice;
use std::sync::Arc;

use massive_geometry::Color;
use massive_layout::MeasuredLayout;
use massive_motion::MotionProfile;

use crate::animated_box::AnimatedBox;
use crate::decal_orders;
use crate::prelude::*;

const ELLIPSIS: char = '…';

/// How a title bar looks and moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBarStyle {
    pub background_color: Color,
    pub text_color: Color,
    pub font_size: f32,
    /// Horizontal text indent in pixels.
    pub indent: f64,
    pub height: TitleBarHeight,
    /// How the bar moves, resizes, and fades. It must be the profile that
    /// [`current_layout::install`](crate::current_layout::install) got, because the bar moves along
    /// with the layout.
    pub motion_profile: MotionProfile,
    /// How the background fades to another color.
    pub color_motion_profile: MotionProfile,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TitleBarHeight {
    Fixed(u32),
    /// As high as the text, but at least this high.
    AtLeast(u32),
}

/// A colored bar with a single line of vertically centered text.
///
/// It asks for no width, because its text must not widen the control it belongs to (ADR 0034), and
/// stretches to the width it is given. If the text does not fit, its start is elided.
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
        let fitted = fitted_text(text, None, style.font_size, style.text_color);
        let item = Leaf::new(measured(&style, &fitted));
        let animated_box = AnimatedBox::new(&item, style.motion_profile);
        let (text_transform, text_location) = identity_location()
            .relative_to(animated_box.location())
            .submit();

        // Both visuals start without shapes, because the size is known only after the layout.
        let background = Visual::new(animated_box.location(), []).submit();
        let text_visual = Visual::new(&text_location, [])
            .with_decal_order(decal_orders::TITLE_BAR_TEXT)
            .submit();

        let initial = TitleBarMovement {
            animated_box,
            background_color: style.background_color.into(),
            background,
        };
        let movement = movement(initial, TitleBarMovement::show).mount();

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

    /// Fades the background to `color`.
    pub fn set_background_color(&mut self, color: Color) {
        if self.style.background_color == color {
            return;
        }
        self.style.background_color = color;
        let motion_profile = self.style.color_motion_profile;
        self.movement
            .queue_modification(self.item.animation_mode(), move |movement, context| {
                movement
                    .background_color
                    .animate_with(context, color, motion_profile);
            });
    }

    /// Fades in a bar that was never shown.
    pub fn fade_in(&self) {
        self.movement
            .modify(|movement, context| movement.animated_box.fade_in(context));
    }

    /// Moves the bar from its place on `leader` to the one that the next layout run gives it there,
    /// and lets it take its new size on the way.
    ///
    /// The control of the bar must follow `leader` from that run on, so that the bar stays with it.
    pub fn move_on(&self, leader: LayoutItemRef) {
        let bar = self.item.to_ref();
        let Some(old_place) = place_on(bar, leader) else {
            return;
        };
        // The closure runs at the end of the frame, when the layout run has placed the bar.
        self.movement.modify(move |movement, context| {
            let (Some(new_place), Some(new_box)) = (place_on(bar, leader), bar.target_box()) else {
                return;
            };
            movement.animated_box.move_from(
                context,
                new_place.inverse() * old_place,
                new_box.bounds.size.xy(),
            );
        });
    }

    /// Fades the bar out at its place on `parent`, and drops it when the fade ends.
    ///
    /// The bar moves and scales along with `parent`.
    ///
    /// It covers a bar that is shown at the same place. Of several bars that fade out there, the
    /// one with the highest `nesting_depth` covers the others.
    ///
    /// It is dropped at once when it or `parent` is not visible, when one of them got a new parent
    /// or anchor since the last layout run, or when the transaction snaps.
    pub fn fade_out_on(self, parent: &LayoutItem, nesting_depth: usize) {
        let Some(place) = place_on(self.item.to_ref(), parent.to_ref()) else {
            return;
        };
        let size = self.placed_size();
        self.fade_out(parent, place, place, size, nesting_depth);
    }

    /// Fades the bar out while it moves from its place on `parent` to that of `destination`, and
    /// drops it when the fade ends.
    ///
    /// It also takes the size of `destination`. Everything else is as for [`Self::fade_out_on`].
    pub fn fade_out_toward(
        self,
        destination: &TitleBar,
        parent: &LayoutItem,
        nesting_depth: usize,
    ) {
        let place_of = |bar: &TitleBar| place_on(bar.item.to_ref(), parent.to_ref());
        let (Some(place), Some(destination_place)) = (place_of(&self), place_of(destination))
        else {
            return;
        };
        let final_size = destination.placed_size();
        self.fade_out(parent, place, destination_place, final_size, nesting_depth);
    }

    /// Returns the size of a bar that a layout run placed.
    fn placed_size(&self) -> Size {
        self.size
            .expect("a placed bar took its size in the transaction that placed it")
    }

    /// Fades the bar out, while it moves from `place` on `parent` to `final_place` and takes
    /// `final_size`.
    ///
    /// Its layout item ends at once.
    fn fade_out(
        mut self,
        parent: &LayoutItem,
        place: Transform,
        final_place: Transform,
        final_size: Size,
        nesting_depth: usize,
    ) {
        let place_location = place
            .submit()
            .to_location()
            .relative_to(parent.location())
            .submit();
        let background_order = decal_orders::fading_title_bar_background(nesting_depth);
        self.text_visual
            .update_with(|text| text.decal_order = Some(background_order + 1));
        self.movement.modify(move |movement, context| {
            movement.animated_box.set_parent(&place_location);
            movement
                .background
                .update_with(|background| background.decal_order = Some(background_order));
            movement
                .animated_box
                .move_to(context, place.inverse() * final_place, final_size);
            movement.animated_box.fade_out(context);
        });
        self.movement
            .release_when_settled((self.text_transform, self.text_visual));
    }

    fn set_size(&mut self, size: Size) {
        self.movement
            .modify(move |movement, context| movement.animated_box.resize(context, size));
        // The text is fitted to the final size once, not to every step of the animation.
        self.size = Some(size);
        self.show_text();
    }

    /// Shows as much of the text as fits.
    fn show_text(&mut self) -> FittedText {
        let available_width = self
            .size
            .map(|size| (size.width - 2.0 * self.style.indent).max(0.0) as u32);
        let TitleBarStyle {
            font_size,
            text_color,
            ..
        } = self.style;
        let mut fitted = fitted_text(&self.text, available_width, font_size, text_color);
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
    animated_box: AnimatedBox,
    /// Lives in the movement, because the movement redraws the background on every step.
    background_color: Animated<Color>,
    background: Handle<Visual>,
}

impl TitleBarMovement {
    fn show(&mut self, progress: AnimationProgress) {
        let size = self.animated_box.advance(progress);
        let background_color = *self.background_color.proceed_with(progress);
        let shape = background_shape(size, background_color);
        // While only the alpha fades, setting the same shape again would allocate in every frame.
        if *self.background.value().shapes == *slice::from_ref(&shape) {
            return;
        }
        self.background.set_shapes([shape].into());
    }
}

/// Returns where `bar` is on `other` once both have stopped animating.
///
/// Returns `None` when one of them is not visible or was dropped, or got a new parent or anchor
/// since the last layout run.
fn place_on(bar: LayoutItemRef, other: LayoutItemRef) -> Option<Transform> {
    let visible_box = |item: LayoutItemRef| item.target_box().filter(|item| item.visible);
    let bar_box = visible_box(bar)?.bounds;
    let other_box = visible_box(other)?.bounds;
    Some(other_box.pivoted_at_origin().inverse() * bar_box.pivoted_at_origin())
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
fn fitted_text(
    text: &str,
    available_width: Option<u32>,
    font_size: f32,
    color: Color,
) -> FittedText {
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
            (run.with_color(color).into_shape(), height)
        }),
        full_height: full_height.unwrap_or_default(),
    }
}

fn background_shape(size: Size, color: Color) -> Shape {
    shapes::Rect::new(size.to_rect(), color).into()
}
