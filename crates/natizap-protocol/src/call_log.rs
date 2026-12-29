//! The account's call history: every call that rang on its devices or was
//! made from its phone, how it ended and how long it lasted.

use std::collections::{HashMap, VecDeque};

use whatsapp_rust::prelude::{Event, EventKind, wa};
use whatsapp_rust::wacore::types::call::{CallAction, ElsewhereOutcome};
use whatsapp_rust::wacore::types::events::CallLogSync;

use crate::ChatId;
use crate::content::{Content, Extra, ScheduledCall};
use crate::live_call::AnsweredHere;

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallOutcome {
    /// Someone picked up, on this device or, for a call made, wherever.
    Answered,
    /// A call that came in was picked up on another of the account's
    /// devices.
    AnsweredElsewhere,
    /// It rang and nobody picked up: a missed call when it came in, an
    /// unanswered one when the account made it.
    Missed,
    /// It was turned down.
    Declined,
    /// It is scheduled and has not happened yet (fix382): not a
    /// history entry, an Upcoming one.
    Upcoming,
}

impl CallOutcome {
    /// How the call history file spells it.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::AnsweredElsewhere => "answered_elsewhere",
            Self::Missed => "missed",
            Self::Declined => "declined",
            Self::Upcoming => "upcoming",
        }
    }

    /// The outcome spelled `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [
            Self::Answered,
            Self::AnsweredElsewhere,
            Self::Missed,
            Self::Declined,
            Self::Upcoming,
        ]
        .into_iter()
        .find(|outcome| outcome.key() == key)
    }
}

/// One call in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRecord {
    /// WhatsApp's id for the call.
    pub id: String,
    /// Who was on the other end: the caller, or who the account called.
    pub peer: ChatId,
    /// The group, for a group call.
    pub group: Option<ChatId>,
    /// It came in, rather than being made by the account.
    pub incoming: bool,
    pub video: bool,
    pub outcome: CallOutcome,
    /// When it started ringing, in Unix seconds.
    pub at: i64,
    /// How long it lasted, when answered.
    pub seconds: Option<u32>,
    /// The scheduled call it is, when it is one (fix382): its title,
    /// end and join link, as far as WhatsApp said them. `at` is its
    /// start and `video` its camera.
    pub scheduled: Option<ScheduledCall>,
}

/// A call still ringing.
#[derive(Debug, Clone)]
struct Ringing {
    peer: ChatId,
    group: Option<ChatId>,
    video: bool,
    at: i64,
    outcome: Option<CallOutcome>,
}

/// Follows calls through their events into [`CallRecord`]s. Feed it every
/// event of [`CallFollower::EVENTS`]. Made by
/// [`Protocol::call_follower`](crate::Protocol::call_follower).
#[derive(Debug)]
pub struct CallFollower {
    ringing: HashMap<String, Ringing>,
    answered: AnsweredHere,
    /// Calls already reported, newest last: a later word on one of
    /// them — answered on the phone after a missed report, say —
    /// is reported again as a correction, never dropped.
    ended: VecDeque<CallRecord>,
}

/// How many ended calls stay correctable.
const ENDED_KEPT: usize = 128;

impl CallFollower {
    pub(crate) fn new(answered: AnsweredHere) -> Self {
        Self {
            ringing: HashMap::new(),
            answered,
            ended: VecDeque::new(),
        }
    }

    /// The events calls are followed through.
    pub const EVENTS: &[EventKind] = &[
        EventKind::IncomingCall,
        EventKind::MissedCall,
        EventKind::CallEndedElsewhere,
        EventKind::HistorySync,
        // Calls placed or taken on the phone put no signalling on
        // this socket; the phone syncs them through app state.
        EventKind::CallLogSync,
        // A scheduled-call invitation in a chat is an Upcoming call
        // too, whether or not the phone syncs its record (fix382).
        EventKind::Messages,
    ];

