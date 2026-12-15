//! A call's video on this side: the other end's pictures, the camera while
//! it is on, and turning a voice call into a video call either way.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{AppContext as _, Context, Entity, Task};
use natizap_playback::{
    AccessUnits, Camera, Inset, ScreenShare, VideoError, VideoFeed, decode_video,
};
use natizap_protocol::Video;

use super::lifecycle::logged;
use super::sharing::{ShareChoices, Sharing};
use super::{CallDesk, Going};
use crate::screen::Screen;

/// Pictures the camera made waiting for the call before new ones are
/// dropped.
const SENT_BACKLOG: usize = 4;

/// Whether the camera shows the user to the other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraState {
    /// Off: the other end is told so.
    Off,
    /// Being opened.
    Opening,
    /// On.
    On,
    /// There is no camera, or it would not open.
    Missing,
}

/// Whether the call sends the user's pictures, as the other end was
/// last told. Choosing a screen to share tells them nothing: until a
/// share (or the camera) actually starts, they keep the profile
/// picture, never a stale last frame or a white flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sending {
    /// Never told: the call is still a voice call to the other end,
    /// so pictures begin with a video upgrade, not a resume.
    NotYet,
    /// Told pictures are coming, from the camera or the screen.
    Now,
    /// Told pictures stopped: they come back with a resume.
    Stopped,
}

/// How pictures begin, for the verb the other end is told with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BeginSending {
    /// A voice call becomes a video call.
    Upgrade,
    /// Pictures resume in a call that is already a video call.
    Resume,
}

impl Sending {
    /// Pictures begin: how, or none while they already flow.
    pub(super) fn begin(&mut self) -> Option<BeginSending> {
        let how = match self {
            Self::NotYet => BeginSending::Upgrade,
            Self::Stopped => BeginSending::Resume,
            Self::Now => return None,
        };
        *self = Self::Now;
        Some(how)
    }

    /// Pictures stop: whether the other end must be told. One never
    /// told is told nothing, so cancelling a share that never started
    /// cannot flash them off the profile picture and back.
    pub(super) fn stop(&mut self) -> bool {
        if *self == Self::Now {
            *self = Self::Stopped;
            true
        } else {
            false
        }
    }
}

/// A call's video, from the moment the call has it.
pub(super) struct CallVideo {
    pub(super) remote: Entity<Screen>,
    /// The feeds behind the screens, kept so a call recording can
    /// tap the pictures themselves, not only watch them drawn.
    pub(super) remote_feed: VideoFeed,
    pub(super) preview_feed: Option<VideoFeed>,
    pub(super) shared_feed: Option<VideoFeed>,
    pub(super) preview: Option<Entity<Screen>>,
    pub(super) camera: CameraState,
    /// The open camera, while it is on.
    open: Option<Camera>,
    /// The call's own end of the pictures sent, fed by the camera, or by
    /// the shared screen with the camera in its corner.
    pub(super) sent: async_channel::Sender<Vec<u8>>,
    feeding: Option<Task<()>>,
    /// Where the camera lends its pictures to the shared screen.
    pub(super) inset: Inset,
    /// Whether the screen is shared.
    pub(super) sharing: Sharing,
    /// The screen shared, while it is, what feeds the call from it, and
    /// what the user sees of it.
    pub(super) shared: Option<ScreenShare>,
    pub(super) screen_feeding: Option<Task<()>>,
    pub(super) shared_preview: Option<Entity<Screen>>,
    /// What natizap's dialog offers to share, while it asks.
    pub(super) choices: Option<ShareChoices>,
    /// Where the other end's pictures go, to hand the call again when the
    /// camera comes back on.
    screen: AccessUnits,
    /// Whether the call sends the other end pictures, as they were
    /// last told.
    pub(super) sending: Sending,
    /// Which attempt at sharing is current: cancelling and pressing
    /// share again must not let the first attempt's capture, picker
    /// pictures or telling finish into the second and show the last
    /// window again.
    pub(super) share_attempt: u64,
    /// Whether the other end was told the pictures are the screen.
    /// A one-to-one call has no such telling, and a voice call's
    /// upgrade is answered after the share starts, so this can lag
    /// the pictures; it is told again when the other end's video
    /// comes on.
    pub(super) share_told: bool,
    /// Whether the other end's camera is on, as they last said.
    pub(super) peer_on: bool,
}

