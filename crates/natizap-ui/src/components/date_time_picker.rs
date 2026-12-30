//! Picking a day and a time: a month grid with the day chosen, and
//! steppers for the hour and minute under it. Wherever a date and time
//! are asked for, this shows instead of only a field to type them in.

use chrono::{
    Datelike as _, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone as _,
    Timelike as _,
};
use gpui::prelude::*;
use gpui::{Context, FontWeight, SharedString, Window, div, px, rgb};

use super::button::{Button, ButtonSize, ButtonVariant};
use crate::Icon;
use crate::i18n::Tr as _;
use crate::theme::{ActiveTheme as _, Theme};

/// A calendar with a time under it, holding the day and time picked.
pub struct DateTimePicker {
    /// The first day of the month on show.
    month: NaiveDate,
    /// The day picked.
    day: NaiveDate,
    /// The hour picked, 0 to 23.
    hour: u32,
    /// The minute picked, 0 to 59.
    minute: u32,
    /// A small date-only calendar: tiny day cells, no time
    /// steppers. Two fit side by side in a dialog (export
    /// From/To), and one fits a small filter panel (Global
    /// Media dates).
    compact: bool,
    /// Show the hour/minute steppers even when compact
    /// (fix497: a small reminder calendar with minutes).
    show_time: bool,
}

impl std::fmt::Debug for DateTimePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DateTimePicker")
            .field("picked", &self.picked())
            .finish()
    }
}

impl DateTimePicker {
    /// Starts on `at`, local time.
    pub fn new(at: NaiveDateTime) -> Self {
        Self {
            month: first_of_month(at.date()),
            day: at.date(),
            hour: at.time().hour(),
            minute: at.time().minute(),
            compact: false,
            show_time: true,
        }
    }

    /// A small date-only calendar starting on `day`: tiny
    /// cells (23px), no time steppers, whole days picked.
    pub fn small_date(day: NaiveDate) -> Self {
        Self {
            month: first_of_month(day),
            day,
            hour: 0,
            minute: 0,
            compact: true,
            show_time: false,
        }
    }

    /// A small calendar with hour and minute steppers
    /// (fix497), starting an hour from now rounded to the
    /// next minute. Tiny day cells like `small_date`, but
    /// the picked moment carries its minutes.
    pub fn small_datetime() -> Self {
        let at = Local::now().naive_local() + Duration::hours(1);
        let mut picker = Self::new(at);
        picker.compact = true;
        picker
    }

    /// The day picked.
    #[must_use]
    pub fn picked_day(&self) -> NaiveDate {
        self.day
    }