    /// The calls `event` finished telling about.
    pub fn hear(&mut self, event: &Event) -> Vec<CallRecord> {
        match event {
            Event::IncomingCall(call) => {
                let at = crate::calls::sent_at(call);
                // `@call` pseudo-address: the creator is the peer
                // (fix412); unnamed, the record files nowhere.
                // `hear` returns a Vec, so no `?` here (fix414).
                let Some(peer) = crate::calls::caller_of(call) else {
                    return Vec::new();
                };
                self.action(&call.action, peer, at).into_iter().collect()
            }
            Event::CallEndedElsewhere(ended) => {
                let outcome = match ended.outcome {
                    ElsewhereOutcome::Accepted => CallOutcome::AnsweredElsewhere,
                    ElsewhereOutcome::Rejected => CallOutcome::Declined,
                    _ => return Vec::new(),
                };
                if let Some(ringing) = self.ringing.get_mut(&ended.call_id) {
                    ringing.outcome = Some(outcome);
                    Vec::new()
                } else {
                    // The call was already reported, missed say, and
                    // only now says another device dealt with it:
                    // report the correction.
                    self.correct(&ended.call_id, outcome, None)
                        .into_iter()
                        .collect()
                }
            }
            // A call that rang while natizap was offline, replayed without
            // its offer: whether it was a video call is lost.
            Event::MissedCall(missed) => {
                let peer = ChatId::new(&missed.from.to_non_ad().to_string());
                if !peer.is_conversation() {
                    return Vec::new();
                }
                vec![self.remember(CallRecord {
                    id: missed.call_id.clone(),
                    peer,
                    group: None,
                    incoming: true,
                    video: false,
                    outcome: CallOutcome::Missed,
                    at: missed.timestamp.as_secs(),
                    seconds: None,
                    scheduled: None,
                })]
            }
            // A call the phone made or took, synced after it ended:
            // without this it never showed here at all. The synced
            // record is the phone's own word, so it corrects an
            // earlier missed report, but an answered call is never
            // corrected back, and the same word twice files once.
            Event::CallLogSync(sync) => {
                let Some(record) = from_synced(sync) else {
                    return Vec::new();
                };
                self.ringing.remove(&record.id);
                if let Some(kept) = self.ended.iter().find(|kept| kept.id == record.id) {
                    let answered = matches!(
                        kept.outcome,
                        CallOutcome::Answered | CallOutcome::AnsweredElsewhere
                    );
                    let downgrade = answered
                        && matches!(record.outcome, CallOutcome::Missed | CallOutcome::Declined);
                    if downgrade
                        || (kept.outcome == record.outcome
                            && kept.scheduled == record.scheduled
                            && (record.seconds.is_none() || kept.seconds == record.seconds))
                    {
                        return Vec::new();
                    }
                }
                tracing::info!(
                    call = %record.id,
                    incoming = record.incoming,
                    outcome = record.outcome.key(),
                    "call synced from the phone filed in the history"
                );
                vec![self.remember(record)]
            }
            Event::Messages(_) => event
                .messages()
                .filter_map(|inbound| {
                    let content = Content::of(&inbound.message)?;
                    let Some(Extra::ScheduledCall(call)) = content.extra else {
                        return None;
                    };
                    if call.canceled || call.start <= 0 {
                        return None;
                    }
                    let source = &inbound.info.source;
                    let chat = ChatId::new(&source.chat.to_string());
                    let group = chat.is_group().then(|| chat.clone());
                    // A broadcast-list invitation belongs to its
                    // organiser (fix398); the account's own echo
                    // under the list names nobody -- filing it
                    // made the Upcoming row, and then the calling
                    // pill, read `<timestamp>@broadcast` (fix421).
                    // The create path / phone record files the
                    // own call under a real peer instead.
                    if chat.is_broadcast_list() && source.is_from_me {
                        return None;
                    }
                    let peer = if source.is_from_me {
                        chat
                    } else {
                        ChatId::new(&source.sender.to_string())
                    };
                    if !peer.is_conversation() {
                        return None;
                    }
                    Some(
                        self.remember(CallRecord {
                            id: format!("scheduled-{}", inbound.info.id),
                            peer,
                            group,
                            incoming: !source.is_from_me,
                            video: call.video,
                            outcome: CallOutcome::Upcoming,
                            at: call.start,
                            seconds: call
                                .end
                                .and_then(|end| u32::try_from(end - call.start).ok()),
                            scheduled: Some(call),
                        }),
                    )
                })
                .collect(),
            Event::HistorySync(history) => history.get().map_or_else(Vec::new, |history| {
                history
                    .call_log_records
                    .iter()
                    .filter_map(from_history)
                    .map(|record| self.remember(record))
                    .collect()
            }),
            _ => Vec::new(),
        }
    }

