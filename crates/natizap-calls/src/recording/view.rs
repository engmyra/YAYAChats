//! Recording as the call's views draw it: its switch beside the
//! other controls, the red dot and clock that say it is going —
//! always, on every view, so a call never records silently — and
//! the consent note asked before the first one.

use gpui::prelude::*;
use gpui::{App, Div, Entity, Window, div, px, rgb};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Tr as _};

use crate::bar::clock;
use crate::desk::{CallDesk, CallShown};

/// Recording's switch: red while it goes.
pub(crate) fn record_button(
    call: &CallShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let recording = call.recording.is_some();
    Button::new("call-record")
        .icon(Icon::Record)
        .variant(if recording {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Ghost
        })
        .size(size)
        .selected(recording)
        .round()
        .tooltip(cx.tr(if recording {
            "Stop recording"
        } else {
            "Record this call"
        }))
        .on_click(on_click)
}

/// The red dot and how long the recording has gone, while it goes;
/// nothing otherwise. Drawn wherever the call shows, controls or
/// not, so recording is never silent.
pub(crate) fn recording_badge(call: &CallShown, cx: &App) -> Option<Div> {
    let seconds = call.recording?;
    let theme = *cx.theme();
    Some(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.alert))
            .text_size(px(12.0))
            .text_color(rgb(theme.alert))
            .child(div().size(px(8.0)).rounded_full().bg(rgb(theme.alert)))
            .child(clock(seconds)),
    )
}

/// The consent note asked before the first recording: what is
/// recorded, that the law may ask the other end's consent, and the
/// answers — tell them, and don't ask again.
pub(crate) fn recording_dialog(desk: &Entity<CallDesk>, cx: &App) -> Option<AlertDialog> {
    if let Some(why) = desk.read(cx).record_error().map(str::to_owned) {
        let dismissing = desk.clone();
        let dismiss = move |_: &mut Window, cx: &mut App| {
            dismissing.update(cx, CallDesk::dismiss_record_error);
        };
        return Some(
            AlertDialog::new(cx.tr("Recording could not start"), dismiss.clone())
                .description(why)
                .action(cx.tr("OK"), ButtonVariant::Primary, dismiss),
        );
    }
    let (question, announcement) = desk.read(cx).record_question()?;
    let theme = *cx.theme();
    let tick = |id: &'static str, on: bool, label: &'static str, announce: bool| {
        let desk = desk.clone();
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .cursor_pointer()
            .text_size(px(13.5))
            .text_color(rgb(theme.text))
            .on_click(move |_, _, cx| {
                desk.update(cx, |desk, cx| desk.tick_record_question(announce, cx));
            })
            .child(
                div()
                    .size(px(18.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if on { theme.accent } else { theme.line }))
                    .when(on, |box_| {
                        box_.bg(rgb(theme.accent)).child(
                            gpui::svg()
                                .path(Icon::Check.path())
                                .size(px(12.0))
                                .text_color(rgb(theme.accent_ink)),
                        )
                    }),
            )
            .child(cx.tr(label))
    };
    let body = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_2()
                .text_size(px(14.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr(
                    "Both sides are recorded to a WAV file on this computer, with a red dot \
                     and a clock on screen while it goes. Recording someone may need their \
                     consent where you or they are: ask first if you are not sure.",
                )),
        )
        .child(tick(
            "record-announce",
            question.announce,
            "Send them a message saying so",
            true,
        ))
        .when(question.announce, |body| body.child(announcement))
        .child(tick(
            "record-dont-show",
            question.dont_show_again,
            "Don't show this again",
            false,
        ));
    let (dismissing, agreeing) = (desk.clone(), desk.clone());
    let dismiss = move |_: &mut Window, cx: &mut App| {
        dismissing.update(cx, CallDesk::dismiss_record_question);
    };
    Some(
        AlertDialog::new(cx.tr("Record this call?"), dismiss.clone())
            .body(body)
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, dismiss)
            .action(cx.tr("Record"), ButtonVariant::Primary, move |_, cx| {
                agreeing.update(cx, CallDesk::agree_to_recording);
            }),
    )
}
