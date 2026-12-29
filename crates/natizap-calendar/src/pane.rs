//! The Calendar place: what is coming up, day by day, the plans agreed in
//! chats waiting for an answer on top, and a field to add an event the
//! way it would be said ("Dentista sexta 14h").

use chrono::{Local, NaiveDate, NaiveDateTime};
use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, EventEmitter, FontWeight, SharedString, Window, div, px, rgb, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::i18n::day_label;
use natizap_ui::motion::rise_in;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, DateTimePicker, Icon, Submitted, TextInput, Tr as _, fill,
};

use crate::calendar::Calendar;
use crate::detect::Suggestion;
use crate::store::{Event, NewEvent};
use crate::when::{When, quick};

/// The user picked an event or a plan: the app opens the chat it came
/// from, or the chat with the person it is with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarChatRequested(pub ChatId);

/// The calendar, in place of the chat list.
pub struct CalendarPane {
    calendar: Entity<Calendar>,
    adding: Entity<TextInput>,
    /// Live search over title, people and date text (fix408),
    /// expired items included.
    searching: Entity<TextInput>,
    /// The calendar an event's day and time are picked on, while open.
    picking: Option<Entity<DateTimePicker>>,
}

impl std::fmt::Debug for CalendarPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalendarPane").finish_non_exhaustive()
    }
}

impl EventEmitter<CalendarChatRequested> for CalendarPane {}

