//! A call's course from placing or answering it until it leaves the
//! screen: following it as it gets going, steps on and ends, and filing it
//! in the history.

use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Task};
use natizap_playback::CallAudio;
use natizap_protocol::{
    ActionError, CallEnd, CallOutcome, CallProgress, CallRecord, ChatId, LiveCall, Protocol, Ring,
    Video, Voice,
};

use super::message::play_instead;
use super::sharing::Sharing;
use super::{
    ANSWER_ATTEMPTS, Call, CallDesk, CallVideo, ENDED_SHOWN, FORMAT, Going, JoinRequest, Phase,
    Reached, voice,
};
use crate::quality::QualityWatch;
use crate::ringtone::Ringing;
use crate::volume::{Listening, PeerMicrophone};

/// A call about to start: who with, which way, since when, and what it
/// sounds and looks like.
pub(super) struct NewCall {
    pub(super) peer: ChatId,
    /// When it was placed or rang, in Unix seconds.
    pub(super) at: i64,
    pub(super) video: Option<CallVideo>,
    pub(super) begin: Begin,
    /// The recorded message to play to the caller instead of the
    /// microphone, hanging up after it.
    pub(super) message: Option<Vec<i16>>,
}

/// How a call begins once its sound is open.
pub(super) enum Begin {
    /// Calling someone, with video's ends for a video call.
    Place(Option<Video>),
    /// Answering a call that rings.
    Answer(Ring, Option<Video>),
    /// Joining a scheduled call by its link (fix382), with
    /// approval for joiners or not (fix400) and video's ends
    /// for a video call.
    JoinLink(String, bool, Option<Video>),
}

impl Begin {
    fn incoming(&self) -> bool {
        matches!(self, Self::Answer(..))
    }

    /// Asks `protocol` to begin the call with `voice`. A link
    /// join also gives its progress queue at once (fix400): who
    /// is waiting to be let in is told while the join is still
    /// under way, before any handle exists, and that queue --
    /// the live call's own -- is then the one place read.
    fn with(
        self,
        peer: &ChatId,
        voice: Voice,
        protocol: &Protocol,
        cx: &App,
    ) -> (
        Task<Result<LiveCall, ActionError>>,
        Option<async_channel::Receiver<CallProgress>>,
    ) {
        match self {
            Self::Place(video) => (protocol.place_call(peer, voice, video, cx), None),
            Self::Answer(ring, video) => (protocol.answer_call(&ring, voice, video, cx), None),
            Self::JoinLink(link, approval, video) => {
                let (started, progress) =
                    protocol.join_call_link(&link, peer, approval, voice, video, cx);
                (started, Some(progress))
            }
        }
    }
}

