//! Finding text in the open conversation: Ctrl+F or the header's search
//! button opens a bar under the header that searches the whole chat, not
//! only what is loaded, steps through the messages holding the text, and
//! lights it up in them.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{Datelike as _, Local, NaiveDate, TimeZone as _};

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, Focusable as _, KeyDownEvent, SharedString, Task, Window, div, px, rgb,
    svg,
};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonVariant, Icon, Submitted, TextInput, fill};

use super::ConversationView;
use super::header::FIND_HEIGHT;
use crate::log::DateFilter;
use crate::rich_text::Found;
use crate::text_search::{Case, Kind};

/// How long typing rests before the chat is searched.
const TYPING_REST: Duration = Duration::from_millis(120);
/// The most messages one search steps through.
const MOST_HITS: usize = 1000;

/// The search bar and what it found.
pub(super) struct Find {
    input: Entity<TextInput>,
    case: Case,
    /// The text last searched for.
    query: String,
    /// The messages holding it, newest first, by id and send time.
    hits: Vec<(SharedString, i64)>,
    /// The hit the search is on.
    at: Option<usize>,
    /// Whether the last search came back.
    searched: bool,
    searching: Task<()>,
    /// The jump-to-date calendar, while it shows under the bar.
    calendar: Option<Calendar>,
    /// The custom date filter's first day, typed `YYYY-MM-DD`.
    filter_from: Entity<TextInput>,
    /// The custom date filter's last day, typed `YYYY-MM-DD`.
    filter_to: Entity<TextInput>,
    /// The typed custom span did not read as two dates.
    filter_bad: bool,
}

/// One month of the jump-to-date calendar: the days holding stored
/// messages in this chat, each by its first message that day.
struct Calendar {
    /// The first day of the month shown.
    month: NaiveDate,
    days: BTreeMap<u32, (SharedString, i64)>,
    loading: bool,
    task: Task<()>,
}

impl std::fmt::Debug for Find {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Find")
            .field("query", &self.query)
            .field("hits", &self.hits.len())
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl ConversationView {
    /// Opens the search bar, or takes the keyboard back to it.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            window.focus(&find.input.focus_handle(cx), cx);
            return;
        }
        let input = cx.new(|cx| TextInput::new("Search in this chat", cx));
        let today = Local::now().date_naive();
        let stamp = today.format("%Y-%m-%d").to_string();
        let filter_from = cx.new(|cx| TextInput::new("From YYYY-MM-DD", cx).starting_with(&stamp));
        let filter_to = cx.new(|cx| TextInput::new("To YYYY-MM-DD", cx).starting_with(&stamp));
        cx.observe(&input, |this, _, cx| this.search_again(cx))
            .detach();
        cx.subscribe(&input, |this, _, _: &Submitted, cx| {
            this.step_find(true, cx);
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        self.find = Some(Find {
            input,
            case: Case::Insensitive,
            query: String::new(),
            hits: Vec::new(),
            at: None,
            searched: false,
            searching: Task::ready(()),
            calendar: None,
            filter_from,
            filter_to,
            filter_bad: false,
        });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.refocus = true;
            cx.notify();
        }
    }

    /// What the search lights up in the messages on screen.
    pub(super) fn found(&self, cx: &Context<Self>) -> Option<Found> {
        let find = self.find.as_ref()?;
        let query = find.input.read(cx).text().trim();
        (!query.is_empty()).then(|| Found {
            query: query.to_owned().into(),
            case: find.case,
            current: find
                .at
                .and_then(|at| find.hits.get(at))
                .map(|(id, _)| id.clone()),
        })
    }

    /// Searches again once typing rests, if the text changed.
    fn search_again(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let query = find.input.read(cx).text().trim().to_owned();
        if query == find.query {
            return;
        }
        find.query.clone_from(&query);
        self.run_find(cx);
    }