impl CalendarPane {
    /// Shows `calendar` in `window`.
    pub fn new(calendar: Entity<Calendar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&calendar, |_, _, cx| cx.notify()).detach();
        let adding = cx.new(|cx| TextInput::new("Add an event: “Dentist Friday 2pm”", cx));
        // The day it would land on shows as it is typed.
        cx.observe(&adding, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&adding, window, Self::submit).detach();
        let searching = cx.new(|cx| TextInput::new("Search calendar", cx));
        cx.observe(&searching, |_, _, cx| cx.notify()).detach();
        Self {
            calendar,
            adding,
            searching,
            picking: None,
        }
    }

    fn submit(
        &mut self,
        _: &Entity<TextInput>,
        Submitted(text): &Submitted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((title, when)) = quick(text, Local::now().naive_local()) else {
            return;
        };
        self.calendar.read(cx).add(NewEvent {
            title,
            when,
            chat: None,
            people: Vec::new(),
            proposal: None,
            call: None,
        });
        self.adding.update(cx, |input, cx| input.clear(window, cx));
    }

    /// Adds the typed event at the day and time picked on the
    /// calendar; the words alone are its title, unless they already
    /// say when, in which case that title is kept.
    fn add_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.picking else {
            return;
        };
        let picked = picker.read(cx).picked();
        let typed = self.adding.read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let title = quick(&typed, Local::now().naive_local()).map_or(typed, |(title, _)| title);
        self.calendar.read(cx).add(NewEvent {
            title,
            when: When {
                date: picked.date(),
                time: Some(picked.time()),
            },
            chat: None,
            people: Vec::new(),
            proposal: None,
            call: None,
        });
        self.adding.update(cx, |input, cx| input.clear(window, cx));
        self.picking = None;
        cx.notify();
    }

    fn add_field(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let typed = self.adding.read(cx).text().trim().to_owned();
        let landing = (!typed.is_empty()).then(|| quick(&typed, Local::now().naive_local()));
        div()
            .px_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .px_3()
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(14.0))
                    .child(
                        svg()
                            .path(Icon::Plus.path())
                            .size(px(15.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(div().flex_1().min_w_0().child(self.adding.clone()))
                    .child(
                        Button::new("calendar-pick")
                            .icon(Icon::Calendar)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .selected(self.picking.is_some())
                            .tooltip(cx.tr("Pick a day and time"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.picking = if this.picking.is_some() {
                                    None
                                } else {
                                    Some(cx.new(|_| DateTimePicker::soon()))
                                };
                                cx.notify();
                            })),
                    ),
            )
            .children(self.picking.clone().map(|picker| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(picker)
                    .child(
                        Button::new("calendar-add-picked")
                            .label(cx.tr("Add at this time"))
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_picked(window, cx);
                            })),
                    )
            }))
            .children(landing.map(|landing| {
                let (note, color) = match landing {
                    Some((title, when)) => (
                        fill(
                            cx.tr("{title} · {when} · Enter to add"),
                            &[("title", &title), ("when", &when_label(&when, cx))],
                        ),
                        theme.mint,
                    ),
                    None => (cx.tr("Say when: a day or a time").to_owned(), theme.muted),
                };
                div()
                    .px_3()
                    .text_size(px(12.0))
                    .text_color(rgb(color))
                    .truncate()
                    .child(note)
            }))
    }

    fn search_field(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let query = self.searching.read(cx).text().trim().to_owned();
        div().px_3().child(
            div()
                .px_3()
                .h(px(36.0))
                .flex()
                .items_center()
                .gap_2()
                .rounded_full()
                .bg(rgb(theme.raised))
                .text_size(px(14.0))
                .child(
                    svg()
                        .path(Icon::Search.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(div().flex_1().min_w_0().child(self.searching.clone()))
                .when(!query.is_empty(), |row| {
                    row.child(
                        Button::new("calendar-search-clear")
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Clear search"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.searching
                                    .update(cx, |input, cx| input.clear(window, cx));
                                cx.notify();
                            })),
                    )
                }),
        )
    }

    fn suggestion(
        &self,
        suggestion: &Suggestion,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let calendar = self.calendar.read(cx);
        let chat = calendar.name(&suggestion.chat);
        let people = names(&suggestion.people, calendar, cx);
        let (keep, drop, open) = (
            suggestion.clone(),
            suggestion.clone(),
            suggestion.chat.clone(),
        );
        let id = SharedString::from(format!("plan-{}", suggestion.proposal));
        let card = div()
            .id(id.clone())
            .mx_3()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.accent))
            .cursor_pointer()
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CalendarChatRequested(open.clone()))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.accent))
                    .child(
                        svg()
                            .path(Icon::Calendar.path())
                            .size(px(14.0))
                            .text_color(rgb(theme.accent)),
                    )
                    .child(fill(cx.tr("Agreed in {chat}"), &[("chat", &chat)])),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(calendar.named_title(&suggestion.title)),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(match people {
                        Some(people) => fill(
                            cx.tr("{when} · with {people}"),
                            &[
                                ("when", &when_label(&suggestion.when, cx)),
                                ("people", &people),
                            ],
                        ),
                        None => when_label(&suggestion.when, cx),
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("{id}-add")))
                            .label(cx.tr("Add to calendar"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.calendar.read(cx).accept(&keep, keep.title.clone());
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("{id}-drop")))
                            .label(cx.tr("Dismiss"))
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.calendar.read(cx).dismiss(&drop);
                            })),
                    ),
            );
        rise_in(id, card, 6.0)
    }

    fn event(&self, event: &Event, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let calendar = self.calendar.read(cx);
        let people = names(&event.people, calendar, cx);
        let chat = event.chat.clone().or_else(|| event.people.first().cloned());
        let expired = expired(event, Local::now().naive_local(), unix_now());
        let gone = event.id;
        let id = SharedString::from(format!("event-{}", event.id));
        let row = div()
            .id(id.clone())
            .group("event")
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .when(expired, |row| row.opacity(0.55))
            .hover(|row| row.bg(theme.hover))
            .when_some(chat, |row, chat| {
                row.cursor_pointer().on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(CalendarChatRequested(chat.clone()))),
                )
            })
            .child(
                div()
                    .w(px(46.0))
                    .flex_none()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if expired { theme.muted } else { theme.accent }))
                    .child(event.when.time.map_or_else(
                        || cx.tr("All day").to_owned(),
                        |time| time.format("%H:%M").to_string(),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(calendar.named_title(&event.title)),
                            )
                            .when(expired, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(rgb(theme.raised))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.alert))
                                        .child(cx.tr(if event.call.is_some() {
                                            "Expired"
                                        } else {
                                            "Overdue"
                                        })),
                                )
                            }),
                    )
                    .children(people.map(|people| {
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(fill(cx.tr("with {people}"), &[("people", &people)]))
                    })),
            )
            .child(
                div()
                    .invisible()
                    .group_hover("event", Styled::visible)
                    .child(
                        Button::new(SharedString::from(format!("{id}-remove")))
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Remove"))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                cx.stop_propagation();
                                pane.calendar.read(cx).remove(gone);
                            })),
                    ),
            );
        rise_in(id, row, 4.0)
    }
}

/// When something happens, in one line, as seen today.
fn when_label(when: &When, cx: &App) -> String {
    when.label(Local::now().date_naive(), cx)
}

/// `people` by name, "Ana, Bia and Caio"; `None` with nobody.
fn names(people: &[ChatId], calendar: &Calendar, cx: &App) -> Option<String> {
    let names: Vec<SharedString> = people.iter().map(|person| calendar.name(person)).collect();
    match names.as_slice() {
        [] => None,
        [one] => Some(one.to_string()),
        [rest @ .., last] => Some(fill(
            cx.tr("{some} and {last}"),
            &[
                (
                    "some",
                    &rest
                        .iter()
                        .map(SharedString::as_ref)
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                ("last", last),
            ],
        )),
    }
}

fn day_heading(date: NaiveDate, today: NaiveDate, theme: Theme, cx: &App) -> Div {
    div()
        .px_5()
        .pt_4()
        .pb_1()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if date == today {
            theme.accent
        } else {
            theme.muted
        }))
        .child(day_label(date, today, cx).to_uppercase())
}

