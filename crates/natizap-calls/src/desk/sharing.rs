//! Sharing the screen in a call: in a video call, or in a voice call,
//! which becomes a video call for it. Unlike WhatsApp, no camera is
//! needed; with one on, it shows in the shared screen's corner, since a
//! call carries one picture.
//!
//! The other end is told nothing while the user chooses, and nothing
//! is fed to the call until pictures may flow: until a share actually
//! starts they keep the profile picture (or the camera, while it is
//! on), never a stale last frame or a white flash. A share whose
//! pictures cannot begin goes back to off instead of showing as on;
//! telling them it is the screen is a label on top of the pictures,
//! and where that telling cannot be made yet the pictures still go.

use std::sync::Arc;

use gpui::{AppContext as _, Context, RenderImage, SharedString};
use natizap_playback::{ScreenShare, ShareSource, SourceId, natizap_asks, share_sources};
use natizap_protocol::{ActionError, LiveCall};

use super::video::{BeginSending, CameraState, Sending};
use super::{CallDesk, Going};
use crate::screen::{Screen, render_image};

/// Whether the screen is shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    /// It is not.
    Off,
    /// The user chooses what to share, or the chosen share is being
    /// told to the other end: nothing of it is shown or sent yet.
    Choosing,
    /// It is, with the camera in its corner while it is on.
    On,
}

/// What natizap's dialog offers to share, while it asks.
#[derive(Debug, Clone)]
pub enum ShareChoices {
    /// The screens and windows are being looked for.
    Finding,
    /// They were found.
    Found(Arc<[ShareChoice]>),
}

/// A screen or window to share, as natizap's dialog shows it.
#[derive(Debug, Clone)]
pub struct ShareChoice {
    /// What to hand [`CallDesk::share_from`].
    pub source: SourceId,
    /// Its name.
    pub name: SharedString,
    /// The app a window belongs to.
    pub app: Option<SharedString>,
    /// A small picture of it.
    pub thumbnail: Option<Arc<RenderImage>>,
}

impl ShareChoice {
    fn from(source: ShareSource) -> Self {
        Self {
            source: source.id,
            name: source.name.into(),
            app: source.app.map(SharedString::from),
            thumbnail: source.thumbnail.and_then(render_image),
        }
    }
}

impl CallDesk {
    /// What natizap's dialog offers to share, while it asks.
    #[must_use]
    pub fn share_choices(&self) -> Option<ShareChoices> {
        self.call
            .as_ref()
            .and_then(|call| call.video.as_ref())
            .and_then(|video| video.choices.clone())
    }

    /// Shares `source`, chosen in natizap's dialog.
    pub fn share_from(&mut self, source: SourceId, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let (serial, Going::Live(live)) = (call.serial, &call.going) else {
            return;
        };
        let live = live.clone();
        if let Some(video) = call.video.as_mut()
            && video.choices.take().is_some()
        {
            let attempt = video.share_attempt;
            self.begin(serial, attempt, &live, Some(source), cx);
        }
    }

    /// Closes natizap's dialog without sharing anything.
    pub fn cancel_sharing(&mut self, cx: &mut Context<Self>) {
        let live = match self.call.as_ref().map(|call| &call.going) {
            Some(Going::Live(live)) => live.clone(),
            _ => return,
        };
        self.stop_sharing(&live, cx);
    }

    /// Starts sharing the screen, or stops.
    pub fn toggle_screen(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let Going::Live(live) = &call.going else {
            return;
        };
        let live = live.clone();
        match call.video.as_ref().map(|video| video.sharing) {
            Some(Sharing::On | Sharing::Choosing) => self.stop_sharing(&live, cx),
            _ => self.share(&live, cx),
        }
    }

