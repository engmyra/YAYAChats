//! Calls natizap itself takes part in: placing one, answering or declining
//! one that rings here, hanging up, and following each until it ends.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, AppContext as _, Task};
use whatsapp_rust::prelude::{Client, Event, EventKind};
use whatsapp_rust::voip::audio::{WA_FRAME_SAMPLES, WA_SAMPLE_RATE};
use whatsapp_rust::voip::{CallHandle, VideoFrame};
use whatsapp_rust::wacore::types::call::{CallAction, IncomingCall};
use whatsapp_rust::{Jid, RawNodeLease};

use crate::actions::{self, ActionError};
use crate::call_log::CallFollower;
use crate::call_video::{Video, VideoRequest};
use crate::call_watch::{Watch, waiting_progress, waiting_room_raw};
use crate::calls::Ringing;
use crate::content::ScheduledCall;
use crate::{ChatId, Protocol};

/// Samples a second in a call's sound, which is mono.
pub const VOICE_RATE: u32 = WA_SAMPLE_RATE;
/// Samples in each frame of a call's sound.
pub const VOICE_FRAME: usize = WA_FRAME_SAMPLES;

/// The calls answered on this device, so the ones that end after being
/// answered here are not taken for missed: WhatsApp tells this device
/// nothing about its own answer.
#[derive(Debug, Clone, Default)]
pub(crate) struct AnsweredHere(Arc<Mutex<HashSet<String>>>);

impl AnsweredHere {
    pub(crate) fn contains(&self, call: &str) -> bool {
        self.lock().contains(call)
    }

    pub(crate) fn insert(&self, call: &str) {
        self.lock().insert(call.to_owned());
    }

    fn forget(&self, call: &str) {
        self.lock().remove(call);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        // A set of ids stays whole whatever a panicking holder did.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A call ringing on this device that natizap can answer.
#[derive(Clone)]
pub struct Ring {
    /// WhatsApp's id for the call.
    pub id: String,
    /// Who is calling.
    pub caller: ChatId,
    /// The group the call rings in, for a group call.
    pub group: Option<ChatId>,
    /// The caller turned their camera on.
    pub video: bool,
    /// When it started ringing, in Unix seconds.
    pub at: i64,
    offer: Arc<IncomingCall>,
}

impl std::fmt::Debug for Ring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ring")
            .field("id", &self.id)
            .field("caller", &self.caller)
            .field("video", &self.video)
            .finish_non_exhaustive()
    }
}

/// A call starting or stopping to ring here.
#[derive(Debug, Clone)]
pub enum RingChange {
    /// A call started ringing.
    Rang(Ring),
    /// The call with this id stopped ringing: the caller gave up, or
    /// another device answered or declined it.
    Stopped(String),
}

/// Tells which calls ring on this device. Feed it every event of
/// [`Rings::EVENTS`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Rings;

impl Rings {
    /// The events calls ring and stop ringing through.
    pub const EVENTS: &[EventKind] = &[
        EventKind::IncomingCall,
        EventKind::MissedCall,
        EventKind::CallEndedElsewhere,
    ];

    /// What `event` says about calls ringing here.
    #[must_use]
    pub fn hear(self, event: &Event) -> Option<RingChange> {
        match event {
            Event::IncomingCall(call) => match &call.action {
                // Calls replayed from while natizap was offline are not
                // answered here; one without media for this device
                // cannot be.
                CallAction::Offer {
                    call_id,
                    is_video,
                    group_jid,
                    ..
                } if !call.offline && call.media().is_some() => Some(RingChange::Rang(Ring {
                    id: call_id.clone(),
                    // `@call` stanza: creator is the caller (fix412).
                    caller: crate::calls::caller_of(call)
                        .unwrap_or_else(|| ChatId::new(&call.from.to_non_ad().to_string())),
                    group: group_jid
                        .as_ref()
                        .map(|group| ChatId::new(&group.to_string())),
                    video: *is_video,
                    at: crate::calls::sent_at(call),
                    offer: Arc::new((**call).clone()),
                })),
                CallAction::Terminate { call_id, .. } => Some(RingChange::Stopped(call_id.clone())),
                _ => None,
            },
            Event::MissedCall(missed) => Some(RingChange::Stopped(missed.call_id.clone())),
            Event::CallEndedElsewhere(ended) => Some(RingChange::Stopped(ended.call_id.clone())),
            _ => None,
        }
    }
}

/// A waiting-room approval request heard outside any call this
/// device joined (fix410): the organiser has not joined yet, so
/// no join pump exists to hear it, but WhatsApp still tells the
/// organiser's devices -- the phone notifies -- and the app must
/// too. `link_token` names which scheduled call it is, to match
/// its Upcoming row; never log it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalRequest {
    Requested {
        call_id: String,
        creator: ChatId,
        user: ChatId,
        link_token: String,
    },
    Gone {
        user: ChatId,
    },
    /// Every waiting snapshot heard (fix416), decisive in the
    /// log Boss sends: source raw/typed, guard enabled, admin,
    /// creator is this account, waiting count, organiser match.
    /// No ids, no link token. Deduped per source+state.
    Snapshot {
        source: &'static str,
        enabled: bool,
        is_admin: bool,
        creator_own: bool,
        users: usize,
        organiser: bool,
    },
}

/// Who waits in a scheduled call's waiting room, read by
/// polling before the organiser joins (fix417).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPoll {
    pub call_id: String,
    pub creator: ChatId,
    pub users: Vec<ChatId>,
    /// Approval really guards this room (fix430): `users`
    /// wait to be let in. False: `users` already joined --
    /// the organiser chose no approval, so a join is news
    /// to notify, not a request to answer.
    pub approval_required: bool,
    /// Which scheduled call it is, to match its Upcoming row;
    /// never log it.
    pub link_token: String,
}

/// A call's sound, at [`VOICE_RATE`] in frames of [`VOICE_FRAME`]
/// samples.
#[derive(Debug, Clone)]
pub struct Voice {
    /// Frames heard by the microphone, to send.
    pub microphone: async_channel::Receiver<Vec<i16>>,
    /// Where frames received go to be played.
    pub speaker: async_channel::Sender<Vec<i16>>,
    /// Where standard Opus packets received go to be decoded and played:
    /// the other end's phone may send Opus instead of the call's own
    /// codec, which only it can tell.
    pub opus: async_channel::Sender<Vec<u8>>,
}

/// How far a call has come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallProgress {
    /// The other end's phone is ringing.
    Ringing,
    /// The other end picked up.
    Answered,
    /// Sound flows between both ends.
    Connected,
    /// The other end's camera came on (`true`) or went off.
    PeerVideo(bool),
    /// The other end asks to turn the call into a video call: answer with
    /// [`Protocol::accept_video`].
    VideoRequested(VideoRequest),
    /// The other end lost pictures and needs a keyframe to go on.
    KeyframeWanted,
    /// The other end turned their microphone off (`false`) or back on.
    PeerMicrophone(bool),
    /// This account joined a call link's room (fix400), before any
    /// media handle exists: which call it is, whose it is, and
    /// whether this account may let people in, is itself waiting
    /// to be let in, found approval already on, and -- when the
    /// organiser asked for approval -- whether turning it on was
    /// accepted. Told as it happens, while the join is still
    /// under way, because the organiser alone in the room gets
    /// no handle until somebody else connects, and the waiting
    /// people are exactly who must be seen before then.
    LinkJoined {
        call_id: String,
        creator: ChatId,
        is_admin: bool,
        in_waiting_room: bool,
        waiting_room_enabled: bool,
        approval_set: bool,
        /// Who already waits in the room at this join (fix416).
        waiting_users: usize,
    },
    /// A waiting snapshot the joined call's pump heard
    /// (fix416): source raw/typed, guard, admin, count,
    /// organiser match -- logged by the desk, no ids.
    WaitingSnapshot {
        source: &'static str,
        enabled: bool,
        is_admin: bool,
        users: usize,
        organiser: bool,
        /// Who the snapshot names waiting (fix425), so a
        /// pressed answer refused on a settling generation
        /// can be sent again on the next snapshot naming
        /// that user -- the diff alone told nobody, because
        /// a repeat snapshot changes nothing and emitted no
        /// new request.
        waiting: Vec<ChatId>,
    },
    /// Guard state read back by preview after the approval
    /// re-assert on the live call (fix416): approval_set=true
    /// with waiting_room_enabled=false (Boss log) proved the
    /// toggle was accepted, not that the guard stood.
    GuardVerified {
        enabled: bool,
        is_admin: bool,
    },
    /// This account is in the call's waiting room (fix400),
    /// waiting for the organiser to let it in.
    WaitingApproval,
    /// `user` is in the waiting room of call `call_id` (whose
    /// organiser is `creator`) asking to join (fix400); answer
    /// with [`Protocol::admit_waiting_user`] or
    /// [`Protocol::deny_waiting_user`]. Told once per waiting
    /// user per snapshot change, and may repeat when a snapshot
    /// is replayed: the same user asking twice is one request.
    JoinRequested {
        call_id: String,
        creator: ChatId,
        user: ChatId,
    },
    /// `user` is no longer waiting: let in, turned away, or gone.
    JoinRequestGone { user: ChatId },
    /// The call's authoritative roster (fix432): who else is
    /// connected, who else terminated, whether anyone else is
    /// present in any other state (ringing, waiting), and
    /// whether this account is connected. A participant
    /// terminating was only logged as a media event nobody
    /// read, so after a decline the stage and pill sat on
    /// Calling with the other end gone (Boss live).
    Roster {
        connected: Vec<ChatId>,
        terminated: Vec<ChatId>,
        others_present: bool,
        self_connected: bool,
    },
    /// Approval was re-asserted on the live call after the
    /// facade re-join (fix406), or refused: the organiser's log
    /// word on whether joiners really wait.
    ApprovalReasserted(bool),
    /// The call is over.
    Ended(CallEnd),
}

