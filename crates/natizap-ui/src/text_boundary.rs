//! Where the caret stops when it moves by a character or by a word.
//!
//! Offsets are byte offsets into the text and always land on grapheme
//! boundaries, so an accented letter or an emoji moves as one.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

/// What a grapheme is, for deciding where a word ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punctuation,
}

fn class(grapheme: &str) -> Class {
    match grapheme.chars().next() {
        Some(ch) if ch.is_whitespace() => Class::Space,
        Some(ch) if ch.is_alphanumeric() || ch == '_' => Class::Word,
        _ => Class::Punctuation,
    }
}

/// The grapheme boundary before `offset`, or 0.
pub(crate) fn previous_grapheme(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

/// The grapheme boundary after `offset`, or the end of `text`.
pub(crate) fn next_grapheme(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .find_map(|(index, _)| (index > offset).then_some(index))
        .unwrap_or(text.len())
}

/// Where Ctrl+Left lands from `offset`: past any spaces, at the start of
/// the run of letters or of punctuation before them.
pub(crate) fn previous_word(text: &str, offset: usize) -> usize {
    let mut graphemes = text[..offset]
        .grapheme_indices(true)
        .rev()
        .skip_while(|(_, grapheme)| class(grapheme) == Class::Space)
        .peekable();
    let Some(&(mut start, first)) = graphemes.peek() else {
        return 0;
    };
    let run = class(first);
    for (index, grapheme) in graphemes {
        if class(grapheme) != run {
            break;
        }
        start = index;
    }
    start
}

/// Where Ctrl+Right lands from `offset`: past any spaces, at the end of the
/// run of letters or of punctuation after them.
pub(crate) fn next_word(text: &str, offset: usize) -> usize {
    let mut graphemes = text[offset..]
        .grapheme_indices(true)
        .map(|(index, grapheme)| (offset + index, grapheme))
        .skip_while(|(_, grapheme)| class(grapheme) == Class::Space)
        .peekable();
    let Some(&(_, first)) = graphemes.peek() else {
        return text.len();
    };
    let run = class(first);
    graphemes
        .find(|(_, grapheme)| class(grapheme) != run)
        .map_or(text.len(), |(index, _)| index)
}

/// The run of one class (letters, spaces or punctuation) `offset` sits
/// in, as a double click takes it. At the very end, the last run.
pub(crate) fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let mut graphemes: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    graphemes.push((text.len(), ""));
    let Some(at) = graphemes
        .iter()
        .position(|(index, _)| *index >= offset)
        .map(|at| at.min(graphemes.len().saturating_sub(2)))
    else {
        return 0..0;
    };
    if graphemes.len() < 2 {
        return 0..text.len();
    }
    let run = class(graphemes[at].1);
    let mut start = at;
    while start > 0 && class(graphemes[start - 1].1) == run {
        start -= 1;
    }
    let mut end = at;
    while end + 1 < graphemes.len() - 1 && class(graphemes[end + 1].1) == run {
        end += 1;
    }
    graphemes[start].0..graphemes[end + 1].0
}

/// The line `offset` sits on, without its newline, as a triple click
/// takes it.
pub(crate) fn line_at(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "é o 7490-1/04, então";

    #[test]
    fn previous_word_skips_spaces_then_one_word() {
        assert_eq!(
            previous_word(TEXT, TEXT.len()),
            TEXT.find("então").unwrap_or(0)
        );
        assert_eq!(previous_word("olá   ", 6), 0);
    }

    #[test]
    fn previous_word_stops_at_punctuation() {
        let after_04 = TEXT.find(',').unwrap_or(0);
        assert_eq!(previous_word(TEXT, after_04), TEXT.find("04").unwrap_or(0));
        let after_comma = after_04 + 1;
        assert_eq!(previous_word(TEXT, after_comma), after_04);
    }

    #[test]
    fn previous_word_treats_accented_letters_as_letters() {
        assert_eq!(previous_word("ação", "ação".len()), 0);
        assert_eq!(previous_word(TEXT, 2), 0);
    }

    #[test]
    fn next_word_skips_spaces_then_one_word() {
        assert_eq!(next_word(TEXT, 2), TEXT.find(" 7490").unwrap_or(0));
        assert_eq!(next_word(TEXT, TEXT.find("então").unwrap_or(0)), TEXT.len());
    }

    #[test]
    fn next_word_stops_at_punctuation() {
        let at_number = TEXT.find("7490").unwrap_or(0);
        assert_eq!(next_word(TEXT, at_number), TEXT.find('-').unwrap_or(0));
    }

    #[test]
    fn word_motion_stays_put_at_the_ends() {
        assert_eq!(previous_word(TEXT, 0), 0);
        assert_eq!(next_word(TEXT, TEXT.len()), TEXT.len());
        assert_eq!(next_word("   ", 0), 3);
    }

    #[test]
    fn grapheme_motion_moves_over_whole_emoji() {
        let text = "a👍🏽b";
        assert_eq!(next_grapheme(text, 1), text.len() - 1);
        assert_eq!(previous_grapheme(text, text.len() - 1), 1);
    }
    #[test]
    fn a_double_click_takes_the_word_it_lands_on() {
        assert_eq!(word_at("hello world", 2), 0..5);
        assert_eq!(word_at("hello world", 8), 6..11);
        assert_eq!(word_at("hello world", 11), 6..11);
        assert_eq!(word_at("hello world", 5), 5..6);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn a_triple_click_takes_the_line_it_lands_on() {
        assert_eq!(line_at("one\ntwo three\nfour", 6), 4..13);
        assert_eq!(line_at("one line", 3), 0..8);
    }
}
