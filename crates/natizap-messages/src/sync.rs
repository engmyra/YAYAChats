//! Translates protocol events into [`MessageChange`]s.

use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind, MessageExt as _, wa};
use natizap_protocol::whatsapp_rust::types::events::{
    InboundMessage, LazyHistorySync, UnavailableType, UndecryptableMessage,
};
use natizap_protocol::whatsapp_rust::types::presence::ReceiptType;
use natizap_protocol::whatsapp_rust::wacore::types::wire_enums::EncMediaType;
use natizap_protocol::{ChatId, Content, ContentKind, Extra, MissedCall, Ringing, SealedVote};

use crate::log::calls::missed_message;
use crate::message::{Delivery, Message, MessageChange, ViewOnce};

/// Protocol events the message store learns from, besides the calls
/// [`Ringing`] follows.
const MESSAGE_EVENTS: &[EventKind] = &[
    EventKind::HistorySync,
    EventKind::FullHistorySyncOnDemandResponse,
    EventKind::Messages,
    EventKind::Receipt,
    EventKind::LoggedOut,
    EventKind::PairSuccess,
    EventKind::Connected,
    EventKind::StarUpdate,
    EventKind::UndecryptableMessage,
    EventKind::ServerAck,
];

/// Translates protocol events, following calls between them to mark the
/// ones nobody answered.
#[derive(Debug)]
pub(crate) struct Sync {
    ringing: Ringing,
}

impl Sync {
    pub(crate) fn new(ringing: Ringing) -> Self {
        Self { ringing }
    }

    /// Every event kind [`Sync::changes`] reads.
    pub(crate) fn events() -> Vec<EventKind> {
        MESSAGE_EVENTS
            .iter()
            .chain(Ringing::EVENTS)
            .copied()
            .collect()
    }

    /// Kinds that travel the unbounded control lane and must never
    /// wait on anything: live messages and the link's own state.
    /// Their forwarder alone may never block, or a live message
    /// sits behind whatever it waits on while the chat list (its
    /// own subscription) already shows it — preview updated, no
    /// bubble, in chats and groups alike.
    pub(crate) fn control_events() -> Vec<EventKind> {
        vec![
            EventKind::Messages,
            EventKind::LoggedOut,
            EventKind::PairSuccess,
            EventKind::Connected,
            EventKind::ServerAck,
        ]
    }

    /// History sync alone: its lane is bounded (16 chunks), so its
    /// forwarder may wait on a full lane — but it must wait alone.
    /// Sharing the urgent forwarder (fix214) let one history chunk
    /// waiting on the full history lane hold every live message
    /// behind it, received and own echo alike.
    pub(crate) fn history_events() -> Vec<EventKind> {
        vec![EventKind::HistorySync]
    }

    /// Kinds nobody waits on: receipts, stars, undecryptable
    /// notices, and call events (a missed call becomes a message,
    /// but nobody waits on it). Their forwarder may wait on the
    /// bounded bulk lane.
    pub(crate) fn bulk_events() -> Vec<EventKind> {
        [
            EventKind::FullHistorySyncOnDemandResponse,
            EventKind::Receipt,
            EventKind::StarUpdate,
            EventKind::UndecryptableMessage,
        ]
        .into_iter()
        .chain(Ringing::EVENTS.iter().copied())
        .collect()
    }

    /// Everything `event` says about messages.
    pub(crate) fn changes(&mut self, event: &Event) -> Vec<MessageChange> {
        match self.ringing.hear(event) {
            Some(missed) => vec![missed_call(missed)],
            None => changes(event),
        }
    }
}

/// A call nobody answered, as a message in its chat.
fn missed_call(call: MissedCall) -> MessageChange {
    MessageChange::Received(missed_message(
        call.chat,
        call.id,
        call.caller,
        call.at,
        call.video,
    ))
}

