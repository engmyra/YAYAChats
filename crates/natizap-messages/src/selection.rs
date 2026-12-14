//! Selecting the text of messages with the mouse.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{CursorStyle, Div, MouseButton, Pixels, Point, SharedString, TextLayout, WeakEntity};

use crate::items::{Body, Bubble, Item};
use crate::view::ConversationView;

/// A place in a message's text: before the byte `offset` of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextPoint {
    message: SharedString,
    offset: usize,
}

/// Text selected by dragging over messages, from where the drag started
/// to where the pointer is; it may run over many messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Selection {
    anchor: TextPoint,
    head: TextPoint,
}

impl Selection {
    /// The selected byte range of each message's text, for the messages
    /// in `items` the selection covers.
    pub(crate) fn spans(&self, items: &[Item]) -> HashMap<SharedString, Range<usize>> {
        self.covered(items)
            .map(|(bubble, text, range)| {
                (
                    bubble.id.clone(),
                    range.start.min(text.len())..range.end.min(text.len()),
                )
            })
            .filter(|(_, range)| !range.is_empty())
            .collect()
    }

    /// Whether the selection covers some of message `id`'s text.
    pub(crate) fn touches(&self, id: &str, items: &[Item]) -> bool {
        self.spans(items).contains_key(id)
    }

    /// The selected text, ready to paste: as it is within one message,
    /// or, over several, each message on its own line with its time and
    /// who wrote it, as the phone copies them. `name` names a message's
    /// author.
    pub(crate) fn copied(
        &self,
        items: &[Item],
        name: impl Fn(&Bubble) -> SharedString,
    ) -> Option<String> {
        let parts: Vec<(&Bubble, &str)> = self
            .covered(items)
            .filter_map(|(bubble, text, range)| {
                let part = text.get(range)?;
                Some((bubble, part)).filter(|(_, part)| !part.is_empty())
            })
            .collect();
        transcript(&parts, name)
    }

    /// The messages with text between the selection's ends, top to
    /// bottom, each with the byte range of its text selected.
    fn covered<'a>(
        &self,
        items: &'a [Item],
    ) -> impl Iterator<Item = (&'a Bubble, &'a str, Range<usize>)> {
        let position = |point: &TextPoint| {
            items
                .iter()
                .position(|item| matches!(item, Item::Bubble(bubble) if bubble.id == point.message))
        };
        let ends = position(&self.anchor)
            .zip(position(&self.head))
            .map(|(anchor, head)| {
                if (anchor, self.anchor.offset) <= (head, self.head.offset) {
                    ((anchor, &self.anchor), (head, &self.head))
                } else {
                    ((head, &self.head), (anchor, &self.anchor))
                }
            });
        ends.into_iter()
            .flat_map(move |((first, from), (last, to))| {
                items[first..=last].iter().filter_map(move |item| {
                    let Item::Bubble(bubble) = item else {
                        return None;
                    };
                    let text = text_of(bubble)?;
                    let start = if bubble.id == from.message {
                        from.offset
                    } else {
                        0
                    };
                    let end = if bubble.id == to.message {
                        to.offset
                    } else {
                        text.len()
                    };
                    // The highlight and the copy both read this range,
                    // so it is snapped to whole characters here: an
                    // offset landing inside a multi-byte letter (an
                    // Arabic one is two bytes) would otherwise paint
                    // a highlight Ctrl+C could not slice out at all.
                    Some((bubble.as_ref(), text, snapped_range(text, start..end)))
                })
            })
    }
}

