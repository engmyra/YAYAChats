//! Showing only some people's messages in the open chat: the header's
//! filter button opens a bar under it, its Contacts picker lists
//! everyone who wrote in the messages loaded so far with how many
//! each wrote, and ticking people narrows the conversation to their
//! messages alone. Nothing ticked shows everyone, as before. A press
//! anywhere outside the bar and its picker collapses the picker list
//! (the bar and whoever is ticked stay), as Escape does first.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, Focusable as _, KeyDownEvent, SharedString, Window, div, px, rgb, svg,
};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon, TextInput, fill};

use super::ConversationView;
use super::header::FIND_HEIGHT;
use crate::items::{Bubble, Item};

mod picker;

/// Rows the picker shows before its list scrolls.
const PICKER_ROWS: usize = 8;
/// How tall one picker row is.
const ROW_HEIGHT: f32 = 36.0;
/// How tall the picker's search row and footer together are.
const PICKER_CHROME: f32 = 96.0;

/// The contact filter over the open chat, while its bar shows.
pub(super) struct ContactFilter {
    search: Entity<TextInput>,
    /// The Contacts picker is open under the bar.
    picker: bool,
    /// Who is ticked, by sender key; empty shows everyone.
    chosen: HashSet<String>,
}

impl std::fmt::Debug for ContactFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContactFilter")
            .field("picker", &self.picker)
            .field("chosen", &self.chosen.len())
            .finish_non_exhaustive()
    }
}

/// One person who wrote in the loaded messages.
struct Sender {
    key: String,
    name: SharedString,
    count: usize,
}

/// Who wrote `bubble`, as a key the filter ticks by: this account is
/// `me`, a group member their phone-number address when known (so a
/// LID and a number for one person tick together), else the address
/// the message names. `None` only for a message naming nobody.
fn sender_key(bubble: &Bubble) -> Option<String> {
    if bubble.from_me {
        return Some("me".to_owned());
    }
    if let Some(sender) = &bubble.sender {
        return Some(sender.profile.as_str().to_owned());
    }
    bubble
        .participant
        .as_ref()
        .or(bubble.reply.sender.as_ref())
        .map(|id| id.as_str().to_owned())
}

/// `items` narrowed to the ticked senders, day headings kept only
/// where a kept message follows them. Nothing ticked keeps all.
fn narrowed(items: &[Item], chosen: &HashSet<String>) -> Vec<Item> {
    if chosen.is_empty() {
        return items.to_vec();
    }
    let mut kept: Vec<Item> = Vec::new();
    let mut day: Option<Item> = None;
    for item in items {
        match item {
            Item::Day(_) => day = Some(item.clone()),
            // A pin entry is nobody's message: it waits outside
            // the filter, with everyone showing again.
            Item::PinnedNotice(_) => {}
            Item::Bubble(bubble) => {
                if sender_key(bubble).is_some_and(|key| chosen.contains(&key)) {
                    if let Some(day) = day.take() {
                        kept.push(day);
                    }
                    kept.push(item.clone());
                }
            }
        }
    }
    kept
}

impl ConversationView {
    /// Opens the contact filter bar and its picker, or closes the
    /// whole filter, showing everyone again.
    pub(super) fn toggle_contact_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.contact_filter.is_some() {
            self.close_contact_filter(cx);
            return;
        }
        let search = cx.new(|cx| TextInput::new("Search contacts", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        window.focus(&search.focus_handle(cx), cx);
        self.contact_filter = Some(ContactFilter {
            search,
            picker: true,
            chosen: HashSet::new(),
        });
        cx.notify();
    }

    /// Closes the filter and shows everyone again.
    fn close_contact_filter(&mut self, cx: &mut Context<Self>) {
        if self.contact_filter.take().is_some() {
            self.refocus = true;
            self.refill_filtered(cx);
        }
    }

    /// Collapses the picker list alone, keeping the bar and whoever
    /// is ticked: a press anywhere outside the pair does this. The
    /// press keeps its own click and focus, so nothing refocuses.
    fn collapse_contact_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(filter) = self.contact_filter.as_mut()
            && filter.picker
        {
            filter.picker = false;
            cx.notify();
        }
    }

