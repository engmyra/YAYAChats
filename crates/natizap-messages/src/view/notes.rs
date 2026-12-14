//! Video notes playing inside their round bubble, with their sound: one at
//! a time, as voice notes play, started and paused by a click.

use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, RenderImage, SharedString, Task};
use image::{Frame, RgbaImage};
use natizap_playback::Playback;

use super::ConversationView;
use crate::items::MediaView;

/// How often a playing note looks for its next picture and redraws its
/// ring: video notes are recorded at about fifteen pictures a second.
const TICK: Duration = Duration::from_millis(40);

/// The video note playing in the open chat, if any.
#[derive(Default)]
pub(super) struct Notes {
    playing: Option<Playing>,
}

impl std::fmt::Debug for Notes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notes")
            .field("playing", &self.playing.as_ref().map(|playing| &playing.id))
            .finish()
    }
}

struct Playing {
    id: SharedString,
    playback: Playback,
    picture: Option<Arc<RenderImage>>,
    paused: bool,
    _ticking: Task<()>,
}

/// How a playing note is drawn.
#[derive(Clone)]
pub(crate) struct NoteShown {
    /// The picture due now, once the first is decoded.
    pub(crate) picture: Option<Arc<RenderImage>>,
    /// How far it has played, from 0 to 1.
    pub(crate) progress: f32,
    /// Paused by the user.
    pub(crate) paused: bool,
}

impl ConversationView {
    /// Plays the video note `media`, pauses it while it plays, or resumes
    /// it; one not downloaded yet is fetched first.
    pub(crate) fn toggle_note(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let id = SharedString::from(media.fetch.message_id.clone());
        if let Some(playing) = self
            .notes
            .playing
            .as_mut()
            .filter(|playing| playing.id == id)
        {
            playing.paused = !playing.paused;
            playing.playback.set_paused(playing.paused);
            cx.notify();
            return;
        }
        let Some(file) = media.file.clone().filter(|file| file.exists()) else {
            let fetch = media.fetch.clone();
            self.log.update(cx, |log, cx| log.download_press(fetch, cx));
            return;
        };
        // One sound at a time: a voice note or another video note playing
        // stops.
        self.voices.stop();
        self.stop_note(cx);
        let ticking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, Self::advance_note).is_err() {
                    break;
                }
            }
        });
        self.notes.playing = Some(Playing {
            id,
            playback: Playback::start(&file),
            picture: None,
            paused: false,
            _ticking: ticking,
        });
        cx.notify();
    }

    /// How the note of message `id` is drawn, while it plays.
    pub(crate) fn note_shown(&self, id: &str) -> Option<NoteShown> {
        let playing = self
            .notes
            .playing
            .as_ref()
            .filter(|playing| playing.id == id)?;
        let total = playing
            .playback
            .status()
            .duration
            .filter(|total| !total.is_zero());
        let progress = total.map_or(0.0, |total| {
            (playing.playback.position().as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
        });
        Some(NoteShown {
            picture: playing.picture.clone(),
            progress,
            paused: playing.paused,
        })
    }

    /// Stops the note playing, if any.
    pub(super) fn stop_note(&mut self, cx: &mut Context<Self>) {
        if let Some(mut playing) = self.notes.playing.take() {
            if let Some(picture) = playing.picture.take() {
                self.gif_tray.retired.keep(picture);
            }
            cx.notify();
        }
    }

    /// Shows the playing note's picture whose time has come; a note that
    /// ended or failed stops, back to its still.
    fn advance_note(&mut self, cx: &mut Context<Self>) {
        let Some(playing) = self.notes.playing.as_mut() else {
            return;
        };
        let status = playing.playback.status();
        if status.ended || status.error.is_some() {
            if let Some(error) = status.error {
                tracing::warn!(%error, "could not play a video note");
            }
            self.stop_note(cx);
            return;
        }
        if playing.paused {
            return;
        }
        if let Some(picture) = playing.playback.due_picture()
            && let Some(buffer) = RgbaImage::from_raw(picture.width, picture.height, picture.bgra)
        {
            // GPUI's images hold BGRA, whatever the buffer's type says.
            let shown = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
            if let Some(old) = playing.picture.replace(shown) {
                self.gif_tray.retired.keep(old);
            }
        }
        // The ring moves on even between pictures.
        cx.notify();
    }
}