/// Everything `event` says about messages, calls aside.
fn changes(event: &Event) -> Vec<MessageChange> {
    match event {
        Event::HistorySync(history) => history_changes(history),
        Event::Messages(batch) => batch.messages.iter().filter_map(live_change).collect(),
        Event::Receipt(receipt) => {
            let delivery = match receipt.r#type {
                ReceiptType::Delivered => Delivery::Delivered,
                ReceiptType::Read | ReceiptType::Played => Delivery::Read,
                // Receipts about this account's own reading, retries and
                // errors say nothing about where a sent message is.
                _ => return Vec::new(),
            };
            let ids: Vec<String> = receipt
                .message_ids
                .iter()
                .map(ToString::to_string)
                .collect();
            tracing::debug!(?ids, ?delivery, "receipt");
            vec![MessageChange::Progressed {
                chat: ChatId::new(&receipt.source.chat.to_string()),
                ids,
                delivery,
                by: ChatId::new(&receipt.source.sender.to_string()),
                at: receipt.timestamp.as_secs(),
            }]
        }
        Event::StarUpdate(update) => vec![MessageChange::Starred {
            message_id: update.message_id.clone(),
            starred: update.action.starred.unwrap_or(false),
        }],
        Event::UndecryptableMessage(unavailable) => {
            kept_on_phone(unavailable).into_iter().collect()
        }
        // The server's own answer to a stanza from here. A plain
        // ack says nothing new; a nack (479 mixed addressing, 463,
        // 400, 404, 503) means the message was refused after the
        // send had already answered Ok, so the bubble must turn
        // not-sent and the code must reach the log file, where a
        // group that silently never arrives can be diagnosed.
        Event::ServerAck(ack) => match &ack.error {
            Some(code) if ack.class.as_deref().is_none_or(|class| class == "message") => {
                let chat = ack
                    .from
                    .as_ref()
                    .map_or_else(|| ChatId::new(""), |from| ChatId::new(&from.to_string()));
                natizap_ui::log_note(&format!(
                    "send: stage=nack server nacked a sent message: code={code} group={} chat_kind={} id={}",
                    chat.is_group(),
                    crate::log::chat_kind(&chat),
                    ack.id
                ));
                vec![MessageChange::Nacked {
                    chat,
                    id: ack.id.clone(),
                    code: code.clone(),
                }]
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Which scheduled-call shape a received message carries, with
/// the fields that decide its mapping (fix397), or `None` for
/// an ordinary message.
fn scheduled_shape(base: &wa::Message) -> Option<String> {
    if let Some(event) = base.event_message.as_option() {
        return Some(format!(
            "event_message is_schedule_call={:?} join_link={} start={:?} name_len={}",
            event.is_schedule_call,
            event
                .join_link
                .as_deref()
                .map_or("absent", |link| if link.contains("/video/") {
                    "video"
                } else if link.contains("/voice/") {
                    "voice"
                } else if link.is_empty() {
                    "empty"
                } else {
                    "other"
                }),
            event.start_time,
            event.name.as_deref().map_or(0, str::len),
        ));
    }
    if let Some(invite) = base.event_invite_message.as_option() {
        // Field presence only, no ids or links (fix405): the
        // received shape Boss asked to copy, so one fresh
        // inbound invite names every field the phone sets.
        return Some(format!(
            "event_invite_message call_link={} start={:?} end={:?} title_len={} \
             status={:?} event_id_len={} event_id_numeric={} caption={} \
             caption_len={} is_canceled={:?} last_updated={} \
             context_info={} context_stanza_len={} context_participant={} \
             context_remote={} context_forwarding={:?} context_forwarded={:?} \
             context_mentioned={} context_quoted={} \
             message_context={} secret={} secret_len={}",
            invite
                .call_link
                .as_deref()
                .map_or("absent", |link| if link.contains("/video/") {
                    "video"
                } else if link.contains("/voice/") {
                    "voice"
                } else if link.is_empty() {
                    "empty"
                } else {
                    "other"
                }),
            invite.start_time,
            invite.end_time,
            invite.event_title.as_deref().map_or(0, str::len),
            invite.status,
            invite.event_id.as_deref().map_or(0, str::len),
            invite
                .event_id
                .as_deref()
                .is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_digit())),
            invite.caption.is_some(),
            invite.caption.as_deref().map_or(0, str::len),
            invite.is_canceled,
            invite.last_updated_ts_usec.is_some(),
            invite.context_info.as_option().is_some(),
            invite
                .context_info
                .as_option()
                .and_then(|context| context.stanza_id.as_deref())
                .map_or(0, str::len),
            invite
                .context_info
                .as_option()
                .is_some_and(|context| context.participant.is_some()),
            invite
                .context_info
                .as_option()
                .is_some_and(|context| context.remote_jid.is_some()),
            invite
                .context_info
                .as_option()
                .and_then(|context| context.forwarding_score),
            invite
                .context_info
                .as_option()
                .and_then(|context| context.is_forwarded),
            invite
                .context_info
                .as_option()
                .map_or(0, |context| context.mentioned_jid.len()),
            invite
                .context_info
                .as_option()
                .is_some_and(|context| context.quoted_message.as_option().is_some()),
            base.message_context_info.as_option().is_some(),
            base.message_context_info
                .as_option()
                .is_some_and(|context| context.message_secret.is_some()),
            base.message_context_info
                .as_option()
                .and_then(|context| context.message_secret.as_deref())
                .map_or(0, <[u8]>::len),
        ));
    }
    base.scheduled_call_creation_message
        .as_option()
        .map(|creation| {
            format!(
                "scheduled_call_creation_message start_ms={:?} title_len={}",
                creation.scheduled_timestamp_ms,
                creation.title.as_deref().map_or(0, str::len),
            )
        })
}

fn live_change(inbound: &InboundMessage) -> Option<MessageChange> {
    let source = &inbound.info.source;
    // A broadcast-list message (a scheduled invitation is one,
    // fix398) belongs in the sender's own chat, as the phone
    // files it, not under the list's timestamp JID.
    let chat = ChatId::of_message(
        &ChatId::new(&source.chat.to_string()),
        &ChatId::new(&source.sender.to_string()),
        source.is_from_me,
    );
    let broadcast = chat.as_str() != source.chat.to_string();
    let base = inbound.message.get_base_message();

    if let Some(reaction) = base.reaction_message.as_option() {
        return Some(MessageChange::Reacted {
            chat,
            message_id: reaction.key.as_option()?.id.clone()?,
            reactor: (!source.is_from_me).then(|| ChatId::new(&source.sender.to_string())),
            emoji: reaction.text.clone(),
        });
    }

    if let Some(vote) = SealedVote::of(inbound) {
        return Some(MessageChange::VoteArrived(vote));
    }

    if let Some(pin) = base.pin_in_chat_message.as_option() {
        use wa::message::pin_in_chat_message::Type;
        let message_id = pin.key.as_option()?.id.clone()?;
        let until = match pin.r#type? {
            Type::PinForAll => {
                // The pin lasts from when it was sent for the length its
                // sender chose; 7 days is WhatsApp's default.
                let since = pin.sender_timestamp_ms.unwrap_or_default() / 1000;
                let length = inbound
                    .message
                    .message_context_info
                    .as_option()
                    .and_then(|context| context.message_add_on_duration_in_secs)
                    .unwrap_or(7 * 86_400);
                Some(since + i64::from(length))
            }
            Type::UnpinForAll => None,
            // Unknown, or a kind added later: not a pin natizap can follow.
            _ => return None,
        };
        return Some(MessageChange::Pinned {
            chat,
            message_id,
            until,
            at: inbound.info.timestamp.as_secs(),
            by_me: source.is_from_me,
            actor: (!source.is_from_me)
                .then(|| inbound.info.push_name.to_string())
                .filter(|name| !name.is_empty()),
        });
    }

    if let Some(protocol) = base.protocol_message.as_option() {
        use wa::message::protocol_message::Type;
        let id = protocol.key.as_option()?.id.clone()?;
        return match protocol.r#type? {
            Type::REVOKE => Some(MessageChange::Deleted { chat, id }),
            Type::MESSAGE_EDIT => {
                let text = protocol
                    .edited_message
                    .as_option()
                    .and_then(Content::of)?
                    .text;
                Some(MessageChange::Edited { chat, id, text })
            }
            _ => None,
        };
    }

    let content = Content::of(&inbound.message);
    // fix397: one receipt line for any scheduled-call shape, so
    // a missing card separates "never arrived" (no line) from
    // "arrived, mapped or not" (this line names the shape, the
    // fields it carried and what it mapped to).
    if let Some(shape) = scheduled_shape(base) {
        let (kind, scheduled) = match &content {
            Some(content) => (
                content.kind.label(),
                matches!(content.extra, Some(Extra::ScheduledCall(_))),
            ),
            None => ("none", false),
        };
        natizap_ui::log_note(&format!(
            "scheduled invite received: shape={shape} mapped_kind={kind} \
             mapped_scheduled={scheduled} from_me={} group={} chat_kind={}",
            source.is_from_me,
            source.is_group,
            if broadcast {
                "broadcast"
            } else if chat.is_group() {
                "group"
            } else {
                "direct"
            }
        ));
    }
    let content = content?;
    // fix445: one line per private group invitation received, with the
    // group it names and whether its card was built -- the same
    // separation of "never arrived" from "arrived, mapped or not" the
    // scheduled invitations get.
    if let Some(Extra::GroupInvite(invite)) = &content.extra {
        natizap_ui::log_note(&format!(
            "group invite received: group={} code_len={} expires={} from_me={}",
            invite.group.as_ref().map_or("-", ChatId::as_str),
            invite.code.len(),
            invite
                .expiration
                .map_or_else(|| "-".to_owned(), |when| when.to_string()),
            source.is_from_me,
        ));
    }
    // Remapped from a broadcast list, it is a direct message
    // from the organiser: no group sender label in their chat.
    let in_group = source.is_group && !source.is_from_me && !broadcast;
    Some(MessageChange::Received(Message {
        chat,
        id: inbound.info.id.to_string(),
        from_me: source.is_from_me,
        sender: in_group.then(|| ChatId::new(&source.sender.to_string())),
        author: in_group
            .then(|| inbound.info.push_name.to_string())
            .filter(|name| !name.is_empty()),
        sent_at: inbound.info.timestamp.as_secs(),
        kind: content.kind,
        text: content.text,
        quote: content.quote,
        media: content.media,
        extra: content.extra,
        forwarding: content.forwarding,
        link: content.link,
        secret: content.secret,
        view_once: view_once(content.view_once, source.is_from_me),
        local_note: None,
        separate: false,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: in_group
            .then_some(source.sender_alt.as_ref())
            .flatten()
            .map(|alt| ChatId::new(&alt.to_string()))
            .filter(|alt| alt.phone_number().is_some()),
        edited: false,
        deleted: false,
        delivery: Delivery::Sent,
    }))
}

