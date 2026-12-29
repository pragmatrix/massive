use massive_context::shaper;
use massive_shapes::{GlyphRun, ShapingRequest, TextAttributes};

use crate::prelude::*;

const ELLIPSIS: char = '…';

/// A line of text that is cut at its start until it fits.
///
/// It keeps what it measured, so that a new width does not shape the text again.
#[derive(Debug)]
pub struct FittedText {
    text: String,
    font_size: f32,
    /// The shaped whole text, or `None` when it cannot be shaped.
    whole: Option<GlyphRun>,
    /// Every end of the text that may be shown, the longest first. `None` until the whole text
    /// does not fit.
    ends: Option<Vec<TextEnd>>,
    /// What is shown. `None` until the text is fitted to a width.
    shown: Option<ShownEnd>,
}

/// An end of a text that may be shown behind an ellipsis, and how wide both are together.
#[derive(Debug, Clone, Copy)]
struct TextEnd {
    /// The byte in the text that the end starts at.
    start: usize,
    /// The width in pixels, added up from the shaped whole text. The end can turn out wider when it
    /// is shaped, because joined or kerned letters change their widths. This width is corrected
    /// then.
    width: f32,
}

/// The part of a text that is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShownEnd {
    Whole,
    /// The end that starts at this byte of the text, behind an ellipsis.
    Cut {
        start: usize,
    },
}

impl FittedText {
    /// Shapes `text` once.
    pub fn new(text: &str, font_size: f32) -> Self {
        Self {
            text: text.to_string(),
            font_size,
            whole: text.size(font_size).shape(),
            ends: None,
            shown: None,
        }
    }

    /// Returns the whole text, also when only an end of it fits.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the line height of the whole text in pixels, or 0 when it cannot be shaped.
    pub fn full_height(&self) -> u32 {
        self.whole
            .as_ref()
            .map_or(0, |whole| whole.metrics.size().height)
    }

    /// Chooses the longest part that fits into `available_width` pixels.
    ///
    /// Returns its glyphs when it is another part than the last call chose. Returns `None` when it
    /// is the same part, or when the text cannot be shaped.
    pub fn fit(&mut self, available_width: u32) -> Option<GlyphRun> {
        let Self {
            text,
            font_size,
            whole,
            ends,
            shown,
        } = self;
        let whole = whole.as_ref()?;
        let ends: &mut [TextEnd] = if whole.metrics.width <= available_width {
            &mut []
        } else {
            ends.get_or_insert_with(|| text_ends(text, *font_size))
        };
        let Some(shortest) = ends.len().checked_sub(1) else {
            // The whole text fits, or it cannot be cut, such as a single letter.
            let shown_before = shown.replace(ShownEnd::Whole);
            return (shown_before != Some(ShownEnd::Whole)).then(|| whole.clone());
        };

        let too_wide = |end: &TextEnd| end.width > available_width as f32;
        let mut index = ends.partition_point(too_wide).min(shortest);
        loop {
            let start = ends[index].start;
            let cut = ShownEnd::Cut { start };
            // The width of an end that was shaped is corrected, so the shown one still fits.
            if *shown == Some(cut) {
                return None;
            }
            let run = format!("{ELLIPSIS}{}", &text[start..])
                .size(*font_size)
                .shape()?;
            raise_widths(&mut ends[..=index], run.metrics.width as f32);
            if index == shortest || !too_wide(&ends[index]) {
                *shown = Some(cut);
                return Some(run);
            }
            // It turned out too wide, so the next shorter one takes its place.
            index += 1;
        }
    }
}

/// Measures every end of `text` that may be shown, the longest first, by shaping the text once.
///
/// Letters that are drawn as one, such as a letter and its accent, stay together.
fn text_ends(text: &str, font_size: f32) -> Vec<TextEnd> {
    let text_start = ELLIPSIS.len_utf8();
    let elided = format!("{ELLIPSIS}{text}");
    let request = ShapingRequest::new(&elided, TextAttributes::default());
    let Some(run) = shaper().shape(&request, font_size) else {
        return Vec::new();
    };
    let mut clusters = run.clusters;
    // The clusters of right-to-left text are not in the order of the text.
    clusters.sort_by_key(|cluster| cluster.byte_range.start);
    let first_letter = clusters.partition_point(|cluster| cluster.byte_range.start < text_start);
    let (ellipsis, letters) = clusters.split_at(first_letter);

    let mut width = ellipsis.iter().map(|cluster| cluster.advance).sum();
    let mut ends: Vec<TextEnd> = Vec::with_capacity(letters.len());
    for letter in letters
        .chunk_by(|a, b| a.byte_range.start == b.byte_range.start)
        .rev()
    {
        width += letter.iter().map(|cluster| cluster.advance).sum::<f32>();
        let start = letter[0].byte_range.start - text_start;
        ends.push(TextEnd { start, width });
    }
    // The end that starts with the first letter is the whole text, which needs no ellipsis.
    ends.pop();
    ends.reverse();
    ends
}

/// Raises the width of the last of `ends` to `shaped_width`, which it turned out to have.
///
/// The longer ends before it become at least as wide, so that the widths stay in order.
fn raise_widths(ends: &mut [TextEnd], shaped_width: f32) {
    for end in ends
        .iter_mut()
        .rev()
        .take_while(|end| end.width < shaped_width)
    {
        end.width = shaped_width;
    }
}