impl Render for CalendarPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let today = Local::now().date_naive();
        let query = self.searching.read(cx).text().trim().to_lowercase();
        let (suggestions, events) = {
            let calendar = self.calendar.read(cx);
            let suggestions = calendar
                .suggestions()
                .iter()
                .filter(|suggestion| {
                    matches(
                        &query,
                        &calendar.named_title(&suggestion.title),
                        names(&suggestion.people, calendar, cx).as_deref(),
                        &suggestion.when,
                        cx,
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            // Filtering keeps the day order and includes
            // expired items (fix408).
            let events = calendar
                .events()
                .iter()
                .filter(|event| {
                    matches(
                        &query,
                        &calendar.named_title(&event.title),
                        names(&event.people, calendar, cx).as_deref(),
                        &event.when,
                        cx,
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            (suggestions, events)
        };
        let mut list = div()
            .id("calendar-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_3();
        if !suggestions.is_empty() {
            list = list.child(
                div().pt_3().flex().flex_col().gap_2().children(
                    suggestions
                        .iter()
                        .map(|suggestion| self.suggestion(suggestion, cx)),
                ),
            );
        }
        let mut day = None;
        for event in &events {
            if day != Some(event.when.date) {
                day = Some(event.when.date);
                list = list.child(day_heading(event.when.date, today, theme, cx));
            }
            list = list.child(self.event(event, cx));
        }
        if events.is_empty() && suggestions.is_empty() {
            list = list.child(
                div()
                    .px_5()
                    .pt_6()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.muted))
                    .child(if query.is_empty() {
                        cx.tr("Nothing planned.").to_owned()
                    } else {
                        fill(
                            cx.tr("No results for \u{201c}{query}\u{201d}"),
                            &[("query", &query)],
                        )
                    })
                    .child(cx.tr(if query.is_empty() {
                        "Plans agreed in your chats show up here to add."
                    } else {
                        "Try another title, person or date, or clear the search."
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .child(cx.tr("Calendar")),
            )
            .child(self.search_field(theme, cx))
            .child(self.add_field(theme, cx))
            .child(list)
    }
}

/// Whether `event` is over (fix408): a scheduled call by its
/// end time when it has one, anything else once its start has
/// passed -- an all-day event only once its day has.
fn expired(event: &Event, now: NaiveDateTime, now_unix: i64) -> bool {
    if let Some(end) = event.call.as_ref().and_then(|call| call.end) {
        return end <= now_unix;
    }
    match event.when.time {
        Some(_) => event.when.start() < now,
        None => event.when.date < now.date(),
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Whether an item matches the live search (fix408): title,
/// people, and date text -- the label as shown, the ISO day
/// and the time -- every word of the query somewhere in it.
fn matches(query: &str, title: &str, people: Option<&str>, when: &When, cx: &App) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {}",
        title.to_lowercase(),
        people.unwrap_or_default().to_lowercase(),
        when_label(when, cx).to_lowercase(),
        when.date.format("%Y-%m-%d"),
        when.time
            .map_or_else(String::new, |time| time.format("%H:%M").to_string()),
    );
    query.split_whitespace().all(|word| haystack.contains(word))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveTime;

    use super::*;
    use crate::store::CallInvite;

    fn event(time: Option<NaiveTime>, call_end: Option<i64>) -> Event {
        Event {
            id: 1,
            title: "test meet 6".into(),
            when: When {
                date: NaiveDate::from_ymd_opt(2026, 12, 29).unwrap(),
                time,
            },
            chat: None,
            people: Vec::new(),
            call: call_end.map(|end| CallInvite {
                link: "https://call.whatsapp.com/video/abc".into(),
                end: Some(end),
                video: true,
                approval_required: false,
            }),
            prompt_done: false,
            snooze_until: None,
        }
    }

    #[test]
    fn past_items_are_expired_and_future_ones_are_not() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 29)
            .unwrap()
            .and_hms_opt(17, 30, 0)
            .unwrap();
        let past = NaiveTime::from_hms_opt(16, 45, 0).unwrap();
        let future = NaiveTime::from_hms_opt(18, 0, 0).unwrap();
        // A scheduled call by its end, a general event by its
        // start, an all-day event only after its day.
        assert!(expired(&event(Some(past), Some(100)), now, 200));
        assert!(!expired(&event(Some(past), Some(300)), now, 200));
        assert!(expired(&event(Some(past), None), now, 200));
        assert!(!expired(&event(Some(future), None), now, 200));
        assert!(!expired(&event(None, None), now, 200));
    }
}
