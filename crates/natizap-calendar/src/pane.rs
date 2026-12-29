//! The Calendar place: what is coming up, day by day, the plans agreed in
//! chats waiting for an answer on top, and a field to add an event the
//! way it would be said ("Dentista sexta 14h").

use chrono::{Local, NaiveDate};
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
        Self {
            calendar,
            adding,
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
                    .child(suggestion.title.clone()),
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
                    .text_color(rgb(theme.accent))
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
                    .child(div().truncate().child(event.title.clone()))
                    .children(people.map(|people| {
                        div()
                            .truncate()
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
        let (suggestions, events) = {
            let calendar = self.calendar.read(cx);
            (calendar.suggestions().to_vec(), calendar.events().to_vec())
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
                    .child(cx.tr("Nothing planned."))
                    .child(cx.tr("Plans agreed in your chats show up here to add.")),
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
            .child(self.add_field(theme, cx))
            .child(list)
    }
}
