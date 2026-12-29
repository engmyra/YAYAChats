//! Following one live call: its signals, its media's events and its end,
//! told as [`CallProgress`]; Opus the other end sends goes on to be
//! decoded.

use std::collections::HashSet;
use std::sync::Arc;

use futures::StreamExt as _;
use whatsapp_rust::Jid;
use whatsapp_rust::prelude::Event;
use whatsapp_rust::voip::{CallEvent, CallHandle, VideoState, depacketize_opus_from_mlow};
use whatsapp_rust::wacore::types::call::CallAction;
use whatsapp_rust::wacore::types::group_call::WaitingRoom;
use whatsapp_rust::wacore_binary::NodeRef;

use crate::ChatId;
use crate::call_video::VideoRequest;
use crate::live_call::{CallEnd, CallProgress};

/// Something a call's watch heard.
enum Heard {
    Signal(Arc<Event>),
    Media(CallEvent),
    Ended,
}

/// Follows one call into [`CallProgress`].
pub(crate) struct Watch {
    id: String,
    answered: bool,
    /// How it ends, once something said so.
    end: Option<CallEnd>,
    /// Who the last waiting-room snapshot had waiting (fix400),
    /// so a snapshot tells only who came and who went.
    waiting: HashSet<ChatId>,
    /// A link join's waiting snapshots are pumped separately for
    /// the call's whole life (fix406), raw node and signal both;
    /// the watch must not tell them a second time, out of order.
    waiting_pumped: bool,
    /// This account's own addresses (fix432), to tell self
    /// from the other people in a roster snapshot.
    own: Vec<Jid>,
}

impl Watch {
    pub(crate) fn new(id: &str, answered: bool) -> Self {
        Self::with_waiting_pumped(id, answered, false, Vec::new())
    }

    pub(crate) fn with_waiting_pumped(
        id: &str,
        answered: bool,
        waiting_pumped: bool,
        own: Vec<Jid>,
    ) -> Self {
        Self {
            id: id.to_owned(),
            answered,
            end: None,
            waiting: HashSet::new(),
            waiting_pumped,
            own,
        }
    }

    pub(crate) async fn run(
        mut self,
        handle: CallHandle,
        signals: async_channel::Receiver<Arc<Event>>,
        opus: async_channel::Sender<Vec<u8>>,
        tell: async_channel::Sender<CallProgress>,
    ) {
        let ending = handle.clone();
        let events = handle.take_events();
        if events.is_none() {
            // The watch is the one reader of a call's media events; were
            // they taken already, only its signals and its end are heard.
            tracing::warn!(call = %self.id, "call media events already taken");
        }
        let heard = futures::stream::select(
            futures::stream::select(
                signals.map(Heard::Signal),
                futures::stream::iter(events).flatten().map(Heard::Media),
            ),
            futures::stream::once(async move {
                ending.wait_ended().await;
                Heard::Ended
            }),
        );
        futures::pin_mut!(heard);
        // What went by, told in the log once the call ends: where a call's
        // voice got lost is otherwise invisible.
        let (mut foreign, mut unwrapped) = (0_u64, 0_u64);
        let (mut rtcp, mut rtcp_audio, mut reported) = (0_u64, 0_u64, 0_u64);
        while let Some(heard) = heard.next().await {
            match &heard {
                Heard::Media(CallEvent::ForeignAudio(packet)) => {
                    foreign += 1;
                    if let Some(packet) = standard_opus(packet) {
                        unwrapped += 1;
                        // Full means the speaker is behind: this piece is lost.
                        let _ = opus.try_send(packet);
                    }
                    continue;
                }
                // Several a second: too many for the log.
                Heard::Media(CallEvent::RtcpReceived {
                    reports_audio,
                    report_blocks,
                    ..
                }) => {
                    rtcp += 1;
                    rtcp_audio += u64::from(*reports_audio);
                    reported += u64::try_from(report_blocks.len()).unwrap_or(0);
                }
                Heard::Signal(_) | Heard::Ended => {}
                // Never the whole snapshot: it carries the join
                // link's token, which is a key to the call.
                Heard::Media(CallEvent::WaitingRoomUpdated(room)) => tracing::info!(
                    call = %self.id,
                    enabled = room.enabled,
                    is_admin = room.is_admin,
                    waiting = room.users.len(),
                    "call waiting room updated"
                ),
                // fix432: counts only -- the whole snapshot
                // carries participant addresses and relay
                // endpoints, which never belong in a log
                // Boss sends on.
                Heard::Media(CallEvent::GroupUpdated(update)) => tracing::info!(
                    participants = update.participants.len(),
                    connected = update
                        .participants
                        .iter()
                        .filter(|participant| participant.is_connected())
                        .count(),
                    terminated = update
                        .participants
                        .iter()
                        .filter(|participant| {
                            participant.state.as_deref() == Some("terminated")
                        })
                        .count(),
                    "call roster updated"
                ),
                Heard::Media(CallEvent::PeerMuteChanged { muted, .. }) => {
                    tracing::info!(muted, "call peer mute changed")
                }
                Heard::Media(event) => tracing::info!(call = %self.id, ?event, "call media event"),
            }
            for progress in self.hear(&heard) {
                let ended = matches!(progress, CallProgress::Ended(_));
                if ended {
                    tracing::info!(
                        call = %self.id,
                        foreign,
                        unwrapped,
                        rtcp,
                        rtcp_audio,
                        reported,
                        "call ended: Opus packets from the other end and how many unwrapped, \
                         RTCP packets heard, ones about audio, report blocks"
                    );
                }
                // Nobody listening is no reason to stop following: the call
                // runs on until it ends.
                let _ = tell.send(progress).await;
                if ended {
                    return;
                }
            }
        }
    }