    /// Keeps `record` correctable and hands it back to report.
    fn remember(&mut self, record: CallRecord) -> CallRecord {
        self.ended.retain(|kept| kept.id != record.id);
        self.ended.push_back(record.clone());
        while self.ended.len() > ENDED_KEPT {
            self.ended.pop_front();
        }
        record
    }

    /// The later word on an already-reported call: the same record
    /// with `outcome`, when that changes anything. An answered call
    /// is never corrected back to missed or declined.
    fn correct(
        &mut self,
        call_id: &str,
        outcome: CallOutcome,
        seconds: Option<u32>,
    ) -> Option<CallRecord> {
        let kept = self.ended.iter().find(|kept| kept.id == call_id)?.clone();
        let answered = matches!(
            kept.outcome,
            CallOutcome::Answered | CallOutcome::AnsweredElsewhere
        );
        if kept.outcome == outcome || answered {
            return None;
        }
        let mut record = kept;
        record.outcome = outcome;
        if seconds.is_some() {
            record.seconds = seconds;
        }
        Some(self.remember(record))
    }

    fn action(&mut self, action: &CallAction, peer: ChatId, at: i64) -> Option<CallRecord> {
        match action {
            CallAction::Offer {
                call_id,
                is_video,
                group_jid,
                ..
            } => {
                self.ringing.entry(call_id.clone()).or_insert(Ringing {
                    peer,
                    group: group_jid
                        .as_ref()
                        .map(|group| ChatId::new(&group.to_string())),
                    video: *is_video,
                    at,
                    outcome: None,
                });
                None
            }
            CallAction::OfferNotice {
                call_id, is_video, ..
            } => {
                self.ringing.entry(call_id.clone()).or_insert(Ringing {
                    peer,
                    group: None,
                    video: *is_video,
                    at,
                    outcome: None,
                });
                None
            }
            // Heard here, an incoming call's answer came from another of
            // the account's devices: this one sends its own.
            CallAction::Accept { call_id, .. } => {
                if let Some(ringing) = self.ringing.get_mut(call_id) {
                    ringing.outcome = Some(CallOutcome::AnsweredElsewhere);
                    None
                } else {
                    // Answered on another device after the call was
                    // already reported missed: correct it.
                    self.correct(call_id, CallOutcome::AnsweredElsewhere, None)
                }
            }
            // `busy` is one device that cannot take the call, while the
            // others keep ringing; no reason is the user declining.
            CallAction::Reject {
                call_id,
                reason: None,
                ..
            } => {
                if let Some(ringing) = self.ringing.get_mut(call_id) {
                    ringing.outcome = Some(CallOutcome::Declined);
                }
                None
            }
            CallAction::Terminate {
                call_id,
                reason,
                duration,
                ..
            } => {
                let Some(ringing) = self.ringing.remove(call_id) else {
                    // No ring here — already reported, missed say —
                    // but the ending says another device answered
                    // or declined: correct the earlier report.
                    let outcome = match reason.as_deref() {
                        Some("accepted_elsewhere") => CallOutcome::AnsweredElsewhere,
                        Some("rejected_elsewhere") => CallOutcome::Declined,
                        _ => return None,
                    };
                    let seconds = duration.map(|millis| millis.saturating_add(500) / 1000);
                    return self.correct(call_id, outcome, seconds);
                };
                let answered_here = self
                    .answered
                    .contains(call_id)
                    .then_some(CallOutcome::Answered);
                let outcome = match (answered_here.or(ringing.outcome), reason.as_deref()) {
                    (Some(outcome), _) => outcome,
                    (None, Some("accepted_elsewhere")) => CallOutcome::AnsweredElsewhere,
                    (None, Some("rejected_elsewhere")) => CallOutcome::Declined,
                    (None, _) => CallOutcome::Missed,
                };
                Some(
                    self.remember(CallRecord {
                        id: call_id.clone(),
                        peer: ringing.peer,
                        group: ringing.group,
                        incoming: true,
                        video: ringing.video,
                        outcome,
                        at: ringing.at,
                        // The stanza gives the length in milliseconds, unlike the
                        // call history, which gives seconds.
                        seconds: duration
                            .map(|millis| millis.saturating_add(500) / 1000)
                            .filter(|_| {
                                matches!(
                                    outcome,
                                    CallOutcome::Answered | CallOutcome::AnsweredElsewhere
                                )
                            }),
                        scheduled: None,
                    }),
                )
            }
            _ => None,
        }
    }
}