impl CallVideo {
    /// A call's video, with the ends the call takes.
    fn new(cx: &mut Context<CallDesk>) -> Result<(Self, Video), VideoError> {
        let (feed, screen) = decode_video()?;
        let remote_feed = feed.clone();
        let remote = cx.new(|cx| Screen::new(feed, cx));
        cx.observe(&remote, |_, _, cx| cx.notify()).detach();
        let (sent, camera) = async_channel::bounded(SENT_BACKLOG);
        Ok((
            Self {
                remote,
                remote_feed,
                preview_feed: None,
                shared_feed: None,
                preview: None,
                camera: CameraState::Off,
                open: None,
                sent,
                feeding: None,
                inset: Inset::default(),
                sharing: Sharing::Off,
                shared: None,
                screen_feeding: None,
                shared_preview: None,
                choices: None,
                screen: screen.clone(),
                sending: Sending::Now,
                share_attempt: 0,
                share_told: false,
                peer_on: true,
            },
            Video { camera, screen },
        ))
    }

    /// Asks the other end's next picture from the camera to be a keyframe.
    pub(super) fn keyframe_wanted(&self) {
        if let Some(camera) = &self.open {
            camera.request_keyframe();
        }
        if let Some(shared) = &self.shared {
            shared.request_keyframe();
        }
    }

    /// Fresh ends for the call to send the camera through again.
    pub(super) fn fresh_ends(&mut self) -> Video {
        let (sent, camera) = async_channel::bounded(SENT_BACKLOG);
        self.sent = sent;
        Video {
            camera,
            screen: self.screen.clone(),
        }
    }

    fn camera_off(&mut self) {
        self.open = None;
        self.feeding = None;
        self.preview = None;
        self.preview_feed = None;
        self.camera = CameraState::Off;
    }
}

impl CallDesk {
    /// The video a new call takes: made, with its camera opening.
    pub(super) fn video_for_call(cx: &mut Context<Self>) -> Option<(CallVideo, Video)> {
        match CallVideo::new(cx) {
            Ok(made) => Some(made),
            Err(error) => {
                tracing::warn!(%error, "the call goes on without video");
                None
            }
        }
    }

    /// Turns the camera on or off. A voice call becomes a video call,
    /// asking the other end to turn theirs on too.
    pub fn toggle_camera(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let Going::Live(live) = &call.going else {
            return;
        };
        let live = live.clone();
        match call.video.as_mut() {
            Some(video) if matches!(video.camera, CameraState::On | CameraState::Opening) => {
                video.camera_off();
                // The shared screen goes on alone.
                if video.sharing != Sharing::Off {
                    cx.notify();
                    return;
                }
                if !video.sending.stop() {
                    cx.notify();
                    return;
                }
                let stopped = self.protocol.read(cx).stop_video(&live, cx);
                logged(
                    stopped,
                    "could not tell the other end the camera went off",
                    cx,
                );
                cx.notify();
            }
            Some(video) => {
                if let Some(how) = video.sending.begin() {
                    // Fresh ends before the camera opens, so its
                    // pictures feed the channel the call takes, never
                    // the one a stopped share or camera left behind.
                    let ends = video.fresh_ends();
                    let protocol = self.protocol.read(cx);
                    let begun = match how {
                        BeginSending::Upgrade => protocol.start_video(&live, ends, cx),
                        BeginSending::Resume => protocol.resume_video(&live, ends, cx),
                    };
                    logged(begun, "could not send the camera", cx);
                }
                self.open_camera(cx);
            }
            None => {
                let Some((video, ends)) = Self::video_for_call(cx) else {
                    return;
                };
                let started = self.protocol.read(cx).start_video(&live, ends, cx);
                logged(started, "could not turn the call into a video call", cx);
                if let Some(call) = self.call.as_mut() {
                    call.video = Some(video);
                    self.show_video();
                }
                self.open_camera(cx);
            }
        }
    }

