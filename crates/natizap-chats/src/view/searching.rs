//! The list while a search is typed: the chats it matches and the chats
//! holding what it looks for, then the messages of every chat holding it,
//! which the app hands over.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Context, Div, EventEmitter, Focusable as _, FontWeight, SharedString,
    Stateful, Window, div, px, rgb, svg,
};
use natizap_protocol::{ChatId, whatsapp_link};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Icon, Tr as _, fill, scrollbar};

use super::{ChatListView, ListRow, row_height};
use crate::list::ChatRow;
use crate::switcher::{WhatsAppLinkChosen, link_title};

/// The chats a search shows at most this many rows of, so the messages
/// below keep room; the rest are a click away.
const MOST_CHAT_ROWS: usize = 4;
/// Once every chat holding a hit is asked for, this many of its rows show
/// at once and the rest scroll, so the messages below keep room.
const MOST_MERGED_ROWS: usize = 12;

/// The user typed in the chat list's search field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryChanged(pub String);

/// One chat holding what is typed, as the messages' search found it: the
/// chat, its first hit and the line around the match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHit {
    /// The chat the hit is in.
    pub chat: ChatId,
    /// The message to open the chat at, when there is one to go to.
    pub id: Option<SharedString>,
    /// When that message was sent, to show the chat back far enough.
    pub sent_at: i64,
    /// The line around the match.
    pub line: SharedString,
    /// Where the match is in `line`.
    pub found: Vec<Range<usize>>,
    /// Who wrote it, in groups, or "You".
    pub by: Option<SharedString>,
    /// The seed the writer's colour is picked by, when the
    /// writer is a group sender (fix437).
    pub by_seed: Option<SharedString>,
    /// The writer is this account: "You" in the accent colour.
    pub by_me: bool,
}

/// The chats holding what is typed changed: the list merges them into its
/// Chats section. Carries the query they were found for, so a list already
/// showing another one merges nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitChatsChanged {
    /// The query the hits answer.
    pub query: String,
    /// The chats holding it, in the order their first hit comes.
    pub chats: Vec<ChatHit>,
}

/// The user picked a chat the search found messages in: open it, at the
/// message found when there is one to go to.
#[derive(Debug, Clone)]
pub struct SearchChatOpened {
    /// The chat picked.
    pub row: ChatRow,
    /// The message to open it at, when there is one to go to.
    pub id: Option<SharedString>,
    /// When that message was sent, to show the chat back far enough.
    pub sent_at: i64,
}

impl EventEmitter<SearchChatOpened> for ChatListView {}
impl EventEmitter<WhatsAppLinkChosen> for ChatListView {}

impl ChatListView {
    /// Shows `results`, the messages holding what is typed, under the
    /// chats it matches while a search is typed.
    pub fn set_message_results(&mut self, results: AnyView, cx: &mut Context<Self>) {
        self.message_results = Some(results);
        cx.notify();
    }

    /// Hands over the chats the messages' search found what is typed in,
    /// with the query they were found for: the Chats section merges them
    /// above the messages, so the list never reads the messages itself.
    pub fn set_hit_chats(&mut self, query: String, chats: Vec<ChatHit>, cx: &mut Context<Self>) {
        self.hit_query = query;
        self.hit_chats = chats;
        cx.notify();
    }