    fn hear(&mut self, heard: &Heard) -> Vec<CallProgress> {
        match heard {
            Heard::Signal(event) => match event.as_ref() {
                Event::IncomingCall(call) if call.action.call_id() == self.id => {
                    self.signal(&call.action)
                }
                Event::RawNode(node) => peer_microphone(node.get(), &self.id)
                    .map(CallProgress::PeerMicrophone)
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            },
            Heard::Media(event) => {
                match event {
                    CallEvent::RelayAllocated => return vec![CallProgress::Connected],
                    CallEvent::RelayAllocateFailed(code) => {
                        self.fail(format!("WhatsApp's relay refused the call ({code})"));
                    }
                    CallEvent::RelayAllocateTimedOut | CallEvent::RelayReconnectTimedOut => {
                        self.fail("the connection to the call was lost".to_owned());
                    }
                    CallEvent::AudioFormatMismatch { .. } => {
                        self.fail(
                            "the other end's sound is in a format YAYAChats lacks".to_owned(),
                        );
                    }
                    CallEvent::MediaSetupFailed(why) => {
                        self.fail(format!("the call's media could not start: {why}"));
                    }
                    // The call's own sending dropped pictures, e.g. after the
                    // relay reconnected, and the other end waits for a
                    // keyframe to go on.
                    CallEvent::VideoKeyframeNeeded => return vec![CallProgress::KeyframeWanted],
                    CallEvent::PeerVideoStateChanged {
                        state,
                        upgrade_token,
                        ..
                    } => return video_state(*state, *upgrade_token).into_iter().collect(),
                    // RTCP feedback asking for a picture to start over from:
                    // PLI (206, 1) or FIR (206, 4).
                    CallEvent::RtcpReceived { feedback, .. }
                        if feedback.iter().any(|asked| {
                            asked.packet_type == 206 && matches!(asked.fmt, 1 | 4)
                        }) =>
                    {
                        return vec![CallProgress::KeyframeWanted];
                    }
                    // The authoritative roster (fix432): who
                    // else is connected or terminated. Ignored
                    // before, so a declined/terminated other
                    // end left the stage stuck on Calling --
                    // the handle's own end never comes while
                    // this account sits alone in the room.
                    CallEvent::GroupUpdated(update) if update.call_id == self.id => {
                        let mut connected = Vec::new();
                        let mut terminated = Vec::new();
                        let mut others_present = false;
                        let mut self_connected = false;
                        for participant in &update.participants {
                            let address = participant.jid.to_non_ad();
                            let pn = participant.pn.as_ref().map(|pn| pn.to_non_ad());
                            let is_self = self.own.contains(&address)
                                || pn.as_ref().is_some_and(|pn| self.own.contains(pn));
                            if is_self {
                                self_connected |= participant.is_connected();
                                continue;
                            }
                            if participant.is_connected() {
                                others_present = true;
                                connected.push(ChatId::new(&address.to_string()));
                            } else if participant.state.as_deref() == Some("terminated") {
                                terminated.push(ChatId::new(&address.to_string()));
                            } else {
                                others_present = true;
                            }
                        }
                        return vec![CallProgress::Roster {
                            connected,
                            terminated,
                            others_present,
                            self_connected,
                        }];
                    }
                    // The waiting room's newer snapshot (fix400):
                    // who came asking and who went, for the
                    // organiser to answer. The same snapshot also
                    // arrives as a signal; the diff against the
                    // last one keeps it told once.
                    CallEvent::WaitingRoomUpdated(room)
                        if room.call_id == self.id && !self.waiting_pumped =>
                    {
                        return waiting_progress(
                            room,
                            &mut self.waiting,
                            false,
                            &HashSet::new(),
                        );
                    }
                    _ => {}
                }
                Vec::new()
            }
            Heard::Ended => {
                let end = self.end.take().unwrap_or(if self.answered {
                    CallEnd::Finished
                } else {
                    CallEnd::Unanswered
                });
                vec![CallProgress::Ended(end)]
            }
        }
    }

