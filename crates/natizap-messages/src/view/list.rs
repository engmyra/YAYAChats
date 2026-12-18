//! The open chat's messages: a list drawn lazily, row by row, with the
//! messages that just arrived rising into place.

use natizap_ui::theme::{ActiveTheme as _, Theme};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnimationElement, AnyElement, App, Context, Div, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, SharedString, WeakEntity, Window, div, linear_color_stop,
    linear_gradient, list, px, rgb,
};
use natizap_protocol::ChatId;
use natizap_ui::motion::rise_in;
use natizap_ui::{Icon, Tr as _, scrollbar};

use super::backdrop::dot_grid;
use super::earlier::above_first;
use super::marking::Marking;
use super::summing::sum_up_button;
use super::thread::{replies_label, reply_counts};
use super::unread::{UnreadBand, unread_band};
use super::{ARRIVAL_RISE, CENTERED_WIDTH, ConversationView};
use crate::bubble::{Attachments, LIT_FOR, render_item};
use crate::items::Item;
use crate::log::Backdrop;
use crate::poll_view::Faces;
use crate::rich_text::TextFocus;

impl ConversationView {
    /// The pictures of everyone who voted on the polls on screen, for the
    /// faces under their options.
    fn voter_faces(&mut self, cx: &mut Context<Self>) -> Faces {
        let voters: HashSet<ChatId> = self
            .log
            .read(cx)
            .items(self.pane)
            .iter()
            .filter_map(|item| match item {
                Item::Bubble(bubble) => bubble.poll.as_ref(),
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
            })
            .flat_map(|poll| poll.chosen_by.iter().flatten())
            .filter_map(|voter| voter.id.clone())
            .collect();
        voters
            .into_iter()
            .filter_map(|id| {
                let picture = self
                    .pictures
                    .update(cx, |pictures, cx| pictures.picture(&id, cx))?;
                Some((id, picture))
            })
            .collect()
    }

    /// The messages of the open chat `chat`, which rise in as a whole when
    /// the chat opens.
    /// What the bubbles draw beyond the messages themselves.
    fn attachments(&mut self, theme: Theme, cx: &mut Context<Self>) -> Attachments {
        let faces = self.voter_faces(cx);
        let log = self.log.read(cx);
        Attachments {
            voice: self.voices.ui(),
            downloads: log.downloads(),
            gone: log.gone(),
            faces,
            theme,
            transcripts: Arc::clone(log.transcripts()),
            reminded: Arc::clone(log.reminded()),
            translations: Arc::clone(log.translations()),
            maps: Arc::clone(log.maps_dir()),
        }
    }