    /// Takes up the other end's request to turn the call into a video
    /// call, with the camera on.
    pub fn accept_video(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let (Going::Live(live), Some(request)) = (&call.going, call.video_request.take()) else {
            return;
        };
        let live = live.clone();
        if call.video.is_none() {
            let Some((video, ends)) = Self::video_for_call(cx) else {
                return;
            };
            let accepted = self
                .protocol
                .read(cx)
                .accept_video(&live, request, ends, cx);
            logged(accepted, "could not take up the request for video", cx);
            if let Some(call) = self.call.as_mut() {
                call.video = Some(video);
                self.show_video();
            }
        } else if let Some(video) = call.video.as_mut()
            && video.sending.begin().is_some()
        {
            // The video is here (a share was being chosen, or pictures
            // had stopped) but the other end was never answered: the
            // request is taken up with fresh ends, or the camera would
            // feed a channel nobody takes.
            let ends = video.fresh_ends();
            let accepted = self
                .protocol
                .read(cx)
                .accept_video(&live, request, ends, cx);
            logged(accepted, "could not take up the request for video", cx);
        }
        self.open_camera(cx);
    }

    /// Leaves the other end's request for video unanswered: the call stays
    /// a voice call.
    pub fn ignore_video(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.as_mut() {
            call.video_request = None;
            cx.notify();
        }
    }

    /// Moves a camera that is on, or opening, to the one chosen now.
    pub(super) fn reopen_camera(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.call.as_mut().and_then(|call| call.video.as_mut()) else {
            return;
        };
        if matches!(video.camera, CameraState::On | CameraState::Opening) {
            video.camera_off();
            self.open_camera(cx);
        }
    }

    /// Opens the camera off the UI thread, and feeds the call from it.
    pub(super) fn open_camera(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let serial = call.serial;
        let Some(video) = call.video.as_mut() else {
            return;
        };
        video.camera = CameraState::Opening;
        cx.notify();
        // From the toggle to the first picture shown, for the log:
        // the wait the user feels, listing, opening and probing
        // included.
        let opening_since = Instant::now();
        let device = self.choices.devices.camera.clone();
        let inset = video.inset.clone();
        let opening = cx.background_spawn(async move { Camera::start(device.as_deref(), inset) });
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |desk, cx| {
                let Some(video) = desk.current(serial).and_then(|call| call.video.as_mut()) else {
                    return;
                };
                // Turned off again while it opened.
                if video.camera != CameraState::Opening {
                    return;
                }
                match opened {
                    Ok((camera, units)) => {
                        let preview_feed = camera.preview();
                        let preview = cx.new(|cx| Screen::new(preview_feed.clone(), cx));
                        let first_frame_logged = Rc::new(Cell::new(false));
                        cx.observe(&preview, move |_, preview, cx| {
                            if !first_frame_logged.get() && preview.read(cx).image().is_some() {
                                first_frame_logged.set(true);
                                natizap_ui::log_note(&format!(
                                    "camera: first frame {} ms after opening",
                                    opening_since.elapsed().as_millis()
                                ));
                            }
                            cx.notify();
                        })
                        .detach();
                        let sent = video.sent.clone();
                        video.feeding = Some(cx.background_spawn(async move {
                            while let Ok(unit) = units.recv().await {
                                if sent.send(unit).await.is_err() {
                                    return;
                                }
                            }
                        }));
                        video.open = Some(camera);
                        video.preview = Some(preview);
                        video.preview_feed = Some(preview_feed);
                        video.camera = CameraState::On;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "no camera for the call");
                        video.camera = CameraState::Missing;
                    }
                }
                // A recording going follows the camera that just
                // opened (or stopped failing to).
                desk.retap_recording();
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{BeginSending, Sending};

    #[test]
    fn a_share_that_never_started_tells_the_other_end_nothing() {
        // Choosing a screen in a voice call: cancelling it must not
        // announce a stop, and starting it is an upgrade, not the
        // resume a stopped direction takes.
        let mut sending = Sending::NotYet;
        assert!(!sending.stop());
        assert_eq!(sending, Sending::NotYet);
        assert_eq!(sending.begin(), Some(BeginSending::Upgrade));
        assert_eq!(sending.begin(), None);
        // Stopped once told, then resumed: stop and start again.
        assert!(sending.stop());
        assert!(!sending.stop());
        assert_eq!(sending.begin(), Some(BeginSending::Resume));
        assert_eq!(sending, Sending::Now);
    }
}