/// `range` of `text` widened to whole characters, clamped to the
/// text: an end inside a character takes that character in, so the
/// range always slices `text` exactly as it is highlighted, in
/// logical order whatever direction it was dragged in.
fn snapped_range(text: &str, range: Range<usize>) -> Range<usize> {
    let mut start = range.start.min(text.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = range.end.clamp(start, text.len());
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    start..end
}

/// `parts`, texts of messages, ready to paste: one bare, or several each
/// on its own line with its time and who wrote it, as the phone copies
/// them. `name` names a message's author.
pub(crate) fn transcript(
    parts: &[(&Bubble, &str)],
    name: impl Fn(&Bubble) -> SharedString,
) -> Option<String> {
    match parts {
        [] => None,
        [(_, part)] => Some((*part).to_owned()),
        parts => Some(
            parts
                .iter()
                .map(|(bubble, part)| format!("[{}] {}: {part}", bubble.time, name(bubble)))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

/// The text a bubble shows, the one selections run over.
pub(crate) fn text_of(bubble: &Bubble) -> Option<&str> {
    match &bubble.body {
        Body::Content {
            text: Some(text), ..
        } => Some(&text.text),
        _ => None,
    }
}

/// A stretch of text on screen that mouse drags select in: the text
/// between code blocks of one message.
#[derive(Clone)]
pub(crate) struct TextHit {
    message: SharedString,
    /// Where the stretch starts in the message's text.
    start: usize,
    layout: TextLayout,
    text: SharedString,
}

impl TextHit {
    /// The stretch of message `message`'s text starting at its byte
    /// `start`, laid out as `layout`.
    pub(crate) fn new(
        message: SharedString,
        start: usize,
        layout: TextLayout,
        text: SharedString,
    ) -> Self {
        Self {
            message,
            start,
            layout,
            text,
        }
    }

    fn point(&self, index: usize) -> TextPoint {
        TextPoint {
            message: self.message.clone(),
            offset: self.start + index.min(self.text.len()),
        }
    }

    /// The byte index of the stretch `position` falls on, or the
    /// nearest one when it falls past the text. The text layout
    /// measures from each row's own left edge as aligned, so a
    /// right-aligned row needs no shifting here.
    pub(crate) fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        self.layout.index_for_position(position)
    }

    /// The caret boundary nearest `position`: before the letter under
    /// it on the side it starts, after it on the side it ends. A drag
    /// runs between carets, not glyph starts, so ending a drag on the
    /// last letter of an Arabic word (its leftmost, at the word's
    /// logical end) takes the whole letter in instead of stopping
    /// before it.
    fn caret_for_position(&self, position: Point<Pixels>) -> usize {
        self.layout
            .closest_index_for_position(position)
            .unwrap_or_else(|nearest| nearest)
    }

    /// Where the pointer at `position` falls in the stretch, when it is
    /// level with it.
    fn point_level_with(&self, position: Point<Pixels>) -> Option<TextPoint> {
        let bounds = self.layout.bounds();
        (bounds.top() <= position.y && position.y < bounds.bottom())
            .then(|| self.point(self.caret_for_position(position)))
    }
}

/// Makes the texts in `hits`, drawn inside `container`, selectable by
/// dragging, within one message or on into others; the conversation keeps
/// the selection.
pub(crate) fn selectable(
    container: Div,
    hits: Vec<TextHit>,
    view: &WeakEntity<ConversationView>,
) -> Div {
    if hits.is_empty() {
        return container;
    }
    let hits = Rc::new(hits);
    let (down_hits, down_view) = (hits.clone(), view.clone());
    let view = view.clone();
    container
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            // Only a press on a character starts a selection.
            let Some((hit, index)) = down_hits
                .iter()
                .find_map(|hit| Some((hit, hit.index_for_position(event.position).ok()?)))
            else {
                return;
            };
            // A double click takes the word, a triple click the line, as
            // in every text editor. A plain press anchors the drag at
            // the caret nearest the pointer, the same boundary the
            // drag's end moves between.
            let range = match event.click_count {
                0 | 1 => {
                    let caret = hit.caret_for_position(event.position);
                    caret..caret
                }
                2 => word_at(&hit.text, index),
                _ => line_at(&hit.text, index),
            };
            let selection = Selection {
                anchor: hit.point(range.start),
                head: hit.point(range.end),
            };
            let _ = down_view.update(cx, |view, cx| view.select_text(Some(selection), cx));
        })
        .on_mouse_up(MouseButton::Left, {
            let view = view.clone();
            move |_, window, cx| {
                let _ = view.update(cx, |view, cx| view.focus_composer(window, cx));
            }
        })
        // The message under the pointer moves the selection's end: to the
        // character level with the pointer, or, over the rest of the
        // bubble (its quote, its time), to the start or end of its text.
        .on_mouse_move(move |event, _, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let (Some(first), Some(last)) = (hits.first(), hits.last()) else {
                return;
            };
            let head = hits
                .iter()
                .find_map(|hit| hit.point_level_with(event.position))
                .unwrap_or_else(|| {
                    if event.position.y < first.layout.bounds().top() {
                        first.point(0)
                    } else {
                        last.point(last.text.len())
                    }
                });
            let _ = view.update(cx, |view, cx| {
                let Some(mut selection) = view.text_selection().cloned() else {
                    return;
                };
                selection.head = head;
                view.select_text(Some(selection), cx);
            });
        })
}

