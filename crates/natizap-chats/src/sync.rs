//! Translates protocol events into [`ChatChange`]s.

use natizap_protocol::whatsapp_rust::prelude::{Event, EventKind, MessageExt as _, wa};
use natizap_protocol::whatsapp_rust::types::events::{InboundMessage, LazyHistorySync};
use natizap_protocol::whatsapp_rust::types::presence::ReceiptType;
use natizap_protocol::{ChatId, Content, ContentKind};

use crate::book::{
    ChatChange, CoveredAction, HistoryChat, Mute, PinChange, Preview, PreviewDelivery,
};

/// Protocol events the chat list learns from.
pub(crate) const CHAT_EVENTS: &[EventKind] = &[
    EventKind::HistorySync,
    EventKind::Messages,
    EventKind::Receipt,
    EventKind::PinUpdate,
    EventKind::MuteUpdate,
    EventKind::ArchiveUpdate,
    EventKind::MarkChatAsReadUpdate,
    EventKind::ClearChatUpdate,
    EventKind::DeleteChatUpdate,
    EventKind::ContactUpdate,
    EventKind::FavoritesUpdate,
    EventKind::LoggedOut,
    // Pairing claims the cache for the paired account (same
    // account keeps it; a different one backs up then clears).
    EventKind::PairSuccess,
    // Connection up is when the own phone JID is known even if it
    // was not at worker start: seed/retry the cache owner then.
    EventKind::Connected,
];

/// WhatsApp's mute timestamp for "until unmuted".
const MUTED_FOREVER: i64 = -1;

/// Everything `event` says about the chats.
pub(crate) fn changes(event: &Event) -> Vec<ChatChange> {
    let id = |jid: &dyn ToString| ChatId::new(&jid.to_string());
    match event {
        Event::HistorySync(history) => history_changes(history),
        Event::Messages(batch) => batch.messages.iter().flat_map(message_changes).collect(),
        Event::Receipt(receipt) => {
            let delivery = match receipt.r#type {
                ReceiptType::Delivered => PreviewDelivery::Delivered,
                ReceiptType::Read | ReceiptType::Played => PreviewDelivery::Read,
                _ => return Vec::new(),
            };
            vec![ChatChange::PreviewDelivery(
                id(&receipt.source.chat),
                receipt
                    .message_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                delivery,
            )]
        }
        Event::PinUpdate(pin) => {
            let pinned = pin.action.pinned.unwrap_or(false);
            // Quiet (fix409): full-sync pin replays logged
            // per chat at every connect; applied line remains.
            let action_at = pin
                .action_timestamp
                .unwrap_or(pin.timestamp)
                .as_secs()
                .max(1);
            vec![ChatChange::Pinned(
                id(&pin.jid),
                PinChange {
                    pinned_at: pinned.then_some(action_at),
                    action_at,
                    full_sync: pin.from_full_sync,
                },
            )]
        }
        Event::FavoritesUpdate(update) => vec![ChatChange::Favorites(
            update
                .action
                .favorites
                .iter()
                .filter_map(|favorite| favorite.id.as_deref())
                .map(ChatId::new)
                .collect(),
        )],
        Event::MuteUpdate(mute) => {
            let state = mute
                .action
                .muted
                .unwrap_or(false)
                .then(|| mute_from(mute.action.mute_end_timestamp.unwrap_or(MUTED_FOREVER)));
            vec![ChatChange::Muted(id(&mute.jid), state)]
        }
        Event::ArchiveUpdate(archive) => {
            vec![ChatChange::Archived(
                id(&archive.jid),
                archive.action.archived.unwrap_or(false),
                covered(
                    archive
                        .action
                        .message_range
                        .as_option()
                        .and_then(|range| range.last_message_timestamp),
                    archive.action_timestamp.map(|at| at.as_secs()),
                    archive.from_full_sync,
                ),
            )]
        }
        Event::MarkChatAsReadUpdate(read) => {
            // The action names the messages it covers: its range's
            // last message time, or when the mutation was made.
            // App-state full sync replays old actions at connect;
            // without the bound a replayed mark-read zeroed the
            // counter of messages that arrived after it, leaving
            // the row looking read while the phone showed unread.
            let covered_until = read
                .action
                .message_range
                .as_option()
                .and_then(|range| range.last_message_timestamp)
                .filter(|&at| at > 0)
                .or_else(|| read.action_timestamp.map(|at| at.as_secs()));
            vec![ChatChange::Read(
                id(&read.jid),
                read.action.read.unwrap_or(true),
                covered_until,
            )]
        }
        Event::ClearChatUpdate(clear) => vec![ChatChange::Cleared(
            id(&clear.jid),
            covered(
                clear
                    .action
                    .message_range
                    .as_option()
                    .and_then(|range| range.last_message_timestamp),
                clear.action_timestamp.map(|at| at.as_secs()),
                clear.from_full_sync,
            ),
        )],
        Event::DeleteChatUpdate(delete) => vec![ChatChange::Deleted(
            id(&delete.jid),
            covered(
                delete
                    .action
                    .message_range
                    .as_option()
                    .and_then(|range| range.last_message_timestamp),
                delete.action_timestamp.map(|at| at.as_secs()),
                delete.from_full_sync,
            ),
        )],
        Event::ContactUpdate(contact) => {
            // A saved contact carries both addresses: the LID the
            // chat may be listed under and the phone number the
            // name was saved under. Learning only the name left
            // the LID chat nameless, its number hidden, and the
            // phone-number chat apart until a message arrived
            // carrying the other address.
            let name = contact
                .action
                .full_name
                .clone()
                .or_else(|| contact.action.first_name.clone());
            contact_changes(
                [
                    Some(id(&contact.jid)),
                    contact.action.lid_jid.as_deref().map(ChatId::new),
                    contact.action.pn_jid.as_deref().map(ChatId::new),
                ],
                name,
            )
        }
        _ => Vec::new(),
    }
}