    /// The messages among `items` rising in at `now`.
    fn arriving(&self, items: &[Item], now: Instant) -> HashSet<SharedString> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Bubble(bubble) if self.arrivals.is_arriving(&bubble.id, now) => {
                    Some(bubble.id.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// What the messages' texts show lit.
    fn text_focus(&self, items: &[Item], cx: &Context<Self>) -> TextFocus {
        TextFocus {
            selected: self
                .selection
                .as_ref()
                .map_or_else(HashMap::new, |selection| selection.spans(items)),
            hovered_link: self.hovered_link.clone(),
            found: self.found(cx),
            choosing: self.marking.is_some(),
        }
    }

    fn close_tray(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.tray.is_open() {
            self.tray.close();
            cx.notify();
        }
    }

    pub(super) fn message_list(
        &mut self,
        chat: &ChatId,
        top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnimationElement<Div> {
        let theme = *cx.theme();
        let shown = self.attachments(theme, cx);
        let log = self.log.read(cx);
        let items = self.contact_filtered(log.shared_items(self.pane));
        let pictures = self.pictures.clone();
        // A community's announcements read as a column down the middle, as
        // on the phone.
        let centered = log
            .group(self.pane)
            .is_some_and(|group| group.community_announcements);
        let view = cx.weak_entity();
        let (reacting, marking) = (self.reacting.clone(), self.marking.clone());
        let unread = self.unread.clone();
        let earlier = log.earlier(self.pane);
        let ask_diag = log.ask_diag(self.pane);
        let loading = items.is_empty() && !log.loaded(self.pane);
        // Downloads move on between draws; their bars follow.
        if !shown.downloads.is_empty() {
            window.request_animation_frame();
        }
        let now = Instant::now();
        // The message just gone to, while it is still lit up.
        let flash = self
            .flash
            .clone()
            .filter(|(_, at)| now.duration_since(*at) < LIT_FOR);
        let arrivals = self.arriving(&items, now);
        let replies = reply_counts(&items);
        let focus = self.text_focus(&items, cx);

        let scrollbar = scrollbar("messages-scrollbar", &self.messages, window, cx);
        let dotted = self.log.read(cx).backdrop() == Backdrop::Dots;
        let messages: Div = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            // A left press anywhere drops the selected text; one on a
            // message's text then starts a new selection. A right press
            // keeps it for the message's menu to copy.
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if event.button == MouseButton::Left && this.selection.take().is_some() {
                    cx.notify();
                }
            }))
            // A link hover the text never reported leaving (the empty
            // space beside a bubble, a recycled row) is dropped once
            // the pointer moves away from where it rested, so it
            // cannot block double-click reply elsewhere.
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.clear_stale_link(event.position, cx);
            }))
            .when(dotted, |pane| pane.child(dot_grid(theme)))
            .children(loading.then(|| {
                // Centered in the pane, so the wait reads as loading
                // at once instead of a blank area under the header.
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Loading messages\u{2026}"))
            }))
            .children(
                ask_diag
                    .clone()
                    .filter(|_| items.is_empty())
                    .map(|diag| div().pt_4().text_xs().child(diag)),
            )
            // Clicking the conversation closes the emoji and stickers tray;
            // the quick reactions close themselves.
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_tray))
            .child(
                list(self.messages.clone(), move |index, _, cx| {
                    let Some(item) = items.get(index) else {
                        return div().into_any_element();
                    };
                    // Only a burst's first message shows its sender.
                    let picture = match item {
                        Item::Bubble(bubble) => bubble.author.as_ref().and_then(|author| {
                            pictures.update(cx, |pictures, cx| pictures.picture(&author.id, cx))
                        }),
                        Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
                    };
                    let lit = matches!(item, Item::Bubble(bubble)
                        if flash.as_ref().is_some_and(|(id, _)| *id == bubble.id));
                    let shown = render_item(
                        item,
                        &view,
                        reacting.as_ref(),
                        &shown,
                        &focus,
                        picture,
                        lit,
                        cx,
                    );
                    let shown = decorate(
                        shown,
                        item,
                        &unread,
                        marking.as_ref(),
                        &replies,
                        &view,
                        theme,
                        cx,
                    );
                    let shown = above_first(
                        shown,
                        earlier.filter(|_| index == 0),
                        ask_diag.clone().filter(|_| index == 0),
                        &view,
                        cx,
                    );
                    match item {
                        Item::Bubble(bubble) if arrivals.contains(&bubble.id) => rise_in(
                            SharedString::from(format!("arrive-{}", bubble.id)),
                            div().w_full().child(shown),
                            ARRIVAL_RISE,
                        )
                        .into_any_element(),
                        _ => shown,
                    }
                })
                .h_full()
                .w_full()
                .pt(top)
                .pb_3()
                .when(centered, |list| list.max_w(px(CENTERED_WIDTH)).px_4())
                .when(!centered, |list| list.px(px(56.0))),
            )
            .child(edge_fade(Edge::Top, top, theme))
            // Only messages left below dissolve into the composer: the
            // latest, at rest above it, stays clear.
            .when(self.away_from_end, |pane| {
                pane.child(edge_fade(Edge::Bottom, px(0.0), theme))
            })
            .child(scrollbar)
            .children(self.day_heading(top, cx))
            .children(self.latest_button(cx));
        rise_in(
            SharedString::from(format!("chat-{}", chat.as_str())),
            messages,
            CHAT_RISE,
        )
    }
}

