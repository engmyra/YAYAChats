//! Answers what agents connected over MCP ask, from the chat list and the
//! message store.

use gpui::{App, AppContext as _, Entity};
use natizap_chats::{ChatList, ChatRow};
use natizap_mcp::{Ask, Chat, Message};
use natizap_messages::{MessageLog, MessageRecord};

/// Answers `ask` from `chats` and `messages`.
pub(crate) fn answer(
    ask: &Ask,
    chats: &Entity<ChatList>,
    messages: &Entity<MessageLog>,
    cx: &mut App,
) {
    match ask {
        Ask::Chats(reply) => {
            let list = chats.read(cx);
            let shown = list.rows().iter().map(|row| chat(row, false));
            let archived = list.archived().iter().map(|row| chat(row, true));
            reply.send(shown.chain(archived).collect());
        }
        Ask::Names(reply) => reply.send(chats.read(cx).names().clone()),
        Ask::History {
            chats,
            before,
            from,
            until,
            limit,
            reply,
        } => {
            let log = messages.read(cx);
            let reading = if from.is_some() || until.is_some() {
                log.history_between(
                    chats.clone(),
                    from.unwrap_or(i64::MIN),
                    until.unwrap_or(i64::MAX),
                    *limit,
                    cx,
                )
            } else {
                log.history(chats.clone(), *before, *limit, cx)
            };
            let reply = reply.clone();
            cx.background_spawn(async move { reply.send(records(reading.await)) })
                .detach();
        }
        Ask::Search {
            chats,
            query,
            limit,
            reply,
        } => {
            let finding = messages
                .read(cx)
                .find(chats.clone(), query.clone(), *limit, cx);
            let reply = reply.clone();
            cx.background_spawn(async move { reply.send(records(finding.await)) })
                .detach();
        }
        Ask::Send { chat, text, reply } => {
            let sending =
                messages.update(cx, |log, cx| log.send_to(chat.clone(), text.clone(), cx));
            let reply = reply.clone();
            cx.background_spawn(async move {
                reply.send(sending.await.map_err(|error| error.to_string()));
            })
            .detach();
        }
    }
}

fn chat(row: &ChatRow, archived: bool) -> Chat {
    Chat {
        id: row.id.clone(),
        addresses: row.addresses.to_vec(),
        title: row.title.to_string(),
        unread: row.unread,
        pinned: row.pinned,
        muted: row.muted,
        archived,
        preview: row.preview.as_ref().map(ToString::to_string),
        sent_at: row.sent_at,
    }
}

fn records(records: Vec<MessageRecord>) -> Vec<Message> {
    records
        .into_iter()
        .map(|record| Message {
            chat: record.chat,
            id: record.id,
            from_me: record.from_me,
            sender: record.sender,
            sender_phone: record.sender_phone,
            author: record.author,
            sent_at: record.sent_at,
            kind: record.kind,
            text: record.text,
            file: record.file,
            deleted: record.deleted,
        })
        .collect()
}
