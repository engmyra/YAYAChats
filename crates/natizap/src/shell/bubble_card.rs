//! A bubble circle's mini chat card, Zeus style: pressing the
//! circle opens the card beside the column, and the shell feeds
//! it the chat's last messages from the store and sends what its
//! composer writes through the message log, filed like any sent
//! message. The card itself lives in the notifier's floating
//! window; nothing here opens the main window.

use gpui::{Context, Entity};
use natizap_accounts::AccountId;
use natizap_chats::ChatList;
use natizap_messages::MessageRecord;
use natizap_notifications::{BubbleCardRequested, BubbleCardSent, BubbleLine};
use natizap_protocol::{ChatId, ContentKind};

use super::Shell;

/// How many messages the mini card's transcript holds.
const LINES: usize = 30;

impl Shell {
    /// A bubble circle was pressed and its mini card opened:
    /// read the chat's last messages into it.
    pub(super) fn fill_bubble_card(
        &mut self,
        account: AccountId,
        asked: &BubbleCardRequested,
        cx: &mut Context<Self>,
    ) {
        let Some(features) = self.features(account) else {
            return;
        };
        let chat = asked.chat.clone();
        let addresses = addresses(&features.chats, &chat, cx);
        // Live appends match every address, not only the one
        // the bubble was kept under (fix335).
        features
            .notifier
            .update(cx, |notifier, _| {
                notifier.set_bubble_addresses(&chat, addresses.clone());
            });
        let reading = features
            .messages
            .read(cx)
            .history(addresses, None, LINES, cx);
        let notifier = features.notifier.clone();
        let names = features.chats.read(cx).names().clone();
        cx.spawn(async move |_, cx| {
            let records = reading.await;
            let lines = records
                .into_iter()
                .filter(|record| !record.deleted)
                .map(|record| line(record, &names))
                .collect();
            let _ = notifier.update(cx, |notifier, cx| {
                notifier.set_bubble_card(&chat, lines, cx);
            });
        })
        .detach();
    }

    /// Words sent from the mini card's composer: sent and filed
    /// through the message log, and the chat read, as answering
    /// from a notification does.
    pub(super) fn send_bubble_card(
        &mut self,
        account: AccountId,
        sent: &BubbleCardSent,
        cx: &mut Context<Self>,
    ) {
        self.send_reply(account, &sent.chat, &sent.text, cx);
    }
}

/// Every address `chat`'s messages may be filed under, from its
/// chat-list row where one stands.
fn addresses(chats: &Entity<ChatList>, chat: &ChatId, cx: &gpui::App) -> Vec<ChatId> {
    let list = chats.read(cx);
    list.rows()
        .iter()
        .chain(list.archived().iter())
        .find(|row| &row.id == chat || row.addresses.contains(chat))
        .map(|row| row.addresses.to_vec())
        .unwrap_or_else(|| vec![chat.clone()])
}

/// One stored message as a mini-card transcript line: its words
/// or caption, what kind it is where it has none, its downloaded
/// photo or sticker where kept, and its author named saved,
/// business, chosen, then number.
fn line(
    record: MessageRecord,
    names: &std::collections::HashMap<ChatId, natizap_protocol::PersonName>,
) -> BubbleLine {
    let author = if record.from_me {
        None
    } else {
        let named = [record.sender.as_ref(), record.sender_phone.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|address| names.get(address))
            .find_map(|name| {
                name.saved
                    .clone()
                    .or_else(|| name.business.clone())
                    .or_else(|| name.chosen.clone().map(|chosen| format!("~{chosen}")))
            });
        named
            .or_else(|| record.author.clone().map(|author| format!("~{author}")))
            .or_else(|| {
                record
                    .sender_phone
                    .as_ref()
                    .and_then(|phone| phone.phone_number())
            })
    };
    let image = matches!(record.kind, ContentKind::Photo | ContentKind::Sticker)
        .then(|| record.file.clone())
        .flatten();
    let text = match record.text.filter(|text| !text.trim().is_empty()) {
        Some(text) => text,
        None if image.is_some() => String::new(),
        None => kind_words(record.kind).to_owned(),
    };
    BubbleLine {
        id: Some(record.id.clone()),
        author,
        text,
        from_me: record.from_me,
        time: chrono::DateTime::from_timestamp(record.sent_at, 0)
            .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
            .unwrap_or_default(),
        image,
        sound: record.sound.clone(),
    }
}

/// What a message with no words is called in the transcript.
fn kind_words(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Text => "",
        ContentKind::Photo => "Photo",
        ContentKind::Video => "Video",
        ContentKind::VoiceMessage => "Voice message",
        ContentKind::Audio => "Audio",
        ContentKind::Document => "Document",
        ContentKind::Sticker => "Sticker",
        ContentKind::Location => "Location",
        ContentKind::Contact => "Contact",
        ContentKind::Poll => "Poll",
        ContentKind::MissedVoiceCall => "Missed voice call",
        ContentKind::MissedVideoCall => "Missed video call",
        ContentKind::VoiceCall => "Voice call",
        ContentKind::VideoCall => "Video call",
    }
}