    /// Backs out of the filter one layer: the picker first, then the
    /// filter itself. Says whether either was open.
    pub(super) fn contact_filter_back(&mut self, cx: &mut Context<Self>) -> bool {
        match self.contact_filter.as_mut() {
            Some(filter) if filter.picker => {
                filter.picker = false;
                self.refocus = true;
                cx.notify();
                true
            }
            Some(_) => {
                self.close_contact_filter(cx);
                true
            }
            None => false,
        }
    }

    /// Whether anyone is ticked, for the header button's lit state.
    pub(super) fn filtering_by_contact(&self) -> bool {
        self.contact_filter
            .as_ref()
            .is_some_and(|filter| !filter.chosen.is_empty())
    }

    /// `items` as the filter shows them.
    pub(super) fn contact_filtered(&self, items: Arc<[Item]>) -> Arc<[Item]> {
        match &self.contact_filter {
            Some(filter) if !filter.chosen.is_empty() => {
                Arc::from(narrowed(&items, &filter.chosen))
            }
            _ => items,
        }
    }

    /// Shows the loaded messages again under the filter as it now
    /// stands, at their latest.
    fn refill_filtered(&mut self, cx: &mut Context<Self>) {
        let items = self.log.read(cx).shared_items(self.pane);
        let items = self.contact_filtered(items);
        self.away_from_end = false;
        self.refill(items, true);
        self.messages.scroll_to_end();
        cx.notify();
    }

    fn toggle_sender(&mut self, key: String, cx: &mut Context<Self>) {
        if let Some(filter) = self.contact_filter.as_mut()
            && !filter.chosen.remove(&key)
        {
            filter.chosen.insert(key);
        }
        self.refill_filtered(cx);
    }

    /// Everyone who wrote in the loaded messages, most messages
    /// first, then by name; `title` names the other side of a
    /// one-to-one chat, whose messages name nobody.
    fn senders(&self, title: &SharedString, cx: &Context<Self>) -> Vec<Sender> {
        let items = self.log.read(cx).shared_items(self.pane);
        let mut by_key: HashMap<String, Sender> = HashMap::new();
        for item in items.iter() {
            let Item::Bubble(bubble) = item else {
                continue;
            };
            let Some(key) = sender_key(bubble) else {
                continue;
            };
            let name = if bubble.from_me {
                cx.tr("You").to_owned().into()
            } else if let Some(sender) = &bubble.sender {
                sender.name.clone()
            } else {
                title.clone()
            };
            by_key
                .entry(key.clone())
                .and_modify(|sender| sender.count += 1)
                .or_insert(Sender {
                    key,
                    name,
                    count: 1,
                });
        }
        let mut senders: Vec<Sender> = by_key.into_values().collect();
        senders.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        senders
    }

    /// How much room the bar and picker take under the header, so
    /// the first message clears them.
    pub(super) fn contact_filter_inset(&self, title: &SharedString, cx: &Context<Self>) -> f32 {
        let Some(filter) = &self.contact_filter else {
            return 0.0;
        };
        let mut inset = FIND_HEIGHT + 6.0;
        if filter.picker {
            let rows = self.shown_senders(title, cx).len().min(PICKER_ROWS);
            inset += PICKER_CHROME + rows as f32 * ROW_HEIGHT + 6.0;
        }
        inset
    }

    /// The senders the picker's search leaves showing.
    fn shown_senders(&self, title: &SharedString, cx: &Context<Self>) -> Vec<Sender> {
        let query = self
            .contact_filter
            .as_ref()
            .map(|filter| filter.search.read(cx).text().trim().to_lowercase())
            .unwrap_or_default();
        self.senders(title, cx)
            .into_iter()
            .filter(|sender| {
                query.is_empty()
                    || sender.name.to_lowercase().contains(&query)
                    || sender.key.to_lowercase().contains(&query)
            })
            .collect()
    }