/// How tall the band is where messages dissolve into the pane, under
/// the header and over the composer.
const FADE: f32 = 28.0;

/// How much of the glass at the top lets what scrolls under it show.
const SEEN_UNDER: f32 = 20.0;

/// An edge of the message list.
#[derive(Clone, Copy)]
enum Edge {
    Top,
    Bottom,
}

/// The band at `edge` where messages dissolve into the pane, so the glass
/// over or beside it sits on a calm surface: GPUI cannot blur what
/// scrolls under. At the top it reaches `under` past the glass there,
/// solid but for the glass's lowest edge, where what passes under shows
/// through: text under text would only blur both.
fn edge_fade(edge: Edge, under: Pixels, theme: Theme) -> Div {
    let solid = Hsla::from(rgb(theme.pane));
    let clear = solid.opacity(0.0);
    let height = under + px(FADE);
    let band = div().absolute().left_0().right_0().h(height);
    match edge {
        Edge::Top => band.top_0().bg(linear_gradient(
            180.0,
            linear_color_stop(solid, (under - px(SEEN_UNDER)).max(px(0.0)) / height),
            linear_color_stop(clear, 1.0),
        )),
        Edge::Bottom => band.bottom_0().bg(linear_gradient(
            0.0,
            linear_color_stop(solid, 0.0),
            linear_color_stop(clear, 1.0),
        )),
    }
}

/// How far a newly opened chat's messages rise into place, in pixels.
const CHAT_RISE: f32 = 10.0;

/// `shown`, the list's row for `item`, with the unread band above it when
/// the unread messages start there, and a check before it while choosing.
fn decorate(
    shown: AnyElement,
    item: &Item,
    unread: &UnreadBand,
    marking: Option<&Marking>,
    replies: &HashMap<SharedString, usize>,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let Item::Bubble(bubble) = item else {
        return shown;
    };
    let shown = match unread.before(&bubble.id) {
        Some(count) => div()
            .w_full()
            .flex()
            .flex_col()
            .child(unread_band(
                count,
                ConversationView::offers_summary(count, bubble.participant.is_some())
                    .then(|| sum_up_button(view, cx)),
                theme,
                cx,
            ))
            .child(shown)
            .into_any_element(),
        None => shown,
    };
    let shown = match marking {
        Some(marking) => {
            ConversationView::markable(shown, &bubble.id, marking.holds(&bubble.id), view, theme)
        }
        None => shown,
    };
    // A message with replies carries their count under it, as in
    // Telegram; the chip opens the replies thread.
    match replies.get(&bubble.id) {
        Some(&count) if marking.is_none() => div()
            .w_full()
            .flex()
            .flex_col()
            .child(shown)
            .child(replies_chip(bubble, count, view, theme, cx))
            .into_any_element(),
        _ => shown,
    }
}

/// The "{count} replies" chip under a message that has replies.
fn replies_chip(
    bubble: &crate::items::Bubble,
    count: usize,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let (threading, id) = (view.clone(), bubble.id.clone());
    div()
        .id(SharedString::from(format!("replies-{id}")))
        .flex()
        .when(bubble.from_me, Styled::justify_end)
        .px_1()
        .pt_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_full()
                .bg(rgb(theme.raised))
                .text_size(px(12.0))
                .text_color(rgb(theme.accent))
                .cursor_pointer()
                .hover(|chip| chip.bg(rgb(theme.line)))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = threading.update(cx, |view, cx| {
                        view.open_thread(id.clone(), cx);
                    });
                })
                .child(
                    gpui::svg()
                        .path(Icon::Reply.path())
                        .size(px(12.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(replies_label(count, cx)),
        )
        .into_any_element()
}
