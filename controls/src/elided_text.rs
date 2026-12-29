use std::ops::Range;

use massive_context::shaper;
use massive_shapes::{GlyphRun, ShapingRequest, TextAttributes};

use crate::prelude::*;

const ELLIPSIS: char = '…';

/// A line of text that is shortened with an ellipsis until it fits.
///
/// It keeps what it measured, so that a new width does not shape the text again.
#[derive(Debug)]
pub struct ElidedText {
    text: String,
    font_size: f32,
    elided_part: ElidedPart,
    /// The shaped whole text, or `None` when it cannot be shaped.
    whole: Option<GlyphRun>,
    /// Every way to shorten the text, the widest first. `None` until the whole text does not fit.
    cuts: Option<Vec<TextCut>>,
    /// What is shown. `None` until the text is fitted to a width.
    shown: Option<ShownPart>,
}

impl ElidedText {
    /// Shapes `text` once.
    pub fn new(text: &str, font_size: f32, elided_part: ElidedPart) -> Self {
        Self {
            text: text.to_string(),
            font_size,
            elided_part,
            whole: text.size(font_size).shape(),
            cuts: None,
            shown: None,
        }
    }

    /// Returns the whole text, also when only a part of it fits.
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
            elided_part,
            whole,
            cuts,
            shown,
        } = self;
        let whole = whole.as_ref()?;
        let cuts: &mut [TextCut] = if whole.metrics.width <= available_width {
            &mut []
        } else {
            cuts.get_or_insert_with(|| text_cuts(text, *font_size, *elided_part))
        };
        let Some(shortest) = cuts.len().checked_sub(1) else {
            // The whole text fits, or it cannot be cut, such as a single letter.
            let shown_before = shown.replace(ShownPart::Whole);
            return (shown_before != Some(ShownPart::Whole)).then(|| whole.clone());
        };

        let too_wide = |cut: &TextCut| cut.width > available_width as f32;
        let mut index = cuts.partition_point(too_wide).min(shortest);
        loop {
            // The width of a cut that was shaped is corrected, so the shown one still fits.
            if *shown == Some(ShownPart::Cut(index)) {
                return None;
            }
            let Range { start, end } = cuts[index].hidden;
            let run = format!("{}{ELLIPSIS}{}", &text[..start], &text[end..])
                .size(*font_size)
                .shape()?;
            raise_widths(&mut cuts[..=index], run.metrics.width as f32);
            if index == shortest || !too_wide(&cuts[index]) {
                *shown = Some(ShownPart::Cut(index));
                return Some(run);
            }
            // It turned out too wide, so the next shorter one takes its place.
            index += 1;
        }
    }
}

/// The part of a text that gives way to an ellipsis when the text does not fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElidedPart {
    Start,
    /// The part around the center, so that about as much is shown before the ellipsis as after it.
    Middle,
    End,
}

/// A way to shorten a text, and how wide the shortened text is together with the ellipsis.
#[derive(Debug, Clone)]
struct TextCut {
    /// The bytes of the text that the ellipsis replaces.
    hidden: Range<usize>,
    /// The width in pixels, added up from the shaped whole text. The shortened text can turn out
    /// wider when it is shaped, because joined or kerned letters change their widths. This width is
    /// corrected then.
    width: f32,
}

/// The part of a text that is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShownPart {
    Whole,
    /// What the cut at this index leaves.
    Cut(usize),
}

/// Measures every way to shorten `text` at its `elided_part`, the widest first, by shaping the text
/// once.
///
/// Letters that are drawn as one, such as a letter and its accent, stay together.
fn text_cuts(text: &str, font_size: f32, elided_part: ElidedPart) -> Vec<TextCut> {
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

    let ellipsis_width: f32 = ellipsis.iter().map(|cluster| cluster.advance).sum();
    // The byte in the text that each letter starts at, and its width.
    let letters: Vec<(usize, f32)> = letters
        .chunk_by(|a, b| a.byte_range.start == b.byte_range.start)
        .map(|letter| {
            let start = letter[0].byte_range.start - text_start;
            (start, letter.iter().map(|cluster| cluster.advance).sum())
        })
        .collect();

    // The letters from `front` to `back` are hidden. Each step shows one more of them, so the cuts
    // come out with the shortest text first.
    let (mut front, mut back) = (0, letters.len());
    let (mut front_width, mut back_width) = (0.0, 0.0);
    let mut hidden = 0..text.len();
    let mut cuts = Vec::with_capacity(letters.len());
    while front < back {
        let grow_front = match elided_part {
            ElidedPart::Start => false,
            ElidedPart::Middle => front_width <= back_width,
            ElidedPart::End => true,
        };
        if grow_front {
            front_width += letters[front].1;
            front += 1;
            hidden.start = letters.get(front).map_or(text.len(), |&(start, _)| start);
        } else {
            back -= 1;
            let (start, width) = letters[back];
            back_width += width;
            hidden.end = start;
        }
        cuts.push(TextCut {
            hidden: hidden.clone(),
            width: ellipsis_width + front_width + back_width,
        });
    }
    // The last one shows every letter, which needs no ellipsis.
    cuts.pop();
    cuts.reverse();
    cuts
}

/// Raises the width of the last of `cuts` to `shaped_width`, which it turned out to have.
///
/// The cuts before it, which show more of the text, become at least as wide, so that the widths
/// stay in order.
fn raise_widths(cuts: &mut [TextCut], shaped_width: f32) {
    for cut in cuts
        .iter_mut()
        .rev()
        .take_while(|cut| cut.width < shaped_width)
    {
        cut.width = shaped_width;
    }
}

#[cfg(test)]
mod tests {
    use massive_context as task_context;

    use super::*;
    use crate::current_layout::test_task::with_layout_task;

    const FONT: &[u8] = include_bytes!(
        "../../assets/fonts/JetBrainsMono-2.304/fonts/variable/JetBrainsMono[wght].ttf"
    );
    const FONT_SIZE: f32 = 16.0;

    #[tokio::test]
    async fn the_elided_part_gives_way_to_the_ellipsis() {
        with_layout_task(async {
            task_context::fonts()
                .load_font(FONT)
                .expect("the bundled font is valid");

            assert_shown("abcdefghij", ElidedPart::Start, "…efghij");
            assert_shown("abcdefghij", ElidedPart::Middle, "abc…hij");
            assert_shown("abcdefghij", ElidedPart::End, "abcdef…");
            // The letters have two bytes each, and the front gets the odd one.
            assert_shown("äöüßéèêëñç", ElidedPart::Middle, "äöü…ñç");
        })
        .await;
    }

    /// Checks that `text` is shown as `expected` when there is just enough space for that.
    fn assert_shown(text: &str, elided_part: ElidedPart, expected: &str) {
        let expected_run = expected
            .size(FONT_SIZE)
            .shape()
            .expect("the font has the letters");
        let mut elided_text = ElidedText::new(text, FONT_SIZE, elided_part);

        let run = elided_text.fit(expected_run.metrics.width);

        assert_eq!(run, Some(expected_run), "{elided_part:?} of {text}");
    }
}