/// Where a message that opens only once starts out: one sent from this
/// account never opens here.
fn view_once(view_once: bool, from_me: bool) -> Option<ViewOnce> {
    view_once.then_some(if from_me {
        ViewOnce::Sent
    } else {
        ViewOnce::Sealed
    })
}

/// A view-once message WhatsApp withheld from this device: the stub
/// says only that it came, and what kind it is, with no ciphertext
/// to open. Android-class companions are sent the content itself
/// instead (see the pairing identity in `natizap-protocol`).
fn kept_on_phone(unavailable: &UndecryptableMessage) -> Option<MessageChange> {
    if unavailable.unavailable_type != UnavailableType::ViewOnce {
        return None;
    }
    let info = &unavailable.info;
    let source = &info.source;
    let kind = match info.media_type {
        Some(EncMediaType::Video | EncMediaType::Ptv | EncMediaType::Gif) => ContentKind::Video,
        Some(EncMediaType::Ptt | EncMediaType::Audio) => ContentKind::VoiceMessage,
        _ => ContentKind::Photo,
    };
    let chat = ChatId::of_message(
        &ChatId::new(&source.chat.to_string()),
        &ChatId::new(&source.sender.to_string()),
        source.is_from_me,
    );
    let in_group =
        source.is_group && !source.is_from_me && chat.as_str() == source.chat.to_string();
    Some(MessageChange::Received(Message {
        chat,
        id: info.id.to_string(),
        from_me: source.is_from_me,
        sender: in_group.then(|| ChatId::new(&source.sender.to_string())),
        author: in_group
            .then(|| info.push_name.to_string())
            .filter(|name| !name.is_empty()),
        sent_at: info.timestamp.as_secs(),
        kind,
        text: None,
        quote: None,
        media: None,
        extra: None,
        forwarding: None,
        link: None,
        secret: None,
        view_once: Some(if source.is_from_me {
            ViewOnce::Sent
        } else {
            ViewOnce::OnPhone
        }),
        local_note: None,
        separate: false,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: in_group
            .then_some(source.sender_alt.as_ref())
            .flatten()
            .map(|alt| ChatId::new(&alt.to_string()))
            .filter(|alt| alt.phone_number().is_some()),
        edited: false,
        deleted: false,
        delivery: Delivery::Sent,
    }))
}