    fn signal(&mut self, action: &CallAction) -> Vec<CallProgress> {
        match action {
            CallAction::PreAccept { .. } if !self.answered => vec![CallProgress::Ringing],
            CallAction::Accept { .. } if !self.answered => {
                self.answered = true;
                vec![CallProgress::Answered]
            }
            // A waiting-room snapshot as signaling (fix400): the
            // organiser hears who is asking even before a media
            // handle exists, which is when it matters most.
            CallAction::WaitingRoomUpdate { room } if !self.waiting_pumped => {
                waiting_progress(room, &mut self.waiting, false, &HashSet::new())
            }
            // `busy` is one of their devices that cannot take calls, while
            // the others ring on.
            CallAction::Reject { reason: None, .. } => {
                self.end.get_or_insert(CallEnd::Declined);
                Vec::new()
            }
            CallAction::Terminate { .. } => {
                let end = if self.answered {
                    CallEnd::Finished
                } else {
                    CallEnd::Unanswered
                };
                self.end.get_or_insert(end);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn fail(&mut self, why: String) {
        self.end.get_or_insert(CallEnd::Failed(why));
    }
}

/// What a waiting-room snapshot says changed (fix400): who newly
/// asks to join and who stopped waiting, against `waiting`, the
/// last snapshot's users, which it leaves holding this one's.
/// Only an admin is asked: an invitee's snapshot lists the other
/// waiting people (and themselves), and prompting them to admit
/// each other would be nonsense -- for them the snapshot says
/// nothing here; their own waiting was told by the join itself.
/// `organiser` is this account's own word that it guards this
/// call (fix406: it chose approval, or the link preview named it
/// admin): a snapshot whose `is_admin` came back false -- the
/// facade re-join's generation, a creator named under the other
/// address -- must not silence the organiser's prompt.
pub(crate) fn waiting_progress(
    room: &WaitingRoom,
    waiting: &mut HashSet<ChatId>,
    organiser: bool,
    own: &HashSet<ChatId>,
) -> Vec<CallProgress> {
    let now: HashSet<ChatId> = if room.is_admin || organiser {
        room.users
            .iter()
            .map(|user| ChatId::new(&user.jid.to_non_ad().to_string()))
            // fix416: this account never asks itself; the
            // arming join can leave its own address in a
            // snapshot, and a self-prompt would auto-admit
            // nobody and confuse the queue.
            .filter(|user| !own.contains(user))
            .collect()
    } else {
        HashSet::new()
    };
    let creator = ChatId::new(&room.call_creator.to_non_ad().to_string());
    let mut told: Vec<CallProgress> = now
        .difference(waiting)
        .map(|user| CallProgress::JoinRequested {
            call_id: room.call_id.clone(),
            creator: creator.clone(),
            user: user.clone(),
        })
        .collect();
    told.extend(
        waiting
            .difference(&now)
            .map(|user| CallProgress::JoinRequestGone { user: user.clone() }),
    );
    *waiting = now;
    told
}

/// A waiting-room snapshot read straight off the raw signaling
/// (fix406): `<call><waiting_room_update><waiting_room …/></…>`.
/// The library dispatches the typed snapshot only when its
/// registry accepts it -- a stale transaction after the facade
/// re-join, an unauthorised sender check -- and a suppressed
/// dispatch left the organiser with no approval prompt at all
/// while the invitee waited. The raw node is always forwarded,
/// so the organiser's pump reads it here as well; the snapshot
/// diff keeps raw and typed tellings to one prompt. Never log
/// the node: it carries the join link's token.
pub(crate) fn waiting_room_raw(node: &NodeRef<'_>) -> Option<WaitingRoom> {
    if node.tag.as_ref() != "call" {
        return None;
    }
    let update = node.get_optional_child("waiting_room_update")?;
    whatsapp_rust::wacore::stanza::group_call::parse_waiting_room_update(&update).ok()
}

/// What the other end's `<video>` state says, given the token that answers
/// a request for video.
fn video_state(
    state: VideoState,
    token: Option<whatsapp_rust::voip::VideoUpgradeToken>,
) -> Option<CallProgress> {
    match state {
        VideoState::UpgradeRequest | VideoState::UpgradeRequestV2 => {
            token.map(|token| CallProgress::VideoRequested(VideoRequest(token)))
        }
        VideoState::Enabled | VideoState::UpgradeAccept => Some(CallProgress::PeerVideo(true)),
        VideoState::Disabled
        | VideoState::Paused
        | VideoState::Stopped
        | VideoState::UpgradeCancel
        | VideoState::UpgradeCancelByTimeout => Some(CallProgress::PeerVideo(false)),
        _ => None,
    }
}

/// `packet`, Opus wrapped the way the call's own codec carries it, as a
/// stock Opus decoder takes it.
fn standard_opus(packet: &[u8]) -> Option<Vec<u8>> {
    let mut packet = packet.to_vec();
    depacketize_opus_from_mlow(&mut packet).ok()?;
    Some(packet)
}

/// Whether the other end's microphone is on, when `node` is call `id`'s
/// `<call>` carrying their `<mute_v2 mute-state>`: WhatsApp's library
/// sends this side's but does not read the other end's, so the call's raw
/// signaling is read for it.
fn peer_microphone(node: &NodeRef<'_>, id: &str) -> Option<bool> {
    if node.tag.as_ref() != "call" {
        return None;
    }
    let mute = node.get_optional_child("mute_v2")?;
    if mute.get_attr("call-id")?.as_str() != id {
        return None;
    }
    match mute.get_attr("mute-state")?.as_str().as_ref() {
        "1" => Some(false),
        "0" => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::Jid;
    use whatsapp_rust::voip::packetize_opus_for_mlow;
    use whatsapp_rust::wacore::types::call::IncomingCall;

    use super::*;

    fn peer() -> Jid {
        Jid::pn("5511912345678")
    }

    fn signal(action: CallAction) -> Heard {
        Heard::Signal(Arc::new(Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(peer())
                .stanza_id("stanza".into())
                .timestamp(whatsapp_rust::time::now_utc())
                .offline(false)
                .action(action)
                .build(),
        ))))
    }

    fn accept(call: &str) -> Heard {
        signal(CallAction::Accept {
            call_id: call.into(),
            call_creator: peer(),
            audio: Vec::new(),
        })
    }

    fn reject(reason: Option<&str>) -> Heard {
        signal(CallAction::Reject {
            call_id: "CALL1".into(),
            call_creator: peer(),
            reason: reason.map(str::to_owned),
        })
    }

    fn terminate_event() -> Arc<Event> {
        Arc::new(Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(peer())
                .stanza_id("stanza".into())
                .timestamp(whatsapp_rust::time::now_utc())
                .offline(false)
                .action(CallAction::Terminate {
                    call_id: "CALL1".into(),
                    call_creator: peer(),
                    reason: None,
                    duration: None,
                    audio_duration: None,
                })
                .build(),
        )))
    }

