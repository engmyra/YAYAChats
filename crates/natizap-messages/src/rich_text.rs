//! Message text on screen: its markup styled, its code blocks set apart and
//! its links, email addresses and phone numbers clickable.

use std::collections::HashMap;
use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, ElementId, FontStyle, FontWeight, InteractiveText, Pixels,
    Point, SharedString, StrikethroughStyle, StyledText, TextRun, UnderlineStyle, WeakEntity,
    Window, div, px, rgb, rgba,
};
use natizap_protocol::{ChatId, LinkKind, Mark};
use natizap_ui::theme::{MONO_FONT, Theme, base_font};
use natizap_ui::{code_block, is_right_to_left};

use crate::items::Text;
use crate::selection::TextHit;
use crate::text_search::{Case, occurrences};
use crate::view::{ChatRequested, ConversationView, ProfileRequested, WhatsAppLinkRequested};

/// The link under the pointer, drawn lit up so it reads as clickable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HoveredLink {
    /// Which stretch of text holds it: `<bubble id>-text-<index>`.
    key: SharedString,
    /// The link, as a byte range of the stretch.
    range: Range<usize>,
    /// Where the pointer last rested on it. Leaving a stretch does not
    /// always report itself (a recycled list row, a fast move into the
    /// empty space beside a bubble), so a hover far from where the
    /// pointer now is is stale and must not block anything.
    position: Point<Pixels>,
}

impl HoveredLink {
    /// Whether the link is in the text stretch `key`.
    pub(crate) fn is_in(&self, key: &str) -> bool {
        self.key == key
    }

    /// Whether the link sits in `bubble_id`'s text. A hover left over
    /// from another message never blocks this one's double click.
    pub(crate) fn is_in_bubble(&self, bubble_id: &str) -> bool {
        self.key
            .strip_prefix(bubble_id)
            .is_some_and(|rest| rest.starts_with("-text-"))
    }

    /// Whether this is the same link as `other`, wherever the pointer
    /// rests on it now.
    pub(crate) fn same_link(&self, other: &Self) -> bool {
        self.key == other.key && self.range == other.range
    }

    /// Whether the pointer has moved away from where this hover was
    /// last reported, so the hover is stale. Moving along a link keeps
    /// reporting its position, so only a move the text never saw —
    /// into the row's empty space or another message — trips this.
    pub(crate) fn moved_from(&self, position: Point<Pixels>) -> bool {
        let dx = f32::from(position.x - self.position.x);
        let dy = f32::from(position.y - self.position.y);
        dx.hypot(dy) > 4.0
    }
}

/// What the texts on screen show lit: the selected text, the link the
/// pointer rests on, and what a search found.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextFocus {
    /// The selected byte range of each message's text, by message.
    pub(crate) selected: HashMap<SharedString, Range<usize>>,
    pub(crate) hovered_link: Option<HoveredLink>,
    pub(crate) found: Option<Found>,
    /// Messages are being chosen: a click marks one, so neither text
    /// selection nor the buttons shown under the pointer apply.
    pub(crate) choosing: bool,
}

/// A search in the open conversation, lit in every message holding it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) query: SharedString,
    pub(crate) case: Case,
    /// The message the search is on, lit stronger than the rest.
    pub(crate) current: Option<SharedString>,
}

/// `text` as paragraphs and code blocks, top to bottom, and the stretches
/// that can be selected. `id` must be unique among the bubbles on screen;
/// `selection` is shown where it falls.
pub(crate) fn rich_text(
    id: &str,
    text: &Text,
    view: &WeakEntity<ConversationView>,
    focus: &TextFocus,
    theme: Theme,
) -> (AnyElement, Vec<TextHit>) {
    let shown = Shown { id, view, focus };
    let mut blocks = text
        .marks
        .iter()
        .filter(|(_, mark)| *mark == Mark::CodeBlock)
        .map(|(range, _)| range.clone())
        .collect::<Vec<_>>();
    blocks.sort_by_key(|range| range.start);
    // Plain text stays a bare text element: wrapped in a column, the
    // bubble's wrapping row squeezes it to one letter per line.
    if blocks.is_empty() {
        return match shown.prose(0, text, 0..text.text.len(), theme) {
            Some((element, hit)) => (element, vec![hit]),
            None => (div().into_any_element(), Vec::new()),
        };
    }
    let mut hits = Vec::new();
    let mut column = div().w_full().flex().flex_col().gap_1p5();
    let mut prose_start = 0;
    for (index, block) in blocks.iter().enumerate() {
        if let Some((element, hit)) = shown.prose(index, text, prose_start..block.start, theme) {
            column = column.child(element);
            hits.push(hit);
        }
        column = column.child(code_block(text.text[block.clone()].to_owned(), theme));
        prose_start = block.end;
    }
    if let Some((element, hit)) =
        shown.prose(blocks.len(), text, prose_start..text.text.len(), theme)
    {
        column = column.child(element);
        hits.push(hit);
    }
    (column.into_any_element(), hits)
}