fn history_delivery(info: &wa::WebMessageInfo) -> Delivery {
    use wa::web_message_info::Status;
    match info.status {
        Some(Status::DELIVERY_ACK) => Delivery::Delivered,
        Some(Status::READ | Status::PLAYED) => Delivery::Read,
        _ => Delivery::Sent,
    }
}

fn history_changes(history: &LazyHistorySync) -> Vec<MessageChange> {
    let (sync_type, request) = (history.sync_type(), history.peer_data_request_session_id());
    let Some(history) = history.get() else {
        tracing::warn!("could not decode a history sync chunk");
        return Vec::new();
    };
    tracing::info!(
        sync_type,
        request,
        conversations = history.conversations.len(),
        messages = history
            .conversations
            .iter()
            .map(|conversation| conversation.messages.len())
            .sum::<usize>(),
        "history sync arrived"
    );
    history
        .conversations
        .iter()
        .flat_map(|conversation| {
            let chat = ChatId::new(&conversation.id);
            conversation
                .messages
                .iter()
                .filter_map(|entry| entry.message.as_option())
                .flat_map(move |info| history_message(&chat, info))
        })
        .collect()
}

fn history_message(chat: &ChatId, info: &wa::WebMessageInfo) -> Vec<MessageChange> {
    let Some(id) = info.key.as_option().and_then(|key| key.id.clone()) else {
        return Vec::new();
    };
    let reactions = info.reactions.iter().filter_map(|reaction| {
        let key = reaction.key.as_option()?;
        let reactor = if key.from_me.unwrap_or(false) {
            None
        } else {
            Some(
                key.participant
                    .as_deref()
                    .map_or_else(|| chat.clone(), ChatId::new),
            )
        };
        Some(MessageChange::Reacted {
            chat: chat.clone(),
            message_id: id.clone(),
            reactor,
            emoji: reaction.text.clone(),
        })
    });
    // A pin or unpin the phone kept in the history: it stands in
    // the chat as its system entry, and the message it names is
    // pinned (or not) from then, whether or not that message has
    // arrived yet.
    let pin = history_pin(chat, info);
    let content = history_content(chat, info);
    let votes = history_votes(chat, &id, info, content.as_ref());
    // The phone marks the messages it starred in the history too.
    let star = info
        .starred
        .unwrap_or(false)
        .then(|| MessageChange::Starred {
            message_id: id.clone(),
            starred: true,
        });
    content
        .into_iter()
        .chain(pin)
        .chain(reactions)
        .chain(votes)
        .chain(star)
        .collect()
}