    fn terminate() -> Heard {
        Heard::Signal(terminate_event())
    }

    #[test]
    fn a_placed_call_is_answered_then_finishes() {
        let mut watch = Watch::new("CALL1", false);
        assert_eq!(watch.hear(&accept("CALL1")), vec![CallProgress::Answered]);
        assert_eq!(
            watch.hear(&Heard::Media(CallEvent::RelayAllocated)),
            vec![CallProgress::Connected]
        );
        assert_eq!(watch.hear(&terminate()), Vec::<CallProgress>::new());
        assert_eq!(
            watch.hear(&Heard::Ended),
            vec![CallProgress::Ended(CallEnd::Finished)]
        );
    }

    #[test]
    fn opus_from_the_other_end_is_unwrapped_for_a_stock_decoder() {
        // A 20 ms wideband CELT frame's table of contents, then its data:
        // the escape carries CELT only.
        let stock = vec![0xB8, 0x11, 0x22, 0x33, 0x44];
        let mut carried = stock.clone();
        assert!(packetize_opus_for_mlow(&mut carried).is_ok());
        assert_ne!(carried, stock);
        assert_eq!(standard_opus(&carried), Some(stock));
    }

    #[test]
    fn a_keyframe_is_wanted_when_the_other_end_lost_pictures() {
        use whatsapp_rust::voip_control::MediaRtcpFeedback;
        let rtcp = |packet_type, fmt| {
            Heard::Media(CallEvent::RtcpReceived {
                packet_types: vec![packet_type],
                sender_ssrc: 1,
                referenced_ssrcs: vec![2],
                reports_audio: false,
                reports_video: true,
                report_blocks: Vec::new(),
                feedback: vec![
                    MediaRtcpFeedback::builder()
                        .packet_type(packet_type)
                        .fmt(fmt)
                        .sender_ssrc(1)
                        .media_ssrc(2)
                        .fci(Vec::new())
                        .build(),
                ],
            })
        };
        let mut watch = Watch::new("CALL1", true);
        assert_eq!(
            watch.hear(&rtcp(206, 1)),
            vec![CallProgress::KeyframeWanted]
        );
        assert_eq!(
            watch.hear(&rtcp(206, 4)),
            vec![CallProgress::KeyframeWanted]
        );
        // A NACK asks for packets again, not for a new picture.
        assert_eq!(watch.hear(&rtcp(205, 1)), Vec::<CallProgress>::new());
    }