/// What every stretch of one message's text is drawn with.
struct Shown<'a> {
    id: &'a str,
    view: &'a WeakEntity<ConversationView>,
    focus: &'a TextFocus,
}

impl Shown<'_> {
    /// The text in `range` between code blocks, styled, or nothing when it
    /// is only line breaks.
    fn prose(
        &self,
        index: usize,
        text: &Text,
        range: Range<usize>,
        theme: Theme,
    ) -> Option<(AnyElement, TextHit)> {
        let slice = &text.text[range.clone()];
        let start = range.start + (slice.len() - slice.trim_start_matches('\n').len());
        let end = range.end - (slice.len() - slice.trim_end_matches('\n').len());
        if start >= end {
            return None;
        }
        let shown: SharedString = text.text[start..end].to_owned().into();
        let marks: Vec<(Range<usize>, Mark)> = text
            .marks
            .iter()
            .filter(|(mark_range, _)| mark_range.start < end && mark_range.end > start)
            .map(|(mark_range, mark)| {
                let clipped = mark_range.start.max(start) - start..mark_range.end.min(end) - start;
                (clipped, *mark)
            })
            .collect();
        let key: SharedString = format!("{}-text-{index}", self.id).into();
        let selected = self.focus.selected.get(self.id).map(|selected| {
            selected.start.clamp(start, end) - start..selected.end.clamp(start, end) - start
        });
        let hovered = self
            .focus
            .hovered_link
            .as_ref()
            .filter(|hovered| hovered.key == key)
            .map(|hovered| hovered.range.clone());
        let (found, current) = self.focus.found.as_ref().map_or_else(
            || (Vec::new(), false),
            |found| {
                (
                    occurrences(&shown, &found.query, found.case),
                    found.current.as_deref() == Some(self.id),
                )
            },
        );
        let lit = Lit {
            selected,
            hovered,
            found: &found,
            current,
        };
        let runs = runs(shown.len(), &marks, &lit, theme);
        let (ranges, targets) = targets(text, &shown, &marks, start..end);
        let view = self.view.clone();
        let rtl = is_right_to_left(&shown);
        let styled = StyledText::new(shown.clone()).with_runs(runs);
        let hit = TextHit::new(
            self.id.to_owned().into(),
            start,
            styled.layout().clone(),
            shown,
        );
        let (hover_view, hover_key, hover_ranges) = (view.clone(), key.clone(), ranges.clone());
        let element = InteractiveText::new(ElementId::Name(key), styled)
            .on_click(
                ranges,
                move |clicked, _: &mut Window, cx: &mut App| match targets.get(clicked) {
                    Some(Target::Link(kind, target)) => open(*kind, target, &view, cx),
                    Some(Target::Profile(request)) => {
                        let request = request.clone();
                        let _ = view.update(cx, |_, cx| cx.emit(request));
                    }
                    None => {}
                },
            )
            .on_hover(move |index, event, _, cx| {
                let link = hovered_link(&hover_key, &hover_ranges, index, event.position);
                let key = hover_key.clone();
                let _ = hover_view.update(cx, |view, cx| view.hover_link(&key, link, cx));
            });
        // Text written right to left reads from the bubble's right edge, as
        // on the phone.
        let element = if rtl {
            div().text_right().child(element).into_any_element()
        } else {
            element.into_any_element()
        };
        Some((element, hit))
    }
}

/// The link `index` falls on in stretch `key`, or nothing, with the
/// pointer resting at `position`.
fn hovered_link(
    key: &SharedString,
    ranges: &[Range<usize>],
    index: Option<usize>,
    position: Point<Pixels>,
) -> Option<HoveredLink> {
    index.and_then(|index| {
        ranges
            .iter()
            .find(|range| range.contains(&index))
            .map(|range| HoveredLink {
                key: key.clone(),
                range: range.clone(),
                position,
            })
    })
}

/// What can be clicked in `shown`, the stretch `within` of `text` with its
/// `marks`: its links and mentions, where each stands in `shown`.
fn targets(
    text: &Text,
    shown: &str,
    marks: &[(Range<usize>, Mark)],
    within: Range<usize>,
) -> (Vec<Range<usize>>, Vec<Target>) {
    let (start, end) = (within.start, within.end);
    let mut targets: Vec<(Range<usize>, Target)> = marks
        .iter()
        .filter_map(|(range, mark)| match mark {
            Mark::Link(kind) => Some((
                range.clone(),
                Target::Link(*kind, kind.target(&shown[range.clone()])),
            )),
            _ => None,
        })
        .collect();
    targets.extend(
        text.mentions
            .iter()
            .filter(|(range, _)| start <= range.start && range.end <= end)
            .map(|(range, mentioned)| {
                let local = range.start - start..range.end - start;
                let request = ProfileRequested {
                    chat: mentioned.profile.clone(),
                    seen_as: mentioned.profile.clone(),
                    title: shown[local.start + 1..local.end]
                        .trim_start_matches('~')
                        .trim()
                        .to_owned()
                        .into(),
                    verified: false,
                    notes: false,
                };
                (local, Target::Profile(request))
            }),
    );
    targets.into_iter().unzip()
}