/// How a phone-kept call record ended, when it is over.
fn outcome_of(record: &wa::CallLogRecord) -> Option<CallOutcome> {
    use wa::call_log_record::CallResult;
    Some(match record.call_result? {
        CallResult::CONNECTED => CallOutcome::Answered,
        CallResult::ACCEPTEDELSEWHERE => CallOutcome::AnsweredElsewhere,
        CallResult::REJECTED => CallOutcome::Declined,
        CallResult::UPCOMING => CallOutcome::Upcoming,
        CallResult::MISSED
        | CallResult::CANCELLED
        | CallResult::UNAVAILABLE
        | CallResult::ABANDONED
        | CallResult::FAILED => CallOutcome::Missed,
        // Ongoing, or a result added later: nothing to file yet.
        _ => return None,
    })
}

/// Who a phone-kept record was with: the caller for a call that
/// came in, the first person rung for one the account made.
fn peer_of(record: &wa::CallLogRecord, incoming: bool) -> Option<ChatId> {
    // A `@call` pseudo-address or broadcast list is never the
    // peer (fix412/fix421): skip it and take the first real
    // participant/creator instead.
    let real = |jid: &str| {
        let id = ChatId::new(jid);
        id.is_conversation().then_some(id)
    };
    if incoming {
        record
            .call_creator_jid
            .as_deref()
            .and_then(real)
            .or_else(|| {
                record
                    .participants
                    .iter()
                    .find_map(|participant| participant.user_jid.as_deref().and_then(real))
            })
    } else {
        record
            .participants
            .iter()
            .find_map(|participant| participant.user_jid.as_deref().and_then(real))
    }
}

fn seconds_of(record: &wa::CallLogRecord) -> Option<u32> {
    record
        .duration
        .and_then(|seconds| u32::try_from(seconds).ok())
        .filter(|seconds| *seconds > 0)
}

/// The scheduled call a phone-kept record is, when it is one: an
/// Upcoming record, or one WhatsApp types a scheduled call. Its
/// title is not in the record; the invitation message carries it.
fn scheduled_of(record: &wa::CallLogRecord, outcome: CallOutcome) -> Option<ScheduledCall> {
    use wa::call_log_record::CallType;
    if outcome != CallOutcome::Upcoming && record.call_type != Some(CallType::SCHEDULED_CALL) {
        return None;
    }
    let start = record.start_time?;
    let video = record.is_video.unwrap_or(false);
    Some(ScheduledCall {
        title: String::new(),
        description: None,
        start,
        end: record
            .duration
            .filter(|duration| *duration > 0)
            .map(|duration| start + duration),
        video,
        join_link: record
            .call_link_token
            .clone()
            .filter(|token| !token.is_empty())
            .map(|token| {
                format!(
                    "https://call.whatsapp.com/{}/{token}",
                    if video { "video" } else { "voice" }
                )
            }),
        canceled: false,
        approval_required: false,
    })
}

