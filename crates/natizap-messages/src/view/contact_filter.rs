//! Filtering the open chat: the header's filter button opens a bar
//! under it with Contacts and Dates. Contacts lists
//! everyone who wrote in the messages loaded so far with how many
//! each wrote (one person under both a LID and a phone-number
//! address is one entry, their counts added), and ticking people
//! narrows the conversation to their messages alone; nothing ticked
//! shows everyone, as before. Dates holds the date filter's quick
//! spans and custom from/to, kept per chat until reset (see
//! `log::date_filter`); closing this panel never resets it. One
//! section shows at a time. A press anywhere outside the bar and
//! its open section collapses the section (the bar, whoever is
//! ticked and any date filter stay), as Escape does first.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Local;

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
use crate::log::DateFilter;

mod picker;

/// Rows the picker shows before its list scrolls.
const PICKER_ROWS: usize = 8;
/// How tall one picker row is.
const ROW_HEIGHT: f32 = 36.0;
/// How tall the picker's search row and footer together are.
const PICKER_CHROME: f32 = 96.0;
/// How tall the Dates section is, so the first message clears it.
const DATES_HEIGHT: f32 = 176.0;

/// The contact filter over the open chat, while its bar shows.
pub(super) struct ContactFilter {
    search: Entity<TextInput>,
    /// The Contacts picker is open under the bar.
    picker: bool,
    /// Who is ticked, by every sender address of theirs; empty
    /// shows everyone.
    chosen: HashSet<String>,
    /// How many people are ticked: one person may hold several
    /// addresses in `chosen`, so this is not its length.
    people: usize,
    /// The Dates section is open under the bar (the Contacts
    /// picker is then closed, and the other way round).
    dates: bool,
    /// The custom date filter's first day, typed `YYYY-MM-DD`.
    pub(super) filter_from: Entity<TextInput>,
    /// The custom date filter's last day, typed `YYYY-MM-DD`.
    pub(super) filter_to: Entity<TextInput>,
    /// The typed custom span did not read as two dates.
    pub(super) filter_bad: bool,
}

impl std::fmt::Debug for ContactFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContactFilter")
            .field("picker", &self.picker)
            .field("chosen", &self.chosen.len())
            .finish_non_exhaustive()
    }
}

/// One person who wrote in the loaded messages, under every
/// address their messages name them by: a LID and a phone-number
/// address for the same person are one entry, so ticking it shows
/// their messages under either address.
struct Sender {
    keys: Vec<String>,
    name: SharedString,
    count: usize,
    /// Their number as shown beside a chosen name, when known:
    /// what ties a LID entry to the same person's number entry.
    phone: Option<SharedString>,
}

impl Sender {
    /// The address naming this entry in the picker.
    fn key(&self) -> &str {
        self.keys.first().map_or("", String::as_str)
    }

    /// Whether this person is ticked, under any of their addresses.
    fn chosen(&self, chosen: &HashSet<String>) -> bool {
        self.keys.iter().any(|key| chosen.contains(key))
    }
}

/// Every address `bubble` names its writer by: the profile address
/// the filter ticks by, the address the message itself carries and
/// the quoted sender. One person may appear under a LID in some
/// messages and their phone-number address in others, and a ticked
/// entry must hold both or half their messages stay hidden.
fn sender_addresses(bubble: &Bubble) -> Vec<String> {
    if bubble.from_me {
        return vec!["me".to_owned()];
    }
    let mut addresses: Vec<String> = Vec::new();
    let mut push = |address: &str| {
        if !addresses.iter().any(|known| known == address) {
            addresses.push(address.to_owned());
        }
    };
    if let Some(sender) = &bubble.sender {
        push(sender.profile.as_str());
        push(sender.id.as_str());
    }
    if let Some(participant) = &bubble.participant {
        push(participant.as_str());
    }
    if let Some(sender) = &bubble.reply.sender {
        push(sender.as_str());
    }
    addresses
}

