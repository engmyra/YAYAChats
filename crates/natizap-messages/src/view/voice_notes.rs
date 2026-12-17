//! Playing voice notes and audio files in their bubbles: play and pause,
//! seeking, speed, and redrawing the bubble while one plays.

use std::time::Duration;

use gpui::{Context, SharedString};

use super::ConversationView;
use crate::items::{Item, MediaView};
use crate::voice::blip;
use natizap_playback::Speed;
use natizap_protocol::ContentKind;

/// The playing voice note as the bar above the tabs shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceBar {
    /// The chat the note came from.
    pub from: Option<SharedString>,
    pub position: Duration,
    pub duration: Option<Duration>,
    /// Share already played, from 0 to 1.
    pub progress: f32,
    pub playing: bool,
    pub loading: bool,
    /// The speed label, as the bubble's pill writes it.
    pub speed: &'static str,
    /// Whether another voice note follows this one.
    pub has_next: bool,
}

/// How often a playing note's bubble is redrawn: often enough for the
/// waveform and clock, far less than every frame.
const VOICE_TICK: Duration = Duration::from_millis(50);

impl ConversationView {
    /// Plays or pauses a voice note or audio file in its bubble.
    pub(crate) fn toggle_voice(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let id = SharedString::from(media.fetch.message_id.clone());
        // One sound at a time: a video note playing stops.
        self.stop_note(cx);
        if self.voices.current_id() != Some(&id) {
            // A new note: capture the voice notes right after it in
            // this chat and where it came from, so the chain and
            // the player bar survive leaving the chat.
            self.voice_queue = self.voice_chain_after(&id, cx);
            self.voice_from = self
                .log
                .read(cx)
                .open_chat(self.pane)
                .map(|chat| chat.title.clone());
        }
        if self.voices.toggle(&id, media.file.as_deref()) {
            let fetch = media.fetch.clone();
            self.log
                .update(cx, |log, cx| log.open_media(fetch, None, cx));
        }
        self.keep_ticking(cx);
    }

    /// The voice notes immediately after `id` in the open chat, in
    /// order, stopping at the first message that is not one: the
    /// chain that follows it when it ends.
    fn voice_chain_after(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> std::collections::VecDeque<MediaView> {
        let items = self.log.read(cx).items(self.pane);
        let mut chain = std::collections::VecDeque::new();
        let mut past = false;
        for item in items {
            let Item::Bubble(bubble) = item else { continue };
            if !past {
                past = bubble.id.as_ref() == id;
                continue;
            }
            match bubble
                .media
                .clone()
                .filter(|media| media.fetch.kind == ContentKind::VoiceMessage)
            {
                Some(media) => chain.push_back(media),
                None => break,
            }
        }
        chain
    }

    /// Plays or pauses a sticker's sound in its bubble, downloading the
    /// sticker and its sound first if either is missing. A click is the
    /// only thing that starts it: stickers never sound on sight.
    pub(crate) fn toggle_sticker_sound(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let id = SharedString::from(media.fetch.message_id.clone());
        // One sound at a time: a video note playing stops.
        self.stop_note(cx);
        // A sticker's sound is not a voice chain: no bar, no next.
        self.voice_queue.clear();
        self.voice_from = None;
        if self.voices.toggle_sticker(&id, media.sound_file.as_deref()) {
            let fetch = media.fetch.clone();
            self.log
                .update(cx, |log, cx| log.open_sticker_sound(fetch, cx));
        }
        self.keep_ticking(cx);
    }

    /// Plays the voice note right after `ended` in the chat, with a blip
    /// between them, as the phone does; nothing when the next message is
    /// not a voice note.
    fn play_next_voice(&mut self, ended: &str, cx: &mut Context<Self>) {
        // A voice message that opens only once is heard to its end once.
        let sealed = self
            .log
            .read(cx)
            .items(self.pane)
            .iter()
            .find_map(|item| match item {
                Item::Bubble(bubble) if bubble.id.as_ref() == ended => bubble.sealed.clone(),
                _ => None,
            });
        if let Some(sealed) = sealed {
            self.log
                .update(cx, |log, cx| log.opened_once(sealed.fetch, cx));
            return;
        }
        // The chain captured when the first note started, so it
        // plays on in order even in another chat now. The queue is
        // put back around the toggle, which would otherwise
        // recapture it from whatever chat is open.
        if let Some(media) = self.voice_queue.pop_front() {
            let rest = std::mem::take(&mut self.voice_queue);
            let from = self.voice_from.clone();
            blip::play();
            self.toggle_voice(&media, cx);
            self.voice_queue = rest;
            self.voice_from = from;
            return;
        }
        self.voice_from = None;
    }

    /// Jumps to `fraction` of the playing note.
    pub(crate) fn seek_voice(&mut self, message_id: &str, fraction: f32, cx: &mut Context<Self>) {
        self.voices.seek(message_id, fraction);
        cx.notify();
    }

    /// Plays voice notes at `speed` from now on.
    pub(crate) fn set_voice_speed(&mut self, speed: Speed, cx: &mut Context<Self>) {
        self.voices.set_speed(speed);
        cx.notify();
    }

    /// Opens or closes the speed menu of `message_id`'s bubble.
    pub(crate) fn toggle_speed_menu(&mut self, message_id: &SharedString, cx: &mut Context<Self>) {
        self.voices.toggle_speed_menu(message_id);
        cx.notify();
    }

    /// What the player bar above the tabs shows, if a voice note
    /// is playing or paused, whichever chat is open.
    pub fn voice_bar(&self) -> Option<VoiceBar> {
        let state = self.voices.peek()?;
        Some(VoiceBar {
            from: self.voice_from.clone(),
            position: state.position,
            duration: state.duration,
            progress: state.progress,
            playing: state.playing,
            loading: state.loading,
            speed: self.voices.speed_label(),
            has_next: !self.voice_queue.is_empty(),
        })
    }

    /// Pauses or resumes the playing voice note, from the bar.
    pub fn voice_bar_toggle(&mut self, cx: &mut Context<Self>) {
        self.voices.toggle_current();
        self.keep_ticking(cx);
    }

    /// Stops the playing voice note and its chain, from the bar.
    pub fn voice_bar_stop(&mut self, cx: &mut Context<Self>) {
        self.voices.stop();
        self.voice_queue.clear();
        self.voice_from = None;
        cx.notify();
    }

    /// Skips to the next voice note in the chain, from the bar.
    pub fn voice_bar_next(&mut self, cx: &mut Context<Self>) {
        if let Some(media) = self.voice_queue.pop_front() {
            let rest = std::mem::take(&mut self.voice_queue);
            let from = self.voice_from.clone();
            self.voices.stop();
            self.toggle_voice(&media, cx);
            self.voice_queue = rest;
            self.voice_from = from;
        }
    }

    /// Jumps to `fraction` of the playing note, from the bar.
    pub fn voice_bar_seek(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.voices.seek_current(fraction);
        cx.notify();
    }

    /// Cycles the voice speed, from the bar.
    pub fn voice_bar_speed(&mut self, cx: &mut Context<Self>) {
        self.voices.cycle_speed();
        cx.notify();
    }

    /// Redraws the playing note until it pauses, stops or ends.
    pub(super) fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.ticking || !self.voices.is_running() {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(VOICE_TICK).await;
                let running = this.update(cx, |view, cx| {
                    cx.notify();
                    if let Some(ended) = view.voices.finished() {
                        view.play_next_voice(&ended, cx);
                    }
                    view.ticking = view.voices.is_running();
                    view.ticking
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}
