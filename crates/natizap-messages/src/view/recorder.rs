//! Recording a voice note from the composer: the send button turns into a
//! microphone while there is nothing to send.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Div, SharedString, Window, div, px, rgb, svg};
use natizap_playback::{Clip, Heard, RecordError, Recorder};
use natizap_protocol::ChatId;
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, Button, ButtonSize, ButtonVariant, Icon};

use super::{ConversationView, RecordingReturnRequested};

/// How often the recording's clock and waveform are redrawn: a
/// bar a tenth of a second, as [`Recorder::wave`] hands them.
const TICK: Duration = Duration::from_millis(100);
/// Bars in the recording bar's live waveform.
const WAVE_BARS: usize = 36;
/// The rate the recorded note is played back at, for the listen before
/// it is sent.
const PLAYBACK_RATE: u32 = 48_000;
/// How long the reason the microphone would not record stays shown.
const PROBLEM_SHOWN: Duration = Duration::from_secs(8);
/// How long the copied confirmation stays shown.
const COPIED_SHOWN: Duration = Duration::from_secs(2);

/// Whether leaving `left` for `opened` asks keep or discard:
/// only while a recording is actively under way for `left`
/// (fix427). A kept voice draft is not passed here at all, so
/// leaving its chat, and every later leave, stays silent; its
/// preview shows again only in its own chat.
pub(super) fn leaving_prompts(
    active_recording: Option<&ChatId>,
    left: &ChatId,
    opened: Option<&ChatId>,
) -> bool {
    active_recording.is_some_and(|recording| recording == left)
        && opened.is_none_or(|opened| opened != left)
}

