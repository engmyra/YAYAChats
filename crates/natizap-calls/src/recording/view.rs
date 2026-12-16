//! Recording as the call's views draw it: its switch beside the
//! other controls, the red dot, clock and live voice waveform that
//! say it is going and both sides are being heard — always, on
//! every view, so a call never records silently — and the consent
//! note asked before the first one.

use gpui::prelude::*;
use gpui::{App, Div, Entity, Window, div, px, rgb};
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Tr as _};

use crate::bar::clock;
use crate::desk::{CallDesk, CallShown};

/// Recording's switch: red while it goes. Hidden altogether
/// while the owner's remote switch disables recording — except
/// while a recording is already going, whose stop switch and
/// badge stay, so a call never records silently or unstoppably.
pub(crate) fn record_button(
    call: &CallShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<Button> {
    let recording = call.recording.is_some();
    if !recording && !natizap_ui::recording_enabled() {
        return None;
    }
    Some(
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
            .on_click(on_click),
    )
}

/// The red dot, how long the recording has gone and a live
/// waveform for each side — the microphone, then the other end —
/// while it goes; nothing otherwise. Drawn wherever the call
/// shows, controls or not, so recording is never silent, and the
/// bars walking are the sign the voice is really in the file. When
/// neither side has carried voice for a while it says so, instead
/// of leaving a silent recording to be found afterwards.
pub(crate) fn recording_badge(call: &CallShown, cx: &App) -> Option<Div> {
    let recording = call.recording?;
    let theme = *cx.theme();
    Some(
        div()
            .flex()
            .flex_none()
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
            .child(clock(recording.seconds))
            .child(voice_wave(Icon::Mic, &recording.microphone_wave, theme))
            .child(voice_wave(Icon::Volume, &recording.speaker_wave, theme))
            .when(recording.silent, |badge| {
                badge.child(div().flex_none().child(cx.tr("No sound")))
            }),
    )
}

/// The recording badge for the call bar, where the full badge's two
/// waveforms beside the timer and the controls merged everything into
/// one crowded strip: the red dot and the recording's clock only,
/// still unmistakable, in half the room. The waveforms stay on the
/// stage, panel and mini window, which have the width for them.
pub(crate) fn recording_badge_compact(call: &CallShown, cx: &App) -> Option<Div> {
    let recording = call.recording?;
    let theme = *cx.theme();
    Some(
        div()
            .flex()
            .flex_none()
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
            .child(clock(recording.seconds)),
    )
}

/// One side's voice as a voice note's bars beside its mark: the
/// recent peaks walking left, the newest at the right, tall with
/// the voice and resting as dots in silence — the sign that side
/// is really being heard, not just that recording is on.
fn voice_wave(mark: Icon, wave: &[f32], theme: Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .child(
            gpui::svg()
                .path(mark.path())
                .size(px(12.0))
                .flex_none()
                .text_color(rgb(theme.muted)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(1.0))
                .h(px(18.0))
                .children(wave.iter().map(|level| {
                    div()
                        .w(px(3.0))
                        .h(px(bar_height(*level)))
                        .rounded(px(1.5))
                        .bg(rgb(if *level >= 0.02 {
                            theme.mint
                        } else {
                            theme.line
                        }))
                })),
        )
}

/// How tall a waveform bar for peak `level`, as a share of full
/// scale, stands: read on a decibel scale from -45 dBFS, so quiet
/// speech still raises bars and only a shout fills the strip.
/// Silence is a dot.
fn bar_height(level: f32) -> f32 {
    if level <= 0.0 {
        return 3.0;
    }
    let decibels = 20.0 * level.min(1.0).log10();
    let share = ((decibels + 45.0) / 45.0).clamp(0.0, 1.0);
    3.0 + share * 15.0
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
    if !natizap_ui::recording_enabled() {
        return None;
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
            .child(div().flex_1().min_w_0().child(cx.tr(label)))
    };
    let body = div()
        .flex()
        .flex_col()
        .gap_1()
        .w_full()
        .min_w_0()
        .child(
            div()
                .pb_2()
                .w_full()
                .min_w_0()
                .text_size(px(14.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr(
                    "Both sides are recorded on this computer (voice as WAV, video as MP4 \
                     with sound), with a red dot and a clock on screen while it goes. \
                     Recording someone may need their consent where you or they are: ask \
                     first if you are not sure.",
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

#[cfg(test)]
mod tests {
    use super::bar_height;

    #[test]
    fn the_bars_rise_with_the_voice_and_rest_as_dots() {
        assert!((bar_height(0.0) - 3.0).abs() < f32::EPSILON);
        // Room noise barely stirs it; ordinary speech peaks stand
        // in the middle; only near full scale fills the strip.
        assert!(bar_height(0.002) < 5.0);
        assert!(bar_height(0.01) > bar_height(0.002));
        assert!((9.0..13.0).contains(&bar_height(0.1)));
        assert!(bar_height(0.3) > bar_height(0.1));
        assert!((bar_height(1.0) - 18.0).abs() < f32::EPSILON);
    }
}