/// A saved contact's addresses folded together, with its name
/// kept under every one: the chat shows once, named as saved,
/// with its number, whichever address it arrived under.
fn contact_changes(addresses: [Option<ChatId>; 3], name: Option<String>) -> Vec<ChatChange> {
    let mut addresses: Vec<ChatId> = addresses.into_iter().flatten().collect();
    addresses.sort();
    addresses.dedup();
    let mut changes = Vec::new();
    if let Some((first, rest)) = addresses.split_first() {
        for other in rest {
            changes.push(ChatChange::SameChat(first.clone(), other.clone()));
        }
    }
    if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
        for address in addresses {
            changes.push(ChatChange::ContactName(address, name.clone()));
        }
    }
    changes
}

/// Which messages an archive/delete/clear was made over, and
/// when: its range's last message time, or when the mutation was
/// made. App-state full sync replays old actions at connect,
/// including one under the address a chat moved away from; the
/// book tells that stub from a genuine phone action by whether
/// the range still covers the chat's latest message.
fn covered(
    range_last: Option<i64>,
    action_timestamp: Option<i64>,
    full_sync: bool,
) -> CoveredAction {
    let action_at = action_timestamp.unwrap_or(0);
    CoveredAction {
        covered_until: range_last
            .filter(|&at| at > 0)
            .or_else(|| (action_at > 0).then_some(action_at)),
        action_at,
        full_sync,
    }
}

fn mute_from(end: i64) -> Mute {
    if end == MUTED_FOREVER {
        Mute::Forever
    } else if end > 100_000_000_000 {
        // The app-state stamp other devices send is in
        // milliseconds; the book counts seconds. Read as seconds
        // a timed mute would stand for tens of thousands of years.
        Mute::Until(end / 1000)
    } else {
        Mute::Until(end)
    }
}

