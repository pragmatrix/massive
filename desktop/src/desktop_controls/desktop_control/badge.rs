use std::sync::Arc;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_geometry::{Rect, SizePx, Transform, Vector3};
use massive_layout::Size as LayoutSize;
use massive_motion::{Animated, AnimationAllocator, AnimationProgress, Ease, Interpolation};
use massive_scene::prelude::*;
use massive_shapes::{GlyphRun, IntoShape, Shape, Size as SizeExt};

use crate::controls::{Anchoring, Control, LayoutItem, LayoutItemRef, Leaf, Resizes};
use crate::desktop_system::ZoomLevel;
use crate::policy::colors;
use crate::policy::constants::zoom_level_indicator;

/// The end of the fade-in on the badge's timeline, which runs from 0 to 1 over its duration.
const FADE_IN_END: f32 =
    zoom_level_indicator::FADE_IN.as_secs_f32() / zoom_level_indicator::DURATION.as_secs_f32();
/// The start of the fade-out on the badge's timeline.
const FADE_OUT_START: f32 = 1.0
    - zoom_level_indicator::FADE_OUT.as_secs_f32() / zoom_level_indicator::DURATION.as_secs_f32();
// The renderer draws decal layers in ascending order, so the maximum stays above other visuals.
const DECAL_ORDER: usize = usize::MAX;
/// Digits reserved for the project nesting depth so the badge does not resize between depths.
const RESERVED_DEPTH: &str = "00";
/// The badge label per zoom level, ordered from outermost to innermost.
const ZOOM_LEVEL_LABELS: [(ZoomLevel, &str); 4] = [
    (ZoomLevel::Project, "Project"),
    (ZoomLevel::Row, "Row"),
    (ZoomLevel::Slot, "Slot"),
    // `Focus` reaches the indicator only on an instance; other targets read as `Slot`.
    (ZoomLevel::Focus, "Instance"),
];

/// The badge in the window's top-right corner that briefly shows the zoom level (ADR 0018).
#[derive(Debug)]
pub struct Badge {
    item: Leaf,
    movement: Movement<BadgeMovement>,
    size: SizePx,
}

impl Badge {
    /// Creates a badge in the top-right corner of `viewport`. It shows nothing yet.
    pub fn new(viewport: LayoutItemRef) -> Self {
        let size = badge_size();
        let mut item = Leaf::new(LayoutSize::from(size));
        let top_right = Vector3::new(1.0, 0.0, 0.0);
        let margin = zoom_level_indicator::MARGIN;
        item.anchor_to(
            viewport,
            Anchoring {
                anchor_point: top_right,
                item_point: top_right,
                transform: Transform::from_xy(-margin, margin),
                visible: true,
            },
        );
        let mut visual = Arc::<[Shape]>::default()
            .into_visual()
            .at(item.location())
            .with_decal_order(DECAL_ORDER)
            .submit();
        let movement = movement(BadgeMovement::new(), move |movement, progress| {
            movement.apply(progress, &mut visual)
        })
        .mount();

        Self {
            item,
            movement,
            size,
        }
    }

    /// Shows the framed level and the nesting depth of the zoom project (ADR 0018).
    pub fn show(&mut self, zoom_level: ZoomLevel, project_depth: usize) {
        let content = BadgeContent::new(
            &format!("{} {project_depth}", zoom_level_label(zoom_level)),
            self.size,
        );
        self.movement.modify(move |movement, context| {
            movement.show(context, content);
        });
    }
}

impl Control for Badge {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        // The badge always has the size its content was made for.
        if let Some(resize) = resizes.take(&self.item) {
            resize.apply(|_| {});
        }
    }
}

#[derive(Debug)]
struct BadgeMovement {
    content: Option<BadgeContent>,
    timeline: Animated<f32>,
}

impl BadgeMovement {
    fn new() -> Self {
        Self {
            content: None,
            timeline: 1.0.into(),
        }
    }

    fn show(&mut self, context: &mut dyn AnimationAllocator, content: BadgeContent) {
        self.content = Some(content);
        self.timeline.snap(0.0);
        self.timeline.animate_with(
            context,
            1.0,
            zoom_level_indicator::DURATION,
            Interpolation::Linear,
        );
    }

    fn apply(&mut self, progress: AnimationProgress, visual: &mut Handle<Visual>) {
        let timeline = *self.timeline.proceed_with(progress);
        let alpha = if timeline < FADE_IN_END {
            (timeline / FADE_IN_END).interpolate(zoom_level_indicator::FADE_INTERPOLATION)
        } else {
            let fade_progress = ((timeline - FADE_OUT_START) / (1.0 - FADE_OUT_START))
                .clamp(0.0, 1.0)
                .interpolate(zoom_level_indicator::FADE_INTERPOLATION);
            1.0 - fade_progress
        };
        let shapes = self
            .content
            .as_ref()
            .map(|content| content.shapes(alpha))
            .unwrap_or_default();
        visual.set_shapes(shapes);
    }
}

#[derive(Debug)]
struct BadgeContent {
    glyph_run: GlyphRun,
    size: SizePx,
}

impl BadgeContent {
    /// Shapes `label` right-aligned in a badge of `size`.
    fn new(label: &str, size: SizePx) -> Self {
        let (horizontal_padding, vertical_padding) = zoom_level_indicator::PADDING;
        let mut glyph_run = shape_label(label);
        glyph_run.translation = Vector3::new(
            size.width
                .saturating_sub(horizontal_padding + glyph_run.metrics.width) as f64,
            vertical_padding as f64,
            0.0,
        );
        Self { glyph_run, size }
    }

    fn shapes(&self, alpha: f32) -> Arc<[Shape]> {
        if alpha == 0.0 {
            return Arc::default();
        }

        let background = massive_shapes::RoundRect::new(
            Rect::from_size((self.size.width as f64, self.size.height as f64)),
            zoom_level_indicator::CORNER_RADIUS,
            colors::zoom_level_indicator::BACKGROUND
                .with_alpha(colors::zoom_level_indicator::BACKGROUND_OPACITY * alpha),
        )
        .into_shape();
        let text = self
            .glyph_run
            .clone()
            .with_color(colors::zoom_level_indicator::TEXT.with_alpha(alpha))
            .into_shape();
        [background, text].into()
    }
}

fn zoom_level_label(zoom_level: ZoomLevel) -> &'static str {
    ZOOM_LEVEL_LABELS
        .iter()
        .find_map(|(level, label)| (*level == zoom_level).then_some(*label))
        .expect("Every zoom level must have a label")
}

/// The badge fits the widest level label followed by the reserved depth digits.
fn badge_size() -> SizePx {
    let glyph_runs =
        ZOOM_LEVEL_LABELS.map(|(_, label)| shape_label(&format!("{label} {RESERVED_DEPTH}")));
    let (horizontal_padding, vertical_padding) = zoom_level_indicator::PADDING;
    let width = glyph_runs
        .iter()
        .map(|glyph_run| glyph_run.metrics.width)
        .max()
        .expect("Zoom-level labels must not be empty")
        + horizontal_padding * 2;
    let height = glyph_runs
        .iter()
        .map(|glyph_run| glyph_run.metrics.size().height)
        .max()
        .expect("Zoom-level labels must not be empty")
        + vertical_padding * 2;
    SizePx::new(width, height)
}

fn shape_label(label: &str) -> GlyphRun {
    label
        .size(zoom_level_indicator::FONT_SIZE)
        .shape()
        .expect("Zoom-level labels must produce glyphs")
}
