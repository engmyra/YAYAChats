//! A line a search found its words in: the text around the match, with
//! every place the words are found in drawn bold, so the match shows
//! wherever the line is drawn: among the messages, or in the chat list.

use std::ops::Range;

use gpui::{FontWeight, HighlightStyle, SharedString, StyledText, rgb};

use crate::theme::Theme;

/// `line` with each range in `found` drawn bold, as a search shows the
/// words it found.
#[must_use]
pub fn found_line(line: SharedString, found: &[Range<usize>], theme: Theme) -> StyledText {
    let highlights = found
        .iter()
        .map(|range| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(rgb(theme.text).into()),
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(line).with_highlights(highlights)
}