/// How a call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// It was answered and someone hung up.
    Finished,
    /// The other end turned it down.
    Declined,
    /// Nobody picked up.
    Unanswered,
    /// The connection could not be made or was lost.
    Failed(String),
}

/// What a call's media counted since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MediaCounts {
    /// Frames of the other end's sound that arrived and played.
    pub decoded: u32,
    /// Frames that never arrived, or late, and were made up to cover the
    /// gap.
    pub concealed: u32,
}

/// A call natizap takes part in. Clones control the same call.
#[derive(Clone)]
pub struct LiveCall {
    pub(crate) handle: CallHandle,
    progress: async_channel::Receiver<CallProgress>,
}

impl std::fmt::Debug for LiveCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveCall")
            .field("id", &self.handle.call_id())
            .finish_non_exhaustive()
    }
}

impl LiveCall {
    /// WhatsApp's id for the call.
    #[must_use]
    pub fn id(&self) -> &str {
        self.handle.call_id()
    }

    /// Stops or resumes sending the microphone's sound, and tells the
    /// other end. Muting takes effect even when the other end cannot be
    /// told; unmuting waits until it was.
    pub fn set_muted(&self, muted: bool, cx: &App) -> Task<Result<(), ActionError>> {
        let handle = self.handle.clone();
        actions::on_tokio(cx, async move {
            handle
                .set_muted(muted)
                .await
                .map_err(|error| ActionError::refused(&error))
        })
    }

    /// Lets `user` in from this live call's waiting room
    /// (fix418), answered on the handle's own generation.
    /// The unbound voip answer names whichever generation the
    /// registry holds at press time -- poll, pre-join or facade
    /// -- so Approve worked only when the press happened to
    /// land on the live one (Boss: sometimes working, nack
    /// 404 @call the rest). The handle is the generation the
    /// organiser actually joined with.
    pub fn admit_waiting(&self, user: &ChatId, cx: &App) -> Task<Result<(), ActionError>> {
        self.answer_waiting(user, true, cx)
    }

    /// Turns `user` away from this live call's waiting room
    /// (fix418), on the handle's own generation, as above.
    pub fn deny_waiting(&self, user: &ChatId, cx: &App) -> Task<Result<(), ActionError>> {
        self.answer_waiting(user, false, cx)
    }

    fn answer_waiting(
        &self,
        user: &ChatId,
        admit: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let user = match actions::jid(user) {
            Ok(user) => user,
            Err(error) => return Task::ready(Err(error)),
        };
        let handle = self.handle.clone();
        actions::on_tokio(cx, async move {
            let answered = if admit {
                handle.admit_waiting_user(&user).await
            } else {
                handle.deny_waiting_user(&user).await
            };
            answered.map_err(|error| ActionError::refused(&error))
        })
    }

    /// What the call's media has counted so far, to tell how well the
    /// connection carries it.
    #[must_use]
    pub fn media_counts(&self) -> MediaCounts {
        let stats = self.handle.media_stats();
        MediaCounts {
            decoded: stats.audio_frames_decoded,
            concealed: stats.audio_frames_concealed,
        }
    }

    /// How the call goes, step by step, ending with
    /// [`CallProgress::Ended`]. Clones share one queue: read it in one
    /// place.
    #[must_use]
    pub fn progress(&self) -> async_channel::Receiver<CallProgress> {
        self.progress.clone()
    }
}

/// Who may be prompted to admit waiting joiners (fix406),
/// shared with the waiting-snapshot pump: filled in once the
/// link preview and this account's addresses are known.
#[derive(Default)]
struct WaitingGate {
    organiser: bool,
    own: Vec<Jid>,
}

/// A link join's waiting-snapshot pump (fix406): its signals
/// and who it may prompt.
struct WaitingPump {
    signals: async_channel::Receiver<Arc<Event>>,
    gate: Arc<Mutex<WaitingGate>>,
}

/// Arming the approval guard on a scheduled call's link
/// (fix416), before any invitation goes out: the guard only
/// ever turned on when the organiser joined, so an invitee
/// joining first entered an unguarded room and was simply in
/// the call when the organiser arrived -- waiting_room_enabled
/// was still false at the organiser's own join (Boss log),
/// approval_set only after. The library has no create-time
/// guard; the toggle needs a live call generation, so arming
/// joins the link at the low level (no media), toggles
/// approval on, and reads the preview back: enabled there is
/// the proof the guard stands before the invitee can enter.
/// Already-enabled preview arms nothing and joins nothing, so
/// a multi-invitee send arms once.
pub(crate) struct GuardArm {
    pub(crate) admin: bool,
    pub(crate) toggle_ok: bool,
    pub(crate) preview_enabled: bool,
    pub(crate) waiting_users: usize,
}

