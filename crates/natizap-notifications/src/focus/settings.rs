//! The Do Not Disturb settings page: turning it on now, the weekly
//! schedule, and the chats that get through.

use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, FontWeight, SharedString, Stateful, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Switch, Tr as _, separator};

use super::{Focus, Lasting, Schedule, until_text};

/// The days of the week, Monday first, as the schedule's chips name them.
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// How far one press moves a schedule's time.
const STEP_MINUTES: i32 = 30;

/// Changes [`Focus`]: the Do Not Disturb page of the settings window.
#[derive(Debug)]
pub struct FocusSettings {
    focus: Entity<Focus>,
}

impl FocusSettings {
    /// Shows and changes `focus`.
    pub fn new(focus: Entity<Focus>, cx: &mut Context<Self>) -> Self {
        cx.observe(&focus, |_, _, cx| cx.notify()).detach();
        Self { focus }
    }

    fn change_schedule(&self, change: impl FnOnce(&mut Schedule), cx: &mut App) {
        self.focus.update(cx, |focus, cx| {
            let mut schedule = focus.schedule();
            change(&mut schedule);
            focus.set_schedule(schedule, cx);
        });
    }

    /// Whether it holds now, and turning it on for a while.
    fn now_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let focus = self.focus.read(cx);
        let (on, ends) = (focus.is_on(), focus.ends());
        let detail = match (on, ends) {
            (true, Some(ends)) => until_text(ends, &|text| cx.tr(text)),
            (true, None) => cx.tr("Until you turn it off").to_owned(),
            (false, _) => cx
                .tr("No sounds and no notifications, except from the chats you let through.")
                .to_owned(),
        };
        let this = cx.weak_entity();
        section(theme, cx.tr("Now"))
            .child(row(cx.tr("Do not disturb"), &detail, theme).child(
                Switch::new("focus-now", on).on_toggle(move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.focus.update(cx, |focus, cx| {
                            if on {
                                focus.turn_on(Lasting::Forever, cx);
                            } else {
                                focus.turn_off(cx);
                            }
                        });
                    });
                }),
            ))
            .when(!on, |section| {
                section.child(div().flex().flex_wrap().gap_2().children(
                    [Lasting::Hour, Lasting::Morning].map(|lasting| {
                        Button::new(SharedString::from(format!("focus-{}", lasting.label())))
                            .label(cx.tr(lasting.label()))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.focus
                                    .update(cx, |focus, cx| focus.turn_on(lasting, cx));
                            }))
                    }),
                ))
            })
    }

    /// The weekly schedule: whether it is followed, its days and times.
    fn schedule_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let schedule = self.focus.read(cx).schedule();
        let this = cx.weak_entity();
        section(theme, cx.tr("Schedule"))
            .child(
                row(
                    cx.tr("On a schedule"),
                    cx.tr("Turns on by itself on the days and at the times you choose."),
                    theme,
                )
                .child(Switch::new("focus-schedule", schedule.on).on_toggle(
                    move |on, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change_schedule(|schedule| schedule.on = on, cx);
                        });
                    },
                )),
            )
            .when(schedule.on, |section| {
                section
                    .child(div().flex().flex_wrap().gap_1p5().children(
                        DAYS.iter().enumerate().map(|(day, name)| {
                            Self::day_chip(day, name, schedule.days[day], theme, cx)
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_6()
                            .child(Self::time(Time::From, schedule, theme, cx))
                            .child(Self::time(Time::To, schedule, theme, cx)),
                    )
            })
    }

    /// A day the schedule starts on, or not; a click changes which.
    fn day_chip(
        day: usize,
        name: &'static str,
        chosen: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tint = if chosen { theme.accent } else { theme.muted };
        div()
            .id(SharedString::from(format!("focus-day-{day}")))
            .w(px(44.0))
            .py_1()
            .text_center()
            .rounded_full()
            .border_1()
            .border_color(rgb(if chosen { theme.accent } else { theme.line }))
            .text_size(px(13.0))
            .text_color(rgb(tint))
            .cursor_pointer()
            .hover(|chip| chip.bg(rgb(theme.raised)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_schedule(|schedule| schedule.days[day] = !schedule.days[day], cx);
            }))
            .child(cx.tr(name))
    }

    /// One of the schedule's times, moved earlier or later by a press.
    fn time(which: Time, schedule: Schedule, theme: Theme, cx: &mut Context<Self>) -> Div {
        let clock = match which {
            Time::From => schedule.from,
            Time::To => schedule.to,
        };
        let step = |minutes: i32, icon: Icon, tip: &'static str| {
            Button::new(SharedString::from(format!(
                "focus-{}-{minutes}",
                which.label()
            )))
            .icon(icon)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Small)
            .round()
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_schedule(
                    |schedule| match which {
                        Time::From => schedule.from = schedule.from.moved(minutes),
                        Time::To => schedule.to = schedule.to.moved(minutes),
                    },
                    cx,
                );
            }))
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(which.label())),
            )
            .child(step(-STEP_MINUTES, Icon::ChevronLeft, "30 minutes earlier"))
            .child(
                div()
                    .w(px(52.0))
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(clock.to_string()),
            )
            .child(step(STEP_MINUTES, Icon::ChevronRight, "30 minutes later"))
    }

    /// The chats that get through, each to stop letting through.
    fn allowed_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let allowed = self.focus.read(cx).allowed().to_vec();
        section(theme, cx.tr("Chats that get through"))
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Their messages chime and show, and their calls ring, even during Do \
                         not disturb. Let a chat through from its menu in the chat list.",
                    )),
            )
            .when(allowed.is_empty(), |section| {
                section.child(div().text_color(rgb(theme.muted)).child(cx.tr("None yet")))
            })
            .children(allowed.into_iter().enumerate().map(|(index, allowed)| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(allowed.name))
                    .child(
                        Button::new(("focus-allowed", index))
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Small)
                            .round()
                            .tooltip("Stop letting through")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let chat = allowed.chat.clone();
                                this.focus
                                    .update(cx, |focus, cx| focus.allow(chat, "", false, cx));
                            })),
                    )
            }))
    }
}

/// The schedule's two times.
#[derive(Debug, Clone, Copy)]
enum Time {
    From,
    To,
}

impl Time {
    fn label(self) -> &'static str {
        match self {
            Self::From => "From",
            Self::To => "To",
        }
    }
}

impl Render for FocusSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_col()
            .child(self.now_section(theme, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.schedule_section(theme, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.allowed_section(theme, cx))
    }
}

/// A part of the page under its heading.
fn section(theme: Theme, heading: &str) -> Div {
    div().flex().flex_col().gap_3().px_5().py_3().child(
        div()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(heading.to_owned()),
    )
}

/// A setting's name and what it means, with room for its control after.
fn row(label: &str, detail: &str, theme: Theme) -> Div {
    div().flex().items_center().gap_3().child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(label.to_owned())
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(detail.to_owned()),
            ),
    )
}
