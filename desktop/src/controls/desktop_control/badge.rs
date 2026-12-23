use std::sync::Arc;

use massive_geometry::Rect;
use massive_motion::{AnimationAllocator, Ease, Interpolation};
use massive_shapes::GlyphRun;

use crate::controls::prelude::*;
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
    /// The top-right corner of the badge, a point. The badge is drawn to the left of it and below
    /// it, so a text of another width moves only the left edge, and needs no layout run.
    corner: Leaf,
    movement: Movement<BadgeMovement>,
}

impl Badge {
    /// Creates a badge in the top-right corner of `viewport`. It shows nothing yet.
    pub fn new(viewport: LayoutItemRef) -> Self {
        let mut corner = Leaf::new(LayoutSize::default());
        let margin = zoom_level_indicator::MARGIN;
        corner.anchor_to(
            viewport,
            Anchoring {
                anchor_point: Vector3::new(1.0, 0.0, 0.0),
                item_point: Vector3::ZERO,
                transform: Transform::from_xy(-margin, margin),
                visible: true,
            },
        );
        let mut visual = Arc::<[Shape]>::default()
            .into_visual()
            .at(corner.location())
            .with_decal_order(DECAL_ORDER)
            .submit();
        let movement = movement(BadgeMovement::new(), move |movement, progress| {
            movement.apply(progress, &mut visual)
        })
        .mount();

        Self { corner, movement }
    }

    /// Shows the framed level and the nesting depth of the zoom project (ADR 0018).
    pub fn show(&mut self, zoom_level: ZoomLevel, project_depth: usize) {
        let content =
            BadgeContent::new(&format!("{} {project_depth}", zoom_level_label(zoom_level)));
        self.movement.modify(move |movement, context| {
            movement.show(context, content);
        });
    }
}

impl Control for Badge {
    fn layout_item(&self) -> &LayoutItem {
        &self.corner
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
            (zoom_level_indicator::DURATION, Interpolation::Linear),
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
    /// The area around the text, relative to the top-right corner of the badge.
    background: Rect,
}

impl BadgeContent {
    fn new(label: &str) -> Self {
        let mut glyph_run = label
            .size(zoom_level_indicator::FONT_SIZE)
            .shape()
            .expect("Zoom-level labels must produce glyphs");
        let (horizontal_padding, vertical_padding) = zoom_level_indicator::PADDING;
        let text_size = glyph_run.metrics.size();
        let width = (text_size.width + 2 * horizontal_padding) as f64;
        let height = (text_size.height + 2 * vertical_padding) as f64;
        glyph_run.translation = Vector3::new(
            horizontal_padding as f64 - width,
            vertical_padding as f64,
            0.0,
        );
        Self {
            glyph_run,
            background: Rect::new((-width, 0.0), (width, height)),
        }
    }

    fn shapes(&self, alpha: f32) -> Arc<[Shape]> {
        if alpha == 0.0 {
            return Arc::default();
        }

        let background = massive_shapes::RoundRect::new(
            self.background,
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