/// A call from the history the phone sends right after linking.
fn from_history(record: &wa::CallLogRecord) -> Option<CallRecord> {
    let incoming = record.is_incoming.unwrap_or(false);
    let group = record
        .group_jid
        .as_deref()
        .map(ChatId::new)
        .filter(|group| group.is_group());
    let peer = peer_of(record, incoming)
        .or_else(|| {
            record
                .call_creator_jid
                .as_deref()
                .map(ChatId::new)
                .filter(|creator| creator.is_conversation())
        })
        .or_else(|| group.clone())?;
    let outcome = outcome_of(record)?;
    Some(CallRecord {
        id: record
            .call_id
            .clone()
            .or_else(|| record.scheduled_call_id.clone())?,
        peer,
        group,
        incoming,
        video: record.is_video.unwrap_or(false),
        outcome,
        at: record.start_time?,
        seconds: seconds_of(record),
        scheduled: scheduled_of(record, outcome),
    })
}

/// A call the phone synced through app state after making or
/// taking it. Direction and identity come from the mutation's
/// index, never the record: `is_incoming` means opposite things
/// in records the phone and WhatsApp Web wrote, and the record's
/// creator may be left unset where the index always carries it.
fn from_synced(sync: &CallLogSync) -> Option<CallRecord> {
    let record = &sync.record;
    let incoming = !sync.from_me;
    let group = record
        .group_jid
        .as_deref()
        .map(ChatId::new)
        .filter(|group| group.is_group());
    let peer = peer_of(record, incoming)
        .or_else(|| {
            // The record left the creator out: the index has it.
            // For a call the account made that is the account
            // itself, so only an incoming call can use it. A
            // `@call` index creator names nobody (fix412).
            incoming
                .then(|| ChatId::new(&sync.call_creator_jid.to_non_ad().to_string()))
                .filter(|creator| creator.is_conversation())
        })
        .or_else(|| group.clone())?;
    let outcome = outcome_of(record)?;
    Some(CallRecord {
        id: sync.call_id.clone(),
        peer,
        group,
        incoming,
        video: record.is_video.unwrap_or(false),
        outcome,
        at: record.start_time?,
        seconds: seconds_of(record),
        scheduled: scheduled_of(record, outcome),
    })
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::Jid;
    use whatsapp_rust::wacore::types::call::{
        CallEndedElsewhere, ElsewhereOutcome, IncomingCall, MissedCall, MissedReason,
    };

    use super::*;

    fn caller() -> Jid {
        Jid::pn("5511912345678")
    }

    fn stanza(action: CallAction) -> Event {
        Event::IncomingCall(Box::new(
            IncomingCall::builder()
                .from(caller())
                .stanza_id("stanza".into())
                .timestamp(whatsapp_rust::time::now_utc())
                .offline(false)
                .action(action)
                .build(),
        ))
    }

    fn offer() -> Event {
        stanza(CallAction::Offer {
            call_id: "CALL1".into(),
            call_creator: caller(),
            caller_pn: None,
            caller_country_code: None,
            device_class: None,
            joinable: false,
            is_video: true,
            audio: Vec::new(),
            group_jid: None,
        })
    }

    fn terminate(reason: Option<&str>, duration: Option<u32>) -> Event {
        stanza(CallAction::Terminate {
            call_id: "CALL1".into(),
            call_creator: caller(),
            reason: reason.map(str::to_owned),
            duration,
            audio_duration: None,
        })
    }

    fn ended(follower: &mut CallFollower, last: &Event) -> Option<(CallOutcome, Option<u32>)> {
        follower
            .hear(last)
            .first()
            .map(|record| (record.outcome, record.seconds))
    }

    #[test]
    fn a_call_answered_on_the_phone_keeps_its_length() {
        let mut follower = CallFollower::new(AnsweredHere::default());
        assert_eq!(follower.hear(&offer()), Vec::new());
        assert_eq!(
            ended(
                &mut follower,
                &terminate(Some("accepted_elsewhere"), Some(73_400))
            ),
            Some((CallOutcome::AnsweredElsewhere, Some(73)))
        );
    }

    #[test]
    fn a_call_answered_here_keeps_its_length() {
        let answered = AnsweredHere::default();
        let mut follower = CallFollower::new(answered.clone());
        follower.hear(&offer());
        answered.insert("CALL1");
        assert_eq!(
            ended(&mut follower, &terminate(None, Some(1_798_038))),
            Some((CallOutcome::Answered, Some(1798)))
        );
    }

    #[test]
    fn a_call_nobody_picked_up_is_missed_without_a_length() {
        let mut follower = CallFollower::new(AnsweredHere::default());
        follower.hear(&offer());
        assert_eq!(
            ended(&mut follower, &terminate(Some("timeout"), Some(30))),
            Some((CallOutcome::Missed, None))
        );
        // Reported once.
        assert_eq!(follower.hear(&terminate(None, None)), Vec::new());
    }

    #[test]
    fn a_declined_call_is_declined() {
        let mut follower = CallFollower::new(AnsweredHere::default());
        follower.hear(&offer());
        follower.hear(&stanza(CallAction::Reject {
            call_id: "CALL1".into(),
            call_creator: caller(),
            reason: None,
        }));
        assert_eq!(
            ended(&mut follower, &terminate(None, None)),
            Some((CallOutcome::Declined, None))
        );
    }

    fn missed_event() -> Event {
        Event::MissedCall(MissedCall::new(
            caller(),
            "CALL1".into(),
            whatsapp_rust::time::now_utc(),
            MissedReason::Offline,
        ))
    }

    #[test]
    fn a_missed_report_is_corrected_when_the_phone_answered() {
        // The offer replayed stale while the app was offline, so the
        // call reported missed; then WhatsApp says another device
        // answered it. The correction must be reported, not dropped.
        let mut follower = CallFollower::new(AnsweredHere::default());
        assert_eq!(
            ended(&mut follower, &missed_event()),
            Some((CallOutcome::Missed, None))
        );
        let elsewhere = Event::CallEndedElsewhere(CallEndedElsewhere::new(
            caller(),
            "CALL1".into(),
            whatsapp_rust::time::now_utc(),
            ElsewhereOutcome::Accepted,
        ));
        assert_eq!(
            ended(&mut follower, &elsewhere),
            Some((CallOutcome::AnsweredElsewhere, None))
        );
        // The same word again corrects nothing.
        assert_eq!(follower.hear(&elsewhere), Vec::new());
    }

    #[test]
    fn a_missed_report_is_corrected_by_a_late_accepted_elsewhere_ending() {
        let mut follower = CallFollower::new(AnsweredHere::default());
        follower.hear(&offer());
        assert_eq!(
            ended(&mut follower, &terminate(Some("timeout"), None)),
            Some((CallOutcome::Missed, None))
        );
        assert_eq!(
            ended(
                &mut follower,
                &terminate(Some("accepted_elsewhere"), Some(42_000))
            ),
            Some((CallOutcome::AnsweredElsewhere, Some(42)))
        );
    }

    #[test]
    fn an_answered_call_is_never_corrected_back_to_missed() {
        let mut follower = CallFollower::new(AnsweredHere::default());
        follower.hear(&offer());
        assert_eq!(
            ended(
                &mut follower,
                &terminate(Some("accepted_elsewhere"), Some(5_000))
            ),
            Some((CallOutcome::AnsweredElsewhere, Some(5)))
        );
        let elsewhere = Event::CallEndedElsewhere(CallEndedElsewhere::new(
            caller(),
            "CALL1".into(),
            whatsapp_rust::time::now_utc(),
            ElsewhereOutcome::Rejected,
        ));
        assert_eq!(follower.hear(&elsewhere), Vec::new());
    }

    fn synced(from_me: bool, record: wa::CallLogRecord) -> Event {
        Event::CallLogSync(
            CallLogSync::builder()
                .call_creator_jid(if from_me {
                    Jid::pn("5511888880000")
                } else {
                    caller()
                })
                .call_id("CALL1".into())
                .from_me(from_me)
                .timestamp(whatsapp_rust::time::now_utc())
                .record(Box::new(record))
                .from_full_sync(false)
                .build(),
        )
    }

    fn phone_record(result: wa::call_log_record::CallResult) -> wa::CallLogRecord {
        let mut record = wa::CallLogRecord::default();
        record.start_time = Some(1_700_000_000);
        record.call_result = Some(result);
        record
    }

    #[test]
    fn a_call_made_on_the_phone_is_filed_outgoing() {
        use wa::call_log_record::CallResult;
        let mut record = phone_record(CallResult::CONNECTED);
        // The trap: a record WhatsApp Web wrote spells a call the
        // account made as incoming. Direction is the index's word.
        record.is_incoming = Some(true);
        record.duration = Some(91);
        let mut participant = wa::call_log_record::ParticipantInfo::default();
        participant.user_jid = Some("5511912345678@s.whatsapp.net".into());
        record.participants = vec![participant];
        let mut follower = CallFollower::new(AnsweredHere::default());
        let filed = follower.hear(&synced(true, record));
        assert_eq!(filed.len(), 1);
        assert!(!filed[0].incoming);
        assert_eq!(filed[0].peer, ChatId::new("5511912345678@s.whatsapp.net"));
        assert_eq!(filed[0].outcome, CallOutcome::Answered);
        assert_eq!(filed[0].seconds, Some(91));
        // The same sync again, as a full sync repeats it, files once.
        let mut again = phone_record(CallResult::CONNECTED);
        again.duration = Some(91);
        let mut participant = wa::call_log_record::ParticipantInfo::default();
        participant.user_jid = Some("5511912345678@s.whatsapp.net".into());
        again.participants = vec![participant];
        assert_eq!(follower.hear(&synced(true, again)), Vec::new());
    }

    #[test]
    fn a_call_taken_on_the_phone_names_the_caller_from_the_index() {
        use wa::call_log_record::CallResult;
        // The record left its creator out; the index carries it.
        let mut record = phone_record(CallResult::ACCEPTEDELSEWHERE);
        record.duration = Some(42);
        let mut follower = CallFollower::new(AnsweredHere::default());
        let filed = follower.hear(&synced(false, record));
        assert_eq!(filed.len(), 1);
        assert!(filed[0].incoming);
        assert_eq!(filed[0].peer, ChatId::new("5511912345678@s.whatsapp.net"));
        assert_eq!(filed[0].outcome, CallOutcome::AnsweredElsewhere);
        assert_eq!(filed[0].seconds, Some(42));
    }

    #[test]
    fn an_upcoming_scheduled_call_is_filed_upcoming() {
        use wa::call_log_record::{CallResult, CallType};
        let mut record = phone_record(CallResult::UPCOMING);
        record.call_type = Some(CallType::SCHEDULED_CALL);
        record.is_video = Some(true);
        record.duration = Some(1_800);
        record.call_link_token = Some("tok".into());
        let mut follower = CallFollower::new(AnsweredHere::default());
        let filed = follower.hear(&synced(false, record));
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].outcome, CallOutcome::Upcoming);
        assert_eq!(filed[0].at, 1_700_000_000);
        let scheduled = filed[0].scheduled.as_ref().expect("it is scheduled");
        assert!(scheduled.video);
        assert_eq!(scheduled.end, Some(1_700_001_800));
        assert_eq!(
            scheduled.join_link.as_deref(),
            Some("https://call.whatsapp.com/video/tok")
        );
    }

    #[test]
    fn spells_outcomes_both_ways() {
        for outcome in [
            CallOutcome::Answered,
            CallOutcome::Missed,
            CallOutcome::Declined,
            CallOutcome::Upcoming,
        ] {
            assert_eq!(CallOutcome::from_key(outcome.key()), Some(outcome));
        }
    }
}