impl CallDesk {
    /// Puts `call` on screen at once, then opens its sound off the UI
    /// thread, begins it and follows it.
    pub(super) fn start(&mut self, call: NewCall, cx: &mut Context<Self>) {
        let NewCall {
            peer,
            at,
            video,
            begin,
            message,
        } = call;
        let incoming = begin.incoming();
        // A previous call's recording error/question never
        // reappears over this call.
        self.record_error = None;
        self.record_question = None;
        self.arrange_new_call(video.is_some());
        self.serial += 1;
        let serial = self.serial;
        // The message's player and its watchers, made here so the
        // sound-opening task below only has to wrap the microphone.
        let (message, message_done) = match message {
            Some(samples) => {
                let (done, finished) = async_channel::bounded(1);
                let going = self.watch_message(serial, samples.len(), finished, cx);
                (Some((samples, going)), Some(done))
            }
            None => (None, None),
        };
        let (message_samples, message_going) = match message {
            Some((samples, going)) => (Some(samples), Some(going)),
            None => (None, None),
        };
        let (devices, calling) = (self.choices.devices.clone(), peer.clone());
        let message_live = message_going
            .as_ref()
            .map(|going| std::sync::Arc::clone(&going.live));
        // Detached, not kept with the call: a call hung up before it got
        // going must still be heard getting going, to be ended then.
        cx.spawn(async move |this, cx| {
            // Opening the devices talks to the sound server: not on the UI
            // thread, where it held the call's screen back.
            let opened = cx
                .background_spawn(async move { CallAudio::open(FORMAT, &devices) })
                .await;
            let (audio, ports) = match opened {
                Ok(opened) => opened,
                Err(error) => {
                    tracing::warn!(%error, "no sound for a call");
                    let _ = this.update(cx, |desk, cx| {
                        desk.finish(serial, &CallEnd::Failed(error.to_string()), cx);
                    });
                    return;
                }
            };
            let begun = this.update(cx, |desk, cx| {
                let call = desk
                    .current(serial)
                    .filter(|call| matches!(call.going, Going::Starting))?;
                call.audio = Some(audio);
                desk.apply_loudness();
                let mut ports = ports;
                // The recorded message goes out in the microphone's
                // place; the microphone itself is never heard.
                if let (Some(samples), Some(live), Some(done)) =
                    (message_samples, message_live, message_done)
                {
                    ports.microphone = play_instead(ports.microphone, samples, live, done);
                }
                let (started, early) =
                    begin.with(&calling, voice(ports), desk.protocol.read(cx), cx);
                // A link join's progress is read from now, not
                // from when its handle lands (fix400): the
                // organiser alone in the room has no handle
                // until somebody connects, and the waiting
                // people must be answerable before then. This
                // reader stays the queue's one reader after the
                // handle lands too.
                let early_taken = early.is_some();
                if let Some(progress) = early {
                    cx.spawn(async move |this, cx| {
                        while let Ok(step) = progress.recv().await {
                            if this
                                .update(cx, |desk, cx| desk.step(serial, step, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                    })
                    .detach();
                }
                Some((started, early_taken))
            });
            // Hung up while the sound opened: nothing to begin.
            let Ok(Some((started, early_taken))) = begun else {
                return;
            };
            let live = match started.await {
                Ok(live) => live,
                Err(error) => {
                    let _ = this.update(cx, |desk, cx| {
                        desk.finish(serial, &CallEnd::Failed(error.to_string()), cx);
                    });
                    return;
                }
            };
            let progress = live.progress();
            let going = this.update(cx, |desk, cx| desk.going(serial, live, cx));
            if !matches!(going, Ok(true)) {
                return;
            }
            // A link join's queue already has its reader, above;
            // a second one would steal steps from it.
            if early_taken {
                return;
            }
            while let Ok(step) = progress.recv().await {
                if this
                    .update(cx, |desk, cx| desk.step(serial, step, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        self.call = Some(Call {
            serial,
            peer,
            incoming,
            phase: Phase::Starting,
            reached: Reached {
                answered: incoming,
                connected: false,
            },
            muted: false,
            listening: Listening::Heard,
            peer_microphone: PeerMicrophone::On,
            going: Going::Starting,
            video,
            video_request: None,
            join_requests: Vec::new(),
            queued_answers: Vec::new(),
            link_joined: false,
            roster_connected: std::collections::HashSet::new(),
            had_roster_other: false,
            declined_joiner: false,
            audio: None,
            captions: None,
            recording: None,
            message: message_going,
            at,
            ticking: None,
            quality: QualityWatch::default(),
            judged: None,
            voiced: 0,
            speaking: false,
            leaving: None,
        });
        self.update_ringer(cx);
        cx.notify();
    }

    /// Looks again at how call `serial` goes, a second after the last look:
    /// its connection's quality and whether the other end speaks.
    fn sample(&mut self, serial: u64, cx: &mut Context<Self>) {
        let Some(call) = self.current(serial) else {
            return;
        };
        if let Some(live) = call.going.live() {
            call.judged = call.quality.hear(live.media_counts());
        }
        if let Some(audio) = &call.audio {
            let voiced = audio.voiced_frames();
            call.speaking = voiced > call.voiced;
            call.voiced = voiced;
        }
        cx.notify();
    }

    /// The call under way, if it is the one numbered `serial`.
    pub(super) fn current(&mut self, serial: u64) -> Option<&mut Call> {
        self.call.as_mut().filter(|call| call.serial == serial)
    }

    /// The call got going: whether to follow it on.
    fn going(&mut self, serial: u64, live: LiveCall, cx: &mut Context<Self>) -> bool {
        let Some(call) = self
            .current(serial)
            .filter(|call| matches!(call.going, Going::Starting))
        else {
            // Hung up, or replaced by another, before it got going.
            let hung_up = self.protocol.read(cx).hang_up(&live, cx);
            logged(hung_up, "could not tell the other end the call ended", cx);
            return false;
        };
        let told = live.set_muted(call.muted, cx);
        logged(told, "could not tell the other end of the microphone", cx);
        call.going = Going::Live(live);
        // A link join's handle lands only once admitted with
        // the relay allocated (fix400) -- the library waits
        // inside the join for both -- so it is live, not
        // ringing, and a waiting-room phase is over.
        let link_live = call.link_joined;
        if link_live {
            call.reached.answered = true;
            call.reached.connected = true;
        }
        call.phase = if link_live {
            Phase::Live {
                since: Instant::now(),
            }
        } else if call.incoming {
            Phase::Connecting
        } else {
            Phase::Calling
        };
        if link_live {
            call.ticking = Some(tick(serial, cx));
        }
        // Taken before the camera opens (fix423): `call`
        // borrows `self`, and `open_camera` needs `self`
        // mutably too -- reading `queued_answers` after it
        // held the first borrow across the second (E0499).
        let open_camera = call.video.is_some();
        // Answers pressed before this handle landed (fix418)
        // go out now, on its generation: pressed against the
        // poll/pre-join generation they drew a nack 404 @call
        // or an unauthorized-snapshot rejection, so Approve
        // worked only when the press chanced on the live
        // generation. Participant state flapping
        // terminated/connected in the same seconds is that
        // generation churn, not the press.
        let queued = std::mem::take(&mut call.queued_answers);
        if open_camera {
            self.open_camera(cx);
        }
        for (request, admit) in queued {
            natizap_ui::log_note(
                "scheduled call waiting room: queued answer sent on the live generation",
            );
            self.send_answer(request, admit, cx);
        }
        self.update_ringer(cx);
        cx.notify();
        true
    }

    fn step(&mut self, serial: u64, step: CallProgress, cx: &mut Context<Self>) {
        // Answered before joining (fix410), taken before the
        // call is borrowed: Approve/Decline on the pending
        // prompt queued this answer for the join's snapshot.
        let auto_admit = match &step {
            CallProgress::JoinRequested { user, .. } => self
                .auto_answers
                .iter()
                .position(|(waiting, _)| *waiting == *user)
                .map(|at| self.auto_answers.remove(at).1),
            _ => None,
        };
        // fix425: a pressed answer refused on a settling
        // generation retries on each later snapshot naming
        // that user, until accepted, gone, or the attempt
        // cap -- the repeat snapshot itself emits no new
        // request (the diff is empty), so without this the
        // press waited for the waiting set to change.
        let snapshot_retries: Vec<(ChatId, bool)> = match &step {
            CallProgress::WaitingSnapshot {
                organiser: true,
                waiting,
                ..
            } => waiting
                .iter()
                .filter_map(|user| {
                    let admit = self
                        .auto_answers
                        .iter()
                        .find(|(waiting_user, _)| waiting_user == user)
                        .map(|(_, admit)| *admit)?;
                    let request = self
                        .call
                        .as_ref()?
                        .join_requests
                        .iter()
                        .find(|request| &request.user == user)?;
                    (request.answer.is_none() && request.attempts < ANSWER_ATTEMPTS)
                        .then_some((user.clone(), admit))
                })
                .collect(),
            _ => Vec::new(),
        };
        // fix425: gone is gone -- a re-armed press must not
        // admit the same person unasked if they ask again.
        if let CallProgress::JoinRequestGone { user } = &step {
            self.auto_answers.retain(|(waiting, _)| waiting != user);
        }
        // fix433: who joins while the organiser is in the
        // room is told by the roster diff below, not by
        // Connected: a link join marks reached.connected
        // the moment its handle lands (going), so the
        // fix430 Connected check -- not yet connected --
        // could never fire, and approval-off joins went
        // unnotified with the organiser already in.
        // fix433: who the unjoined poll already told about,
        // taken before the call is borrowed.
        let polled_told: std::collections::HashSet<ChatId> = self
            .polled_waiting
            .values()
            .flat_map(|told| told.iter().cloned())
            .collect();
        let was_live = self
            .call
            .as_ref()
            .is_some_and(|call| matches!(call.phase, Phase::Live { .. }));
        let Some(call) = self.current(serial) else {
            return;
        };
        match step {
            CallProgress::Ringing => {
                if !call.reached.answered && call.phase != Phase::WaitingApproval {
                    call.phase = Phase::Ringing;
                }
            }
            CallProgress::Answered => call.reached.answered = true,
            CallProgress::Connected => call.reached.connected = true,
            CallProgress::LinkJoined {
                call_id,
                creator,
                is_admin,
                in_waiting_room,
                waiting_room_enabled,
                approval_set,
                waiting_users,
            } => {
                call.link_joined = true;
                // The decisive line for the log Boss can send
                // (fix400): tracing goes to a console a Windows
                // release drops. Plain about what is unproven:
                // approval was set against the low-level join,
                // and the facade join that follows is a second
                // join of the same link.
                // fix411: generation/waiting/participants, no raw
                // ids. Empty call_id = single facade join; named
                // call = approval pre-join plus facade re-join.
                let generation = if call_id.is_empty() {
                    "single"
                } else {
                    "prejoin+facade"
                };
                let participants = waiting_users;
                natizap_ui::log_note(&format!(
                    "scheduled call link joined: generation={generation} \
                     is_admin={is_admin} waiting={in_waiting_room} \
                     waiting_room_enabled={waiting_room_enabled} \
                     approval_set={approval_set} \
                     waiting_participants={participants}"
                ));
                let _ = creator;
                // The handle may have landed before this step
                // was read: then the call is live already, as
                // `going` would have made it.
                if call.going.live().is_some()
                    && !matches!(call.phase, Phase::Live { .. } | Phase::Ended(_))
                {
                    call.reached.answered = true;
                    call.reached.connected = true;
                    call.phase = Phase::Live {
                        since: Instant::now(),
                    };
                    call.ticking = Some(tick(serial, cx));
                }
                return cx.notify();
            }
            CallProgress::WaitingApproval => {
                natizap_ui::log_note("scheduled call: waiting for approval to join");
                if !matches!(call.phase, Phase::Live { .. } | Phase::Ended(_)) {
                    call.phase = Phase::WaitingApproval;
                }
                return cx.notify();
            }
            CallProgress::JoinRequested {
                call_id,
                creator,
                user,
            } => {
                // Answered before joining (fix410): Approve or
                // Decline was pressed on the pending prompt, the
                // organiser joined to answer, and this snapshot
                // naming the user is where the answer lands.
                if let Some(admit) = auto_admit {
                    // fix416: the only auto-admit there is, and
                    // it is not auto: Approve/Decline was pressed
                    // before joining. Logged with its reason so
                    // an admit without a press is visible as such.
                    natizap_ui::log_note(if admit {
                        "scheduled call waiting room: admit_reason=approved_before_join"
                    } else {
                        "scheduled call waiting room: admit_reason=declined_before_join"
                    });
                    // A re-armed press (fix418) already has
                    // its prompt back on screen: answer that
                    // one, never a duplicate beside it.
                    if !call
                        .join_requests
                        .iter()
                        .any(|waiting| waiting.user == user)
                    {
                        call.join_requests.push(JoinRequest {
                            call_id,
                            creator,
                            user: user.clone(),
                            answer: None,
                            attempts: 0,
                            notified_at: Instant::now(),
                        });
                    }
                    // fix425: the pre-join prompt's press has
                    // landed here; its Approving entry goes.
                    self.pending_approvals
                        .retain(|pending| pending.request.user != user);
                    self.answer_join(&user, admit, cx);
                    return cx.notify();
                }
                // The same request can be told twice -- raw node
                // and typed signal both -- and is one prompt,
                // one banner and one chime either way (fix406).
                if call
                    .join_requests
                    .iter()
                    .any(|waiting| waiting.user == user)
                {
                    return cx.notify();
                }
                let peer = call.peer.clone();
                call.join_requests.push(JoinRequest {
                    call_id,
                    creator,
                    user: user.clone(),
                    answer: None,
                    attempts: 0,
                    notified_at: Instant::now(),
                });
                let waiting = call.join_requests.len();
                natizap_ui::log_note(&format!(
                    "scheduled call waiting room: approval request received waiting={waiting}"
                ));
                // Banner and chime (fix406): the prompt in the
                // call bar/stage is invisible from the tray or
                // another window, which is where the organiser
                // missed it. Do Not Disturb still wins, as for
                // a ringing call.
                self.notify_join_request(&user, &peer, None, cx);
                return cx.notify();
            }
            CallProgress::JoinRequestGone { user } => {
                // fix429: verified -- admitted or refused, the
                // user left the waiting room.
                if call
                    .join_requests
                    .iter()
                    .any(|waiting| waiting.user == user && waiting.answer.is_some())
                {
                    natizap_ui::log_note(
                        "scheduled call waiting room: answer verified, participant left the waiting room",
                    );
                }
                call.join_requests.retain(|waiting| waiting.user != user);
                self.auto_answers.retain(|(waiting, _)| waiting != &user);
                drop(cx.dismiss_system_notification(&format!("join-request:{}", user.as_str())));
                return cx.notify();
            }
            CallProgress::WaitingSnapshot {
                source,
                enabled,
                is_admin,
                users,
                organiser,
                waiting,
            } => {
                natizap_ui::log_note(&format!(
                    "scheduled call waiting room: snapshot source={source} \
                     enabled={enabled} is_admin={is_admin} users={users} \
                     organiser={organiser} organiser_joined=true"
                ));
                // fix429: an answered user a snapshot no
                // longer names waiting is verified connected
                // (admit) or refused (decline); only then does
                // the Approving/Declining prompt go.
                if organiser {
                    let verified: Vec<ChatId> = call
                        .join_requests
                        .iter()
                        .filter(|request| {
                            request.answer.is_some() && !waiting.contains(&request.user)
                        })
                        .map(|request| request.user.clone())
                        .collect();
                    if !verified.is_empty() {
                        natizap_ui::log_note(&format!(
                            "scheduled call waiting room: answer verified by snapshot waiting={}",
                            waiting.len()
                        ));
                        call.join_requests
                            .retain(|request| !verified.contains(&request.user));
                        self.auto_answers
                            .retain(|(waiting_user, _)| !verified.contains(waiting_user));
                    }
                }
                for (user, admit) in snapshot_retries {
                    natizap_ui::log_note(
                        "scheduled call waiting room: pressed answer retried on snapshot",
                    );
                    self.answer_join(&user, admit, cx);
                }
                return cx.notify();
            }
            CallProgress::GuardVerified { enabled, is_admin } => {
                natizap_ui::log_note(&format!(
                    "scheduled call waiting room: guard after reassert \
                     enabled={enabled} is_admin={is_admin}"
                ));
                return cx.notify();
            }
            CallProgress::ApprovalReasserted(ok) => {
                natizap_ui::log_note(if ok {
                    "scheduled call waiting room: approval re-asserted on the live call"
                } else {
                    "scheduled call waiting room: approval re-assert refused on the live call"
                });
                return cx.notify();
            }
            CallProgress::Roster {
                connected,
                terminated,
                others_present,
                self_connected,
            } => {
                // fix432: the roster is the word on who is
                // still in the call. Counts only in the log.
                natizap_ui::log_note(&format!(
                    "call roster: connected={} terminated={} \
                     others_present={others_present} self_connected={self_connected}",
                    connected.len(),
                    terminated.len()
                ));
                if !connected.is_empty() {
                    call.had_roster_other = true;
                    call.reached.answered = true;
                    call.reached.connected = true;
                }
                // fix433: newly connected others are a join
                // to notify, approval on or off, organiser
                // already in -- the roster diff, every time,
                // not a media event that may or may not
                // arrive. Who the unjoined poll already
                // told about is not told twice.
                let joined: Vec<ChatId> = if call.link_joined {
                    connected
                        .iter()
                        .filter(|user| !call.roster_connected.contains(*user))
                        .filter(|user| !polled_told.contains(*user))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                let peer = call.peer.clone();
                call.roster_connected = connected.iter().cloned().collect();
                // Alone after somebody was connected, or
                // after declining the only joiner: over.
                // Alone from the start is waiting for the
                // others, and somebody ringing/waiting is
                // still to come -- neither ends here.
                // fix434: a declined request still listed --
                // answered, or refused (404) and re-armed --
                // is not somebody still to come. fix432
                // required `join_requests` empty, which a
                // refused deny never let happen, so the
                // terminated roster below never ended the
                // stuck Calling stage (Boss live fix433).
                let only_declined_waiting = call.join_requests.iter().all(|request| {
                    request.answer == Some(false)
                        || (request.answer.is_none() && request.attempts > 0)
                });
                let alone_after = self_connected
                    && connected.is_empty()
                    && !others_present
                    && (call.join_requests.is_empty()
                        || (call.declined_joiner
                            && !terminated.is_empty()
                            && only_declined_waiting))
                    && (call.had_roster_other || call.declined_joiner);
                if alone_after {
                    natizap_ui::log_note(
                        "call roster: nobody else present after connected/declined; ending the stuck call",
                    );
                    call.reached.answered = true;
                    return self.hang_up(cx);
                }
                // In the room is live, alone or not: never
                // Calling once the roster has this account
                // connected (the stuck pill Boss saw).
                if self_connected
                    && call.link_joined
                    && matches!(
                        call.phase,
                        Phase::Starting | Phase::Calling | Phase::Connecting
                    )
                {
                    call.reached.answered = true;
                    call.phase = Phase::Live {
                        since: Instant::now(),
                    };
                    call.ticking = Some(tick(serial, cx));
                }
                for user in joined {
                    natizap_ui::log_note(
                        "scheduled call: participant joined organiser_joined=true",
                    );
                    // fix435: same controls in the calling
                    // place; Join now just clears it, the
                    // organiser is already in.
                    self.joined_notice(
                        super::JoinedNotice {
                            user,
                            title: "Scheduled call".to_owned(),
                            peer: peer.clone(),
                            link: None,
                            link_token: None,
                            video: true,
                            at: Instant::now(),
                            snoozed_until: None,
                        },
                        cx,
                    );
                }
                return cx.notify();
            }
            CallProgress::Ended(end) => return self.finish(serial, &end, cx),
            CallProgress::PeerVideo(on) => {
                // A share that started before the other end answered
                // the video upgrade could not be told as a screen
                // then; told now, it is labelled as one.
                let mut tell_share = false;
                if let Some(video) = call.video.as_mut() {
                    video.peer_on = on;
                    tell_share = on && video.sharing == Sharing::On && !video.share_told;
                    video.share_told |= tell_share;
                }
                if tell_share && let Some(live) = call.going.live().cloned() {
                    let told = self.protocol.read(cx).share_screen(&live, true, cx);
                    logged(
                        told,
                        "could not tell the other end the screen is shared",
                        cx,
                    );
                }
                // The recording's main picture follows the peer's
                // video coming and going, not only camera/share
                // changes.
                self.retap_recording();
                return cx.notify();
            }
            CallProgress::VideoRequested(request) => {
                call.video_request = Some(request);
                return cx.notify();
            }
            CallProgress::KeyframeWanted => {
                if let Some(video) = &call.video {
                    video.keyframe_wanted();
                }
                return;
            }
            CallProgress::PeerMicrophone(on) => {
                call.peer_microphone = if on {
                    PeerMicrophone::On
                } else {
                    PeerMicrophone::Off
                };
                return cx.notify();
            }
        }
        if call.reached.answered && !matches!(call.phase, Phase::Live { .. }) {
            if call.reached.connected {
                call.phase = Phase::Live {
                    since: Instant::now(),
                };
                call.ticking = Some(tick(serial, cx));
            } else {
                call.phase = Phase::Connecting;
            }
        }
        let live_now = !was_live
            && self
                .call
                .as_ref()
                .is_some_and(|call| matches!(call.phase, Phase::Live { .. }));
        if live_now && let Some(message) = self.call.as_ref().and_then(|call| call.message.as_ref())
        {
            // The caller can hear now: the message starts.
            message
                .live
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.update_ringer(cx);
        cx.notify();
        if live_now {
            self.maybe_auto_record(cx);
        }
    }

    /// The call ended as `end` says: its sound stops, it goes in the
    /// history, and it leaves the screen shortly after.
    pub(super) fn finish(&mut self, serial: u64, end: &CallEnd, cx: &mut Context<Self>) {
        // The recording ends with the call, its file finished while
        // the sound is still open to close its taps cleanly.
        if self
            .call
            .as_ref()
            .is_some_and(|call| call.serial == serial && !matches!(call.phase, Phase::Ended(_)))
        {
            self.record_question = None;
            self.stop_recording(cx);
        }
        // fix425: a join that ends with a pressed answer
        // unlanded asks again on the pending prompt, instead
        // of leaving it saying Approving forever; armed
        // answers for the ended call do not carry over.
        for pending in &mut self.pending_approvals {
            if pending.answer.is_some() {
                pending.answer = None;
                pending.notified_at = Instant::now();
            }
        }
        self.auto_answers.clear();
        let log = self.log.clone();
        let Some(call) = self.current(serial) else {
            return;
        };
        if matches!(call.phase, Phase::Ended(_)) {
            return;
        }
        let seconds = match call.phase {
            Phase::Live { since } => u32::try_from(since.elapsed().as_secs()).ok(),
            _ => None,
        };
        call.captions = None;
        call.message = None;
        call.audio = None;
        // The camera goes off with the call.
        let video = call.video.take().is_some();
        call.video_request = None;
        for waiting in &call.join_requests {
            drop(
                cx.dismiss_system_notification(&format!("join-request:{}", waiting.user.as_str())),
            );
        }
        call.join_requests.clear();
        call.ticking = None;
        call.phase = Phase::Ended(end.clone());
        if let Some(live) = call.going.live() {
            let record = CallRecord {
                id: live.id().to_owned(),
                peer: call.peer.clone(),
                group: None,
                incoming: call.incoming,
                video,
                outcome: match end {
                    CallEnd::Declined => CallOutcome::Declined,
                    _ if call.reached.answered => CallOutcome::Answered,
                    _ => CallOutcome::Missed,
                },
                at: call.at,
                seconds,
                scheduled: None,
            };
            log.read(cx).import(vec![record]);
        }
        let leaving = cx.background_executor().timer(ENDED_SHOWN);
        call.leaving = Some(cx.spawn(async move |this, cx| {
            leaving.await;
            let _ = this.update(cx, |desk, cx| {
                desk.call = None;
                desk.update_ringer(cx);
                cx.notify();
            });
        }));
        // Heard however it ended: hung up here, there, or lost.
        self.farewell = Some(Ringing::Ended.play_once(cx));
        self.update_ringer(cx);
        cx.notify();
    }
}

/// Redraws every second, for a live call's clock.
fn tick(serial: u64, cx: &Context<CallDesk>) -> Task<()> {
    let timer = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        loop {
            timer.timer(Duration::from_secs(1)).await;
            if this.update(cx, |desk, cx| desk.sample(serial, cx)).is_err() {
                return;
            }
        }
    })
}

/// Lets `task` finish on its own, logging how it failed.
pub(super) fn logged(task: Task<Result<(), ActionError>>, failed: &'static str, cx: &App) {
    cx.background_spawn(async move {
        if let Err(error) = task.await {
            tracing::warn!(%error, "{failed}");
        }
    })
    .detach();
}