    #[test]
    fn a_keyframe_is_wanted_after_the_call_dropped_pictures() {
        let mut watch = Watch::new("CALL1", true);
        assert_eq!(
            watch.hear(&Heard::Media(CallEvent::VideoKeyframeNeeded)),
            vec![CallProgress::KeyframeWanted]
        );
    }

    #[test]
    fn the_other_ends_camera_going_off_is_told() {
        let mut watch = Watch::new("CALL1", true);
        let stopped = Heard::Media(CallEvent::PeerVideoStateChanged {
            source: peer(),
            call_creator: peer(),
            state: VideoState::Stopped,
            orientation: None,
            upgrade_token: None,
        });
        assert_eq!(watch.hear(&stopped), vec![CallProgress::PeerVideo(false)]);
    }

    #[test]
    fn other_calls_signals_are_ignored() {
        let mut watch = Watch::new("CALL1", false);
        assert_eq!(watch.hear(&accept("CALL2")), Vec::<CallProgress>::new());
    }

    #[test]
    fn a_declined_call_says_so() {
        let mut watch = Watch::new("CALL1", false);
        // One of their devices being busy is not them declining.
        watch.hear(&reject(Some("busy")));
        watch.hear(&reject(None));
        watch.hear(&terminate());
        assert_eq!(
            watch.hear(&Heard::Ended),
            vec![CallProgress::Ended(CallEnd::Declined)]
        );
    }

