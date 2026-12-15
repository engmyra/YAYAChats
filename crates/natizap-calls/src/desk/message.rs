//! Answering a call with a recorded message: when the choice is on
//! and a message file is chosen, an incoming one-to-one call is
//! answered by itself; with the choice off, the ringing call still
//! offers a Reject with message button that answers it the same way by
//! hand. Either way the message is played to the caller in place
//! of the microphone, and the call hangs up once it has played.
//! The microphone itself is never heard: silence goes out before
//! the call is live and after the message, until the hang-up lands.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{AppContext as _, Context, Task};
use natizap_playback::sound_samples;
use natizap_protocol::{Ring, VOICE_FRAME, VOICE_RATE};

use super::{CallDesk, Phase};

/// The longest message played: a longer file is cut here, so a call
/// never stays answered for minutes by mistake.
const LONGEST_SECONDS: usize = 120;
/// Silence after the message before hanging up, in frames, so its
/// last words are not clipped by the hang-up.
const TAIL_FRAMES: usize = (VOICE_RATE as usize / VOICE_FRAME) / 2;
/// How long past the message's own length the call may still be
/// connecting before it is hung up anyway.
const CONNECT_GRACE: Duration = Duration::from_secs(60);

/// A recorded message being played to the caller.
pub(super) struct MessageGoing {
    /// Set once the call is live: only then does the message start,
    /// so none of it is spent while the call connects.
    pub(super) live: Arc<AtomicBool>,
    _watching: Task<()>,
    _giving_up: Task<()>,
}

/// Plays `samples` out in place of the microphone, frame by frame.
struct Player {
    samples: Vec<i16>,
    at: usize,
    tail: usize,
    told_done: bool,
}

impl Player {
    fn new(samples: Vec<i16>) -> Self {
        Self {
            samples,
            at: 0,
            tail: 0,
            told_done: false,
        }
    }

    /// The next frame of `len` samples to send instead of the
    /// microphone's, and whether the message has just finished
    /// (said once). Silence until `live`, silence after the tail.
    fn frame(&mut self, len: usize, live: bool) -> (Vec<i16>, bool) {
        let mut frame = vec![0; len];
        if !live {
            return (frame, false);
        }
        if self.at < self.samples.len() {
            let take = len.min(self.samples.len() - self.at);
            frame[..take].copy_from_slice(&self.samples[self.at..self.at + take]);
            self.at += take;
            return (frame, false);
        }
        if self.tail < TAIL_FRAMES {
            self.tail += 1;
            if self.tail == TAIL_FRAMES && !self.told_done {
                self.told_done = true;
                return (frame, true);
            }
        }
        (frame, false)
    }
}

impl CallDesk {
    /// Whether incoming calls are answered with the recorded message.
    #[must_use]
    pub fn recorded_message(&self) -> bool {
        self.choices.recorded_message
    }

    /// The message file chosen, if any.
    #[must_use]
    pub fn recorded_message_file(&self) -> Option<&Path> {
        self.choices.recorded_message_file.as_deref()
    }

    /// Where a message recorded in the settings is kept: beside the
    /// call settings, in the account's own folder.
    #[must_use]
    pub fn recorded_message_home(&self) -> PathBuf {
        self.settings.with_file_name("call-message.ogg")
    }