/// The pin or unpin a history entry records, when it is one.
fn history_pin(chat: &ChatId, info: &wa::WebMessageInfo) -> Option<MessageChange> {
    use wa::message::pin_in_chat_message::Type;
    let message = info.message.as_option()?;
    let pin = message.pin_in_chat_message.as_option()?;
    let message_id = pin.key.as_option()?.id.clone()?;
    let at = info
        .message_timestamp
        .and_then(|at| i64::try_from(at).ok())
        .unwrap_or_default();
    let until = match pin.r#type? {
        Type::PinForAll => {
            let since = pin.sender_timestamp_ms.unwrap_or_default() / 1000;
            let length = message
                .message_context_info
                .as_option()
                .and_then(|context| context.message_add_on_duration_in_secs)
                .unwrap_or(7 * 86_400);
            Some(since + i64::from(length))
        }
        Type::UnpinForAll => None,
        _ => return None,
    };
    let by_me = info
        .key
        .as_option()
        .and_then(|key| key.from_me)
        .unwrap_or(false);
    Some(MessageChange::Pinned {
        chat: chat.clone(),
        message_id,
        until,
        at,
        by_me,
        actor: (!by_me)
            .then(|| info.push_name.clone())
            .flatten()
            .filter(|name| !name.is_empty()),
    })
}

/// The votes the phone kept with a poll in the history, already opened.
fn history_votes(
    chat: &ChatId,
    poll_id: &str,
    info: &wa::WebMessageInfo,
    poll: Option<&MessageChange>,
) -> Vec<MessageChange> {
    let Some(MessageChange::Received(Message {
        extra: Some(Extra::Poll(poll)),
        ..
    })) = poll
    else {
        return Vec::new();
    };
    info.poll_updates
        .iter()
        .filter_map(|update| {
            let key = update.poll_update_message_key.as_option()?;
            let vote = update.vote.as_option()?;
            Some(MessageChange::Voted {
                poll_id: poll_id.to_owned(),
                voter: (!key.from_me.unwrap_or(false)).then(|| {
                    key.participant
                        .as_deref()
                        .map_or_else(|| chat.clone(), ChatId::new)
                }),
                options: poll.chosen(&vote.selected_options),
                cast_at: update.sender_timestamp_ms.unwrap_or_default(),
            })
        })
        .collect()
}