    /// Asks what to share, off the UI thread. The call is not turned
    /// into a video call yet, and pictures do not resume yet: that
    /// waits until a share actually starts, so cancelling leaves the
    /// other end on the profile picture throughout.
    fn share(&mut self, live: &LiveCall, cx: &mut Context<Self>) {
        if self.call.as_ref().is_some_and(|call| call.video.is_none()) {
            let Some((mut video, _ends)) = Self::video_for_call(cx) else {
                return;
            };
            // The ends are dropped with the choice unmade; fresh ones
            // are handed over when pictures actually begin.
            video.sending = Sending::NotYet;
            if let Some(call) = self.call.as_mut() {
                call.video = Some(video);
            }
            self.show_video();
        }
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let serial = call.serial;
        let Some(video) = call.video.as_mut() else {
            return;
        };
        video.share_attempt += 1;
        let attempt = video.share_attempt;
        video.sharing = Sharing::Choosing;
        cx.notify();
        if !natizap_asks() {
            return self.begin(serial, attempt, live, None, cx);
        }
        video.choices = Some(ShareChoices::Finding);
        // Each source's picture takes a while: never on the UI thread.
        let finding = cx.background_spawn(async { share_sources() });
        cx.spawn(async move |this, cx| {
            let found = finding.await;
            let _ = this.update(cx, |desk, cx| {
                let Some(video) = desk.current(serial).and_then(|call| call.video.as_mut()) else {
                    return;
                };
                // Closed, or pressed again, while they were looked
                // for: the last attempt's pictures are not shown.
                if video.share_attempt == attempt && video.choices.is_some() {
                    let found = found.into_iter().map(ShareChoice::from).collect();
                    video.choices = Some(ShareChoices::Found(found));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Starts capturing `source`, or what the desktop's dialog has the
    /// user choose, off the UI thread: that dialog waits for the user.
    fn begin(
        &mut self,
        serial: u64,
        attempt: u64,
        live: &LiveCall,
        source: Option<SourceId>,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        let inset = video.inset.clone();
        let starting = cx.background_spawn(async move { ScreenShare::start(source, inset) });
        let live = live.clone();
        cx.spawn(async move |this, cx| {
            let chosen = starting.await;
            let _ = this.update(cx, |desk, cx| {
                desk.captured(serial, attempt, &live, chosen, cx)
            });
        })
        .detach();
    }

    /// The capture started, or could not: the other end is told, in
    /// order, and only then does the share show and feed the call.
    fn captured(
        &mut self,
        serial: u64,
        attempt: u64,
        live: &LiveCall,
        chosen: Result<
            (ScreenShare, async_channel::Receiver<Vec<u8>>),
            natizap_playback::VideoError,
        >,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        // Stopped, pressed again, or the call ended, while the user
        // chose: this capture is dropped, never shown or sent.
        if video.sharing != Sharing::Choosing || video.share_attempt != attempt {
            return;
        }
        let (share, units) = match chosen {
            Ok(chosen) => chosen,
            Err(error) => {
                tracing::warn!(%error, "the screen is not shared");
                return self.stop_sharing(live, cx);
            }
        };
        // Fresh ends first, before anything captures the channel to
        // feed: feeding the channel a stopped share or camera left
        // behind sent the pictures nowhere, while the other end was
        // told they were coming and flashed white back to the
        // profile picture.
        let prior = video.sending;
        let how = video.sending.begin();
        let ends = how.map(|_| video.fresh_ends());
        let beginning = how.zip(ends).map(|(how, ends)| {
            let protocol = self.protocol.read(cx);
            match how {
                BeginSending::Upgrade => protocol.start_video(live, ends, cx),
                BeginSending::Resume => protocol.resume_video(live, ends, cx),
            }
        });
        let live = live.clone();
        cx.spawn(async move |this, cx| {
            if let Some(beginning) = beginning
                && let Err(error) = beginning.await
            {
                let _ = this.update(cx, |desk, cx| {
                    desk.share_failed(serial, attempt, &live, prior, &error, cx);
                });
                return;
            }
            // Told only once pictures may flow, and only while this
            // attempt is still the one being made.
            let told = this.update(cx, |desk, cx| {
                let current = desk
                    .current(serial)
                    .and_then(|call| call.video.as_ref())
                    .is_some_and(|video| {
                        video.sharing == Sharing::Choosing && video.share_attempt == attempt
                    });
                current.then(|| desk.protocol.read(cx).share_screen(&live, true, cx))
            });
            let told = match told {
                Ok(Some(told)) => told,
                Ok(None) => {
                    let _ = this.update(cx, |desk, cx| {
                        desk.share_abandoned(serial, &live, false, cx);
                    });
                    return;
                }
                Err(_) => return,
            };
            // The label, not the pictures: a one-to-one call cannot
            // be told, and a voice call's upgrade is answered later,
            // so a refusal here does not stop the share. It is told
            // again when the other end's video comes on.
            let told_sharing = match told.await {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "could not tell the other end the screen is shared"
                    );
                    false
                }
            };
            let _ = this.update(cx, |desk, cx| {
                desk.share_started(serial, attempt, &live, told_sharing, share, units, cx);
            });
        })
        .detach();
    }

    /// Pictures may flow: the share shows, and feeds the call through
    /// the channel the call now takes.
    #[expect(
        clippy::too_many_arguments,
        reason = "the attempt, whether it was told, and its capture"
    )]
    fn share_started(
        &mut self,
        serial: u64,
        attempt: u64,
        live: &LiveCall,
        told_sharing: bool,
        share: ScreenShare,
        units: async_channel::Receiver<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        if video.sharing != Sharing::Choosing || video.share_attempt != attempt {
            // Stopped while it was being told: told back, below.
            return self.share_abandoned(serial, live, told_sharing, cx);
        }
        video.inset.set_lending(true);
        let shared_feed = share.preview();
        let preview = cx.new(|cx| Screen::new(shared_feed.clone(), cx));
        // On means there is a picture: the share shows from the first
        // frame, so the tile never paints a share with nothing in it.
        cx.observe(&preview, move |desk, preview, cx| {
            if preview.read(cx).image().is_some() {
                desk.share_showing(serial, attempt, cx);
            }
            cx.notify();
        })
        .detach();
        video.shared_preview = Some(preview);
        video.shared_feed = Some(shared_feed);
        let sent = video.sent.clone();
        let ending = live.clone();
        video.screen_feeding = Some(cx.spawn(async move |this, cx| {
            while let Ok(unit) = units.recv().await {
                if sent.send(unit).await.is_err() {
                    // The call stopped taking pictures: the share is
                    // over, not on with nothing reaching the other
                    // end.
                    let _ = this.update(cx, |desk, cx| {
                        let current = desk
                            .current(serial)
                            .and_then(|call| call.video.as_ref())
                            .is_some_and(|video| {
                                video.sharing == Sharing::On && video.share_attempt == attempt
                            });
                        if current {
                            desk.stop_sharing(&ending, cx);
                        }
                    });
                    return;
                }
            }
            // The desktop stopped the sharing, from its own indicator.
            let _ = this.update(cx, |desk, cx| desk.stop_sharing(&ending, cx));
        }));
        video.shared = Some(share);
        video.share_told = told_sharing;
        // The first frame may have come while the other end was told, so
        // the share shows now if it has one; otherwise the preview's own
        // observe promotes it the moment it does.
        let ready = video
            .shared_preview
            .as_ref()
            .is_some_and(|preview| preview.read(cx).image().is_some());
        if ready {
            video.sharing = Sharing::On;
        }
        // A recording going takes the share into its corner (or as
        // its main picture) from here.
        self.retap_recording();
        cx.notify();
    }

    /// The share has its first picture: it shows, and the call draws it.
    /// Until then the share is still being chosen, so the sharer keeps the
    /// picture they had rather than a share with nothing in it.
    fn share_showing(&mut self, serial: u64, attempt: u64, cx: &mut Context<Self>) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        if video.sharing != Sharing::Choosing || video.share_attempt != attempt {
            return;
        }
        video.sharing = Sharing::On;
        // Now the share is the recording's own picture.
        self.retap_recording();
        cx.notify();
    }

    /// Pictures could not begin: back to off, plainly, with nothing
    /// announced stopped that was never announced started.
    fn share_failed(
        &mut self,
        serial: u64,
        attempt: u64,
        live: &LiveCall,
        prior: Sending,
        error: &ActionError,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        let camera_on = matches!(video.camera, CameraState::On | CameraState::Opening);
        if video.sharing != Sharing::Choosing || video.share_attempt != attempt {
            if video.sharing == Sharing::Off && !camera_on {
                // Pictures never began, whatever cancelling assumed:
                // the next start takes the same verb as this one.
                video.sending = prior;
            }
            return;
        }
        tracing::warn!(%error, "the screen is not shared");
        if !camera_on {
            // Nothing was announced, so nothing is announced stopped:
            // the profile picture stays, with no flash either way.
            video.sending = prior;
        }
        self.stop_sharing(live, cx);
    }

    /// A share was stopped while it was being told: the telling is
    /// undone, in order, unless a newer attempt or the camera has
    /// taken the pictures over.
    fn share_abandoned(
        &mut self,
        serial: u64,
        live: &LiveCall,
        told_sharing: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = self.current(serial).and_then(|call| call.video.as_mut()) else {
            return;
        };
        if video.sharing != Sharing::Off {
            return;
        }
        let camera_on = matches!(video.camera, CameraState::On | CameraState::Opening);
        let stop_pictures = !camera_on && video.sending.stop();
        if told_sharing || stop_pictures {
            self.tell_stopped(serial, live, told_sharing, stop_pictures, cx);
        }
    }

    /// Stops sharing the screen: the camera, if on, sends its own
    /// pictures again, else the call stops sending pictures. One that
    /// never started tells the other end nothing.
    fn stop_sharing(&mut self, live: &LiveCall, cx: &mut Context<Self>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let serial = call.serial;
        let Some(video) = call.video.as_mut() else {
            return;
        };
        // Whatever an earlier attempt still has in flight finishes
        // into nothing.
        video.share_attempt += 1;
        let was_on = video.sharing == Sharing::On;
        // The other end hears about a share as soon as pictures may flow,
        // before the first frame shows here, so it is told the share
        // stopped even when it never got as far as showing.
        let told_sharing = was_on || video.share_told;
        video.sharing = Sharing::Off;
        video.choices = None;
        video.inset.set_lending(false);
        video.shared = None;
        video.screen_feeding = None;
        video.shared_preview = None;
        video.shared_feed = None;
        video.share_told = false;
        let camera_on = matches!(video.camera, CameraState::On | CameraState::Opening);
        let stop_pictures = !camera_on && video.sending.stop();
        // The recording falls back to the camera (or nothing).
        self.retap_recording();
        cx.notify();
        if told_sharing || stop_pictures {
            self.tell_stopped(serial, live, told_sharing, stop_pictures, cx);
        }
    }

    /// Tells the other end the screen is no longer shared, then that
    /// pictures stopped: in that order, and only while still stopped,
    /// so a share or camera started meanwhile is not undone by the
    /// telling of the last one.
    fn tell_stopped(
        &mut self,
        serial: u64,
        live: &LiveCall,
        told_sharing: bool,
        stop_pictures: bool,
        cx: &mut Context<Self>,
    ) {
        let live = live.clone();
        cx.spawn(async move |this, cx| {
            if told_sharing {
                let told = this.update(cx, |desk, cx| {
                    let stopped = desk
                        .current(serial)
                        .and_then(|call| call.video.as_ref())
                        .is_some_and(|video| video.sharing == Sharing::Off);
                    stopped.then(|| desk.protocol.read(cx).share_screen(&live, false, cx))
                });
                match told {
                    Ok(Some(told)) => {
                        if let Err(error) = told.await {
                            tracing::warn!(
                                %error,
                                "could not tell the other end the screen is no longer shared"
                            );
                        }
                    }
                    Ok(None) => {}
                    Err(_) => return,
                }
            }
            if stop_pictures {
                let stopped = this.update(cx, |desk, cx| {
                    let stopped = desk
                        .current(serial)
                        .and_then(|call| call.video.as_ref())
                        .is_some_and(|video| {
                            video.sharing == Sharing::Off
                                && video.sending == Sending::Stopped
                                && !matches!(video.camera, CameraState::On | CameraState::Opening)
                        });
                    stopped.then(|| desk.protocol.read(cx).stop_video(&live, cx))
                });
                match stopped {
                    Ok(Some(stopped)) => {
                        if let Err(error) = stopped.await {
                            tracing::warn!(
                                %error,
                                "could not tell the other end the pictures stopped"
                            );
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {}
                }
            }
        })
        .detach();
    }
}