/// What clicking a stretch of text does.
enum Target {
    /// Opens a link, written as its address.
    Link(LinkKind, String),
    /// Shows the profile of someone mentioned.
    Profile(ProfileRequested),
}

/// Opens a clicked link: a WhatsApp link here in the app
/// (fix456), as a pasted one opens, anything else in the
/// browser. A broken WhatsApp link says so in the app too,
/// through the same notice a pasted one gets.
pub(crate) fn open_link(target: &str, view: &WeakEntity<ConversationView>, cx: &mut App) {
    if let Some(link) = natizap_protocol::whatsapp_link(target) {
        let _ = view.update(cx, |_, cx| cx.emit(WhatsAppLinkRequested(link)));
    } else if natizap_protocol::safe_sender_url(target) {
        cx.open_url(target);
    }
}

fn open(kind: LinkKind, target: &str, view: &WeakEntity<ConversationView>, cx: &mut App) {
    match kind {
        LinkKind::Web => open_link(target, view, cx),
        LinkKind::Email => { if natizap_protocol::safe_sender_url(target) { cx.open_url(target); } }
        LinkKind::TaxId => cx.write_to_clipboard(ClipboardItem::new_string(target.to_owned())),
        LinkKind::Phone => {
            let phone = ChatId::new(&format!("{target}@s.whatsapp.net"));
            let _ = view.update(cx, |_, cx| cx.emit(ChatRequested { phone }));
        }
    }
}

/// What lights a stretch of text up, besides its marks.
#[derive(Debug, Default)]
struct Lit<'a> {
    /// The text selected in it.
    selected: Option<Range<usize>>,
    /// The link the pointer rests on.
    hovered: Option<Range<usize>>,
    /// What a search found in it.
    found: &'a [Range<usize>],
    /// Whether the search is on this message.
    current: bool,
}

/// One text run per stretch of `len` bytes that `marks` style alike, with
/// the selected text behind a highlight, the hovered link lit up and what
/// a search found marked.
fn runs(len: usize, marks: &[(Range<usize>, Mark)], lit: &Lit<'_>, theme: Theme) -> Vec<TextRun> {
    let selected = lit.selected.clone().filter(|range| !range.is_empty());
    let hovered = lit.hovered.clone().filter(|range| !range.is_empty());
    let mut edges: Vec<usize> = marks
        .iter()
        .flat_map(|(range, _)| [range.start, range.end])
        .chain(selected.iter().flat_map(|range| [range.start, range.end]))
        .chain(hovered.iter().flat_map(|range| [range.start, range.end]))
        .chain(lit.found.iter().flat_map(|range| [range.start, range.end]))
        .chain([0, len])
        .filter(|&edge| edge <= len)
        .collect();
    edges.sort_unstable();
    edges.dedup();
    edges
        .windows(2)
        .map(|edge| {
            let covering = marks
                .iter()
                .filter(|(range, _)| range.start <= edge[0] && range.end >= edge[1])
                .map(|(_, mark)| *mark);
            let mut run = run(edge[1] - edge[0], covering, theme);
            let covers = |range: &Range<usize>| range.start <= edge[0] && range.end >= edge[1];
            if lit.found.iter().any(covers) {
                // The message the search is on stands out from the others
                // holding the same words.
                let alpha = if lit.current { 0xb0 } else { 0x48 };
                run.background_color = Some(rgba((theme.accent << 8) | alpha).into());
                if lit.current {
                    run.color = rgb(theme.accent_ink).into();
                }
            }
            if hovered
                .as_ref()
                .is_some_and(|range| range.start <= edge[0] && range.end >= edge[1])
            {
                run.color = rgb(theme.accent).into();
                run.background_color = Some(rgba((theme.accent << 8) | 0x24).into());
            }
            if selected
                .as_ref()
                .is_some_and(|range| range.start <= edge[0] && range.end >= edge[1])
            {
                run.background_color = Some(theme.selection.into());
            }
            run
        })
        .collect()
}