/// The content of a missed call the phone kept in the history, which
/// carries no message, only its kind.
fn missed_call_stub(info: &wa::WebMessageInfo) -> Option<Content> {
    use wa::web_message_info::StubType;
    let kind = match info.message_stub_type? {
        StubType::CALL_MISSED_VOICE | StubType::CALL_MISSED_GROUP_VOICE => {
            ContentKind::MissedVoiceCall
        }
        StubType::CALL_MISSED_VIDEO | StubType::CALL_MISSED_GROUP_VIDEO => {
            ContentKind::MissedVideoCall
        }
        _ => return None,
    };
    Some(Content {
        kind,
        text: None,
        quote: None,
        mentions: Vec::new(),
        media: None,
        extra: None,
        forwarding: None,
        link: None,
        secret: None,
        view_once: false,
    })
}

fn history_content(chat: &ChatId, info: &wa::WebMessageInfo) -> Option<MessageChange> {
    let key = info.key.as_option()?;
    let content = match info.message.as_option() {
        Some(message) => Content::of(message)?,
        None => missed_call_stub(info)?,
    };
    let from_me = key.from_me.unwrap_or(false);
    let in_group = chat.is_group() && !from_me;
    let sender = info.participant.as_ref().or(key.participant.as_ref());
    Some(MessageChange::Received(Message {
        chat: chat.clone(),
        id: key.id.clone()?,
        from_me,
        sender: sender.filter(|_| in_group).map(|jid| ChatId::new(jid)),
        author: info.push_name.clone().filter(|_| in_group),
        sent_at: info
            .message_timestamp
            .and_then(|s| i64::try_from(s).ok())
            .unwrap_or(0),
        kind: content.kind,
        text: content.text,
        quote: content.quote,
        media: content.media,
        extra: content.extra,
        forwarding: content.forwarding,
        link: content.link,
        // The history keeps it beside the message too.
        secret: content.secret.or_else(|| info.message_secret.clone()),
        view_once: view_once(content.view_once, from_me),
        local_note: None,
        separate: false,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: None,
        edited: false,
        deleted: false,
        delivery: if from_me {
            history_delivery(info)
        } else {
            Delivery::Sent
        },
    }))
}

#[cfg(test)]
mod tests {
    use natizap_protocol::whatsapp_rust::types::events::Receipt;
    use natizap_protocol::whatsapp_rust::types::message::MessageSource;

    use super::*;

    fn receipt(r#type: ReceiptType) -> Event {
        Event::Receipt(
            Receipt::builder()
                .source(MessageSource::default())
                .message_ids(vec!["3EB0A".into(), "3EB0B".into()])
                .timestamp(natizap_protocol::whatsapp_rust::time::now_utc())
                .r#type(r#type)
                .offline(false)
                .build(),
        )
    }

    #[test]
    fn delivery_and_read_receipts_move_sent_messages_forward() {
        let progress = |r#type| -> Vec<(Vec<String>, Delivery)> {
            changes(&receipt(r#type))
                .into_iter()
                .filter_map(|change| match change {
                    MessageChange::Progressed { ids, delivery, .. } => Some((ids, delivery)),
                    _ => None,
                })
                .collect()
        };
        let ids = vec!["3EB0A".to_owned(), "3EB0B".to_owned()];
        assert_eq!(
            progress(ReceiptType::Delivered),
            [(ids.clone(), Delivery::Delivered)]
        );
        assert_eq!(progress(ReceiptType::Read), [(ids, Delivery::Read)]);
        assert_eq!(changes(&receipt(ReceiptType::ReadSelf)), []);
    }

    #[test]
    fn subscribes_to_the_events_it_translates() {
        // Translating an event is useless if the subscription never asks
        // for it.
        assert!(MESSAGE_EVENTS.contains(&receipt(ReceiptType::Read).kind()));
    }
}
