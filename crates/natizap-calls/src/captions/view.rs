//! Live captions as the call's views draw them: their switch and the
//! translation's beside the call's controls, the strip of lines over the
//! foot of the call, and the question asked before a model's download.

use gpui::prelude::*;
use gpui::{App, Div, Entity, Pixels, Window, div, rgb};
use natizap_ui::theme::Theme;
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon, Tr as _, fill};

use crate::desk::{CallDesk, CaptionQuestion, CaptionsShown};
use crate::keys::CAPTIONS;

/// Live captions' switch.
pub(crate) fn captions_button(
    shown: &CaptionsShown,
    possible: bool,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<Button> {
    possible.then(|| {
        Button::new("call-captions")
            .icon(Icon::Captions)
            .variant(if shown.on {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            })
            .size(size)
            .selected(shown.on)
            .round()
            .tooltip(CAPTIONS.tip(cx.tr(if shown.on {
                "Turn captions off"
            } else {
                "Turn captions on"
            })))
            .on_click(on_click)
    })
}

/// The switch translating the captions into the interface's language,
/// beside theirs while they are on.
pub(crate) fn translate_button(
    shown: &CaptionsShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<Button> {
    shown
        .on
        .then(|| {
            Button::new("call-captions-translate")
                .icon(Icon::Translate)
                .variant(if shown.translating {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                })
                .size(size)
                .selected(shown.translating)
                .round()
                .tooltip(cx.tr(if shown.translating {
                    "Show captions as said"
                } else {
                    "Translate captions into your language"
                }))
        })
        .map(|button| button.on_click(on_click))
}

/// The captions' lines, `bottom` above the foot of the call, as wide as
/// `widest`; nothing while captions are off.
pub(crate) fn captions_strip(
    shown: &CaptionsShown,
    bottom: Pixels,
    widest: Pixels,
    size: Pixels,
    theme: Theme,
    cx: &App,
) -> Option<Div> {
    if !shown.on {
        return None;
    }
    let line = |text: gpui::SharedString, opacity: f32| {
        div()
            .text_size(size)
            .line_height(size * 1.35)
            .text_color(rgb(theme.text))
            .opacity(opacity)
            .child(text)
    };
    let mut lines: Vec<Div> = shown
        .lines
        .iter()
        .map(|caption| {
            line(
                caption.text.clone(),
                // Still being said: it may change yet.
                if caption.said {
                    caption.opacity * 0.85
                } else {
                    caption.opacity
                },
            )
        })
        .collect();
    if let Some(note) = shown.note.filter(|_| lines.is_empty()) {
        lines.push(
            div()
                .text_size(size * 0.85)
                .text_color(rgb(theme.muted))
                .italic()
                .child(cx.tr(note)),
        );
    }
    if lines.is_empty() {
        return None;
    }
    Some(
        div()
            .absolute()
            .bottom(bottom)
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .px_4()
            .child(
                // A surface of the theme's, not the dark scrim: the theme's
                // text reads on it in light themes too.
                theme
                    .glass(div())
                    .max_w(widest)
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(rgb(theme.panel))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .children(lines),
            ),
    )
}

/// The question asked before a model for the captions is downloaded.
pub(crate) fn captions_dialog(desk: &Entity<CallDesk>, cx: &App) -> Option<AlertDialog> {
    let asking = desk.read(cx);
    let question = asking.caption_question()?;
    let megabytes = asking.caption_download_megabytes(cx).to_string();
    let (title, description, agree) = match question {
        CaptionQuestion::Speech => (
            "Show captions on this computer?",
            "YAYAChats downloads a {size} MB speech model once. What the other end says is \
             then written down here: their voice never leaves your computer.",
            "Download and show captions",
        ),
        CaptionQuestion::Translation => (
            "Translate captions on this computer?",
            "YAYAChats downloads {size} MB of translation models once. Captions are then \
             translated here: they never leave your computer.",
            "Download and translate",
        ),
    };
    let (dismissing, agreeing) = (desk.clone(), desk.clone());
    let dismiss = move |_: &mut Window, cx: &mut App| {
        dismissing.update(cx, CallDesk::dismiss_caption_question);
    };
    Some(
        AlertDialog::new(cx.tr(title), dismiss.clone())
            .description(fill(cx.tr(description), &[("size", &megabytes)]))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, dismiss)
            .action(cx.tr(agree), ButtonVariant::Primary, move |_, cx| {
                agreeing.update(cx, CallDesk::agree_to_captions);
            }),
    )
}
