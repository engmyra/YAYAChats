//! Recording a video note from the composer: the camera shows the user in
//! a circle above the composer while the clock runs, up to a minute, and
//! the note goes when they send it or the minute is up.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, RenderImage, SharedString, Task, div, px, rgb};
use image::{Frame, RgbaImage};
use natizap_playback::{NOTE_LONGEST, NoteError, NoteRecorder};
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon};

use super::ConversationView;
use crate::round_video::{NOTE_SIDE, ring, round_picture};

/// How often the camera's newest picture, the clock and the ring are
/// drawn: about as often as the camera gives pictures.
const TICK: Duration = Duration::from_millis(66);

/// A video note being recorded, or the camera opening for one.
#[derive(Default)]
pub(super) struct Noting {
    state: Option<State>,
}

impl std::fmt::Debug for Noting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Noting")
            .field("recording", &self.state.is_some())
            .finish()
    }
}

enum State {
    /// The camera is opening.
    Opening {
        _opening: Task<()>,
    },
    Recording(Box<Recording>),
}

struct Recording {
    recorder: NoteRecorder,
    /// What the camera sees now, as in a mirror.
    picture: Option<Arc<RenderImage>>,
    _watching: Task<()>,
}

impl ConversationView {
    /// The button that records a video note, beside the microphone.
    pub(super) fn note_button(cx: &mut Context<Self>) -> Button {
        Button::new("record-note")
            .icon(Icon::Video)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Large)
            .round()
            .tooltip(cx.tr("Record a video message"))
            .on_click(cx.listener(|this, _, _, cx| this.start_note(cx)))
    }

    /// Whether a video note is being recorded or the camera is opening.
    pub(super) fn noting(&self) -> bool {
        self.noting.state.is_some()
    }

    fn start_note(&mut self, cx: &mut Context<Self>) {
        if self.noting() {
            return;
        }
        let opening = cx.spawn(async move |this, cx| {
            // Opening the camera blocks until it gives its first picture.
            let opened = cx
                .background_spawn(async move { NoteRecorder::start(None) })
                .await;
            let _ = this.update(cx, |this, cx| this.note_opened(opened, cx));
        });
        self.noting.state = Some(State::Opening { _opening: opening });
        cx.notify();
    }

    fn note_opened(&mut self, opened: Result<NoteRecorder, NoteError>, cx: &mut Context<Self>) {
        // Thrown away while the camera opened.
        if !matches!(self.noting.state, Some(State::Opening { .. })) {
            return;
        }
        let recorder = match opened {
            Ok(recorder) => recorder,
            Err(error) => {
                self.noting.state = None;
                self.note_failed(&error, cx);
                return;
            }
        };
        let preview = recorder.preview();
        let watching = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let picture = preview.take();
                let going = this.update(cx, |this, cx| this.note_tick(picture, cx));
                if !going.unwrap_or(false) {
                    break;
                }
            }
        });
        self.noting.state = Some(State::Recording(Box::new(Recording {
            recorder,
            picture: None,
            _watching: watching,
        })));
        cx.notify();
    }

    /// Shows the camera's newest `picture`, if any, and sends the note once
    /// it is as long as a note may be. Whether it is still recording.
    fn note_tick(
        &mut self,
        picture: Option<natizap_playback::Picture>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(State::Recording(recording)) = self.noting.state.as_mut() else {
            return false;
        };
        let Recording {
            recorder,
            picture: shown,
            ..
        } = &mut **recording;
        if let Some(picture) = picture
            && let Some(buffer) = RgbaImage::from_raw(picture.width, picture.height, picture.bgra)
        {
            // GPUI's images hold BGRA, whatever the buffer's type says.
            let image = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
            if let Some(old) = shown.replace(image) {
                self.gif_tray.retired.keep(old);
            }
        }
        if recorder.elapsed() >= NOTE_LONGEST {
            self.finish_note(true, cx);
            return false;
        }
        cx.notify();
        true
    }

    /// Throws away the note being recorded, if any: it was for the chat
    /// left behind.
    pub(super) fn discard_note(&mut self, cx: &mut Context<Self>) {
        self.finish_note(false, cx);
    }

    /// Sends the note, or throws it away.
    fn finish_note(&mut self, send: bool, cx: &mut Context<Self>) {
        let Some(state) = self.noting.state.take() else {
            return;
        };
        cx.notify();
        let State::Recording(recording) = state else {
            return;
        };
        let Recording {
            recorder, picture, ..
        } = *recording;
        if let Some(picture) = picture {
            self.gif_tray.retired.keep(picture);
        }
        if !send {
            return;
        }
        match recorder.stop() {
            Ok(take) => {
                let reply = self.replying.take().map(|replying| replying.reply);
                self.log
                    .update(cx, |log, cx| log.send_note(self.pane, take, reply, cx));
            }
            Err(error) => self.note_failed(&error, cx),
        }
    }

    /// Shows a while why the camera or microphone would not record.
    fn note_failed(&mut self, error: &NoteError, cx: &mut Context<Self>) {
        tracing::warn!(%error, "could not record a video note");
        let problem: SharedString = match error {
            NoteError::Microphone(error) => {
                self.mic_failed(error, cx);
                return;
            }
            // The usual cause on Windows and macOS: the system keeps apps
            // from the camera until allowed.
            NoteError::Camera(_) => cx
                .tr(
                    "The camera could not be opened. Check that YAYAChats may use it in \
                     your system's privacy settings.",
                )
                .into(),
            _ => cx.tr("The video message could not be recorded.").into(),
        };
        self.show_problem(problem, cx);
    }

    /// The composer while recording a video note: the user in a circle,
    /// and throw it away, how long it is, send.
    pub(super) fn note_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let (elapsed, picture) = match &self.noting.state {
            Some(State::Recording(recording)) => {
                (recording.recorder.elapsed(), recording.picture.clone())
            }
            _ => (Duration::ZERO, None),
        };
        let seconds = elapsed.as_secs();
        let progress = elapsed.as_secs_f32() / NOTE_LONGEST.as_secs_f32();
        let circle = div()
            .relative()
            .size(px(NOTE_SIDE))
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(theme.deep))
            .map(|circle| match picture {
                Some(picture) => circle.child(round_picture(picture, NOTE_SIDE)),
                None => circle.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Opening the camera…")),
                ),
            })
            .child(ring(progress, NOTE_SIDE, theme.alert));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(circle)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("discard-note")
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Large)
                            .round()
                            .tooltip(cx.tr("Discard"))
                            .on_click(cx.listener(|this, _, _, cx| this.finish_note(false, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(10.0)).rounded_full().bg(rgb(theme.alert)))
                            .child(div().text_color(rgb(theme.text)).child(format!(
                                "{}:{:02} / {}:{:02}",
                                seconds / 60,
                                seconds % 60,
                                NOTE_LONGEST.as_secs() / 60,
                                NOTE_LONGEST.as_secs() % 60
                            )))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(theme.muted))
                                    .child(cx.tr("Recording a video message")),
                            ),
                    )
                    .child(
                        Button::new("send-note")
                            .icon(Icon::Send)
                            .size(ButtonSize::Large)
                            .round()
                            .tooltip(cx.tr("Send"))
                            .on_click(cx.listener(|this, _, _, cx| this.finish_note(true, cx))),
                    ),
            )
    }
}