/// The digits of `sender`'s number, from the number shown beside
/// their name or from a phone-number address of theirs.
fn phone_digits(sender: &Sender) -> Option<String> {
    if let Some(phone) = &sender.phone {
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    sender.keys.iter().find_map(|key| {
        key.strip_suffix("@s.whatsapp.net")
            .map(str::to_owned)
            .filter(|digits| !digits.is_empty())
    })
}

/// A name as people are matched by it: the `~` of a chosen name and
/// the case it was written in do not make two people.
fn matched_name(name: &str) -> String {
    name.trim().trim_start_matches('~').trim().to_lowercase()
}

/// Whether `a` and `b` are one person under two addresses: they
/// share an address, or a number, or — a LID entry beside a
/// phone-number entry — the same name, which is how a person whose
/// LID was never tied to their number still shows twice. Two
/// entries with different known numbers are two people however
/// alike their names, and so are two LIDs or two numbers.
fn same_person(a: &Sender, b: &Sender) -> bool {
    if a.keys.iter().any(|key| b.keys.contains(key)) {
        return true;
    }
    if let (Some(one), Some(other)) = (phone_digits(a), phone_digits(b)) {
        return one == other;
    }
    let name = matched_name(&a.name);
    if name.is_empty()
        || name != matched_name(&b.name)
        || name.contains('@')
        || name
            .chars()
            .all(|character| character.is_ascii_digit() || "+- ".contains(character))
    {
        return false;
    }
    let lid = |sender: &Sender| sender.keys.iter().any(|key| key.ends_with("@lid"));
    let number = |sender: &Sender| {
        sender
            .keys
            .iter()
            .any(|key| key.ends_with("@s.whatsapp.net"))
    };
    (lid(a) && number(b)) || (number(a) && lid(b))
}

/// `senders` with each person once: entries for one person under
/// two addresses merged, counts added and addresses held together,
/// so the picker never lists anyone twice.
fn merged(senders: Vec<Sender>) -> Vec<Sender> {
    let mut people: Vec<Sender> = Vec::new();
    for sender in senders {
        match people
            .iter_mut()
            .find(|person| same_person(person, &sender))
        {
            Some(person) => {
                // The name of the side that wrote more, or that
                // knows the number, is the one shown.
                if sender.count > person.count
                    || (sender.count == person.count
                        && person.phone.is_none()
                        && sender.phone.is_some())
                {
                    person.name = sender.name;
                }
                if person.phone.is_none() {
                    person.phone = sender.phone;
                }
                for key in sender.keys {
                    if !person.keys.contains(&key) {
                        person.keys.push(key);
                    }
                }
                person.count += sender.count;
            }
            None => people.push(sender),
        }
    }
    people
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
            Item::PinnedNotice(_) | Item::Note(_) => {}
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
        let stamp = Local::now().date_naive().format("%Y-%m-%d").to_string();
        let filter_from = cx.new(|cx| TextInput::new("From YYYY-MM-DD", cx).starting_with(&stamp));
        let filter_to = cx.new(|cx| TextInput::new("To YYYY-MM-DD", cx).starting_with(&stamp));
        window.focus(&search.focus_handle(cx), cx);
        self.contact_filter = Some(ContactFilter {
            search,
            picker: true,
            chosen: HashSet::new(),
            people: 0,
            dates: false,
            filter_from,
            filter_to,
            filter_bad: false,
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

    /// Collapses the open section alone, keeping the bar, whoever
    /// is ticked and any date filter: a press anywhere outside the
    /// pair does this. The press keeps its own click and focus, so
    /// nothing refocuses.
    fn collapse_contact_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(filter) = self.contact_filter.as_mut()
            && (filter.picker || filter.dates)
        {
            filter.picker = false;
            filter.dates = false;
            cx.notify();
        }
    }

    /// Backs out of the filter one layer: the picker first, then the
    /// filter itself. Says whether either was open.
    pub(super) fn contact_filter_back(&mut self, cx: &mut Context<Self>) -> bool {
        match self.contact_filter.as_mut() {
            Some(filter) if filter.picker || filter.dates => {
                filter.picker = false;
                filter.dates = false;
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

    /// Ticks or unticks one person, under every address of theirs
    /// at once, so their messages show whichever address each
    /// carries.
    fn toggle_sender(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        if let Some(filter) = self.contact_filter.as_mut() {
            if keys.iter().any(|key| filter.chosen.contains(key)) {
                for key in &keys {
                    filter.chosen.remove(key);
                }
                filter.people = filter.people.saturating_sub(1);
            } else {
                filter.chosen.extend(keys);
                filter.people += 1;
            }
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
            let addresses = sender_addresses(bubble);
            let phone = bubble
                .sender
                .as_ref()
                .and_then(|sender| sender.phone.clone());
            by_key
                .entry(key)
                .and_modify(|sender: &mut Sender| {
                    sender.count += 1;
                    for address in &addresses {
                        if !sender.keys.contains(address) {
                            sender.keys.push(address.clone());
                        }
                    }
                    if sender.phone.is_none() {
                        sender.phone.clone_from(&phone);
                    }
                })
                .or_insert(Sender {
                    keys: addresses,
                    name,
                    count: 1,
                    phone,
                });
        }
        let mut senders = merged(by_key.into_values().collect());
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
        if filter.dates {
            inset += DATES_HEIGHT + 6.0;
            if filter.filter_bad {
                inset += 20.0;
            }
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
                    || sender
                        .keys
                        .iter()
                        .any(|key| key.to_lowercase().contains(&query))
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
        let section_open = self
            .contact_filter
            .as_ref()
            .is_some_and(|filter| filter.picker || filter.dates);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .when(section_open, |panel| {
                    panel.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.collapse_contact_picker(cx);
                    }))
                })
                .child(bar)
                .children(self.contact_picker(title, cx))
                .children(self.date_filter_section(cx)),
        )
    }

    /// The Dates section under the bar: quick spans, a custom
    /// from/to, and All to reset. The chosen filter is kept for
    /// this chat until reset; a quick span is a rule, so Today
    /// means the new day tomorrow too. It lives here with the
    /// other filters, not under the search bar.
    fn date_filter_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let filter = self.contact_filter.as_ref()?;
        if !filter.dates {
            return None;
        }
        let applied = self.log.read(cx).date_filter(self.pane);
        let mut quick: Vec<Div> = DateFilter::QUICK
            .into_iter()
            .enumerate()
            .map(|(index, span)| {
                div().child(
                    Button::new(("date-filter-quick", index))
                        .label(cx.tr_text(&span.label()))
                        .variant(ButtonVariant::Ghost)
                        .selected(applied == Some(span))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_date_filter(Some(span), cx)
                        })),
                )
            })
            .collect();
        quick.push(
            div().child(
                Button::new("date-filter-all")
                    .label(cx.tr("All"))
                    .variant(ButtonVariant::Ghost)
                    .selected(applied.is_none())
                    .tooltip(cx.tr("Show the whole chat again"))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_date_filter(None, cx))),
            ),
        );
        Some(
            div()
                .flex_none()
                .mx_3()
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .rounded(px(16.0))
                .bg(theme.glass_fill())
                .map(|card: Div| theme.glass(card))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.contact_filter_back(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Show messages from")),
                )
                .child(div().flex().flex_wrap().gap_1().children(quick))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(118.0))
                                .flex_none()
                                .text_size(px(13.0))
                                .child(filter.filter_from.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("to")),
                        )
                        .child(
                            div()
                                .w(px(118.0))
                                .flex_none()
                                .text_size(px(13.0))
                                .child(filter.filter_to.clone()),
                        )
                        .child(
                            Button::new("date-filter-custom")
                                .label(cx.tr("Apply"))
                                .variant(ButtonVariant::Ghost)
                                .selected(matches!(applied, Some(DateFilter::Custom { .. })))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.apply_custom_filter(cx)),
                                ),
                        ),
                )
                .when(filter.filter_bad, |card| {
                    card.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(theme.alert))
                            .child(cx.tr("Dates as YYYY-MM-DD")),
                    )
                }),
        )
    }

    /// The bar under the header, while the filter is open: who it
    /// shows, the picker toggle, Clear and Close.
    fn contact_filter_bar(&self, title: &SharedString, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let filter = self.contact_filter.as_ref()?;
        let chosen = filter.people;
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
                                    filter.dates = false;
                                    window.focus(&filter.search.focus_handle(cx), cx);
                                } else {
                                    this.refocus = true;
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("contact-filter-dates")
                        .label(match self.log.read(cx).date_filter(self.pane) {
                            Some(applied) => {
                                format!("{} · {}", cx.tr("Dates"), applied.label())
                            }
                            None => cx.tr("Dates").to_owned(),
                        })
                        .icon(if filter.dates {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        })
                        .variant(ButtonVariant::Ghost)
                        .selected(filter.dates)
                        .tooltip(cx.tr("Show messages from"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(filter) = this.contact_filter.as_mut() {
                                filter.dates = !filter.dates;
                                if filter.dates {
                                    filter.picker = false;
                                    window.focus(&filter.filter_from.focus_handle(cx), cx);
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
                                    filter.people = 0;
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
                Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => None,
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

    fn sender(keys: &[&str], name: &str, count: usize) -> Sender {
        Sender {
            keys: keys.iter().map(|key| (*key).to_owned()).collect(),
            name: name.to_owned().into(),
            count,
            phone: None,
        }
    }

    #[test]
    fn a_lid_and_a_number_for_one_person_merge_with_counts_added() {
        // The live case: most messages under the number, one under
        // the LID, the same saved name on both.
        let people = merged(vec![
            sender(&["260971234567@s.whatsapp.net"], "Mohamed Salah LTS", 48),
            sender(&["123456789012345@lid"], "Mohamed Salah LTS", 1),
            sender(&["260979999999@s.whatsapp.net"], "Someone Else", 3),
        ]);
        assert_eq!(people.len(), 2);
        let mohamed = &people[0];
        assert_eq!(mohamed.count, 49);
        assert_eq!(mohamed.keys.len(), 2);
        // Ticking the merged entry holds both addresses, so the
        // filter keeps the messages under either.
        let chosen: HashSet<String> = mohamed.keys.iter().cloned().collect();
        assert!(mohamed.chosen(&chosen));
        assert!(chosen.contains("123456789012345@lid"));
        assert!(chosen.contains("260971234567@s.whatsapp.net"));
    }

    #[test]
    fn two_numbers_with_one_name_stay_two_people() {
        let people = merged(vec![
            sender(&["260971111111@s.whatsapp.net"], "Ahmed", 5),
            sender(&["260972222222@s.whatsapp.net"], "Ahmed", 2),
            sender(&["111111111111111@lid"], "Ahmed", 1),
            sender(&["222222222222222@lid"], "Ahmed", 1),
        ]);
        // The LID entries each merge into a number entry of the
        // same name — indistinguishable from one person's two
        // addresses — but the two numbers never merge together.
        assert_eq!(people.len(), 2);
        assert_eq!(people.iter().map(|person| person.count).sum::<usize>(), 9);
    }

    #[test]
    fn a_known_number_ties_a_lid_entry_to_its_number_entry() {
        let mut lid = sender(&["123456789012345@lid"], "~ Mohamed", 1);
        lid.phone = Some("+260 97 1234567".into());
        let people = merged(vec![
            sender(&["260971234567@s.whatsapp.net"], "Mohamed Salah LTS", 48),
            lid,
        ]);
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].count, 49);
        assert_eq!(people[0].name.as_ref(), "Mohamed Salah LTS");
    }
}
