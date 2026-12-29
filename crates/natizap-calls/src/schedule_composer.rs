//! The dialog that schedules a call (fix382): its title, when it
//! starts, how long it runs and whether the camera is on. Who is
//! invited is picked after, from the chats.

use chrono::Local;
use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, EventEmitter, Focusable as _, FontWeight, SharedString, Window, div, px,
    rgb,
};
use natizap_protocol::ScheduledCall;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, DateTimePicker, Switch, TextInput};

/// The call is written and people should be invited to it. Its join
/// link is made when the invitations go out.
#[derive(Debug, Clone)]
pub struct ScheduleWritten(pub ScheduledCall);

/// The user gave up on scheduling.
#[derive(Debug, Clone, Copy)]
pub struct ScheduleDropped;

/// How long a scheduled call may run, in minutes.
const DURATIONS: [i64; 4] = [15, 30, 60, 120];

/// The switches a scheduled call is written with. Approval is
/// off unless the organiser turns it on (fix400): a call that
/// suddenly held its invitees in a waiting room because a dialog
/// defaulted that way would read as a broken join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Options {
    video: bool,
    approval_required: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            video: true,
            approval_required: false,
        }
    }
}

/// A scheduled call being written.
#[derive(Debug)]
pub struct ScheduleComposer {
    title: Entity<TextInput>,
    when: Entity<DateTimePicker>,
    minutes: i64,
    options: Options,
}

impl EventEmitter<ScheduleWritten> for ScheduleComposer {}
impl EventEmitter<ScheduleDropped> for ScheduleComposer {}

impl ScheduleComposer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| TextInput::new("Call title", cx));
        cx.observe(&title, |_, _, cx| cx.notify()).detach();
        window.focus(&title.focus_handle(cx), cx);
        Self {
            title,
            when: cx.new(|_| DateTimePicker::soon()),
            minutes: 30,
            options: Options::default(),
        }
    }

    /// The call, once it has a title and a start still to come.
    fn call(&self, cx: &Context<Self>) -> Option<ScheduledCall> {
        let title = self.title.read(cx).text().trim().to_owned();
        let start = self.when.read(cx).timestamp()?;
        (!title.is_empty() && start > Local::now().timestamp())
            .then(|| written(title, start, self.minutes, self.options))
    }
}

/// The call the dialog's fields make: no join link yet (it is
/// made when the invitations go out), never canceled, and the
/// approval choice as the organiser left the switch.
fn written(title: String, start: i64, minutes: i64, options: Options) -> ScheduledCall {
    ScheduledCall {
        title,
        description: None,
        start,
        end: Some(start + minutes * 60),
        video: options.video,
        join_link: None,
        canceled: false,
        approval_required: options.approval_required,
    }
}

impl Render for ScheduleComposer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let ready = self.call(cx);
        let composer = cx.weak_entity();
        let durations = DURATIONS.iter().map(|minutes| {
            let (composer, minutes) = (composer.clone(), *minutes);
            Button::new(SharedString::from(format!("schedule-{minutes}")))
                .label(format!("{minutes} min"))
                .variant(if self.minutes == minutes {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .on_click(move |_, _, cx| {
                    let _ = composer.update(cx, |composer, cx| {
                        composer.minutes = minutes;
                        cx.notify();
                    });
                })
        });
        theme
            .glass(
                div()
                    .id("schedule-composer")
                    .w(px(400.0))
                    .max_h(px(640.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme.panel))
                    .text_color(rgb(theme.text))
                    .on_click(|_, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(cx.tr("Schedule call")),
            )
            .child(label(cx.tr("Title"), theme))
            .child(field(&self.title, theme))
            .child(label(cx.tr("When"), theme))
            .child(self.when.clone())
            .child(label(cx.tr("Duration"), theme))
            .child(div().flex().gap_2().children(durations))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(14.0)).child(cx.tr("Video call")))
                    .child(
                        Switch::new("schedule-video", self.options.video).on_toggle({
                            let composer = composer.clone();
                            move |on, _, cx| {
                                let _ = composer.update(cx, |composer, cx| {
                                    composer.options.video = on;
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .child(cx.tr("Need approval to join")),
                    )
                    .child(
                        Switch::new("schedule-approval", self.options.approval_required).on_toggle(
                            {
                                let composer = composer.clone();
                                move |on, _, cx| {
                                    let _ = composer.update(cx, |composer, cx| {
                                        composer.options.approval_required = on;
                                        cx.notify();
                                    });
                                }
                            },
                        ),
                    ),
            )
            .child(
                div()
                    .pt_2()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("schedule-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ScheduleDropped))),
                    )
                    .child(
                        Button::new("schedule-invite")
                            .label(cx.tr("Invite people"))
                            .variant(if ready.is_some() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|composer, _, _, cx| {
                                if let Some(call) = composer.call(cx) {
                                    cx.emit(ScheduleWritten(call));
                                }
                            })),
                    ),
            )
    }
}

fn label(text: &'static str, theme: Theme) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(text)
}

fn field(input: &Entity<TextInput>, theme: Theme) -> Div {
    div()
        .px_3()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(rgb(theme.line))
        .child(input.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_off_unless_the_organiser_turns_it_on() {
        let call = written("Planning".into(), 1_900_000_000, 30, Options::default());
        assert!(call.video);
        assert!(!call.approval_required);
        let guarded = written(
            "Planning".into(),
            1_900_000_000,
            30,
            Options {
                approval_required: true,
                ..Options::default()
            },
        );
        assert!(guarded.approval_required);
    }
}