    #[test]
    fn a_call_ending_before_an_answer_went_unanswered() {
        let mut watch = Watch::new("CALL1", false);
        watch.hear(&terminate());
        assert_eq!(
            watch.hear(&Heard::Ended),
            vec![CallProgress::Ended(CallEnd::Unanswered)]
        );
    }

    #[test]
    fn a_lost_connection_is_a_failure() {
        let mut watch = Watch::new("CALL1", true);
        watch.hear(&Heard::Media(CallEvent::RelayAllocateTimedOut));
        assert!(matches!(
            watch.hear(&Heard::Ended).as_slice(),
            [CallProgress::Ended(CallEnd::Failed(_))]
        ));
    }

    #[test]
    fn a_roster_names_others_connected_and_terminated_not_self() {
        use whatsapp_rust::wacore::types::group_call::{GroupCallParticipant, GroupCallUpdate};
        let own = Jid::lid("100000000000001");
        let ana = Jid::lid("100000000000002");
        let bob = Jid::lid("100000000000003");
        let person = |jid: Jid, state: &str| {
            let mut participant = GroupCallParticipant::new(jid, Vec::new());
            participant.state = Some(state.to_owned());
            participant
        };
        let update = GroupCallUpdate::builder()
            .call_id("CALL1".into())
            .call_creator(own.clone())
            .transaction_id(1)
            .media("video".into())
            .connected_limit(32)
            .joinable(true)
            .av_upgradable(false)
            .rekey_requested(false)
            .participants(vec![
                person(own.clone(), "connected"),
                person(ana.clone(), "connected"),
                person(bob.clone(), "terminated"),
            ])
            .build();
        let mut watch = Watch::with_waiting_pumped("CALL1", true, false, vec![own]);
        assert_eq!(
            watch.hear(&Heard::Media(CallEvent::GroupUpdated(Box::new(update)))),
            vec![CallProgress::Roster {
                connected: vec![ChatId::new(&ana.to_string())],
                terminated: vec![ChatId::new(&bob.to_string())],
                others_present: true,
                self_connected: true,
            }]
        );
    }

    #[test]
    fn a_waiting_room_snapshot_tells_who_asks_and_who_went() {
        use whatsapp_rust::wacore::types::group_call::{
            CallLinkMedia, WaitingRoom, WaitingRoomUser,
        };
        let ana = Jid::pn("5511911111111");
        let room = |is_admin: bool, users: Vec<Jid>| {
            WaitingRoom::builder()
                .call_id("CALL1".into())
                .call_creator(peer())
                .link_token("tok".into())
                .media(CallLinkMedia::Video)
                .enabled(true)
                .is_admin(is_admin)
                .users(
                    users
                        .into_iter()
                        .map(|jid| {
                            WaitingRoomUser::builder()
                                .jid(jid)
                                .state("waiting".into())
                                .build()
                        })
                        .collect(),
                )
                .build()
        };
        let mut waiting = HashSet::new();
        // An invitee is never asked to admit the other waiting
        // people, themselves included.
        assert!(waiting_progress(&room(false, vec![ana.clone()]), &mut waiting, false, &HashSet::new()).is_empty());
        let asked = waiting_progress(&room(true, vec![ana.clone()]), &mut waiting, false, &HashSet::new());
        assert_eq!(
            asked,
            vec![CallProgress::JoinRequested {
                call_id: "CALL1".into(),
                creator: ChatId::new(&peer().to_string()),
                user: ChatId::new(&ana.to_string()),
            }]
        );
        // The same snapshot again -- as the signal and the media
        // event both deliver it -- tells nothing twice.
        assert!(waiting_progress(&room(true, vec![ana]), &mut waiting, false, &HashSet::new()).is_empty());
        assert_eq!(
            waiting_progress(&room(true, Vec::new()), &mut waiting, false, &HashSet::new()),
            vec![CallProgress::JoinRequestGone {
                user: ChatId::new("5511911111111@s.whatsapp.net"),
            }]
        );
    }