/// What a character is, for picking the word around a double click.
#[derive(PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    /// Punctuation and symbols: a double click takes one at a time.
    Other,
}

impl CharClass {
    fn of(character: char) -> Self {
        if character.is_alphanumeric() || character == '_' {
            Self::Word
        } else if character.is_whitespace() {
            Self::Space
        } else {
            Self::Other
        }
    }
}

/// The word around the byte `index` of `text`: the run of letters and
/// digits, or of spaces, it falls in, or the one symbol it is on.
fn word_at(text: &str, index: usize) -> Range<usize> {
    // An index inside a multi-byte letter means that letter.
    let index = snapped_range(text, index..index).start;
    // Past the last character, the one before it is meant.
    let Some((start, character)) = text[index..]
        .chars()
        .next()
        .map(|character| (index, character))
        .or_else(|| text[..index].char_indices().next_back())
    else {
        return index..index;
    };
    let class = CharClass::of(character);
    let end = start + character.len_utf8();
    if class == CharClass::Other {
        return start..end;
    }
    let start = text[..start]
        .char_indices()
        .rev()
        .take_while(|(_, character)| CharClass::of(*character) == class)
        .last()
        .map_or(start, |(at, _)| at);
    let end = text[end..]
        .char_indices()
        .find(|(_, character)| CharClass::of(*character) != class)
        .map_or(text.len(), |(at, _)| end + at);
    start..end
}

