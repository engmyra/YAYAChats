//! Transcribing voice notes from the conversation: the button in a note's
//! player that asks for it, the block under the note saying it is under
//! way, then what the note says, and the question asked before the speech
//! model's first download.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, SharedString, WeakEntity, Window, div, px, relative, rgb, svg,
};
use natizap_speech::MODEL_MEGABYTES;
use natizap_ui::theme::Theme;
use natizap_ui::{AlertDialog, ButtonVariant, Icon, Tooltip, Tr as _, fill};

use super::ConversationView;
use crate::items::MediaView;
use crate::log::Transcript;

impl ConversationView {
    /// Transcribes `media`'s voice note, asking first when the speech
    /// model is not downloaded yet.
    fn ask_to_transcribe(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let Some(file) = media.file.clone() else {
            return;
        };
        let id = media.fetch.message_id.clone();
        if self.log.read(cx).speech_ready() {
            self.log.update(cx, |log, cx| log.transcribe(id, file, cx));
        } else {
            self.transcribe_asked = Some((id, file));
            cx.notify();
        }
    }

    /// The question asked before the speech model's first download.
    pub(super) fn transcribe_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let (id, file) = self.transcribe_asked.clone()?;
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| {
                    view.transcribe_asked = None;
                    cx.notify();
                });
            }
        };
        Some(
            AlertDialog::new(
                cx.tr("Transcribe voice notes on this computer?"),
                close.clone(),
            )
            .description(fill(
                cx.tr(
                    "YAYAChats downloads a {size} MB speech model once. Voice notes are then \
                         turned into text here: their sound never leaves your computer.",
                ),
                &[("size", &MODEL_MEGABYTES.to_string())],
            ))
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
            .action(
                cx.tr("Download and transcribe"),
                ButtonVariant::Primary,
                move |_, cx| {
                    let (id, file): (String, PathBuf) = (id.clone(), file.clone());
                    let _ = view.update(cx, |view, cx| {
                        view.transcribe_asked = None;
                        view.log.update(cx, |log, cx| log.transcribe(id, file, cx));
                    });
                },
            ),
        )
    }
}

/// What voice note `media` says, on a block set into the bubble so it
/// reads apart from the player, or that it is being written down; none
/// before it is asked for.
pub(crate) fn transcript_block(
    transcript: Option<&Transcript>,
    theme: Theme,
    cx: &App,
) -> Option<AnyElement> {
    let block = |text: SharedString| -> Div {
        div()
            .mt_2()
            .max_w(px(340.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(12.0))
            .bg(rgb(theme.deep))
            .text_size(px(13.0))
            .line_height(relative(1.45))
            .text_color(rgb(theme.muted))
            .child(text)
    };
    Some(match transcript? {
        Transcript::Done(text) => block(text.clone().into())
            .text_color(rgb(theme.text))
            .into_any_element(),
        Transcript::Working => block(cx.tr("Transcribing…").into())
            .italic()
            .into_any_element(),
        Transcript::Fetching => block(cx.tr("Downloading the speech model…").into())
            .italic()
            .into_any_element(),
        Transcript::Failed(reason) => {
            block(format!("{}: {reason}", cx.tr("Could not transcribe this note")).into())
                .into_any_element()
        }
    })
}

/// The button in voice note `media`'s player that has it written down,
/// once it is downloaded and while it is not transcribed yet.
pub(crate) fn transcribe_button(
    media: &MediaView,
    transcript: Option<&Transcript>,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Option<AnyElement> {
    if transcript.is_some() {
        return None;
    }
    media.file.as_ref()?;
    let (media, view) = (media.clone(), view.clone());
    Some(
        div()
            .id(SharedString::from(format!(
                "transcribe-{}",
                media.fetch.message_id
            )))
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(rgb(theme.muted))
            .cursor_pointer()
            .hover(|button| button.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
            .tooltip(Tooltip::text(cx.tr("Transcribe")))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.ask_to_transcribe(&media, cx));
            })
            .child(
                svg()
                    .path(Icon::Captions.path())
                    .size(px(14.0))
                    .text_color(rgb(theme.muted)),
            )
            .into_any_element(),
    )
}