    /// The bar and, while it is open, its picker, as one piece of
    /// glass under the header, so a press anywhere outside the pair
    /// collapses the picker list; a press on the bar (its Contacts
    /// toggle, Clear, Close) or in the list is inside and keeps it.
    pub(super) fn contact_filter_panel(
        &self,
        title: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let bar = self.contact_filter_bar(title, cx)?;
        let picker_open = self
            .contact_filter
            .as_ref()
            .is_some_and(|filter| filter.picker);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .when(picker_open, |panel| {
                    panel.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.collapse_contact_picker(cx);
                    }))
                })
                .child(bar)
                .children(self.contact_picker(title, cx)),
        )
    }

    /// The bar under the header, while the filter is open: who it
    /// shows, the picker toggle, Clear and Close.
    fn contact_filter_bar(&self, title: &SharedString, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let filter = self.contact_filter.as_ref()?;
        let chosen = filter.chosen.len();
        let shown = if chosen == 0 {
            cx.tr("All contacts").to_owned()
        } else {
            let messages = self
                .shown_items
                .iter()
                .filter(|item| matches!(item, Item::Bubble(_)))
                .count();
            fill(
                cx.tr("{count} messages from {people} people"),
                &[
                    ("count", &messages.to_string()),
                    ("people", &chosen.to_string()),
                ],
            )
        };
        Some(
            div()
                .flex_none()
                .h(px(FIND_HEIGHT))
                .mx_3()
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_full()
                .bg(theme.glass_fill())
                .map(|bar: Div| theme.glass(bar))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.contact_filter_back(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    svg()
                        .path(Icon::Sliders.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(
                    Button::new("contact-filter-picker")
                        .label(if chosen == 0 {
                            cx.tr("Contacts").to_owned()
                        } else {
                            format!("{} · {chosen}", cx.tr("Contacts"))
                        })
                        .icon(if filter.picker {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        })
                        .variant(ButtonVariant::Ghost)
                        .selected(filter.picker)
                        .tooltip(cx.tr("Show only these people's messages"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(filter) = this.contact_filter.as_mut() {
                                filter.picker = !filter.picker;
                                if filter.picker {
                                    window.focus(&filter.search.focus_handle(cx), cx);
                                } else {
                                    this.refocus = true;
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(shown),
                )
                .when(chosen > 0, |bar| {
                    bar.child(
                        Button::new("contact-filter-clear")
                            .label(cx.tr("Clear").to_owned())
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(filter) = this.contact_filter.as_mut() {
                                    filter.chosen.clear();
                                }
                                this.refill_filtered(cx);
                            })),
                    )
                })
                .child(
                    Button::new("contact-filter-close")
                        .icon(Icon::Close)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Close (Esc)"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_contact_filter(cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{chat_items, text_message};

    fn group_items() -> Vec<Item> {
        let mut mine = text_message("1", 1_700_000_000, true, "mine");
        mine.chat = natizap_protocol::ChatId::new("9@g.us");
        let mut ahmed = text_message("2", 1_700_000_100, false, "ahmed");
        ahmed.chat = natizap_protocol::ChatId::new("9@g.us");
        ahmed.sender = Some(natizap_protocol::ChatId::new("111@s.whatsapp.net"));
        let mut sara = text_message("3", 1_700_000_200, false, "sara");
        sara.chat = natizap_protocol::ChatId::new("9@g.us");
        sara.sender = Some(natizap_protocol::ChatId::new("222@s.whatsapp.net"));
        chat_items(&[mine, ahmed, sara])
    }

    #[test]
    fn nothing_ticked_keeps_everything() {
        let all = group_items();
        assert_eq!(narrowed(&all, &HashSet::new()).len(), all.len());
    }

    #[test]
    fn only_ticked_senders_stay_with_their_day() {
        let all = group_items();
        let chosen: HashSet<String> = ["111@s.whatsapp.net".to_owned()].into();
        let kept = narrowed(&all, &chosen);
        let ids: Vec<&str> = kept
            .iter()
            .filter_map(|item| match item {
                Item::Bubble(bubble) => Some(bubble.id.as_ref()),
                Item::Day(_) | Item::PinnedNotice(_) => None,
            })
            .collect();
        assert_eq!(ids, ["2"]);
        assert!(matches!(kept.first(), Some(Item::Day(_))));
    }

    #[test]
    fn own_messages_tick_as_me() {
        let all = group_items();
        let chosen: HashSet<String> = ["me".to_owned()].into();
        let kept = narrowed(&all, &chosen);
        assert_eq!(
            kept.iter()
                .filter(|item| matches!(item, Item::Bubble(_)))
                .count(),
            1
        );
    }
}