    /// Picks `day` instead, showing its month.
    pub fn set_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.day = day;
        self.month = first_of_month(day);
        cx.notify();
    }

    /// Local midnight at the start of the picked day, in
    /// Unix seconds: a From day includes its whole day.
    #[must_use]
    pub fn day_start_timestamp(&self) -> Option<i64> {
        Local
            .from_local_datetime(&self.day.and_hms_opt(0, 0, 0)?)
            .earliest()
            .map(|at| at.timestamp())
    }

    /// The last second of the picked day, in Unix seconds:
    /// a To day includes its whole day.
    #[must_use]
    pub fn day_end_timestamp(&self) -> Option<i64> {
        Local
            .from_local_datetime(&self.day.and_hms_opt(23, 59, 59)?)
            .latest()
            .map(|at| at.timestamp())
    }

    /// Starts an hour from now, rounded to the next five minutes.
    pub fn soon() -> Self {
        let at = Local::now().naive_local() + Duration::hours(1);
        let minute = (at.minute() / 5 + 1) * 5;
        let at = at + Duration::minutes(i64::from(minute - at.minute()));
        Self::new(at)
    }

    /// The day and time picked, local time.
    #[must_use]
    pub fn picked(&self) -> NaiveDateTime {
        let time = NaiveTime::from_hms_opt(self.hour, self.minute, 0).unwrap_or_default();
        self.day.and_time(time)
    }

    /// The moment picked, in Unix seconds.
    #[must_use]
    pub fn timestamp(&self) -> Option<i64> {
        Local
            .from_local_datetime(&self.picked())
            .earliest()
            .map(|at| at.timestamp())
    }

    /// Picks `at` instead, showing its month.
    pub fn set(&mut self, at: NaiveDateTime, cx: &mut Context<Self>) {
        let compact = self.compact;
        let show_time = self.show_time;
        *self = Self::new(at);
        self.compact = compact;
        self.show_time = show_time;
        cx.notify();
    }

    fn step_month(&mut self, months: i32, cx: &mut Context<Self>) {
        let total = self.month.year() * 12 + self.month.month0() as i32 + months;
        let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
        if let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) {
            self.month = first;
            cx.notify();
        }
    }

    fn header(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let title = format!(
            "{} {}",
            cx.tr(month_name(self.month.month())),
            self.month.year()
        );
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("picker-month-before")
                    .icon(Icon::ChevronLeft)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Previous month"))
                    .on_click(cx.listener(|this, _, _, cx| this.step_month(-1, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(if self.compact { 11.5 } else { 14.0 }))
                    .child(title),
            )
            .child(
                Button::new("picker-month-after")
                    .icon(Icon::ChevronRight)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Next month"))
                    .on_click(cx.listener(|this, _, _, cx| this.step_month(1, cx))),
            )
            .text_color(rgb(theme.text))
    }

    fn grid(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let today = Local::now().date_naive();
        // Monday first: back from the first of the month to its Monday.
        let start =
            self.month - Duration::days(i64::from(self.month.weekday().num_days_from_monday()));
        let weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let cell_w = if self.compact { 23.0 } else { 36.0 };
        let cell_h = if self.compact { 21.0 } else { 32.0 };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().children(weekdays.into_iter().map(|day| {
                div()
                    .w(px(cell_w))
                    .text_center()
                    .text_size(px(if self.compact { 9.0 } else { 11.0 }))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(day))
            })))
            .children((0..6).map(|week| {
                div().flex().children((0..7).map(|weekday| {
                    let date = start + Duration::days(week * 7 + weekday);
                    let picked = date == self.day;
                    let in_month = date.month() == self.month.month();
                    let cell = div()
                        .id(SharedString::from(format!("picker-day-{date}")))
                        .w(px(cell_w))
                        .h(px(cell_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_size(px(if self.compact { 10.5 } else { 13.0 }))
                        .cursor_pointer()
                        .when(picked, |cell| {
                            cell.bg(rgb(theme.accent))
                                .text_color(rgb(theme.accent_ink))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!picked && date == today, |cell| {
                            cell.border_1().border_color(rgb(theme.accent))
                        })
                        .when(!picked && !in_month, |cell| {
                            cell.text_color(rgb(theme.muted))
                        })
                        .hover(|cell| if picked { cell } else { cell.bg(theme.hover) })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.day = date;
                            this.month = first_of_month(date);
                            cx.notify();
                        }))
                        .child(date.day().to_string());
                    cell
                }))
            }))
    }

    fn time(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .child(stepper(
                "picker-hour",
                format!("{:02}", self.hour),
                cx.tr("Hour"),
                theme,
                cx.listener(|this, _, _, cx| {
                    this.hour = (this.hour + 23) % 24;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.hour = (this.hour + 1) % 24;
                    cx.notify();
                }),
            ))
            .child(div().text_size(px(16.0)).child(":"))
            .child(stepper(
                "picker-minute",
                format!("{:02}", self.minute),
                cx.tr("Minute"),
                theme,
                cx.listener(|this, _, _, cx| {
                    let step = if this.compact { 1 } else { 5 };
                    this.minute = (this.minute + 60 - step) % 60;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    let step = if this.compact { 1 } else { 5 };
                    this.minute = (this.minute + step) % 60;
                    cx.notify();
                }),
            ))
    }
}

/// One time value with a step down and a step up beside it.
fn stepper(
    id: &'static str,
    value: String,
    label: &'static str,
    theme: Theme,
    down: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    up: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_0p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Button::new(SharedString::from(format!("{id}-down")))
                        .icon(Icon::ChevronDown)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .on_click(down),
                )
                .child(
                    div()
                        .w(px(40.0))
                        .py_1()
                        .text_center()
                        .rounded_lg()
                        .bg(rgb(theme.raised))
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
                .child(
                    Button::new(SharedString::from(format!("{id}-up")))
                        .icon(Icon::ChevronUp)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .on_click(up),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap_or(date)
}

fn month_name(month: u32) -> &'static str {
    [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ]
    .get(usize::try_from(month.saturating_sub(1)).unwrap_or(0))
    .copied()
    .unwrap_or("January")
}

impl Render for DateTimePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .when(self.compact, |picker| picker.gap_1().p_1())
            .when(!self.compact, |picker| picker.p_2())
            .text_color(rgb(theme.text))
            .child(self.header(theme, cx))
            .child(self.grid(theme, cx))
            .when(self.show_time, |picker| picker.child(self.time(theme, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::DateTimePicker;
    use chrono::NaiveDate;

    #[test]
    fn small_date_covers_its_whole_day() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 24).expect("a day");
        let picker = DateTimePicker::small_date(day);
        assert_eq!(picker.picked_day(), day);
        let start = picker.day_start_timestamp().expect("midnight");
        let end = picker.day_end_timestamp().expect("last second");
        // Whole day included: 23:59:59 is 86,399 seconds on,
        // give or take a daylight-saving shift of an hour.
        assert!(
            (82_799..=89_999).contains(&(end - start)),
            "{}",
            end - start
        );
    }
}
