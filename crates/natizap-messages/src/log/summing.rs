//! Summing up what the user missed in the chat on screen, read off the UI
//! thread.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, AppContext as _, Task};
use natizap_protocol::ChatId;

use super::{MessageLog, Pane};
use crate::authors::{Members, Senders};
use crate::message::Message;
use crate::store::MessageStore;
use crate::summary::{Chat, Digest, digest, reading};

impl MessageLog {
    /// What the user missed in `pane`'s chat, `unread` of whose messages
    /// were unread when it opened (see [`digest`]); `you` names the
    /// user. `None` with no chat open; the task resolves to `None` when
    /// there is nothing to sum up.
    pub(crate) fn sum_up(
        &self,
        pane: Pane,
        unread: u32,
        you: String,
        cx: &App,
    ) -> Option<Task<Option<Digest>>> {
        let open = self.open_chat(pane)?;
        let addresses = open.addresses.clone();
        let (title, one_to_one) = (open.title.to_string(), !open.id.is_group());
        let group = self.group(pane);
        let admins: Vec<ChatId> = group.map_or_else(Vec::new, |group| group.admins.clone());
        let members = Members {
            phones: group.map_or_else(HashMap::new, |group| group.phones.iter().cloned().collect()),
            names: Arc::clone(&self.names),
            ..Members::default()
        };
        let own = self.protocol.read(cx).account().addresses();
        let path = self.store_path.clone();
        let unread = usize::try_from(unread).unwrap_or(usize::MAX);
        Some(cx.background_spawn(async move {
            let read = MessageStore::open_reading(&path).and_then(|store| {
                let messages = store.latest(&addresses, reading(unread))?;
                let reactions = store.reactions(&messages)?;
                Ok((messages, reactions))
            });
            let (messages, reactions) = read
                .inspect_err(|error| tracing::warn!(%error, "could not read a chat to sum it up"))
                .ok()?;
            let reactions: HashMap<String, usize> = reactions
                .into_iter()
                .map(|(id, reactions)| (id, reactions.len()))
                .collect();
            let senders = Senders::of(&messages, &members);
            let name_of = |message: &Message| match (&message.sender, message.from_me) {
                (_, true) => you.clone(),
                (Some(sender), false) => senders.name_of(sender).to_string(),
                (None, false) => title.clone(),
            };
            digest(&Chat {
                messages: &messages,
                unread,
                reactions: &reactions,
                own: &own,
                admins: &admins,
                one_to_one,
                name_of: &name_of,
            })
        }))
    }
}