fn run(len: usize, marks: impl Iterator<Item = Mark>, theme: Theme) -> TextRun {
    let mut font = base_font();
    let mut run = TextRun {
        len,
        font: font.clone(),
        color: rgb(theme.text).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    for mark in marks {
        match mark {
            Mark::Bold => font.weight = FontWeight::BOLD,
            Mark::Italic => font.style = FontStyle::Italic,
            Mark::Strikethrough => {
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                });
            }
            Mark::Code | Mark::CodeBlock => {
                font.family = MONO_FONT.into();
                run.background_color = Some(rgb(theme.deep).into());
            }
            Mark::Quote => run.color = rgb(theme.muted).into(),
            Mark::Mention => {
                run.color = rgb(theme.link).into();
                font.weight = FontWeight::SEMIBOLD;
            }
            Mark::Link(_) => {
                run.color = rgb(theme.link).into();
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: None,
                    wavy: false,
                });
            }
        }
    }
    run.font = font;
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_text_where_its_styles_change() {
        let theme = natizap_ui::theme::GRAPHITE;
        let marks = [(0..4, Mark::Bold), (2..8, Mark::Link(LinkKind::Web))];
        let runs: Vec<(usize, bool, bool)> = runs(10, &marks, &Lit::default(), theme)
            .iter()
            .map(|run| {
                (
                    run.len,
                    run.font.weight == FontWeight::BOLD,
                    run.underline.is_some(),
                )
            })
            .collect();
        assert_eq!(
            runs,
            [
                (2, true, false),
                (2, true, true),
                (4, false, true),
                (2, false, false)
            ]
        );
    }

    #[test]
    fn lights_up_only_the_hovered_link() {
        let theme = natizap_ui::theme::GRAPHITE;
        let marks = [
            (0..4, Mark::Link(LinkKind::Web)),
            (6..10, Mark::Link(LinkKind::Web)),
        ];
        let hovering = Lit {
            hovered: Some(6..10),
            ..Lit::default()
        };
        let lit: Vec<(usize, bool)> = runs(10, &marks, &hovering, theme)
            .iter()
            .map(|run| (run.len, run.background_color.is_some()))
            .collect();
        assert_eq!(lit, [(4, false), (2, false), (4, true)]);
    }

    #[test]
    fn links_in_mixed_direction_text_keep_their_logical_ranges() {
        use std::sync::Arc;

        use crate::items::Text as MessageText;
        // "Call 0971234567 or visit https://example.com" in Arabic.
        let text = "اتصل على 0971234567 أو زر https://example.com";
        let url_at = text.find("https://example.com").unwrap_or(0);
        let phone_at = text.find("0971234567").unwrap_or(0);
        let message = MessageText {
            text: text.to_owned().into(),
            marks: Arc::from([
                (
                    phone_at..phone_at + "0971234567".len(),
                    Mark::Link(LinkKind::Phone),
                ),
                (
                    url_at..url_at + "https://example.com".len(),
                    Mark::Link(LinkKind::Web),
                ),
            ]),
            mentions: Arc::from([]),
        };
        let (ranges, targets) = targets(&message, text, &message.marks, 0..text.len());
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "0971234567");
        assert_eq!(&text[ranges[1].clone()], "https://example.com");
        assert_eq!(targets.len(), 2);
        assert!(matches!(
            targets[0],
            Target::Link(LinkKind::Phone, ref target) if target.as_str() == "0971234567"
        ));
        assert!(matches!(
            targets[1],
            Target::Link(LinkKind::Web, ref target) if target.as_str() == "https://example.com"
        ));
    }

    #[test]
    fn a_hover_belongs_only_to_its_own_bubble() {
        let hovered = HoveredLink {
            key: "12-text-0".into(),
            range: 0..4,
            position: Point::new(px(10.0), px(10.0)),
        };
        assert!(hovered.is_in_bubble("12"));
        // A bubble whose id is a prefix of this one's does not own it.
        assert!(!hovered.is_in_bubble("1"));
        assert!(!hovered.is_in_bubble("13"));
    }

    #[test]
    fn a_hover_the_pointer_left_behind_is_stale() {
        let hovered = HoveredLink {
            key: "12-text-0".into(),
            range: 0..4,
            position: Point::new(px(10.0), px(10.0)),
        };
        assert!(!hovered.moved_from(Point::new(px(12.0), px(11.0))));
        assert!(hovered.moved_from(Point::new(px(80.0), px(10.0))));
        assert!(hovered.moved_from(Point::new(px(10.0), px(60.0))));
    }

    #[test]
    fn marks_what_a_search_found() {
        let theme = natizap_ui::theme::GRAPHITE;
        let found = [Range { start: 2, end: 5 }];
        let searching = Lit {
            found: &found,
            ..Lit::default()
        };
        let marked: Vec<(usize, bool)> = runs(8, &[], &searching, theme)
            .iter()
            .map(|run| (run.len, run.background_color.is_some()))
            .collect();
        assert_eq!(marked, [(2, false), (3, true), (3, false)]);
    }
}