/// The line around the byte `index` of `text`, without its line break.
fn line_at(text: &str, index: usize) -> Range<usize> {
    let index = snapped_range(text, index..index).start;
    let start = text[..index].rfind('\n').map_or(0, |at| at + 1);
    let end = text[index..].find('\n').map_or(text.len(), |at| index + at);
    start..end
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone as _};

    use super::*;
    use crate::testing::{chat_items, text_message};

    fn at(minute: u32) -> i64 {
        Local
            .with_ymd_and_hms(2026, 11, 20, 10, minute, 0)
            .single()
            .map_or(0, |time| time.timestamp())
    }

    /// "good morning" from Ana at 10:01, "how are you?" from me at 10:02
    /// and "fine" from Ana at 10:03.
    fn chat() -> Vec<Item> {
        chat_items(&[
            text_message("1", at(1), false, "good morning"),
            text_message("2", at(2), true, "how are you?"),
            text_message("3", at(3), false, "fine"),
        ])
    }

    fn select(from: (&str, usize), to: (&str, usize)) -> Selection {
        let point = |(message, offset): (&str, usize)| TextPoint {
            message: message.to_owned().into(),
            offset,
        };
        Selection {
            anchor: point(from),
            head: point(to),
        }
    }

    fn name(bubble: &Bubble) -> SharedString {
        if bubble.from_me { "You" } else { "Ana" }.into()
    }

    #[test]
    fn within_one_message_copies_just_the_text() {
        let selection = select(("1", 5), ("1", 12));
        assert_eq!(selection.copied(&chat(), name).as_deref(), Some("morning"));
    }

    #[test]
    fn over_messages_copies_each_with_its_time_and_author() {
        let selection = select(("1", 5), ("3", 2));
        assert_eq!(
            selection.copied(&chat(), name).as_deref(),
            Some("[10:01] Ana: morning\n[10:02] You: how are you?\n[10:03] Ana: fi"),
        );
    }

    #[test]
    fn dragging_upwards_selects_the_same_text() {
        let items = chat();
        let down = select(("1", 5), ("2", 3));
        let up = select(("2", 3), ("1", 5));
        assert_eq!(down.copied(&items, name), up.copied(&items, name));
        assert_eq!(up.spans(&items).get("1"), Some(&(5..12)));
        assert_eq!(up.spans(&items).get("2"), Some(&(0..3)));
        assert!(!up.touches("3", &items));
    }

    #[test]
    fn a_bare_press_selects_nothing() {
        let selection = select(("2", 4), ("2", 4));
        assert_eq!(selection.copied(&chat(), name), None);
        assert!(selection.spans(&chat()).is_empty());
    }

    fn word(text: &str, index: usize) -> &str {
        &text[word_at(text, index)]
    }

    #[test]
    fn a_double_click_takes_the_whole_word() {
        let text = "see you amanhã, ok?";
        assert_eq!(word(text, 0), "see");
        assert_eq!(word(text, 2), "see");
        assert_eq!(word(text, 10), "amanhã");
        assert_eq!(word(text, text.len()), "?");
    }

    #[test]
    fn a_double_click_takes_an_arabic_word() {
        let text = "مرحبا Hello كيف حالك";
        assert_eq!(word(text, 0), "مرحبا");
        let at = text.find("كيف").unwrap_or(0);
        assert_eq!(word(text, at), "كيف");
        // Inside a two-byte letter is still that letter's word.
        assert_eq!(word(text, at + 1), "كيف");
        let at = text.find("Hello").unwrap_or(0);
        assert_eq!(word(text, at), "Hello");
    }

    #[test]
    fn an_arabic_message_copies_its_logical_text() {
        let items = chat_items(&[text_message("1", at(1), false, "مرحبا، كيف حالك؟")]);
        let selection = select(("1", 0), ("1", "مرحبا، كيف حالك؟".len()));
        assert_eq!(
            selection.copied(&items, name).as_deref(),
            Some("مرحبا، كيف حالك؟")
        );
    }

    #[test]
    fn a_highlighted_arabic_word_copies_exactly_either_drag_way() {
        // "Hello, how are you" in Arabic; the middle word is the one
        // highlighted, dragged over right to left as it reads or
        // left to right against it. Either way Ctrl+C gets that word
        // alone, in logical order, and the highlight is its range.
        let text = "مرحبا كيف حالك";
        let items = chat_items(&[text_message("1", at(1), false, text)]);
        let start = text.find("كيف").unwrap_or(0);
        let end = start + "كيف".len();
        for selection in [
            select(("1", start), ("1", end)),
            select(("1", end), ("1", start)),
        ] {
            assert_eq!(selection.spans(&items).get("1"), Some(&(start..end)));
            assert_eq!(selection.copied(&items, name).as_deref(), Some("كيف"));
        }
    }

    #[test]
    fn arabic_offsets_inside_a_letter_still_copy_the_highlight() {
        // Offsets landing inside two-byte Arabic letters widen to
        // whole letters instead of failing to slice: the copy is
        // exactly the highlighted word, never nothing.
        let text = "مرحبا كيف حالك";
        let items = chat_items(&[text_message("1", at(1), false, text)]);
        let start = text.find("كيف").unwrap_or(0);
        let end = start + "كيف".len();
        let selection = select(("1", start + 1), ("1", end - 1));
        assert_eq!(selection.spans(&items).get("1"), Some(&(start..end)));
        assert_eq!(selection.copied(&items, name).as_deref(), Some("كيف"));
        // Part of a word copies just that part, logical order kept.
        let part = select(("1", start), ("1", start + "كي".len()));
        assert_eq!(part.copied(&items, name).as_deref(), Some("كي"));
    }

    #[test]
    fn a_double_click_on_a_symbol_takes_only_it() {
        let text = "wait... what";
        assert_eq!(word(text, 5), ".");
    }

    #[test]
    fn a_double_click_between_words_takes_the_spaces() {
        let text = "one   two";
        assert_eq!(word(text, 4), "   ");
    }

    #[test]
    fn a_triple_click_takes_the_line_without_its_break() {
        let text = "first line\nsecond line\nthird";
        assert_eq!(&text[line_at(text, 14)], "second line");
        assert_eq!(&text[line_at(text, 0)], "first line");
        assert_eq!(&text[line_at(text, text.len())], "third");
    }

    #[test]
    fn nothing_to_pick_in_empty_text() {
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(line_at("", 0), 0..0);
    }
}