fn message_changes(inbound: &InboundMessage) -> Vec<ChatChange> {
    let source = &inbound.info.source;
    // Broadcast-list messages file under the sender (fix398):
    // the list JID named nobody and made an "Unknown contact"
    // chat for every scheduled invitation received.
    let chat = ChatId::of_message(
        &ChatId::new(&source.chat.to_string()),
        &ChatId::new(&source.sender.to_string()),
        source.is_from_me,
    );
    let broadcast = chat.as_str() != source.chat.to_string();
    // Participant-bearing on the wire, direct once remapped.
    let is_group = source.is_group && !broadcast;
    let mut changes = Vec::new();

    let setting = inbound
        .message
        .get_base_message()
        .protocol_message
        .as_option()
        .filter(|protocol| {
            protocol.r#type == Some(wa::message::protocol_message::Type::EphemeralSetting)
        });
    if let Some(setting) = setting {
        let seconds = setting.ephemeral_expiration.filter(|&seconds| seconds > 0);
        changes.push(ChatChange::Disappearing(chat.clone(), seconds));
    }

    // A one-to-one chat only: a status update also arrives
    // not-a-group, with the poster's alternate address, and
    // linking that to `status@broadcast` filed the person's
    // phone number as an alias of the broadcast, so their chat
    // could never be created and the saved contact stayed out
    // of the left panel. The sender branch below links the
    // poster to their alternate, as a group's does.
    if !is_group && chat.is_conversation() {
        let alternate = if source.is_from_me {
            &source.recipient_alt
        } else {
            &source.sender_alt
        }
        .as_ref()
        .map(|alternate| ChatId::new(&alternate.to_string()))
        .filter(|alternate| *alternate != chat);
        // The alternate (`sender_pn`/`recipient_pn` on the wire)
        // is the pairing itself: link it at once, so a chat
        // under the LID and a saved name (or a second chat)
        // under the phone number become one row on arrival,
        // without waiting for a pairing lookup to disclose it.
        if let Some(alternate) = &alternate {
            changes.push(ChatChange::SameChat(chat.clone(), alternate.clone()));
        }
        // A business's messages carry the name WhatsApp verified for it, and
        // a "high" level when WhatsApp vouches for it with a seal.
        // Filed under both addresses, as the chosen name is: the
        // alias merge shows it either way, but the name itself
        // must not depend on the link surviving.
        let business = inbound
            .info
            .verified_name
            .as_ref()
            .and_then(|verified| verified.name.clone())
            .filter(|_| !source.is_from_me);
        if let Some(name) = business {
            let vouched = inbound.info.verified_level.as_deref() == Some("high");
            changes.push(ChatChange::BusinessName(
                chat.clone(),
                name.clone(),
                Some(vouched),
            ));
            if let Some(alternate) = &alternate {
                changes.push(ChatChange::BusinessName(
                    alternate.clone(),
                    name,
                    Some(vouched),
                ));
            }
        }
        if !source.is_from_me && !inbound.info.push_name.is_empty() {
            changes.push(ChatChange::PushName(
                chat.clone(),
                inbound.info.push_name.to_string(),
            ));
            if let Some(alternate) = &alternate {
                changes.push(ChatChange::PushName(
                    alternate.clone(),
                    inbound.info.push_name.to_string(),
                ));
            }
        }
    }
    // In a group, and in a status update, the chat is not the
    // person: their chosen name, and the other address they go
    // by, belong to the sender. Learned under the chat instead,
    // a poster known only from their status — or a member known
    // only from a group — stayed "Unknown contact" although
    // every message they sent carried their name.
    if !source.is_from_me && (is_group || chat.as_str() == "status@broadcast") {
        let sender = ChatId::new(&source.sender.to_string());
        let alternate = source
            .sender_alt
            .as_ref()
            .map(|alternate| ChatId::new(&alternate.to_string()))
            .filter(|alternate| *alternate != sender);
        if let Some(alternate) = &alternate {
            changes.push(ChatChange::SameChat(sender.clone(), alternate.clone()));
        }
        // A business sender's verified name belongs to the sender
        // too: filed only from one-to-one chats, a member known
        // only from a group showed a raw LID in their bubble and
        // export while their profile fetched the name live.
        let business = inbound
            .info
            .verified_name
            .as_ref()
            .and_then(|verified| verified.name.clone());
        if let Some(name) = business {
            let vouched = inbound.info.verified_level.as_deref() == Some("high");
            changes.push(ChatChange::BusinessName(
                sender.clone(),
                name.clone(),
                Some(vouched),
            ));
            if let Some(alternate) = &alternate {
                changes.push(ChatChange::BusinessName(
                    alternate.clone(),
                    name,
                    Some(vouched),
                ));
            }
        }
        let push_name = inbound.info.push_name.trim();
        if !push_name.is_empty() {
            changes.push(ChatChange::PushName(sender, push_name.to_owned()));
            if let Some(alternate) = alternate {
                changes.push(ChatChange::PushName(alternate, push_name.to_owned()));
            }
        }
    }

    // Deleted for everyone (fix535): the revoke names the
    // removed message; when it heads the chat its preview
    // becomes the deleted line. Without this the row kept
    // showing the removed text.
    if let Some(protocol) = inbound
        .message
        .get_base_message()
        .protocol_message
        .as_option()
        .filter(|protocol| protocol.r#type == Some(wa::message::protocol_message::Type::REVOKE))
        && let Some(id) = protocol.key.as_option().and_then(|key| key.id.clone())
    {
        changes.push(ChatChange::MessageDeleted(chat.clone(), id));
    }

    if let Some((kind, text)) = Content::of(&inbound.message).map(|content| preview_of(&content)) {
        let author = (is_group && !source.is_from_me)
            .then(|| inbound.info.push_name.to_string())
            .filter(|name| !name.trim().is_empty());
        let author_id =
            (is_group && !source.is_from_me).then(|| ChatId::new(&source.sender.to_string()));
        changes.push(ChatChange::Message(
            chat,
            Preview {
                kind,
                text,
                sent_at: inbound.info.timestamp.as_secs(),
                from_me: source.is_from_me,
                author,
                author_id,
                id: Some(inbound.info.id.to_string()),
                delivery: source.is_from_me.then_some(PreviewDelivery::Sent),
                deleted: false,
            },
        ));
    }
    changes
}

fn history_changes(history: &LazyHistorySync) -> Vec<ChatChange> {
    let Some(history) = history.get() else {
        tracing::warn!("could not decode a history sync chunk");
        return Vec::new();
    };
    let mut changes = Vec::new();

    for mapping in &history.phone_number_to_lid_mappings {
        if let (Some(lid), Some(phone)) = (&mapping.lid_jid, &mapping.pn_jid) {
            changes.push(ChatChange::SameChat(ChatId::new(lid), ChatId::new(phone)));
        }
    }
    // The address book rides inline in the history sync: a saved
    // contact's LID, number and name together, before any message
    // from them teaches the same pairing the slow way.
    for contact in &history.inline_contacts {
        changes.extend(contact_changes(
            [
                contact.lid_jid.as_deref().map(ChatId::new),
                contact.pn_jid.as_deref().map(ChatId::new),
                None,
            ],
            contact
                .full_name
                .clone()
                .or_else(|| contact.first_name.clone()),
        ));
    }
    for conversation in &history.conversations {
        let id = ChatId::new(&conversation.id);
        for other in [
            &conversation.pn_jid,
            &conversation.lid_jid,
            &conversation.new_jid,
        ]
        .into_iter()
        .flatten()
        {
            changes.push(ChatChange::SameChat(id.clone(), ChatId::new(other)));
        }
        // A business's messages carry the name WhatsApp verified for it.
        if id.is_group() {
            // In a group the name belongs to the sender, not the
            // chat: filed nowhere, a member known only from
            // history showed a raw `@lid` in bubble and export
            // while their profile fetched the name live.
            let mut filed: Vec<ChatId> = Vec::new();
            for info in conversation
                .messages
                .iter()
                .filter_map(|entry| entry.message.as_option())
            {
                let key = info.key.as_option();
                if key.and_then(|key| key.from_me).unwrap_or(false) {
                    continue;
                }
                let sender = info
                    .participant
                    .as_ref()
                    .or_else(|| key.and_then(|key| key.participant.as_ref()))
                    .map(|jid| ChatId::new(jid));
                let Some(sender) = sender else { continue };
                if filed.contains(&sender) {
                    continue;
                }
                filed.push(sender.clone());
                if let Some(name) = info.verified_biz_name.clone() {
                    changes.push(ChatChange::BusinessName(sender.clone(), name, None));
                }
                // Their chosen name rides on their history
                // messages too: filed nowhere, a non-contact
                // known only from history showed their number
                // alone (or raw `@lid`) with no `~ name` beside
                // it, although every message carried it.
                if let Some(name) = info
                    .push_name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                {
                    changes.push(ChatChange::PushName(sender, name));
                }
            }
        } else if let Some(name) = conversation
            .messages
            .iter()
            .filter_map(|entry| entry.message.as_option())
            .find_map(|info| info.verified_biz_name.clone())
        {
            changes.push(ChatChange::BusinessName(id.clone(), name, None));
        }
        changes.push(ChatChange::History(
            id.clone(),
            history_chat(conversation, id.is_group()),
        ));
    }
    for pushname in &history.pushnames {
        if let (Some(jid), Some(name)) = (&pushname.id, &pushname.pushname)
            && !name.trim().is_empty()
        {
            changes.push(ChatChange::PushName(ChatId::new(jid), name.clone()));
        }
    }
    changes
}

/// What a message shows as its chat's preview: its kind, and its text,
/// caption or file name.
fn preview_of(content: &Content) -> (ContentKind, String) {
    let text = content
        .text
        .clone()
        .filter(|text| !text.is_empty())
        // A scheduled invitation previews as itself even with
        // no title (fix397), and a private group invitation as its
        // group (fix445).
        .or_else(|| {
            matches!(
                content.extra,
                Some(
                    natizap_protocol::Extra::ScheduledCall(_)
                        | natizap_protocol::Extra::GroupInvite(_)
                )
            )
            .then(|| content.summary())
        })
        .or_else(|| {
            content
                .media
                .as_ref()
                .and_then(|media| media.file_name.clone())
        })
        .unwrap_or_default();
    (content.kind, text)
}

fn history_chat(conversation: &wa::Conversation, is_group: bool) -> HistoryChat {
    let preview = conversation
        .messages
        .iter()
        .filter_map(|entry| entry.message.as_option())
        .filter_map(|info| {
            let (kind, text) = preview_of(&Content::of(info.message.as_option()?)?);
            let from_me = info
                .key
                .as_option()
                .and_then(|key| key.from_me)
                .unwrap_or(false);
            let author = (is_group && !from_me)
                .then(|| info.push_name.clone())
                .flatten()
                .filter(|name| !name.trim().is_empty());
            let author_id = (is_group && !from_me)
                .then(|| {
                    info.participant
                        .as_ref()
                        .or_else(|| {
                            info.key
                                .as_option()
                                .and_then(|key| key.participant.as_ref())
                        })
                        .map(|jid| ChatId::new(jid))
                })
                .flatten();
            Some(Preview {
                kind,
                text,
                sent_at: timestamp(info.message_timestamp),
                from_me,
                author,
                author_id,
                id: info.key.as_option().and_then(|key| key.id.clone()),
                delivery: from_me.then(|| history_delivery(info)),
                deleted: false,
            })
        })
        .max_by_key(|preview| preview.sent_at);

    let active_at = timestamp(conversation.conversation_timestamp)
        .max(timestamp(conversation.last_msg_timestamp));
    HistoryChat {
        name: conversation
            .name
            .clone()
            .or_else(|| conversation.display_name.clone()),
        preview,
        active_at,
        // No count sent is silence, not zero: the book keeps the
        // counter it holds rather than clearing it. A stub for the
        // address a chat moved away from arrives like this.
        unread: conversation.unread_count,
        marked_unread: conversation.marked_as_unread,
        disappearing: conversation
            .ephemeral_expiration
            .filter(|&seconds| seconds > 0),
        pinned_at: conversation.pinned.filter(|&at| at > 0).map(i64::from),
        pinned_known: conversation.pinned.is_some(),
        mute: conversation
            .mute_end_time
            .filter(|&end| end > 0)
            .map(|end| mute_from(i64::try_from(end).unwrap_or(MUTED_FOREVER))),
        archived: conversation.archived.unwrap_or(false),
    }
}

fn history_delivery(info: &wa::WebMessageInfo) -> PreviewDelivery {
    use wa::web_message_info::Status;
    match info.status {
        Some(Status::DELIVERY_ACK) => PreviewDelivery::Delivered,
        Some(Status::READ | Status::PLAYED) => PreviewDelivery::Read,
        _ => PreviewDelivery::Sent,
    }
}

fn timestamp(seconds: Option<u64>) -> i64 {
    seconds.and_then(|s| i64::try_from(s).ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_contact_links_its_lid_and_number_before_any_message() {
        let changes = contact_changes(
            [
                Some(ChatId::new("576123456789012@lid")),
                Some(ChatId::new("260961717804@s.whatsapp.net")),
                Some(ChatId::new("576123456789012@lid")),
            ],
            Some("Ana".into()),
        );
        assert_eq!(
            changes,
            [
                ChatChange::SameChat(
                    ChatId::new("260961717804@s.whatsapp.net"),
                    ChatId::new("576123456789012@lid"),
                ),
                ChatChange::ContactName(ChatId::new("260961717804@s.whatsapp.net"), "Ana".into(),),
                ChatChange::ContactName(ChatId::new("576123456789012@lid"), "Ana".into()),
            ]
        );
    }
}