    /// Turns answering with the recorded message on or off.
    pub fn set_recorded_message(&mut self, on: bool, cx: &mut Context<Self>) {
        self.choices.recorded_message = on;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Keeps `file` as the message played, or none. A file kept
    /// joins the list to choose from; none only stops playing,
    /// the list stays.
    pub fn set_recorded_message_file(&mut self, file: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(file) = &file
            && !self.choices.recorded_message_files.contains(file)
        {
            self.choices.recorded_message_files.push(file.clone());
        }
        self.choices.recorded_message_file = file;
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Every message file kept to choose from: custom audio files
    /// picked and ones recorded in the settings.
    #[must_use]
    pub fn recorded_message_files(&self) -> &[PathBuf] {
        &self.choices.recorded_message_files
    }

    /// Adds custom audio `files` to the list, playing the first
    /// one added. Files already kept are not added twice.
    pub fn add_recorded_message_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut first = None;
        for file in files {
            if !self.choices.recorded_message_files.contains(&file) {
                first.get_or_insert_with(|| file.clone());
                self.choices.recorded_message_files.push(file);
            }
        }
        if let Some(first) = first {
            self.choices.recorded_message_file = Some(first);
        }
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Takes `file` off the list; when it was the one played, the
    /// next kept file plays instead, or none when the list ends.
    /// The file itself is not deleted.
    pub fn remove_recorded_message_file(&mut self, file: &Path, cx: &mut Context<Self>) {
        self.choices
            .recorded_message_files
            .retain(|kept| kept != file);
        if self.choices.recorded_message_file.as_deref() == Some(file) {
            self.choices.recorded_message_file =
                self.choices.recorded_message_files.first().cloned();
        }
        self.choices.write(self.settings.clone(), cx);
        cx.notify();
    }

    /// Whether the ringing call can be answered with the recorded
    /// message by hand: a file is chosen and it is one-to-one (a
    /// group never hears it). The automatic choice being off does
    /// not hide the button.
    #[must_use]
    pub fn message_answerable(&self) -> bool {
        self.choices.recorded_message_file.is_some()
            && self.rings.first().is_some_and(|ring| ring.group.is_none())
    }

    /// Answers the call ringing longest with the recorded message,
    /// whether or not automatic answering is on: the message
    /// plays, then the call hangs up. A file that cannot be read
    /// leaves the call ringing, to answer or decline as usual.
    pub fn answer_with_message(&mut self, cx: &mut Context<Self>) {
        let Some(ring) = self.rings.first().cloned() else {
            return;
        };
        self.answer_message(ring, true, cx);
    }

    /// Whether `ring` is answered with the recorded message: a
    /// file is chosen, it is one-to-one (a group never hears it),
    /// and either the automatic choice is on with no call under
    /// way to interrupt, or the user pressed the button
    /// (`by_hand`), which ends a call under way as Answer does.
    fn message_wanted(&self, ring: &Ring, by_hand: bool) -> Option<PathBuf> {
        if (!by_hand && !self.choices.recorded_message) || ring.group.is_some() {
            return None;
        }
        if !by_hand
            && self
                .call
                .as_ref()
                .is_some_and(|call| !matches!(call.phase, Phase::Ended(_)))
        {
            return None;
        }
        self.choices.recorded_message_file.clone()
    }

    /// Answers `ring` with the recorded message once its file is
    /// read, if it still rings then. A file that cannot be read
    /// leaves the call ringing as usual, for the user to answer.
    pub(super) fn auto_answer_message(&mut self, ring: Ring, cx: &mut Context<Self>) {
        self.answer_message(ring, false, cx);
    }

    /// Answers `ring` with the recorded message once its file is
    /// read, if it still rings then.
    fn answer_message(&mut self, ring: Ring, by_hand: bool, cx: &mut Context<Self>) {
        let Some(file) = self.message_wanted(&ring, by_hand) else {
            return;
        };
        tracing::info!("answering with the recorded message");
        let reading = cx.background_spawn(async move {
            sound_samples(&file, VOICE_RATE).map(|samples| {
                samples
                    .into_iter()
                    .take(VOICE_RATE as usize * LONGEST_SECONDS)
                    .map(to_i16)
                    .collect::<Vec<i16>>()
            })
        });
        cx.spawn(async move |this, cx| {
            let samples = match reading.await {
                Ok(samples) if !samples.is_empty() => samples,
                Ok(_) => {
                    tracing::warn!("the recorded message is empty: the call rings as usual");
                    return;
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "could not read the recorded message: the call rings as usual"
                    );
                    return;
                }
            };
            let _ = this.update(cx, |desk, cx| {
                // Still ringing, still wanted, nothing else under way.
                if desk.rings.iter().any(|other| other.id == ring.id)
                    && desk.message_wanted(&ring, by_hand).is_some()
                {
                    desk.answer_ring(ring, Some(samples), cx);
                }
            });
        })
        .detach();
    }

    /// Starts watching call `serial`'s message: hangs up once it
    /// has played, or once it has waited far past its length to
    /// connect. The player sends into `done` when it finishes.
    pub(super) fn watch_message(
        &self,
        serial: u64,
        samples: usize,
        done: async_channel::Receiver<()>,
        cx: &mut Context<Self>,
    ) -> MessageGoing {
        let watching = cx.spawn(async move |this, cx| {
            if done.recv().await.is_ok() {
                let _ = this.update(cx, |desk, cx| {
                    if desk
                        .call
                        .as_ref()
                        .is_some_and(|call| call.serial == serial && call.message.is_some())
                    {
                        tracing::info!("recorded message played: hanging up");
                        desk.hang_up(cx);
                    }
                });
            }
        });
        let length = Duration::from_secs(samples as u64 / u64::from(VOICE_RATE) + 1);
        let timer = cx.background_executor().timer(length + CONNECT_GRACE);
        let giving_up = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |desk, cx| {
                if desk
                    .call
                    .as_ref()
                    .is_some_and(|call| call.serial == serial && call.message.is_some())
                {
                    tracing::warn!("recorded message never played out: hanging up");
                    desk.hang_up(cx);
                }
            });
        });
        MessageGoing {
            live: Arc::new(AtomicBool::new(false)),
            _watching: watching,
            _giving_up: giving_up,
        }
    }
}

/// `microphone` with the message in its place: a thread takes each
/// microphone frame and sends the player's frame of the same length
/// instead, so the call's own pacing carries the message. It ends
/// when either end closes.
pub(super) fn play_instead(
    microphone: async_channel::Receiver<Vec<i16>>,
    samples: Vec<i16>,
    live: Arc<AtomicBool>,
    done: async_channel::Sender<()>,
) -> async_channel::Receiver<Vec<i16>> {
    let (sender, receiver) = async_channel::bounded(2);
    std::thread::Builder::new()
        .name("natizap-call-message".into())
        .spawn(move || {
            let mut player = Player::new(samples);
            while let Ok(frame) = microphone.recv_blocking() {
                let (out, finished) = player.frame(frame.len(), live.load(Ordering::Relaxed));
                if sender.send_blocking(out).is_err() {
                    return;
                }
                if finished {
                    let _ = done.try_send(());
                }
            }
        })
        .map_err(|error| tracing::warn!(%error, "could not start the recorded message"))
        .ok();
    receiver
}

/// An `f32` sample as the call takes it.
#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped to the i16 range first"
)]
fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

#[cfg(test)]
mod tests {
    use super::{Player, TAIL_FRAMES};

    #[test]
    fn silence_until_live_then_the_message_then_done_once() {
        let mut player = Player::new(vec![1, 2, 3, 4, 5]);
        // Not live: silence, and nothing of the message is spent.
        assert_eq!(player.frame(2, false), (vec![0, 0], false));
        assert_eq!(player.frame(2, true), (vec![1, 2], false));
        assert_eq!(player.frame(2, true), (vec![3, 4], false));
        // The last piece is padded with silence.
        assert_eq!(player.frame(2, true), (vec![5, 0], false));
        let mut done = 0;
        for _ in 0..TAIL_FRAMES + 3 {
            let (frame, finished) = player.frame(2, true);
            assert_eq!(frame, vec![0, 0]);
            done += usize::from(finished);
        }
        assert_eq!(done, 1);
    }
}