    #[test]
    fn an_organiser_is_asked_even_when_the_snapshot_denies_admin() {
        use whatsapp_rust::wacore::types::group_call::{
            CallLinkMedia, WaitingRoom, WaitingRoomUser,
        };
        let ana = Jid::pn("5511911111111");
        let room = WaitingRoom::builder()
            .call_id("CALL1".into())
            .call_creator(peer())
            .link_token("tok".into())
            .media(CallLinkMedia::Video)
            .enabled(true)
            .is_admin(false)
            .users(vec![
                WaitingRoomUser::builder()
                    .jid(ana.clone())
                    .state("pending".into())
                    .build(),
            ])
            .build();
        let mut waiting = HashSet::new();
        // Fix406: the organiser who chose approval is prompted
        // even when the snapshot's is_admin is false.
        assert_eq!(
            waiting_progress(&room, &mut waiting, true, &HashSet::new()),
            vec![CallProgress::JoinRequested {
                call_id: "CALL1".into(),
                creator: ChatId::new(&peer().to_string()),
                user: ChatId::new(&ana.to_string()),
            }]
        );
    }

    #[test]
    fn a_waiting_snapshot_is_read_off_the_raw_signaling() {
        use whatsapp_rust::wacore_binary::builder::NodeBuilder;
        let ana = Jid::pn("5511911111111");
        let node = NodeBuilder::new("call")
            .children([NodeBuilder::new("waiting_room_update")
                .attr("call-id", "CALL1")
                .attr("call-creator", peer())
                .children([NodeBuilder::new("waiting_room")
                    .attr("call-id", "CALL1")
                    .attr("call-creator", peer())
                    .attr("link-token", "tok")
                    .attr("media", "video")
                    .attr("enabled", "1")
                    .attr("is_admin", "1")
                    .children([NodeBuilder::new("user")
                        .attr("jid", ana.clone())
                        .attr("state", "pending")
                        .build()])
                    .build()])
                .build()])
            .build();
        let room = waiting_room_raw(&node.as_node_ref()).expect("snapshot parsed");
        assert_eq!(room.call_id, "CALL1");
        assert!(room.enabled && room.is_admin);
        assert_eq!(room.users.len(), 1);
        assert_eq!(room.users[0].jid, ana);
        // Other signaling says nothing here.
        let other = NodeBuilder::new("message").build();
        assert!(waiting_room_raw(&other.as_node_ref()).is_none());
    }

    #[test]
    fn hears_the_other_end_turn_their_microphone_off_and_on() {
        use whatsapp_rust::wacore::stanza::call::build_mute_v2;
        let stanza = |call: &str, muted: bool| build_mute_v2(call, &peer(), &peer(), "w1", muted);
        let off = stanza("CALL1", true);
        assert_eq!(peer_microphone(&off.as_node_ref(), "CALL1"), Some(false));
        let on = stanza("CALL1", false);
        assert_eq!(peer_microphone(&on.as_node_ref(), "CALL1"), Some(true));
        // Another call's, or no call's at all, says nothing of this one.
        assert_eq!(peer_microphone(&off.as_node_ref(), "CALL2"), None);
        let other = whatsapp_rust::wacore_binary::builder::NodeBuilder::new("message").build();
        assert_eq!(peer_microphone(&other.as_node_ref(), "CALL1"), None);
    }
}
