use std::sync::Arc;
use std::time::Duration;

use massive_geometry::{Color, Rect};
use massive_motion::{AnimationAllocator, Ease, Interpolation};
use massive_shapes::GlyphRun;

use crate::decal_orders;
use crate::prelude::*;

/// How a badge looks, and how long it is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BadgeStyle {
    pub fade_in: Duration,
    /// How long the badge is fully shown between its fades.
    pub hold: Duration,
    pub fade_out: Duration,
    pub fade_interpolation: Interpolation,
    /// The badge's distance from the viewport's top-right corner.
    pub margin: f64,
    pub font_size: f32,
    /// The horizontal and vertical padding around the text.
    pub padding: (u32, u32),
    pub corner_radius: f32,
    pub background_color: Color,
    pub text_color: Color,
}

impl Default for BadgeStyle {
    fn default() -> Self {
        Self {
            fade_in: Duration::from_millis(125),
            hold: Duration::from_millis(1000),
            fade_out: Duration::from_millis(250),
            fade_interpolation: Interpolation::CubicOut,
            margin: 16.0,
            font_size: 36.0,
            padding: (16, 12),
            corner_radius: 8.0,
            background_color: Color::rgb_u32(0x181818).with_alpha(0.85),
            text_color: Color::rgb_u32(0xf5f5f5),
        }
    }
}

impl BadgeStyle {
    /// Returns where the layout anchors a badge of this style in its viewport, the top-right corner.
    pub fn anchoring(&self) -> Anchoring {
        Anchoring {
            anchor_point: Vector3::new(1.0, 0.0, 0.0),
            transform: Transform::from_xy(-self.margin, self.margin),
            ..Anchoring::default()
        }
    }

    /// Returns how long the badge is shown, including its fades.
    fn duration(&self) -> Duration {
        self.fade_in + self.hold + self.fade_out
    }

    /// Returns the alpha at `timeline`, which runs from 0 to 1 over the badge's duration.
    fn alpha_at(&self, timeline: f32) -> f32 {
        // Without a fade-out, only this ends the badge.
        if timeline >= 1.0 {
            return 0.0;
        }
        let elapsed = timeline * self.duration().as_secs_f32();
        let fade_in = self.fade_in.as_secs_f32();
        if elapsed < fade_in {
            return (elapsed / fade_in).interpolate(self.fade_interpolation);
        }
        let fade_out_start = fade_in + self.hold.as_secs_f32();
        if elapsed <= fade_out_start {
            return 1.0;
        }
        let fade_progress = ((elapsed - fade_out_start) / self.fade_out.as_secs_f32()).min(1.0);
        1.0 - fade_progress.interpolate(self.fade_interpolation)
    }
}

/// A badge in the top-right corner of a viewport that briefly shows a text.
#[derive(Debug)]
pub struct Badge {
    style: BadgeStyle,
    /// The top-right corner of the badge, a point. The badge is drawn to the left of it and below
    /// it, so a text of another width moves only the left edge, and needs no layout run.
    corner: Leaf,
    movement: Movement<BadgeMovement>,
}

impl Badge {
    /// Creates a badge that shows nothing yet.
    ///
    /// The layout has to anchor it with [`BadgeStyle::anchoring`].
    pub fn new(style: BadgeStyle) -> Self {
        let corner = Leaf::new(LayoutSize::default());
        let mut visual = Arc::<[Shape]>::default()
            .into_visual()
            .at(corner.location())
            .with_decal_order(decal_orders::BADGE)
            .submit();
        let movement = movement(BadgeMovement::new(style), move |movement, progress| {
            movement.apply(progress, &mut visual)
        })
        .mount();

        Self {
            style,
            corner,
            movement,
        }
    }

    /// Shows `text`, in place of one that is still shown.
    pub fn show(&mut self, text: &str) {
        let content = BadgeContent::new(text, &self.style);
        self.movement.modify(move |movement, context| {
            movement.show(context, content);
        });
    }
}

impl ControlPart for Badge {
    fn layout_item(&self) -> LayoutItemRef {
        self.corner.to_ref()
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.corner
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        // The corner has no size.
        if let Some(resize) = resizes.take(&self.corner) {
            resize.apply(|_| {});
        }
    }
}

#[derive(Debug)]
struct BadgeMovement {
    style: BadgeStyle,
    /// `None` until the first text is shown, and after one that cannot be shaped.
    content: Option<BadgeContent>,
    timeline: Animated<f32>,
}

impl BadgeMovement {
    fn new(style: BadgeStyle) -> Self {
        Self {
            style,
            content: None,
            timeline: 1.0.into(),
        }
    }

    fn show(&mut self, context: &mut dyn AnimationAllocator, content: Option<BadgeContent>) {
        self.content = content;
        self.timeline.snap(0.0);
        self.timeline
            .animate_with(context, 1.0, (self.style.duration(), Interpolation::Linear));
    }

    fn apply(&mut self, progress: AnimationProgress, visual: &mut Handle<Visual>) {
        let timeline = *self.timeline.proceed_with(progress);
        let alpha = self.style.alpha_at(timeline);
        let shapes = self
            .content
            .as_ref()
            .map(|content| content.shapes(alpha, &self.style))
            .unwrap_or_default();
        visual.set_shapes(shapes);
    }
}

#[derive(Debug)]
struct BadgeContent {
    glyph_run: GlyphRun,
    /// The area around the text, relative to the top-right corner of the badge.
    background: Rect,
}

impl BadgeContent {
    /// Returns `None` when `text` cannot be shaped.
    fn new(text: &str, style: &BadgeStyle) -> Option<Self> {
        let mut glyph_run = text.size(style.font_size).shape()?;
        let (horizontal_padding, vertical_padding) = style.padding;
        let text_size = glyph_run.metrics.size();
        let width = (text_size.width + 2 * horizontal_padding) as f64;
        let height = (text_size.height + 2 * vertical_padding) as f64;
        glyph_run.translation = Vector3::new(
            horizontal_padding as f64 - width,
            vertical_padding as f64,
            0.0,
        );
        Some(Self {
            glyph_run,
            background: Rect::new((-width, 0.0), (width, height)),
        })
    }

    fn shapes(&self, alpha: f32, style: &BadgeStyle) -> Arc<[Shape]> {
        if alpha == 0.0 {
            return Arc::default();
        }

        let background = massive_shapes::RoundRect::new(
            self.background,
            style.corner_radius,
            faded(style.background_color, alpha),
        )
        .into_shape();
        let text = self
            .glyph_run
            .clone()
            .with_color(faded(style.text_color, alpha))
            .into_shape();
        [background, text].into()
    }
}

fn faded(color: Color, alpha: f32) -> Color {
    color.with_alpha(color.alpha * alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_badge_without_fades_is_opaque_until_it_ends() {
        let style = BadgeStyle {
            fade_in: Duration::ZERO,
            fade_out: Duration::ZERO,
            ..BadgeStyle::default()
        };

        assert_eq!(style.alpha_at(0.0), 1.0);
        assert_eq!(style.alpha_at(0.999), 1.0);
        assert_eq!(style.alpha_at(1.0), 0.0);
    }
}