    /// Clears the search, when its field holds the keyboard and
    /// something is typed; says whether it did, for Escape, which
    /// clears a search before it closes a chat tab.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.search.focus_handle(cx).is_focused(window)
            || self.search.read(cx).text().is_empty()
        {
            return false;
        }
        self.search
            .update(cx, |search, cx| search.clear(window, cx));
        true
    }

    /// Tells the app what is typed, when it changed.
    pub(super) fn query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_owned();
        if query != self.query {
            self.query.clone_from(&query);
            // What the last query found says nothing of this one, and the
            // chats it found are asked for again once it is searched.
            self.hit_chats.clear();
            self.all_hit_chats = false;
            cx.emit(QueryChanged(query));
        }
    }

    /// The chats the search shows, then the messages, while searching
    /// with message results at hand.
    pub(super) fn searching(
        &self,
        rows: Vec<ChatRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = *cx.theme();
        let results = self
            .message_results
            .clone()
            .filter(|_| !self.query.is_empty())?;
        let merged = self.merged_rows(&rows, cx);
        let total = merged.len();
        // The chats matching by name come first, then the ones holding a
        // hit; a few show until the rest are asked for, and a longer list
        // scrolls in its own room.
        let cap = if self.all_hit_chats {
            total
        } else {
            MOST_CHAT_ROWS
        };
        let shown = total.min(cap);
        let visible = shown.min(MOST_MERGED_ROWS);
        let more = total - shown;
        let rows_height = row_height() * f32::from(u8::try_from(visible).unwrap_or(u8::MAX));
        let chats = (!merged.is_empty()).then(|| {
            div()
                .flex_none()
                .flex()
                .flex_col()
                .child(heading(cx.tr("Chats"), theme))
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .h(px(rows_height + if more > 0 { row_height() } else { 0.0 }))
                                .child(Self::chats(
                                    merged.into_iter().take(shown).collect(),
                                    &self.search_scroll,
                                    cx,
                                ))
                                .children((more > 0).then(|| more_row(more, theme, cx))),
                        )
                        .child(scrollbar(
                            "search-chats-scrollbar",
                            &self.search_scroll,
                            window,
                            cx,
                        )),
                )
        });
        // A pasted WhatsApp link stands over the results, so it
        // opens from the list's own search as from the switcher
        // (fix441).
        let link = whatsapp_link(&self.query).map(|link| {
            let title = link_title(&link, cx);
            div()
                .id("search-whatsapp-link")
                .flex_none()
                .h(px(row_height()))
                .mx_2()
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_xl()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.raised)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(WhatsAppLinkChosen(link.clone()));
                }))
                .child(
                    svg()
                        .path(Icon::Link.path())
                        .size(px(20.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.text))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("WhatsApp link")),
                )
        });
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(link)
                .children(chats)
                .child(div().flex_1().min_h_0().child(results))
                .into_any_element(),
        )
    }

    /// The Chats section's rows while searching: the chats matching by
    /// name first, as they come, then the chats holding a hit, each chat
    /// once, matched by every address it goes by.
    fn merged_rows(&self, rows: &[ChatRow], cx: &App) -> Vec<ListRow> {
        // A row the notes found, or whose notes also answer, says
        // so on its line (fix458): the lookup is per shown row
        // only, against the small notes book, never the messages.
        let list = self.list.read(cx);
        let mut merged: Vec<ListRow> = rows
            .iter()
            .cloned()
            .map(|row| {
                let note = list.crm_search_hit(&row.addresses, &self.query);
                ListRow {
                    row,
                    hit: None,
                    note,
                }
            })
            .collect();
        if self.hit_query != self.query {
            return merged;
        }
        // Every address already shown, once (fix409): a scan of
        // the merged rows per hit rebuilt quadratically on each
        // incoming message while searching.
        let mut shown: HashSet<ChatId> = merged
            .iter()
            .flat_map(|shown| shown.row.addresses.iter().chain([&shown.row.id]).cloned())
            .collect();
        for (row, hit) in self.hit_rows(cx) {
            if !shown.insert(hit.chat.clone()) {
                continue;
            }
            merged.push(ListRow {
                row,
                hit: Some(hit),
                note: None,
            });
        }
        merged
    }

    /// The chats holding a hit, as the list shows them, in the order
    /// their first hit comes: the ones of the folder showing that the chip
    /// and the label keep. Locked chats hold no hits, so none shows here.
    fn hit_rows(&self, cx: &App) -> Vec<(ChatRow, ChatHit)> {
        let list = self.list.read(cx);
        if self.hit_chats.is_empty() {
            return Vec::new();
        }
        let label = self
            .active_label
            .as_deref()
            .filter(|name| list.labels().get(name).is_some());
        let wanted: HashSet<&ChatId> = self.hit_chats.iter().map(|hit| &hit.chat).collect();
        let mut places: HashMap<ChatId, ChatRow> = HashMap::new();
        for row in self.folder.rows(list).iter() {
            // Only the chats holding a hit are kept, so a long list is
            // walked once with a lookup per row and nothing cloned of the
            // rest.
            if !wanted.contains(&row.id)
                && !row.addresses.iter().any(|address| wanted.contains(address))
            {
                continue;
            }
            if !self.filter.keeps(row) {
                continue;
            }
            if let Some(name) = label
                && !list.labels().carries(&row.addresses, name)
                && !list.labels().carries(std::slice::from_ref(&row.id), name)
            {
                continue;
            }
            for address in row.addresses.iter().chain([&row.id]) {
                places.insert(address.clone(), row.clone());
            }
        }
        self.hit_chats
            .iter()
            .filter_map(|hit| places.get(&hit.chat).map(|row| (row.clone(), hit.clone())))
            .collect()
    }
}

/// The row that asks for the chats past the few showing.
fn more_row(more: usize, theme: Theme, cx: &mut Context<ChatListView>) -> Stateful<Div> {
    div()
        .id("search-chats-more")
        .h(px(row_height()))
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .rounded_xl()
        .cursor_pointer()
        .text_size(px(13.5))
        .text_color(rgb(theme.accent))
        .hover(|style| style.bg(rgb(theme.raised)))
        .on_click(cx.listener(|this, _, _, cx| {
            this.all_hit_chats = true;
            cx.notify();
        }))
        .child(fill(
            cx.tr("Show {count} more"),
            &[("count", &more.to_string())],
        ))
}

fn heading(label: &'static str, theme: Theme) -> Div {
    div()
        .px_5()
        .pt_2()
        .pb_1()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.accent))
        .child(label)
}