    fn run_find(&mut self, cx: &mut Context<Self>) {
        let chats = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|chat| chat.addresses.clone());
        let Some(find) = self.find.as_mut() else {
            return;
        };
        find.hits.clear();
        find.at = None;
        find.searched = false;
        let (query, case) = (find.query.clone(), find.case);
        if query.is_empty() {
            find.searching = Task::ready(());
            cx.notify();
            return;
        }
        let log = self.log.clone();
        find.searching = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_REST).await;
            let Ok(searching) = this.update(cx, |_, cx| {
                log.read(cx)
                    .search(chats, query, case, Kind::Any, MOST_HITS, cx)
            }) else {
                return;
            };
            let found = searching.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(find) = this.find.as_mut() {
                    let filter = this.log.read(cx).date_filter(this.pane);
                    find.hits = found
                        .into_iter()
                        .filter(|message| filter.is_none_or(|filter| filter.holds(message.sent_at)))
                        .map(|message| (message.id.into(), message.sent_at))
                        .collect();
                    find.searched = true;
                    find.at = None;
                }
                this.step_find(true, cx);
            });
        });
        cx.notify();
    }

    /// Goes to the next older message holding the text (`older`), or the
    /// next newer one.
    fn step_find(&mut self, older: bool, cx: &mut Context<Self>) {
        let chats = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map_or_else(Vec::new, |chat| chat.addresses.clone());
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let last = find.hits.len().checked_sub(1);
        let at = match (find.at, older) {
            (None, _) => last.map(|_| 0),
            (Some(at), true) => Some(last.map_or(at, |last| (at + 1).min(last))),
            (Some(at), false) => Some(at.saturating_sub(1)),
        };
        find.at = at;
        let hit = at.and_then(|at| find.hits.get(at)).cloned();
        if let Some((id, sent_at)) = hit {
            self.go_to(id, sent_at, chats, cx);
        }
        cx.notify();
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = self.find.as_mut() {
            find.case = match find.case {
                Case::Insensitive => Case::Sensitive,
                Case::Sensitive => Case::Insensitive,
            };
        }
        self.run_find(cx);
    }

    fn find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "escape" => self.close_find(cx),
            "enter" if keystroke.modifiers.shift => self.step_find(false, cx),
            "up" => self.step_find(true, cx),
            "down" => self.step_find(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Shows or hides the jump-to-date calendar under the bar.
    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        if find.calendar.take().is_some() {
            cx.notify();
            return;
        }
        let today = Local::now().date_naive();
        find.calendar = Some(Calendar {
            month: NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today),
            days: BTreeMap::new(),
            loading: false,
            task: Task::ready(()),
        });
        self.load_calendar(cx);
    }

    fn step_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(calendar) = self.find.as_mut().and_then(|find| find.calendar.as_mut()) else {
            return;
        };
        let total = calendar.month.year() * 12 + calendar.month.month() as i32 - 1 + delta;
        let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
        let Some(month) = NaiveDate::from_ymd_opt(year, month, 1) else {
            return;
        };
        calendar.month = month;
        calendar.days.clear();
        self.load_calendar(cx);
    }

    /// Reads the shown month's stored messages off the UI thread and
    /// marks their days. Only what is already downloaded/stored here
    /// is read; no history is fetched from WhatsApp.
    fn load_calendar(&mut self, cx: &mut Context<Self>) {
        let chats = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map_or_else(Vec::new, |chat| chat.addresses.clone());
        let Some(calendar) = self.find.as_mut().and_then(|find| find.calendar.as_mut()) else {
            return;
        };
        let month = calendar.month;
        let next = if month.month() == 12 {
            NaiveDate::from_ymd_opt(month.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(month.year(), month.month() + 1, 1)
        };
        let (Some(from), Some(until)) = (local_midnight(month), next.and_then(local_midnight))
        else {
            return;
        };
        calendar.loading = true;
        let log = self.log.clone();
        calendar.task = cx.spawn(async move |this, cx| {
            let Ok(reading) = this.update(cx, |_, cx| {
                log.read(cx).messages_between(chats, from, until, cx)
            }) else {
                return;
            };
            let found = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(calendar) = this.find.as_mut().and_then(|find| find.calendar.as_mut())
                else {
                    return;
                };
                if calendar.month != month {
                    return;
                }
                calendar.loading = false;
                calendar.days.clear();
                for (id, sent_at) in found {
                    if let Some(at) = Local.timestamp_opt(sent_at, 0).single()
                        && at.year() == month.year()
                        && at.month() == month.month()
                    {
                        calendar
                            .days
                            .entry(at.day())
                            .or_insert_with(|| (id.into(), sent_at));
                    }
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Jumps to the first stored message of `day` in the shown month.
    fn jump_day(&mut self, day: u32, cx: &mut Context<Self>) {
        let chats = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map_or_else(Vec::new, |chat| chat.addresses.clone());
        let hit = self
            .find
            .as_ref()
            .and_then(|find| find.calendar.as_ref())
            .and_then(|calendar| calendar.days.get(&day).cloned());
        if let Some((id, sent_at)) = hit {
            // Jumping to a day the filter excludes resets the
            // filter first, or the jump would land on rows the
            // filter keeps off screen.
            if self
                .log
                .read(cx)
                .date_filter(self.pane)
                .is_some_and(|filter| !filter.holds(sent_at))
            {
                self.apply_date_filter(None, cx);
            }
            self.go_to(id, sent_at, chats, cx);
        }
        cx.notify();
    }

    /// Applies `filter` to this chat (`None` resets it), kept
    /// per chat until reset, and searches again inside it.
    fn apply_date_filter(&mut self, filter: Option<DateFilter>, cx: &mut Context<Self>) {
        self.log
            .update(cx, |log, cx| log.set_date_filter(self.pane, filter, cx));
        if let Some(find) = self.find.as_mut() {
            find.filter_bad = false;
        }
        self.run_find(cx);
        cx.notify();
    }

    /// Applies the typed custom from/to span.
    fn apply_custom_filter(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        let from = find.filter_from.read(cx).text().trim().parse::<NaiveDate>();
        let to = find.filter_to.read(cx).text().trim().parse::<NaiveDate>();
        match (from, to) {
            (Ok(from), Ok(to)) => self.apply_date_filter(Some(DateFilter::Custom { from, to }), cx),
            _ => {
                if let Some(find) = self.find.as_mut() {
                    find.filter_bad = true;
                }
                cx.notify();
            }
        }
    }

    /// The sign over the messages while a date filter is applied
    /// to this chat, with its quick reset: shown whether the
    /// search bar is open or not, so filtered-out messages never
    /// look missing.
    pub(super) fn date_filter_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let filter = self.log.read(cx).date_filter(self.pane)?;
        Some(
            div()
                .mx_3()
                .px_4()
                .py(px(6.0))
                .flex()
                .items_center()
                .gap_2()
                .rounded_full()
                .bg(theme.glass_fill())
                .map(|bar| theme.glass(bar))
                .child(
                    svg()
                        .path(Icon::Calendar.path())
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text))
                        .child(fill(
                            cx.tr("Date filter: {span}"),
                            &[("span", &filter.label())],
                        )),
                )
                .child(
                    Button::new("date-filter-reset")
                        .label(cx.tr("Reset"))
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Show the whole chat again"))
                        .on_click(cx.listener(|this, _, _, cx| this.apply_date_filter(None, cx))),
                ),
        )
    }

    /// The calendar card under the bar: month navigation and the
    /// month's days, those holding stored messages lit and clickable.
    fn calendar_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let calendar = self.find.as_ref()?.calendar.as_ref()?;
        let month = calendar.month;
        let next = if month.month() == 12 {
            NaiveDate::from_ymd_opt(month.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(month.year(), month.month() + 1, 1)
        }?;
        let month_days = (next - month).num_days() as u32;
        let lead = month.weekday().num_days_from_monday();
        let mut cells: Vec<Div> = Vec::new();
        for _ in 0..lead {
            cells.push(div().w(px(36.0)).h(px(32.0)).flex_none());
        }
        for day in 1..=month_days {
            let has = calendar.days.contains_key(&day);
            cells.push(if has {
                div().w(px(36.0)).h(px(32.0)).flex_none().child(
                    Button::new(("find-day", day as usize))
                        .label(day.to_string())
                        .variant(ButtonVariant::Ghost)
                        .highlighted(true)
                        .tooltip(cx.tr("Jump to date"))
                        .on_click(cx.listener(move |this, _, _, cx| this.jump_day(day, cx))),
                )
            } else {
                div()
                    .w(px(36.0))
                    .h(px(32.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(day.to_string())
            });
        }
        let mut rows: Vec<Div> = Vec::new();
        let mut cells = cells.into_iter();
        loop {
            let row: Vec<Div> = cells.by_ref().take(7).collect();
            if row.is_empty() {
                break;
            }
            rows.push(div().flex().children(row));
        }
        Some(
            div()
                .mx_3()
                .p_3()
                .rounded(px(16.0))
                .bg(theme.glass_fill())
                .map(|card| theme.glass(card))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("find-prev-month")
                                .icon(Icon::ChevronLeft)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Previous month"))
                                .on_click(cx.listener(|this, _, _, cx| this.step_month(-1, cx))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_center()
                                .text_size(px(14.0))
                                .text_color(rgb(theme.text))
                                .child(month.format("%B %Y").to_string()),
                        )
                        .child(
                            Button::new("find-next-month")
                                .icon(Icon::ChevronRight)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .tooltip(cx.tr("Next month"))
                                .on_click(cx.listener(|this, _, _, cx| this.step_month(1, cx))),
                        ),
                )
                .child(
                    div().flex().children(
                        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
                            .into_iter()
                            .map(|day| {
                                div()
                                    .w(px(36.0))
                                    .flex_none()
                                    .text_center()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme.muted))
                                    .child(day)
                            }),
                    ),
                )
                .children(rows)
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.muted))
                        .child(if calendar.loading {
                            cx.tr("Searching…").to_owned()
                        } else {
                            cx.tr("Days with messages in this chat").to_owned()
                        }),
                )
                .child(self.date_filter_controls(cx)),
        )
    }

    /// The date filter's controls under the calendar: quick
    /// spans, a custom from/to, and All to reset. The chosen
    /// filter is kept for this chat until reset; a quick span is
    /// a rule, so Today means the new day tomorrow too.
    fn date_filter_controls(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let find = self.find.as_ref().expect("controls under the find bar");
        let applied = self.log.read(cx).date_filter(self.pane);
        let mut quick: Vec<Div> = DateFilter::QUICK
            .into_iter()
            .enumerate()
            .map(|(index, filter)| {
                div().child(
                    Button::new(("date-filter-quick", index))
                        .label(cx.tr_text(&filter.label()))
                        .variant(ButtonVariant::Ghost)
                        .selected(applied == Some(filter))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_date_filter(Some(filter), cx)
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
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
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
                            .child(find.filter_from.clone()),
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
                            .child(find.filter_to.clone()),
                    )
                    .child(
                        Button::new("date-filter-custom")
                            .label(cx.tr("Apply"))
                            .variant(ButtonVariant::Ghost)
                            .selected(matches!(applied, Some(DateFilter::Custom { .. })))
                            .on_click(cx.listener(|this, _, _, cx| this.apply_custom_filter(cx))),
                    ),
            )
            .when(find.filter_bad, |controls| {
                controls.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.alert))
                        .child(cx.tr("Dates as YYYY-MM-DD")),
                )
            })
    }

    /// The bar under the header, while a search is open.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        let find = self.find.as_ref()?;
        let count = match (&find.at, find.hits.len(), find.searched) {
            _ if find.query.is_empty() => String::new(),
            (_, _, false) => cx.tr("Searching…").to_owned(),
            (_, 0, true) => cx.tr("No results").to_owned(),
            (Some(at), total, true) => fill(
                cx.tr("{at} of {total}"),
                &[("at", &(at + 1).to_string()), ("total", &total.to_string())],
            ),
            (None, total, true) => fill(cx.tr("{total} found"), &[("total", &total.to_string())]),
        };
        let bar = div()
            .flex_none()
            .h(px(FIND_HEIGHT))
            .mx_3()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .rounded_full()
            .bg(theme.glass_fill())
            .map(|bar| theme.glass(bar))
            .capture_key_down(cx.listener(|this, event, _, cx| this.find_key(event, cx)))
            .child(
                svg()
                    .path(Icon::Search.path())
                    .size(px(15.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.0))
                    .child(find.input.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(count),
            )
            .child(
                Button::new("find-case")
                    .label("Aa")
                    .variant(ButtonVariant::Ghost)
                    .selected(find.case == Case::Sensitive)
                    .tooltip(cx.tr("Match case"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx))),
            )
            .child(
                Button::new("find-older")
                    .icon(Icon::ChevronUp)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Older (Enter)"))
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
            )
            .child(
                Button::new("find-newer")
                    .icon(Icon::ChevronDown)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Newer (Shift+Enter)"))
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
            )
            .child(
                Button::new("find-calendar")
                    .icon(Icon::Calendar)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(find.calendar.is_some())
                    .tooltip(cx.tr("Jump to date"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_calendar(cx))),
            )
            .child(
                Button::new("find-close")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Close (Esc)"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_find(cx))),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(bar)
                .children(self.calendar_card(cx)),
        )
    }
}

/// Local midnight at the start of `date`, as a Unix timestamp.
fn local_midnight(date: NaiveDate) -> Option<i64> {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|at| at.timestamp())
}