impl ConversationView {
    /// Send while there is text, else a microphone that starts recording.
    pub(super) fn send_or_record(&self, cx: &mut Context<Self>) -> Button {
        if self.composer.read(cx).text().trim().is_empty() {
            Button::new("record")
                .icon(Icon::Mic)
                .size(ButtonSize::Large)
                .round()
                .tooltip(cx.tr("Record a voice message"))
                .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx)))
        } else {
            Button::new("send")
                .icon(Icon::Send)
                .size(ButtonSize::Large)
                .round()
                .tooltip(cx.tr("Send"))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        }
    }

    /// Whether a voice note is being recorded.
    pub(super) fn recording(&self) -> bool {
        self.recorder.is_some()
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        // The chat the note is for is the one open now, not the one open
        // when Send is pressed (fix353a).
        let Some(chat) = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map(|open| open.id.clone())
        else {
            return;
        };
        // A kept voice draft waits in another chat (fix419):
        // recording here would throw it away when this note is
        // kept, so say so instead of losing it silently.
        if self
            .pending_voice
            .as_ref()
            .is_some_and(|pending| pending.chat != chat)
        {
            self.show_problem(
                cx.tr("A kept voice note waits in its chat. Send or discard it there first.")
                    .into(),
                cx,
            );
            return;
        }
        match Recorder::start() {
            Ok(recorder) => {
                self.recorder = Some(recorder);
                self.recording_for = Some(chat);
                self.pending_voice = None;
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(TICK).await;
                        let recording = this.update(cx, |this, cx| {
                            cx.notify();
                            this.recording()
                        });
                        if !recording.unwrap_or(false) {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => self.mic_failed(&error, cx),
        }
        cx.notify();
    }

    /// Shows a while why the microphone would not record.
    pub(super) fn mic_failed(&mut self, error: &RecordError, cx: &mut Context<Self>) {
        tracing::warn!(%error, "could not record");
        let problem: SharedString = match error {
            RecordError::NoMicrophone => cx.tr("No microphone was found.").into(),
            // The usual cause on Windows and macOS: the system keeps apps
            // from the microphone until allowed.
            _ => cx
                .tr(
                    "The microphone could not be opened. Check that YAYAChats may use it in \
                     your system's privacy settings.",
                )
                .into(),
        };
        self.show_problem(problem, cx);
    }

    /// Shows `problem` a while above the composer: why the microphone or
    /// the camera would not record.
    pub(super) fn show_problem(&mut self, problem: SharedString, cx: &mut Context<Self>) {
        self.mic_problem = Some(problem.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROBLEM_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                if this.mic_problem.as_ref() == Some(&problem) {
                    this.mic_problem = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Confirms a bubble's text or caption reached the clipboard,
    /// shown a while above the composer.
    pub(crate) fn show_copied(&mut self, cx: &mut Context<Self>) {
        self.copied = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Why the microphone or the camera would not record, while it is
    /// shown; else the copied confirmation, while it is.
    pub(super) fn mic_problem(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = *cx.theme();
        if self.mic_problem.is_none() && self.copied {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(
                        svg()
                            .path(Icon::Check.path())
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(cx.tr("Copied")),
            );
        }
        let problem = self.mic_problem.clone()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.0))
                .text_color(rgb(theme.alert))
                .child(
                    svg()
                        .path(Icon::MicOff.path())
                        .size(px(14.0))
                        .flex_none()
                        .text_color(rgb(theme.alert)),
                )
                .child(problem),
        )
    }

    /// Pauses the recording (fix428): the clock stops and
    /// nothing more is heard until it resumes, appending to
    /// the same note.
    fn pause_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recorder) = self.recorder.as_ref() {
            recorder.pause();
        }
        cx.notify();
    }

    /// Resumes a paused recording (fix428), stopping any
    /// listen-so-far first so it does not talk over the note.
    fn resume_recording(&mut self, cx: &mut Context<Self>) {
        self.paused_listen = None;
        if let Some(recorder) = self.recorder.as_ref() {
            recorder.resume();
        }
        cx.notify();
    }

    /// Plays what a paused recording has heard so far, or
    /// stops it while it plays (fix428). The recording itself
    /// stays paused and untouched.
    fn listen_paused(&mut self, cx: &mut Context<Self>) {
        if self.paused_listen.take().is_some() {
            cx.notify();
            return;
        }
        let Some(samples) = self
            .recorder
            .as_ref()
            .filter(|recorder| recorder.paused())
            .map(|recorder| recorder.heard().samples_at(PLAYBACK_RATE))
        else {
            return;
        };
        match Clip::play(&samples, PLAYBACK_RATE) {
            Ok(clip) => {
                let length = clip.length();
                self.paused_listen = Some(clip);
                self.paused_listen_round += 1;
                let round = self.paused_listen_round;
                // The button goes back to Play when the sound
                // ends, unless a later listen replaced it.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(length).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.paused_listen_round == round {
                            this.paused_listen = None;
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(error) => {
                tracing::warn!(%error, "could not play the paused recording back");
                self.show_problem(cx.tr("The recording could not be played.").into(), cx);
            }
        }
        cx.notify();
    }

    fn finish_recording(&mut self, send: bool, cx: &mut Context<Self>) {
        self.paused_listen = None;
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        let chat = self.recording_for.take();
        if send && let Some(chat) = chat {
            let heard = recorder.stop();
            let peaks = heard.peaks(WAVE_BARS);
            let length = heard.length();
            self.pending_voice = Some(PendingVoice {
                chat,
                heard,
                length,
                peaks,
                playing: None,
            });
        }
        cx.notify();
    }

    /// Whether a recorded note waits to be listened to and sent
    /// in the chat on screen: a note kept on leaving its chat
    /// (fix419) waits there, not over every other chat's
    /// composer, and shows again on returning.
    pub(super) fn pending_voice(&self) -> bool {
        self.pending_voice.as_ref().is_some_and(|pending| {
            self.shown_chat
                .as_ref()
                .is_some_and(|shown| shown.as_str() == pending.chat.as_str())
        })
    }

    /// Keep, on leaving the recording's chat (fix419): stop it
    /// into that chat's voice draft, to listen to and send on
    /// returning there. A note already recorded stays as it is.
    fn keep_recording(&mut self, cx: &mut Context<Self>) {
        self.recording_prompt = None;
        if self.recorder.is_some() {
            self.finish_recording(true, cx);
        }
        cx.notify();
    }

    /// Discard, on leaving the recording's chat (fix419): the
    /// recording only goes; nothing else in either chat moves.
    fn discard_recording(&mut self, cx: &mut Context<Self>) {
        self.recording_prompt = None;
        if self.recorder.is_some() {
            self.finish_recording(false, cx);
        } else {
            self.pending_voice = None;
        }
        cx.notify();
    }

    /// Backing out of the recording question (fix419): return
    /// to the recording's chat, the recording still under way.
    pub(super) fn stay_with_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.recording_prompt.take() {
            cx.emit(RecordingReturnRequested { chat });
        }
        cx.notify();
    }

    /// The keep-or-discard question over the chat moved to
    /// while a recording was under way in the one left (fix419).
    pub(super) fn recording_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let left = self.recording_prompt.as_ref()?;
        let view = cx.weak_entity();
        let stay = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| view.stay_with_recording(cx));
            }
        };
        let mut dialog =
            AlertDialog::new(cx.tr("Keep this recording?"), stay.clone()).description(format!(
                "{} {}",
                cx.tr("You left the chat this voice note is for:"),
                left.title
            ));
        dialog = dialog.action(cx.tr("Stay"), ButtonVariant::Ghost, stay);
        {
            let view = view.clone();
            dialog = dialog.action(cx.tr("Discard"), ButtonVariant::Danger, move |_, cx| {
                let _ = view.update(cx, |view, cx| view.discard_recording(cx));
            });
        }
        dialog = dialog.action(cx.tr("Keep"), ButtonVariant::Primary, move |_, cx| {
            let _ = view.update(cx, |view, cx| view.keep_recording(cx));
        });
        Some(dialog)
    }

    /// Plays the recorded note back, or stops it while it plays.
    fn listen_voice(&mut self, cx: &mut Context<Self>) {
        if self
            .pending_voice
            .as_mut()
            .and_then(|pending| pending.playing.take())
            .is_some()
        {
            cx.notify();
            return;
        }
        let Some(samples) = self
            .pending_voice
            .as_ref()
            .map(|pending| pending.heard.samples_at(PLAYBACK_RATE))
        else {
            return;
        };
        match Clip::play(&samples, PLAYBACK_RATE) {
            Ok(clip) => {
                let length = clip.length();
                if let Some(pending) = self.pending_voice.as_mut() {
                    pending.playing = Some(clip);
                }
                // The button goes back to Play when the sound ends.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(length).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(pending) = this.pending_voice.as_mut() {
                            pending.playing = None;
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(error) => {
                tracing::warn!(%error, "could not play the recording back");
                self.show_problem(cx.tr("The recording could not be played.").into(), cx);
            }
        }
        cx.notify();
    }

    /// Sends the recorded note to the chat it was recorded for.
    fn send_voice(&mut self, cx: &mut Context<Self>) {
        let Some(PendingVoice { chat, heard, .. }) = self.pending_voice.take() else {
            return;
        };
        let reply = self.replying.take().map(|replying| replying.reply);
        self.log
            .update(cx, |log, cx| log.send_voice_to(chat, heard, reply, cx));
        cx.notify();
    }

    /// The composer while recording: throw it away, the red dot
    /// and clock, the voice walking as a voice note's bars — the
    /// sign the microphone really hears it, resting as dots in
    /// silence — pause, and send. While paused (fix428) the dot
    /// rests grey and the clock stands still: listen to what
    /// was heard so far, resume appending to the same note, or
    /// send it to the preview as it stands.
    pub(super) fn recording_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let paused = self
            .recorder
            .as_ref()
            .is_some_and(|recorder| recorder.paused());
        let seconds = self
            .recorder
            .as_ref()
            .map_or(0, |recorder| recorder.elapsed().as_secs());
        let wave = self
            .recorder
            .as_ref()
            .map_or_else(|| vec![0.0; WAVE_BARS], |recorder| recorder.wave(WAVE_BARS));
        let listening = self.paused_listen.is_some();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                Button::new("discard-recording")
                    .icon(Icon::Trash)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Discard"))
                    .on_click(cx.listener(|this, _, _, cx| this.finish_recording(false, cx))),
            )
            .when(paused, |bar| {
                bar.child(
                    Button::new("listen-paused")
                        .icon(if listening { Icon::Pause } else { Icon::Play })
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Large)
                        .round()
                        .tooltip(cx.tr("Listen so far"))
                        .on_click(cx.listener(|this, _, _, cx| this.listen_paused(cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(10.0)).rounded_full().bg(rgb(if paused {
                        theme.muted
                    } else {
                        theme.alert
                    })))
                    .child(div().text_color(rgb(theme.text)).child(format!(
                        "{}:{:02}",
                        seconds / 60,
                        seconds % 60
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .h(px(24.0))
                            .children(wave.iter().map(|level| {
                                div()
                                    .w(px(3.0))
                                    .h(px(wave_bar_height(*level)))
                                    .rounded(px(1.5))
                                    .bg(rgb(if *level >= 0.02 {
                                        theme.mint
                                    } else {
                                        theme.line
                                    }))
                            })),
                    ),
            )
            .child(if paused {
                Button::new("resume-recording")
                    .icon(Icon::Mic)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Resume recording"))
                    .on_click(cx.listener(|this, _, _, cx| this.resume_recording(cx)))
            } else {
                Button::new("pause-recording")
                    .icon(Icon::Pause)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Pause"))
                    .on_click(cx.listener(|this, _, _, cx| this.pause_recording(cx)))
            })
            .child(
                Button::new("send-recording")
                    .icon(Icon::Send)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Stop and listen before sending"))
                    .on_click(cx.listener(|this, _, _, cx| this.finish_recording(true, cx))),
            )
    }

    /// The composer while a recorded note waits: throw it away, play it
    /// back, its length and waveform, and send it to the chat it was
    /// recorded for.
    pub(super) fn voice_preview_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let Some(pending) = self.pending_voice.as_ref() else {
            return div();
        };
        let playing = pending.playing.is_some();
        let seconds = pending.length.as_secs();
        let peaks = pending.peaks.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                Button::new("discard-voice")
                    .icon(Icon::Trash)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Discard"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_voice = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("listen-voice")
                    .icon(if playing { Icon::Pause } else { Icon::Play })
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Listen"))
                    .on_click(cx.listener(|this, _, _, cx| this.listen_voice(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(rgb(theme.text)).child(format!(
                        "{}:{:02}",
                        seconds / 60,
                        seconds % 60
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .h(px(24.0))
                            .children(peaks.iter().map(|level| {
                                div()
                                    .w(px(3.0))
                                    .h(px(wave_bar_height(*level)))
                                    .rounded(px(1.5))
                                    .bg(rgb(if *level >= 0.02 {
                                        theme.mint
                                    } else {
                                        theme.line
                                    }))
                            })),
                    ),
            )
            .child(
                Button::new("send-voice")
                    .icon(Icon::Send)
                    .size(ButtonSize::Large)
                    .round()
                    .tooltip(cx.tr("Send"))
                    .on_click(cx.listener(|this, _, _, cx| this.send_voice(cx))),
            )
    }
}

/// A voice note recorded and waiting for Send: its sound, listened to
/// first, and the chat it belongs to — the one open when the recording
/// started, which need not be the one open now (fix353a).
#[derive(Debug)]
pub(super) struct PendingVoice {
    /// The chat the note goes to.
    chat: ChatId,
    /// What the microphone heard.
    heard: Heard,
    /// How long it plays.
    length: Duration,
    /// Its peaks, oldest first, as the bar draws them.
    peaks: Vec<f32>,
    /// The preview playing, while it is; dropping it stops it.
    playing: Option<Clip>,
}

/// How tall a waveform bar for peak `level`, as a share of full
/// scale, stands: read on a decibel scale from -45 dBFS, so quiet
/// speech still raises bars and only a shout fills the strip.
/// Silence is a dot.
fn wave_bar_height(level: f32) -> f32 {
    if level <= 0.0 {
        return 3.0;
    }
    let decibels = 20.0 * level.min(1.0).log10();
    let share = ((decibels + 45.0) / 45.0).clamp(0.0, 1.0);
    3.0 + share * 21.0
}

#[cfg(test)]
mod tests {
    use super::{leaving_prompts, wave_bar_height};
    use natizap_protocol::ChatId;

    #[test]
    fn only_leaving_an_active_recording_asks() {
        let home = ChatId::new("1@s.whatsapp.net");
        let away = ChatId::new("2@s.whatsapp.net");
        // Actively recording for the chat left: ask.
        assert!(leaving_prompts(Some(&home), &home, Some(&away)));
        assert!(leaving_prompts(Some(&home), &home, None));
        // A kept draft means no active recording: never ask,
        // however often its chat is left (fix427).
        assert!(!leaving_prompts(None, &home, Some(&away)));
        assert!(!leaving_prompts(None, &home, None));
        // Recording for another chat, or staying put: no ask.
        assert!(!leaving_prompts(Some(&away), &home, Some(&away)));
        assert!(!leaving_prompts(Some(&home), &home, Some(&home)));
    }

    #[test]
    fn the_bars_rise_with_the_voice_and_rest_as_dots() {
        assert!((wave_bar_height(0.0) - 3.0).abs() < f32::EPSILON);
        assert!(wave_bar_height(0.002) < 6.0);
        assert!((12.0..18.0).contains(&wave_bar_height(0.1)));
        assert!((wave_bar_height(1.0) - 24.0).abs() < f32::EPSILON);
    }
}