pub(crate) async fn arm_approval_guard(client: &Client, link: &str, video: bool) -> GuardArm {
    use whatsapp_rust::wacore::types::group_call::CallLinkMedia;
    let media = if video {
        CallLinkMedia::Video
    } else {
        CallLinkMedia::Audio
    };
    let mut arm = GuardArm {
        admin: false,
        toggle_ok: false,
        preview_enabled: false,
        waiting_users: 0,
    };
    if let Ok(preview) = client.voip().preview_call_link(link, media).await {
        arm.admin = preview.is_admin;
        arm.preview_enabled = preview.waiting_room_enabled;
        if arm.preview_enabled {
            arm.toggle_ok = true;
            return arm;
        }
    }
    let Ok(join) = client.voip().join_call_link(link, media).await else {
        return arm;
    };
    arm.admin = join.is_admin;
    arm.waiting_users = join
        .waiting_room
        .as_ref()
        .map_or(0, |room| room.users.len());
    if !join.is_admin {
        return arm;
    }
    for _ in 0..2 {
        if client
            .voip()
            .set_approval_required(&join.call_id, &join.call_creator, true)
            .await
            .is_ok()
        {
            arm.toggle_ok = true;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(preview) = client.voip().preview_call_link(link, media).await {
            arm.preview_enabled = preview.waiting_room_enabled;
            if arm.preview_enabled {
                break;
            }
        }
    }
    arm
}

impl Protocol {
    /// Approval requests for calls this account organises, heard
    /// whether or not it joined the call yet (fix410): a global
    /// waiting-snapshot pump over the raw signaling the client
    /// always forwards. Only snapshots naming this account admin
    /// or creator prompt; an invitee's snapshot prompts nobody,
    /// and this account itself never asks itself.
    pub fn approval_requests(&self, cx: &App) -> async_channel::Receiver<ApprovalRequest> {
        let signals = self.subscribe(&[EventKind::IncomingCall, EventKind::RawNode]);
        let connection = self.connection.clone();
        let (tx, requests) = async_channel::unbounded();
        cx.background_spawn(async move {
            let mut waiting: std::collections::HashMap<String, HashSet<ChatId>> =
                std::collections::HashMap::new();
            let mut last_snapshot: Option<(&'static str, String, bool, bool, usize)> = None;
            while let Ok(event) = signals.recv().await {
                let (source, room) = match event.as_ref() {
                    Event::IncomingCall(call) => match &call.action {
                        CallAction::WaitingRoomUpdate { room } => {
                            ("typed", Some((**room).clone()))
                        }
                        _ => ("typed", None),
                    },
                    Event::RawNode(node) => ("raw", waiting_room_raw(node.get())),
                    _ => ("raw", None),
                };
                let Some(room) = room else { continue };
                let Ok(client) = connection.client() else {
                    continue;
                };
                let own: Vec<Jid> = [client.pn(), client.lid()]
                    .into_iter()
                    .flatten()
                    .map(|jid| jid.to_non_ad())
                    .collect();
                let creator_own = own.contains(&room.call_creator.to_non_ad());
                let organiser = room.is_admin || creator_own;
                // fix416: every snapshot is logged by the desk,
                // organiser match or not -- silence before meant
                // nobody could tell "no snapshot arrived" from
                // "snapshot arrived, match failed".
                let snapshot_key = (
                    source,
                    room.call_id.clone(),
                    room.enabled,
                    organiser,
                    room.users.len(),
                );
                if last_snapshot.as_ref() != Some(&snapshot_key) {
                    last_snapshot = Some(snapshot_key);
                    let _ = tx
                        .send(ApprovalRequest::Snapshot {
                            source,
                            enabled: room.enabled,
                            is_admin: room.is_admin,
                            creator_own,
                            users: room.users.len(),
                            organiser,
                        })
                        .await;
                }
                if !organiser {
                    continue;
                }
                let now: HashSet<ChatId> = room
                    .users
                    .iter()
                    .filter(|user| !own.contains(&user.jid.to_non_ad()))
                    .map(|user| ChatId::new(&user.jid.to_non_ad().to_string()))
                    .collect();
                let before = waiting.entry(room.call_id.clone()).or_default();
                let creator = ChatId::new(&room.call_creator.to_non_ad().to_string());
                for user in now.difference(before) {
                    let _ = tx
                        .send(ApprovalRequest::Requested {
                            call_id: room.call_id.clone(),
                            creator: creator.clone(),
                            user: user.clone(),
                            link_token: room.link_token.clone(),
                        })
                        .await;
                }
                for user in before.difference(&now) {
                    let _ = tx.send(ApprovalRequest::Gone { user: user.clone() }).await;
                }
                *before = now;
            }
        })
        .detach();
        requests
    }

    /// Who waits to join the scheduled call at `link`, asked
    /// before the organiser joins (fix417). WhatsApp pushes no
    /// waiting snapshot to an unjoined organiser -- the phone
    /// notifies, the app heard nothing until the organiser
    /// joined (Boss log fix416: guard armed, snapshot users=0
    /// at create, then silence). The preview carries no
    /// waiting users, only enabled/admin, so polling is the
    /// same low-level link join guard-arming already makes
    /// (no media): its ack names who waits. `None` when this
    /// account is not the room's admin or the ask was refused.
    pub fn poll_waiting(
        &self,
        link: String,
        video: bool,
        approval: bool,
        cx: &App,
    ) -> Task<Result<Option<WaitingPoll>, ActionError>> {
        self.connection.run(cx, move |client| async move {
            use whatsapp_rust::wacore::types::group_call::CallLinkMedia;
            let media = if video {
                CallLinkMedia::Video
            } else {
                CallLinkMedia::Audio
            };
            let Ok(join) = client.voip().join_call_link(&link, media).await else {
                return Ok(None);
            };
            // fix430: only the organiser's own room is
            // polled. Approval chosen: admin or nothing, and
            // a fallen guard is re-armed. Approval off: the
            // join ack's group roster names who already
            // joined, which is the notification Boss missed.
            let own_room = join.is_admin
                || [client.pn(), client.lid()]
                    .into_iter()
                    .flatten()
                    .any(|jid| jid.to_non_ad() == join.call_creator.to_non_ad());
            if !own_room {
                return Ok(None);
            }
            if approval && !join.waiting_room_enabled {
                // Guard fell off since arming: put it back
                // before anyone else can walk in unasked.
                let _ = client
                    .voip()
                    .set_approval_required(&join.call_id, &join.call_creator, true)
                    .await;
            }
            let own: Vec<Jid> = [client.pn(), client.lid()]
                .into_iter()
                .flatten()
                .map(|jid| jid.to_non_ad())
                .collect();
            let guarded = approval || join.waiting_room_enabled;
            let room = join.waiting_room.as_ref();
            let mut users: Vec<ChatId> = room.map_or_else(Vec::new, |room| {
                room.users
                    .iter()
                    .filter(|user| !own.contains(&user.jid.to_non_ad()))
                    .map(|user| ChatId::new(&user.jid.to_non_ad().to_string()))
                    .collect()
            });
            if !guarded {
                // Approval off (fix430): who is in the room
                // already, from the join ack's roster.
                if let Some(group) = &join.group {
                    for participant in &group.participants {
                        // fix433: self under either address
                        // is not a joiner; the roster names
                        // this account by LID with its number
                        // beside it, and matching only the
                        // roster address could tell the
                        // organiser they joined themselves --
                        // or, the other way, drop the real
                        // joiner as self.
                        let is_self = own.contains(&participant.jid.to_non_ad())
                            || participant
                                .pn
                                .as_ref()
                                .is_some_and(|pn| own.contains(&pn.to_non_ad()));
                        if participant.state.as_deref() != Some("connected") || is_self {
                            continue;
                        }
                        let user =
                            ChatId::new(&participant.jid.to_non_ad().to_string());
                        if !users.contains(&user) {
                            users.push(user);
                        }
                    }
                }
            }
            Ok(Some(WaitingPoll {
                call_id: join.call_id.clone(),
                creator: ChatId::new(&join.call_creator.to_non_ad().to_string()),
                users,
                approval_required: guarded,
                link_token: room.map_or_else(
                    || link.rsplit('/').next().unwrap_or_default().to_owned(),
                    |room| room.link_token.clone(),
                ),
            }))
        })
    }

    /// Follows calls into missed ones, knowing which this device answered.
    #[must_use]
    pub fn ringing(&self) -> Ringing {
        Ringing::new(self.answered.clone())
    }

    /// Follows calls into the call history, knowing which this device
    /// answered.
    #[must_use]
    pub fn call_follower(&self) -> CallFollower {
        CallFollower::new(self.answered.clone())
    }

    /// This account's own addresses (fix432), so a call
    /// roster can tell this account from the other people.
    fn own_jids(&self) -> Vec<Jid> {
        self.connection
            .client()
            .map(|client| {
                [client.pn(), client.lid()]
                    .into_iter()
                    .flatten()
                    .map(|jid| jid.to_non_ad())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Calls `peer`, a person or a group, with `voice` as the call's sound and, for a video
    /// call, `video` as its pictures.
    pub fn place_call(
        &self,
        peer: &ChatId,
        voice: Voice,
        video: Option<Video>,
        cx: &App,
    ) -> Task<Result<LiveCall, ActionError>> {
        let to = match actions::jid(peer) {
            Ok(to) => to,
            Err(error) => return Task::ready(Err(error)),
        };
        let signals = self.subscribe(&[EventKind::IncomingCall, EventKind::RawNode]);
        let opus = voice.opus.clone();
        let video = video.map(|video| video.endpoints(cx));
        let group = peer.is_group();
        let started = self.connection.run(cx, move |client| async move {
            let handle = if group {
                // A group's call rings its members as they are now.
                Box::pin(place_group_call(&client, &to, voice, video)).await
            } else {
                let voip = client.voip();
                let call = voip.call(&to).audio(voice.microphone, voice.speaker);
                let call = match video {
                    Some((camera, screen)) => call.video(camera, screen),
                    None => call,
                };
                call.start()
                    .await
                    .map_err(|error| ActionError::refused(&error))
            }?;
            Ok((handle, client.acquire_raw_node_forwarding()))
        });
        let (tell, progress) = async_channel::unbounded();
        follow(
            started,
            signals,
            None,
            opus,
            false,
            self.own_jids(),
            tell,
            progress,
            cx,
        )
        .0
    }

    /// Makes a call link to join by, for a scheduled call being
    /// created (fix382): its address, `call.whatsapp.com/video/…`
    /// or `…/voice/…`.
    pub fn create_call_link(&self, video: bool, cx: &App) -> Task<Result<String, ActionError>> {
        self.connection.run(cx, move |client| async move {
            use whatsapp_rust::wacore::types::group_call::CallLinkMedia;
            let media = if video {
                CallLinkMedia::Video
            } else {
                CallLinkMedia::Audio
            };
            client
                .voip()
                .create_call_link(media)
                .await
                .map(|link| link.url())
                .map_err(|error| ActionError::refused(&error))
        })
    }

    /// Starts/joins a scheduled call (fix382) whose invitation is
    /// in `peer`'s chat, by its join `link`, with `voice` as its
    /// sound and, for a video call, `video` as its pictures. The
    /// link itself says which kind of call it is (fix390):
    /// joining by the call window's guess instead — camera ends
    /// present or not — made the library refuse a video link
    /// joined without a camera, and a voice link joined with one.
    /// A video link needs video ends, as the library insists; an
    /// audio link takes none, so ends offered to one are dropped
    /// rather than refused.
    ///
    /// Which call is actually placed (fix395): joining a call
    /// link rings nobody -- WhatsApp behaviour, not a bug: alone
    /// in the link's room the library waits inside `start()` for
    /// someone else to connect (the relay is allocated only
    /// then), so the organiser waited and the invited members
    /// heard nothing, and no handle exists yet to ring them
    /// with. So when the invitation's chat names who to ring --
    /// a person, or a group whose members a group call rings --
    /// starting the scheduled call places that real call offer
    /// instead, and the other side's phone rings as an incoming
    /// call. The link itself is only the fallback for a chat
    /// that names nobody callable (no participant list), where
    /// waiting in the link's room is all WhatsApp offers; that
    /// fallback also sends the chat one call-started message
    /// carrying the link, so somebody is told. Plainly: a real
    /// offer and the link's room are different calls -- someone
    /// who joins by the link alone (a guest, another app) will
    /// not meet a call placed this way, and vice versa.
    ///
    /// Approval (fix400) is the exception that must use the
    /// link's room: a waiting room exists only there, so when
    /// the organiser chose "Need approval to join" (`approval`,
    /// remembered only on their own copy), starting joins by
    /// link alone -- nobody rings -- sends the chat the
    /// call-started message with the link, and turns approval
    /// on in the live room. The same link-only join happens
    /// when the link's preview says approval is already on:
    /// that is the invitee arriving at a guarded call (their
    /// invitation carries no approval field to know it by), who
    /// then waits in the waiting room instead of ringing the
    /// organiser into a different call.
    ///
    /// The progress receiver is handed back beside the started
    /// call, not only inside it: while the organiser waits alone
    /// in the room there is no handle yet -- `start()` returns
    /// only once somebody connects -- and who is asking to join
    /// must be told during that wait, not after it. Read it in
    /// one place; it is the same queue the live call carries.
    pub fn join_call_link(
        &self,
        link: &str,
        peer: &ChatId,
        approval: bool,
        voice: Voice,
        video: Option<Video>,
        cx: &App,
    ) -> (
        Task<Result<LiveCall, ActionError>>,
        async_channel::Receiver<CallProgress>,
    ) {
        let signals = self.subscribe(&[EventKind::IncomingCall, EventKind::RawNode]);
        // A second subscription for waiting-room snapshots
        // (fix400, widened fix406): pumped into progress for
        // the call's whole life, not only while `start()` is
        // under way -- the organiser got no approval prompt
        // once the handle had landed. Raw nodes ride along:
        // the library suppresses the typed snapshot's dispatch
        // when its registry rejects it, and the raw snapshot
        // is the only word left then. This pump is the one
        // teller of waiting snapshots; the watch stays silent
        // on them, so no replay can resurrect a gone request.
        // fix425: own addresses in the gate from the start,
        // not only once the preview lands. A snapshot in
        // that window named this account creator with
        // is_admin false, the gate knew neither word, and
        // the organiser match failed -- the snapshot was
        // logged rejected/unauthorized and nobody prompted.
        let own_now: Vec<Jid> = self
            .connection
            .client()
            .map(|client| {
                [client.pn(), client.lid()]
                    .into_iter()
                    .flatten()
                    .map(|jid| jid.to_non_ad())
                    .collect()
            })
            .unwrap_or_default();
        let gate = Arc::new(Mutex::new(WaitingGate {
            organiser: approval,
            own: own_now,
        }));
        let early = WaitingPump {
            signals: self.subscribe(&[EventKind::IncomingCall, EventKind::RawNode]),
            gate: gate.clone(),
        };
        let opus = voice.opus.clone();
        let (tell, progress) = async_channel::unbounded();
        // `call.whatsapp.com/video/…` or `…/voice/…`: the segment
        // is the call's kind. A bare token carries none, and the
        // ends offered are the only word then.
        let link_video = if link.contains("/video/") {
            Some(true)
        } else if link.contains("/voice/") || link.contains("/audio/") {
            Some(false)
        } else {
            None
        };
        let video_ends = match link_video {
            Some(false) => None,
            _ => video.map(|video| video.endpoints(cx)),
        };
        if link_video == Some(true) && video_ends.is_none() {
            // Said plainly in the call window instead of a join
            // the library would refuse behind a calling screen.
            return (
                Task::ready(Err(ActionError::Rejected(
                    "this is a video call link and no camera could be opened for it".into(),
                ))),
                progress,
            );
        }
        tracing::info!(
            video = link_video.unwrap_or(video_ends.is_some()),
            approval,
            "joining a scheduled call by its link"
        );
        let link = link.to_owned();
        let peer = peer.clone();
        let told = tell.clone();
        let started = self.connection.run(cx, move |client| async move {
            use whatsapp_rust::wacore::types::group_call::CallLinkMedia;
            let video_call = link_video.unwrap_or(video_ends.is_some());
            let media = if video_call {
                CallLinkMedia::Video
            } else {
                CallLinkMedia::Audio
            };
            // Who the invitation names, when it names anyone
            // callable (fix395): a group rings its members, a
            // person rings on their phone. Anything else -- a
            // broadcast, a channel, a bot, an address that does
            // not parse -- has no participant list to ring, and
            // the link below is the only way in.
            let own: Vec<Jid> = [client.pn(), client.lid()]
                .into_iter()
                .flatten()
                .map(|jid| jid.to_non_ad())
                .collect();
            let ring = actions::jid(&peer).ok().filter(|to| {
                (peer.is_group() || to.is_pn() || to.is_lid()) && !own.contains(&to.to_non_ad())
            });
            // The link's own word on approval (fix400), asked
            // before choosing: an invitee's copy cannot know the
            // organiser guarded the call, but the preview can.
            // A preview WhatsApp refuses decides nothing: the
            // organiser's own approval choice still joins by
            // link, and without it the ringing call goes ahead
            // as before.
            let preview = match client.voip().preview_call_link(&link, media).await {
                Ok(preview) => Some(preview),
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "scheduled call link preview refused; approval state unknown"
                    );
                    None
                }
            };
            let guarded = preview
                .as_ref()
                .is_some_and(|preview| preview.waiting_room_enabled);
            // Who the waiting pump may prompt (fix406): the
            // organiser who chose approval, or whoever the
            // preview names admin of this link's room.
            if let Ok(mut gate) = gate.lock() {
                gate.organiser = approval
                    || preview
                        .as_ref()
                        .is_some_and(|preview| preview.is_admin);
                gate.own = own.clone();
            }
            // fix411: a scheduled Join always enters the link's
            // room, approval or not. Ringing the invitee placed a
            // different call: the invitee who tapped the link sat
            // in the room "waiting for other" while the organiser
            // was in the ringing call, and only a phone joining
            // the room itself connected them. The started message
            // below is how the chat is told, as WhatsApp does.
            let link_only = true;
            let handle = if link_only {
                // Nobody rings on this path, so the chat is told
                // the call started, with the link to tap -- but
                // only by whoever started it: the organiser who
                // chose approval, or the fallback with nobody to
                // ring. An invitee arriving at a guarded call
                // announces nothing. A link WhatsApp would not
                // preview is not announced; the join itself
                // still runs and reports its failure.
                if (approval
                    || ring.is_none()
                    || preview.as_ref().is_some_and(|p| p.is_admin))
                    && preview.is_some()
                    && peer.is_conversation()
                    && let Ok(to) = actions::jid(&peer)
                {
                    let (client, link) = (client.clone(), link.clone());
                    // fix413: group is read before the spawn so
                    // `peer` itself is not moved into it; the join
                    // below still names `peer` as creator.
                    let group = peer.is_group();
                    // fix424: once per link and chat. Every
                    // join/rejoin used to announce again; the
                    // invitee's phone filled with started
                    // messages for one call.
                    if claim_started(&link, &peer) {
                        let peer = peer.clone();
                        tokio::spawn(async move {
                            let invite = remembered_invite(&link);
                            let text = call_started_text(
                                &link,
                                video_call,
                                group,
                                approval,
                                invite.as_ref(),
                            );
                            match actions::send_text(client, to, text, None, Vec::new(), group)
                                .await
                            {
                                Ok(_) => {
                                    tracing::info!(
                                        group,
                                        "scheduled call started message sent"
                                    );
                                }
                                Err(error) => {
                                    // Nobody was told: the next
                                    // join may announce again.
                                    release_started(&link, &peer);
                                    tracing::warn!(
                                        %error,
                                        "scheduled call started message failed"
                                    );
                                }
                            }
                        });
                    } else {
                        tracing::info!(
                            "scheduled call started message already sent for this link and chat; not repeating it on rejoin"
                        );
                    }
                }
                // Join once at the low level before the facade
                // start (fix400): it is the only word on which
                // call this link is, whose it is, whether this
                // account may let people in, and whether it is
                // itself waiting -- and approval can only be
                // turned on against that live call. Plainly:
                // the facade start below then joins the same
                // link a second time, under a new generation;
                // whether the approval set here survives that
                // re-join is the server's word, not proven here,
                // and the desk's log line says so. A low-level
                // join refused is not the end: the facade join
                // still runs and its answer is the one shown.
                let mut joined: Option<(String, Jid, bool)> = None;
                // fix411: one join generation unless approval must
                // be turned on. The low-level pre-join plus facade
                // re-join left the invitee waiting under the first
                // generation while media waited under the second;
                // the organiser's admit named the first and the
                // invitee never left "waiting for other". Without
                // approval to set, the facade join is the only
                // join, and the preview already said admin/guarded.
                if !approval {
                    let is_admin = preview.as_ref().is_some_and(|p| p.is_admin);
                    let _ = told.try_send(CallProgress::LinkJoined {
                        call_id: String::new(),
                        creator: peer.clone(),
                        is_admin,
                        in_waiting_room: guarded && !is_admin,
                        waiting_room_enabled: guarded,
                        approval_set: false,
                        waiting_users: 0,
                    });
                    if guarded && !is_admin {
                        let _ = told.try_send(CallProgress::WaitingApproval);
                    }
                }
                match if approval {
                    client.voip().join_call_link(&link, media).await.map(Some)
                } else {
                    Ok(None)
                } {
                    Ok(Some(join)) => {
                        joined = Some((
                            join.call_id.clone(),
                            join.call_creator.clone(),
                            join.is_admin,
                        ));
                        let mut approval_set = false;
                        if approval && join.is_admin {
                            match client
                                .voip()
                                .set_approval_required(&join.call_id, &join.call_creator, true)
                                .await
                            {
                                Ok(()) => approval_set = true,
                                Err(error) => tracing::warn!(
                                    %error,
                                    call = %join.call_id,
                                    "approval could not be turned on for the scheduled call"
                                ),
                            }
                        } else if approval {
                            tracing::warn!(
                                call = %join.call_id,
                                "approval was asked for but this account is not the call's admin;                                  it cannot turn approval on"
                            );
                        }
                        let creator =
                            ChatId::new(&join.call_creator.to_non_ad().to_string());
                        let _ = told.try_send(CallProgress::LinkJoined {
                            call_id: join.call_id.clone(),
                            creator: creator.clone(),
                            is_admin: join.is_admin,
                            in_waiting_room: join.in_waiting_room,
                            waiting_room_enabled: join.waiting_room_enabled,
                            approval_set,
                            waiting_users: join
                                .waiting_room
                                .as_ref()
                                .map_or(0, |room| room.users.len()),
                        });
                        if join.in_waiting_room {
                            let _ = told.try_send(CallProgress::WaitingApproval);
                        }
                        // Whoever already waits in the room asks
                        // now, not at the next snapshot. Never
                        // this account itself.
                        if (join.is_admin || approval)
                            && let Some(room) = &join.waiting_room
                        {
                            for user in &room.users {
                                if own.contains(&user.jid.to_non_ad()) {
                                    continue;
                                }
                                let _ = told.try_send(CallProgress::JoinRequested {
                                    call_id: join.call_id.clone(),
                                    creator: creator.clone(),
                                    user: ChatId::new(
                                        &user.jid.to_non_ad().to_string(),
                                    ),
                                });
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(
                        %error,
                        "low-level scheduled call link join refused;                          joining by the facade alone, approval state unproven"
                    ),
                }
                // Approval re-asserted against the facade
                // re-join's generation while it starts (fix406):
                // approval set on the low-level join alone did
                // not reliably survive the second join -- the
                // invitee could enter, or wait with nobody
                // prompted. The toggle names the call, so each
                // try lands on whichever generation is current;
                // between joins it simply fails and retries.
                let reassert_stop = Arc::new(AtomicBool::new(false));
                if approval
                    && let Some((call_id, creator, _)) = joined.clone()
                {
                    let (client, stop, told) =
                        (client.clone(), reassert_stop.clone(), told.clone());
                    tokio::spawn(async move {
                        while !stop.load(Ordering::Relaxed) {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            match client
                                .voip()
                                .set_approval_required(&call_id, &creator, true)
                                .await
                            {
                                Ok(()) => {
                                    // fix411: once is enough. Toggling
                                    // approval every second while the
                                    // organiser waited alone kept
                                    // resetting the waiting room the
                                    // invitee was admitted from.
                                    let _ = told
                                        .try_send(CallProgress::ApprovalReasserted(true));
                                    break;
                                }
                                Err(error) => tracing::warn!(
                                    %error,
                                    "approval re-assert during scheduled call start refused"
                                ),
                            }
                        }
                    });
                }
                let voip = client.voip();
                let call = voip
                    .call_link(&link, media)
                    .audio(voice.microphone, voice.speaker);
                let call = match video_ends {
                    Some((camera, screen)) => call.video(camera, screen),
                    None => call,
                };
                let started = Box::pin(call.start()).await;
                reassert_stop.store(true, Ordering::Relaxed);
                let handle = started.map_err(|error| ActionError::refused(&error))?;
                // And once on the live handle itself (fix406),
                // for everyone who joins from here on.
                if approval {
                    match handle.set_approval_required(true).await {
                        Ok(()) => {
                            let _ = told.try_send(CallProgress::ApprovalReasserted(true));
                        }
                        Err(error) => {
                            tracing::warn!(
                                %error,
                                "approval re-assert on the live scheduled call refused"
                            );
                            let _ =
                                told.try_send(CallProgress::ApprovalReasserted(false));
                        }
                    }
                    // fix416: read the guard back. A toggle
                    // accepted is not a guard standing; the
                    // preview's word is what the next joiner
                    // meets, and the desk logs it.
                    if let Ok(preview) = client.voip().preview_call_link(&link, media).await {
                        let _ = told.try_send(CallProgress::GuardVerified {
                            enabled: preview.waiting_room_enabled,
                            is_admin: preview.is_admin,
                        });
                    }
                }
                handle
            } else {
                match ring {
                    Some(to) if peer.is_group() => {
                        tracing::info!(
                            "starting scheduled call as a group call ringing its members"
                        );
                        Box::pin(place_group_call(&client, &to, voice, video_ends)).await?
                    }
                    Some(to) => {
                        tracing::info!(
                            "starting scheduled call as a direct call ringing the invitee"
                        );
                        let voip = client.voip();
                        let call = voip.call(&to).audio(voice.microphone, voice.speaker);
                        let call = match video_ends {
                            Some((camera, screen)) => call.video(camera, screen),
                            None => call,
                        };
                        Box::pin(call.start())
                            .await
                            .map_err(|error| ActionError::refused(&error))?
                    }
                    // `link_only` above already took this case.
                    None => unreachable!("no one to ring joins by link"),
                }
            };
            Ok((handle, client.acquire_raw_node_forwarding()))
        });
        follow(
            started,
            signals,
            Some(early),
            opus,
            false,
            self.own_jids(),
            tell,
            progress,
            cx,
        )
    }

    /// Lets `user` into call `call_id`'s waiting room (fix400),
    /// whose organiser is `creator`, as a JoinRequested progress
    /// named them.
    pub fn admit_waiting_user(
        &self,
        call_id: &str,
        creator: &ChatId,
        user: &ChatId,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.waiting_room_answer(call_id, creator, user, true, cx)
    }

    /// Turns `user` away from call `call_id`'s waiting room
    /// (fix400), whose organiser is `creator`.
    pub fn deny_waiting_user(
        &self,
        call_id: &str,
        creator: &ChatId,
        user: &ChatId,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        self.waiting_room_answer(call_id, creator, user, false, cx)
    }

    fn waiting_room_answer(
        &self,
        call_id: &str,
        creator: &ChatId,
        user: &ChatId,
        admit: bool,
        cx: &App,
    ) -> Task<Result<(), ActionError>> {
        let (creator, user) = match (actions::jid(creator), actions::jid(user)) {
            (Ok(creator), Ok(user)) => (creator, user),
            (Err(error), _) | (_, Err(error)) => return Task::ready(Err(error)),
        };
        let call_id = call_id.to_owned();
        self.connection.run(cx, move |client| async move {
            let voip = client.voip();
            let answered = if admit {
                voip.admit_waiting_user(&call_id, &creator, &user).await
            } else {
                voip.deny_waiting_user(&call_id, &creator, &user).await
            };
            answered.map_err(|error| ActionError::refused(&error))
        })
    }

    /// Answers `ring`, with `voice` as the call's sound and, when the
    /// caller turned their camera on, `video` as its pictures.
    pub fn answer_call(
        &self,
        ring: &Ring,
        voice: Voice,
        video: Option<Video>,
        cx: &App,
    ) -> Task<Result<LiveCall, ActionError>> {
        let signals = self.subscribe(&[EventKind::IncomingCall, EventKind::RawNode]);
        let opus = voice.opus.clone();
        // Before answering: the caller may hang up before the answer
        // returns, and that call was not missed either.
        self.answered.insert(&ring.id);
        let (answered, id, offer) = (
            self.answered.clone(),
            ring.id.clone(),
            Arc::clone(&ring.offer),
        );
        // An offer without video takes none: the library refuses it.
        let video = video
            .filter(|_| ring.video)
            .map(|video| video.endpoints(cx));
        let started = self.connection.run(cx, move |client| async move {
            let voip = client.voip();
            let answer = voip.accept(&offer).audio(voice.microphone, voice.speaker);
            let answer = match video {
                Some((camera, screen)) => answer.video(camera, screen),
                None => answer,
            };
            // The answer's setup is large: on the heap, not the stack.
            let started = Box::pin(answer.start()).await;
            if started.is_err() {
                answered.forget(&id);
            }
            let handle = started.map_err(|error| ActionError::refused(&error))?;
            Ok((handle, client.acquire_raw_node_forwarding()))
        });
        let (tell, progress) = async_channel::unbounded();
        follow(
            started,
            signals,
            None,
            opus,
            true,
            self.own_jids(),
            tell,
            progress,
            cx,
        )
        .0
    }

    /// Turns `ring` down.
    pub fn decline_call(&self, ring: &Ring, cx: &App) -> Task<Result<(), ActionError>> {
        let offer = Arc::clone(&ring.offer);
        self.connection.run(cx, move |client| async move {
            client
                .voip()
                .reject(&offer)
                .await
                .map_err(|error| ActionError::refused(&error))
        })
    }

    /// Ends `call`, telling the other end. Its sound stops even when the
    /// other end cannot be told.
    pub fn hang_up(&self, call: &LiveCall, cx: &App) -> Task<Result<(), ActionError>> {
        let handle = call.handle.clone();
        let told = self.connection.run(cx, {
            let handle = handle.clone();
            move |client| async move {
                client
                    .voip()
                    .terminate(handle.call_id(), &handle.peer_jid(), handle.call_creator())
                    .await
                    .map_err(|error| ActionError::refused(&error))
            }
        });
        cx.background_spawn(async move {
            let told = told.await;
            handle.hangup_local().await;
            told
        })
    }
}

/// The most other members a WhatsApp group call can ring: 32 people in
/// the call, this account one of them. A group with more cannot be
/// rung whole; WhatsApp's own clients ask who to ring instead, which
/// natizap does not yet, so the call is refused in words, below.
const GROUP_CALL_MAX_REMOTE: usize = 31;

/// The one message the link fallback of a starting scheduled
/// call sends its chat (fix395): plain words a phone notification
/// shows, the join link to tap, and `@all` in a group so it
/// notifies even in a muted group. A bare link token is written
/// out as the address a phone opens.
/// What invitations sent from here said, by link token
/// (fix424), so the call-started message can carry the same
/// title and details the invitation text did. In memory only:
/// after a restart, or for a call scheduled on the phone, the
/// started text falls back to its plain form. Bounded by the
/// invitations one session sends; a token is one call.
static INVITES: Mutex<Option<HashMap<String, ScheduledCall>>> = Mutex::new(None);

/// Remembers an invitation this account just sent (fix424).
pub(crate) fn remember_invite(link: &str, call: &ScheduledCall) {
    let mut invites = INVITES.lock().unwrap_or_else(PoisonError::into_inner);
    invites
        .get_or_insert_with(HashMap::new)
        .insert(link_token(link).to_owned(), call.clone());
}

fn remembered_invite(link: &str) -> Option<ScheduledCall> {
    INVITES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|invites| invites.get(link_token(link)).cloned())
}

/// A call link's token: its last segment, the same whether
/// the link arrived whole or as the bare token.
fn link_token(link: &str) -> &str {
    link.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(link)
}

/// Chats already told a scheduled call started, by link token
/// and chat (fix424): every join and rejoin spawned the
/// started message again -- Boss's invitee got it at 10:12,
/// 10:14, 10:14, 10:15, 10:43 and 10:45 for one call. Once
/// per link and chat is the announcement; rejoining is not
/// news. In memory only, so a restart can announce once more
/// -- the protocol layer has no store of its own to persist
/// the marker in, and plumbing one through every join for
/// this alone was not worth the churn.
static STARTED_TOLD: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Claims the one started announcement for `link` in `peer`:
/// `true` for the first claim, `false` for every rejoin
/// after it. A failed send releases the claim, so the next
/// join can still announce a call nobody was told about.
fn claim_started(link: &str, peer: &ChatId) -> bool {
    let mut told = STARTED_TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    told.get_or_insert_with(HashSet::new)
        .insert(started_key(link, peer))
}

fn release_started(link: &str, peer: &ChatId) {
    let mut told = STARTED_TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(told) = told.as_mut() {
        told.remove(&started_key(link, peer));
    }
}

fn started_key(link: &str, peer: &ChatId) -> String {
    format!("{}|{}", link_token(link), peer.as_str())
}

/// The call-started message (fix424): the invitation's own
/// title and detail lines when this account sent that
/// invitation, approval named when the join knows it, and
/// the plain started line otherwise -- never a bare link
/// when the details are known here.
fn call_started_text(
    link: &str,
    video: bool,
    group: bool,
    approval: bool,
    invite: Option<&ScheduledCall>,
) -> String {
    let full_link = if link.contains("call.whatsapp.com") {
        link.to_owned()
    } else {
        let kind = if video { "video" } else { "voice" };
        format!("https://call.whatsapp.com/{kind}/{link}")
    };
    let mention = if group { "@all " } else { "" };
    let Some(invite) = invite else {
        let approval = if approval {
            "\n\u{1f512} Need approval to join"
        } else {
            ""
        };
        return format!(
            "{mention}\u{1f4de} Scheduled call started.{approval}\nJoin here: {full_link}"
        );
    };
    let title = if invite.title.trim().is_empty() {
        "Scheduled call"
    } else {
        invite.title.trim()
    };
    let mut text = format!("{mention}\u{1f4de} Scheduled call started: {title}");
    // The remembered copy may predate the approval choice
    // being turned on for this join; either word names it.
    let mut details = invite.clone();
    details.approval_required |= approval;
    for line in actions::scheduled_detail_lines(&details, None) {
        text.push('\n');
        text.push_str(&line);
    }
    text.push_str(&format!("\nJoin here: {full_link}"));
    text
}

/// Places a call bound to `group`, ringing its members as they are now.
///
/// The roster is fetched fresh and the members to ring chosen here,
/// rather than handed to the client's group-bound builder: that one
/// rings whoever its cached roster holds, so a stale cache (only this
/// account synced so far, a member under both their addresses) or a
/// group past the call's size failed setup with the client's bare
/// "group-bound call requires 1..=31 remote users", which says neither
/// which group nor what to do. Here this account is left out under
/// either of its addresses, duplicates ring once, and a group nobody
/// else is in, or too many are, is refused in plain words. When the
/// fresh roster cannot be fetched, the cached one is tried as before.
async fn place_group_call(
    client: &Client,
    group: &Jid,
    voice: Voice,
    video: Option<(
        async_channel::Receiver<Vec<u8>>,
        async_channel::Sender<VideoFrame>,
    )>,
) -> Result<CallHandle, ActionError> {
    let targets = match client.groups().fetch_metadata(group).await {
        Ok(metadata) => {
            let own: Vec<Jid> = [client.pn(), client.lid()]
                .into_iter()
                .flatten()
                .map(|jid| jid.to_non_ad())
                .collect();
            let members: Vec<(Jid, Option<Jid>, Option<Jid>)> = metadata
                .participants
                .into_iter()
                .map(|member| (member.jid, member.phone_number, member.lid))
                .collect();
            Some(ring_targets(&members, &own))
        }
        Err(error) => {
            tracing::warn!(%error, "no fresh group roster for a call; ringing the cached one");
            None
        }
    };
    let others = targets.as_ref().map(Vec::len);
    if let Some(others) = others {
        if others == 0 {
            return Err(ActionError::Rejected(
                "no one else is in this group to call".to_owned(),
            ));
        }
        if others > GROUP_CALL_MAX_REMOTE {
            return Err(ActionError::Rejected(format!(
                "this group has {others} other members and a WhatsApp group call can ring at most {GROUP_CALL_MAX_REMOTE} of them"
            )));
        }
    }
    let voip = client.voip();
    let started = match &targets {
        Some(targets) => {
            let call = voip
                .group_call(targets)
                .group(group.to_non_ad())
                .audio(voice.microphone, voice.speaker);
            let call = match video {
                Some((camera, screen)) => call.video(camera, screen),
                None => call,
            };
            Box::pin(call.start()).await
        }
        None => {
            let call = voip
                .group_call_by_id(group)
                .audio(voice.microphone, voice.speaker);
            let call = match video {
                Some((camera, screen)) => call.video(camera, screen),
                None => call,
            };
            Box::pin(call.start()).await
        }
    };
    started.map_err(|error| group_call_error(&error, others))
}

/// Who a group call rings: every member but this account, known by any
/// of its addresses (`own`), each once however many addresses the
/// roster lists them under. A member is their address in the group,
/// their phone-number address and their LID address, as known.
fn ring_targets(members: &[(Jid, Option<Jid>, Option<Jid>)], own: &[Jid]) -> Vec<Jid> {
    let mut seen: HashSet<Jid> = HashSet::new();
    let mut targets = Vec::new();
    for (address, phone, lid) in members {
        let addresses = [Some(address), phone.as_ref(), lid.as_ref()]
            .into_iter()
            .flatten()
            .map(Jid::to_non_ad);
        if addresses.clone().any(|address| own.contains(&address)) {
            continue;
        }
        // The same person under two roster entries rings once, under
        // whichever address came first.
        if addresses.into_iter().any(|address| !seen.insert(address)) {
            continue;
        }
        targets.push(address.to_non_ad());
    }
    targets
}

/// A group call's setup failure in words that say what happened: the
/// client's own ("call setup failed: group-bound call requires
/// 1..=31 remote users") names neither the group nor the remedy.
/// `others` is how many members were to ring, when the roster was
/// fetched fresh.
fn group_call_error(error: &dyn std::fmt::Display, others: Option<usize>) -> ActionError {
    let said = error.to_string();
    if said.contains("remote users") {
        return ActionError::Rejected(match others {
            Some(0) => "no one else is in this group to call".to_owned(),
            Some(others) => format!(
                "this group has {others} other members and a WhatsApp group call can ring at most {GROUP_CALL_MAX_REMOTE} of them"
            ),
            None => format!(
                "a WhatsApp group call can ring at most {GROUP_CALL_MAX_REMOTE} other members, and this group has more, or no one else is in it"
            ),
        });
    }
    if said.contains("valid group JID") {
        return ActionError::Rejected("this chat is not a group WhatsApp can call".to_owned());
    }
    if said.contains("targets must be unique") || said.contains("cannot be the local user") {
        // The roster moved under the setup: ringing again reads it anew.
        return ActionError::Rejected(
            "the group's member list changed while the call was being set up; try again".to_owned(),
        );
    }
    ActionError::refused(error)
}

/// Once `started` gives a call, follows it through `signals`, its media's
/// events and its end. `started` also gives what has the client hand over
/// the raw signaling the call's watch reads the other end's microphone
/// from, kept for as long as the watch runs.
///
/// `waiting`, when given, is a link join's waiting-snapshot pump
/// (fix400, widened fix406): snapshots -- typed signal and raw
/// node both, the raw one because the library suppresses the
/// typed dispatch when its registry rejects a snapshot -- are
/// pumped into the same progress queue for the call's whole
/// life, not only while `started` is under way: the organiser
/// alone in the room has no handle until somebody connects, and
/// once the handle had landed the prompt stopped coming at all.
/// The pump is the one teller of waiting snapshots (the watch
/// stays silent on them), so no buffered replay can resurrect a
/// request already gone. It stops when the watch ends. The
/// progress receiver is returned beside the call so the desk
/// can read it during the wait; it is the live call's own
/// queue, read in one place.
fn follow(
    started: Task<Result<(CallHandle, RawNodeLease), ActionError>>,
    signals: async_channel::Receiver<Arc<Event>>,
    waiting: Option<WaitingPump>,
    opus: async_channel::Sender<Vec<u8>>,
    answered: bool,
    own: Vec<Jid>,
    tell: async_channel::Sender<CallProgress>,
    progress: async_channel::Receiver<CallProgress>,
    cx: &App,
) -> (
    Task<Result<LiveCall, ActionError>>,
    async_channel::Receiver<CallProgress>,
) {
    let executor = cx.background_executor().clone();
    let early = progress.clone();
    let started = cx.background_spawn(async move {
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let pumped = waiting.is_some();
        if let Some(waiting) = waiting {
            let told = tell.clone();
            executor
                .spawn(async move {
                    use futures::FutureExt as _;
                    let mut waiting_users: HashSet<ChatId> = HashSet::new();
                    let mut last_snapshot: Option<(
                        (&'static str, bool, bool, usize),
                        std::time::Instant,
                    )> = None;
                    loop {
                        futures::select_biased! {
                            _ = stopped.recv().fuse() => break,
                            event = waiting.signals.recv().fuse() => {
                                let Ok(event) = event else { break };
                                let (source, room) = match event.as_ref() {
                                    Event::IncomingCall(call) => match &call.action {
                                        CallAction::WaitingRoomUpdate { room } => {
                                            ("typed", Some((**room).clone()))
                                        }
                                        _ => ("typed", None),
                                    },
                                    Event::RawNode(node) => {
                                        ("raw", waiting_room_raw(node.get()))
                                    }
                                    _ => ("raw", None),
                                };
                                let Some(room) = room else { continue };
                                // Prompt only this call's organiser
                                // (fix406): whoever chose approval,
                                // the preview's admin, a snapshot
                                // naming this account admin, or a
                                // call this account created. An
                                // invitee's snapshot prompts nobody.
                                let (organiser, own) = waiting
                                    .gate
                                    .lock()
                                    .map(|gate| {
                                        (
                                            gate.organiser
                                                || room.is_admin
                                                || gate
                                                    .own
                                                    .contains(&room.call_creator.to_non_ad()),
                                            gate.own
                                                .iter()
                                                .map(|jid| {
                                                    ChatId::new(&jid.to_non_ad().to_string())
                                                })
                                                .collect::<HashSet<ChatId>>(),
                                        )
                                    })
                                    .unwrap_or_default();
                                // fix416: the snapshot itself is
                                // logged by the desk, source and
                                // guard state named, match or not.
                                let snapshot_key =
                                    (source, room.enabled, organiser, room.users.len());
                                // fix425: an identical repeat is
                                // still told, throttled -- it is
                                // the retry trigger for a pressed
                                // answer the settling generation
                                // refused, and deduping it away
                                // left Approve dead until the
                                // waiting set happened to change.
                                let repeat_due = organiser
                                    && !room.users.is_empty()
                                    && last_snapshot.as_ref().is_some_and(|(_, at)| {
                                        at.elapsed() >= Duration::from_secs(2)
                                    });
                                if last_snapshot.as_ref().map(|(key, _)| key)
                                    != Some(&snapshot_key)
                                    || repeat_due
                                {
                                    last_snapshot =
                                        Some((snapshot_key, std::time::Instant::now()));
                                    let _ = told
                                        .send(CallProgress::WaitingSnapshot {
                                            source,
                                            enabled: room.enabled,
                                            is_admin: room.is_admin,
                                            users: room.users.len(),
                                            organiser,
                                            waiting: room
                                                .users
                                                .iter()
                                                .map(|user| {
                                                    ChatId::new(
                                                        &user.jid.to_non_ad().to_string(),
                                                    )
                                                })
                                                .filter(|user| !own.contains(user))
                                                .collect(),
                                        })
                                        .await;
                                }
                                // fix425: a snapshot that does not
                                // name this account organiser --
                                // a settling generation, creator
                                // under the other address -- says
                                // nothing about who waits; running
                                // the diff on it emptied the set
                                // and told every request gone.
                                // Preserve the set: the next
                                // organiser snapshot diffs
                                // against who truly waited.
                                if !organiser {
                                    continue;
                                }
                                for progress in waiting_progress(
                                    &room,
                                    &mut waiting_users,
                                    organiser,
                                    &own,
                                ) {
                                    if told.send(progress).await.is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                })
                .detach();
        }
        let begun = started.await;
        let (handle, raw) = match begun {
            Ok(begun) => begun,
            Err(error) => {
                let _ = stop.try_send(());
                return Err(error);
            }
        };
        let watch = Watch::with_waiting_pumped(handle.call_id(), answered, pumped, own);
        let watching = watch.run(handle.clone(), signals, opus, tell);
        executor
            .spawn(async move {
                watching.await;
                // The call is over: the waiting pump stops with
                // the watch, and the progress queue can close.
                let _ = stop.try_send(());
                drop(raw);
            })
            .detach();
        Ok(LiveCall { handle, progress })
    });
    (started, early)
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::Jid;

    use super::*;

    #[test]
    fn a_call_hung_up_elsewhere_stops_ringing() {
        let caller = Jid::pn("5511912345678");
        let terminate = Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(caller.clone())
                .stanza_id("stanza".into())
                .timestamp(whatsapp_rust::time::now_utc())
                .offline(false)
                .action(CallAction::Terminate {
                    call_id: "CALL1".into(),
                    call_creator: caller,
                    reason: None,
                    duration: None,
                    audio_duration: None,
                })
                .build(),
        ));
        let stopped = Rings.hear(&terminate);
        assert!(matches!(stopped, Some(RingChange::Stopped(id)) if id == "CALL1"));
    }
    #[test]
    fn a_group_call_rings_everyone_else_once() {
        let own_pn = Jid::pn("5511900000000");
        let own_lid = Jid::lid("100000000000001");
        let ana_pn = Jid::pn("5511911111111");
        let ana_lid = Jid::lid("100000000000002");
        let members = vec![
            // This account, listed under its LID with its number beside it.
            (own_lid.clone(), Some(own_pn.clone()), None),
            (ana_lid.clone(), Some(ana_pn.clone()), None),
            // Ana again under her number: she still rings once.
            (ana_pn, None, Some(ana_lid.clone())),
            (Jid::pn("5511922222222"), None, None),
        ];
        assert_eq!(
            ring_targets(&members, &[own_pn, own_lid]),
            [ana_lid, Jid::pn("5511922222222")]
        );
    }

    #[test]
    fn a_started_scheduled_call_announces_its_join_link() {
        assert_eq!(
            call_started_text(
                "https://call.whatsapp.com/video/abc",
                true,
                true,
                false,
                None
            ),
            "@all \u{1f4de} Scheduled call started.\nJoin here: https://call.whatsapp.com/video/abc"
        );
        assert_eq!(
            call_started_text("tok", false, false, true, None),
            "\u{1f4de} Scheduled call started.\n\u{1f512} Need approval to join\nJoin here: https://call.whatsapp.com/voice/tok"
        );
        // fix424: an invitation sent from here lends the
        // started message its title and details.
        let invite = ScheduledCall {
            title: "hello".into(),
            description: None,
            start: 1_800_000_000,
            end: Some(1_800_001_800),
            video: true,
            join_link: None,
            canceled: false,
            approval_required: false,
        };
        let text = call_started_text(
            "https://call.whatsapp.com/video/abc",
            true,
            false,
            true,
            Some(&invite),
        );
        assert!(
            text.starts_with("\u{1f4de} Scheduled call started: hello\n"),
            "{text}"
        );
        assert!(text.contains("(30 min)"), "{text}");
        assert!(text.contains("\u{1f512} Need approval to join"), "{text}");
        assert!(
            text.ends_with("Join here: https://call.whatsapp.com/video/abc"),
            "{text}"
        );
    }

    #[test]
    fn a_started_call_is_announced_once_per_link_and_chat() {
        // fix424: rejoins do not re-announce; another chat,
        // or the same link in its other form, is told apart
        // only by chat -- the token is the call either way.
        let peer = ChatId::new("5511911111111@s.whatsapp.net");
        let other = ChatId::new("5511922222222@s.whatsapp.net");
        assert!(claim_started(
            "https://call.whatsapp.com/video/tok424",
            &peer
        ));
        assert!(!claim_started(
            "https://call.whatsapp.com/video/tok424",
            &peer
        ));
        assert!(!claim_started("tok424", &peer));
        assert!(claim_started("tok424", &other));
        // A failed send releases the claim for the next join.
        release_started("tok424", &peer);
        assert!(claim_started("tok424", &peer));
    }

    #[test]
    fn a_group_bound_refusal_says_what_happened() {
        let bare = "call setup failed: group-bound call requires 1..=31 remote users";
        assert_eq!(
            group_call_error(&bare, Some(48)).to_string(),
            "WhatsApp refused: this group has 48 other members and a WhatsApp group call can ring at most 31 of them"
        );
        assert_eq!(
            group_call_error(&bare, Some(0)).to_string(),
            "WhatsApp refused: no one else is in this group to call"
        );
        // Anything else keeps the client's own words.
        assert_eq!(
            group_call_error(&"call setup failed: no relay", Some(3)).to_string(),
            "WhatsApp refused: call setup failed: no relay"
        );
    }
}
