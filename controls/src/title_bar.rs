use std::slice;
use std::sync::Arc;

use massive_geometry::Color;
use massive_layout::MeasuredLayout;
use massive_motion::MotionProfile;

use crate::animated_box::AnimatedBox;
use crate::decal_orders;
use crate::elided_text::{ElidedPart, ElidedText};
use crate::prelude::*;

/// The part of a title that is hidden first when it does not fit (ADR 0034).
const ELIDED_PART: ElidedPart = ElidedPart::Start;

/// How a title bar looks, and how its color changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBarStyle {
    pub background_color: Color,
    pub text_color: Color,
    pub font_size: f32,
    /// Horizontal text indent in pixels.
    pub indent: f64,
    pub height: TitleBarHeight,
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
    text: ElidedText,
    /// The size the text is fitted to. `None` until the first layout.
    size: Option<Size>,
    movement: Movement<TitleBarMovement>,
    text_transform: Handle<Transform>,
    text_visual: Handle<Visual>,
}

impl TitleBar {
    pub fn new(style: TitleBarStyle, text: &str) -> Self {
        let text = ElidedText::new(text, style.font_size, ELIDED_PART);
        let item = Leaf::new(measured(&style, &text));
        let animated_box = AnimatedBox::new(&item);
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
            text,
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
    pub fn text(&self) -> &str {
        self.text.text()
    }

    /// Returns the shapes of the text, which a bar that fades out still shows.
    pub fn text_shapes(&self) -> Arc<[Shape]> {
        self.text_visual.value().shapes.clone()
    }

    pub fn set_text(&mut self, text: &str) {
        if self.text.text() == text {
            return;
        }
        self.text = ElidedText::new(text, self.style.font_size, ELIDED_PART);
        // The old text goes away, also when the new one cannot be shaped.
        self.text_visual.set_shapes([].into());
        self.show_text();
        self.item.set_measured(measured(&self.style, &self.text));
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
    /// one with the highest `nesting_depth` covers the others. `nesting_depth` is the number of
    /// controls with a title bar that contain the control of this bar.
    ///
    /// It is dropped at once when it or `parent` is not visible, when one of them got a new parent
    /// or anchor since the last layout run, or when the transaction snaps.
    pub fn fade_out_on(mut self, parent: &LayoutItem, nesting_depth: usize) {
        let Some(place) = place_on(self.item.to_ref(), parent.to_ref()) else {
            return;
        };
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

    /// Shows as much of the text as fits into the size, once a layout run has set it.
    fn show_text(&mut self) {
        let Some(size) = self.size else {
            return;
        };
        let available_width = (size.width - 2.0 * self.style.indent).max(0.0) as u32;
        if let Some(run) = self.text.fit(available_width) {
            let shape = run.with_color(self.style.text_color).into_shape();
            self.text_visual.set_shapes([shape].into());
        }
        let text_height = match &*self.text_visual.value().shapes {
            [Shape::GlyphRun(run)] => run.metrics.size().height,
            _ => 0,
        };

        // Centered on the shaped line height, not on glyph bounds, and snapped to whole pixels.
        let top = ((size.height - f64::from(text_height)) * 0.5).round();
        self.text_transform
            .update_if_changed(Transform::from_translation(Vector3::new(
                self.style.indent,
                top,
                0.0,
            )));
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
fn measured(style: &TitleBarStyle, text: &ElidedText) -> MeasuredLayout<3> {
    let height = match style.height {
        TitleBarHeight::Fixed(height) => height,
        TitleBarHeight::AtLeast(height) => height.max(text.full_height()),
    };
    MeasuredLayout::new([0, height, 0].into(), [true, false, false])
}

fn background_shape(size: Size, color: Color) -> Shape {
    shapes::Rect::new(size.to_rect(), color).into()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use massive_context::{self as task_context, FrameCycle};
    use massive_layout::VStack;
    use massive_motion::Interpolation;
    use massive_scene::LocationSpace;

    use super::*;
    use crate::counting_allocator::allocations_of;
    use crate::current_layout::{lay_out, test_task::with_layout_task};

    const FONT: &[u8] = include_bytes!(
        "../../assets/fonts/JetBrainsMono-2.304/fonts/variable/JetBrainsMono[wght].ttf"
    );
    /// The end of the titles, longer than the bars show of it.
    const TITLE_END: &str = "massive/controls/src/arrangement_tree/layout_item.rs";

    #[tokio::test]
    async fn a_resize_that_shows_the_same_part_of_the_title_shapes_nothing() {
        let titled = last_resize_to(&[300, 301], TITLE_END).await;
        let untitled = last_resize_to(&[300, 301], "").await;

        assert!(titled.glyphs_before < TITLE_END.len());
        assert_eq!(titled.glyphs_after, titled.glyphs_before);
        assert_eq!(titled.allocations, untitled.allocations);
    }

    #[tokio::test]
    async fn the_cost_of_a_resize_does_not_grow_with_the_hidden_part_of_the_title() {
        // The first cut may cost more, and the shaper has a cache for what it shaped before.
        let widths = [300, 200, 300, 200];
        let long_title = "directory/".repeat(20) + TITLE_END;

        let short = last_resize_to(&widths, TITLE_END).await;
        let long = last_resize_to(&widths, &long_title).await;

        assert!(short.glyphs_after < short.glyphs_before);
        assert_eq!(long.glyphs_after, short.glyphs_after);
        assert_eq!(long.allocations, short.allocations);
    }

    /// What the last resize of a title bar did.
    struct LastResize {
        allocations: u64,
        glyphs_before: usize,
        glyphs_after: usize,
    }

    /// Resizes a new title bar with `title` to each of `widths`, in a task of its own, so that
    /// nothing allocates differently because of another bar.
    async fn last_resize_to(widths: &[u32], title: &str) -> LastResize {
        with_layout_task(async {
            task_context::fonts()
                .load_font(FONT)
                .expect("the bundled font is valid");
            let style = TitleBarStyle {
                background_color: Color::BLACK,
                text_color: Color::WHITE,
                font_size: 16.0,
                indent: 0.0,
                height: TitleBarHeight::Fixed(20),
                color_motion_profile: MotionProfile::new(
                    Duration::from_millis(250),
                    Interpolation::CubicOut,
                ),
            };
            let mut bar = TitleBar::new(style, title);
            // The bar stretches to the width of the item below it.
            let mut content = Leaf::new(LayoutSize::from([0, 0, 0]));
            let mut panel = Arrangement::new(VStack::default());
            let anchoring = Anchoring {
                anchor_point: Vector3::ZERO,
                item_point: Vector3::ZERO,
                transform: Transform::IDENTITY,
                visible: true,
            };
            panel.anchor_to(LocationSpace::World, anchoring);
            panel.insert_at(0.into(), bar.layout_item_mut(), ());
            panel.insert_at(1.into(), &mut content, ());

            let mut last = LastResize {
                allocations: 0,
                glyphs_before: 0,
                glyphs_after: 0,
            };
            for &width in widths {
                content.set_measured(LayoutSize::from([width, 0, 0]));
                let frame = FrameCycle::begin();
                let mut resizes = Resizes::default();
                let (allocations, ()) = allocations_of(|| {
                    lay_out(&mut resizes, |resizes| {
                        bar.apply_layout(resizes);
                        let _size = resizes.take(&content);
                    });
                });
                frame.end();
                last = LastResize {
                    allocations,
                    glyphs_before: last.glyphs_after,
                    glyphs_after: glyph_count(&bar.text_shapes()),
                };
            }
            last
        })
        .await
    }

    fn glyph_count(shapes: &[Shape]) -> usize {
        let [Shape::GlyphRun(run)] = shapes else {
            panic!("a title bar shows its text as one glyph run: {shapes:?}");
        };
        run.glyphs.len()
    }
}
