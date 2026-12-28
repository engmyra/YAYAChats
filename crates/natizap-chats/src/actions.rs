//! What the chat list's menu does to a whole chat: pinning, archiving,
//! marking read, clearing, deleting and blocking, shown at once and synced
//! to the account's other devices.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Task};
use natizap_protocol::whatsapp_rust::prelude::EventKind;
use natizap_protocol::{ChatAction, ChatId, Protocol};

use crate::book::{ChatChange, CoveredAction, PinChange};
use crate::list::{ChatList, ChatRow, Input, unix_now};

/// How many chats WhatsApp lets stay pinned at once.
pub(crate) const MAX_PINNED: usize = 3;

impl ChatList {
    /// Applies `action` to `row`'s chat here at once, and on the account's
    /// other devices. Archiving a pinned chat unpins it, as on the phone.
    pub fn act(&self, row: &ChatRow, action: ChatAction, cx: &App) {
        let id = row.id.clone();
        let change = match action {
            ChatAction::Pin(pinned) => {
                let now = unix_now();
                ChatChange::Pinned(id, PinChange::local(pinned.then_some(now), now))
            }
            ChatAction::Archive(archived) => {
                ChatChange::Archived(id, archived, CoveredAction::local(unix_now()))
            }
            ChatAction::MarkRead(read) => ChatChange::Read(id, read, None),
            ChatAction::Clear => ChatChange::Cleared(id, CoveredAction::local(unix_now())),
            ChatAction::Delete => ChatChange::Deleted(id, CoveredAction::local(unix_now())),
        };
        self.send(Input::Change(change));
        if action == ChatAction::MarkRead(true) {
            // The list clears unread here and on the other devices; only the
            // messages can send the receipt, so the app is told to.
            let mut owed = self.read_receipts.borrow_mut();
            if !owed.iter().any(|(chat, _, _)| chat == &row.id) {
                // The preview's id too: the newest unread message may
                // not be kept in the message store yet, and its id is
                // the one the sender is waiting to see turn blue.
                let latest = (!row.preview_from_me)
                    .then(|| row.preview_id.clone())
                    .flatten();
                owed.push((row.id.clone(), Arc::clone(&row.addresses), latest));
            }
        }
        if action == ChatAction::Archive(true) && row.pinned {
            self.act(row, ChatAction::Pin(false), cx);
        }
        let acting =
            self.protocol
                .read(cx)
                .chat_action(&row.id, &row.addresses, action, row.sent_at, cx);
        cx.background_spawn(async move {
            match acting.await {
                Ok(()) if matches!(action, ChatAction::Pin(_)) => {
                    natizap_ui::log_note(&format!(
                        "pin sync sent to WhatsApp: pinned={}",
                        action == ChatAction::Pin(true)
                    ));
                }
                Ok(()) => {}
                Err(error) => {
                    tracing::warn!(%error, ?action, "chat change not synced to the other devices");
                }
            }
        })
        .detach();
    }

    /// Whether another chat may be pinned: WhatsApp keeps at most
    /// [`MAX_PINNED`].
    #[must_use]
    pub fn can_pin(&self) -> bool {
        // Every pinned chat counts against WhatsApp's limit,
        // not only the listed ones: a pinned chat archived,
        // locked or snoozed here still holds its pin on the
        // phone, and pinning past it here was refused there.
        // The folders overlap (a locked snoozed chat is in
        // both), so count each chat once.
        let mut pinned: HashSet<&ChatId> = HashSet::new();
        for row in self
            .rows()
            .iter()
            .chain(self.archived().iter())
            .chain(self.snoozed().iter())
            .chain(self.locked().iter())
        {
            if row.pinned {
                pinned.insert(&row.id);
            }
        }
        pinned.len() < MAX_PINNED
    }

    /// Whether `row` may be put among the Favorites: a chat
    /// with people, a group included, but not a channel, the
    /// status broadcast or this account itself. Not the status
    /// saver's favourite star and not a label: those stay as
    /// they are.
    #[must_use]
    pub fn can_favorite(&self, row: &ChatRow, cx: &App) -> bool {
        let protocol = self.protocol.read(cx);
        row.id.is_conversation() && !row.addresses.iter().any(|address| protocol.is_own(address))
    }

    /// Puts `row`'s chat among the Favorites (`true`) or takes
    /// it out, here at once and on the account's other
    /// devices. WhatsApp keeps one list for the whole account,
    /// so the phone's list as last received goes back whole
    /// with this one chat added at its end or taken out under
    /// every address it goes by; nothing else in it moves. A
    /// send WhatsApp refuses puts the old list back here and
    /// says so in the log, rather than leaving this computer
    /// showing a favorite the phone never got.
    pub fn set_favorite(&mut self, row: &ChatRow, favorite: bool, cx: &mut Context<Self>) {
        let before: Vec<ChatId> = self.favorites().iter().cloned().collect();
        // The address the phone knows the chat under, as a pin
        // goes: its phone number when one is known. A group
        // and a bot go by their own address; a person known
        // only by LID goes by that.
        let named = if row.id.is_group() || row.id.is_bot() {
            row.id.clone()
        } else {
            row.addresses
                .iter()
                .find(|address| address.phone_number().is_some())
                .unwrap_or(&row.id)
                .clone()
        };
        let after = favorites_with(&before, &row.addresses, &named, favorite);
        if after == before {
            return;
        }
        self.send(Input::Change(ChatChange::Favorites(after.clone())));
        let sending = self.protocol.read(cx).set_favorites(after, cx);
        cx.spawn(async move |this, _cx| match sending.await {
            Ok(()) => {
                natizap_ui::log_note(&format!(
                    "favorites sync sent to WhatsApp: favorite={favorite}"
                ));
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    favorite,
                    "favorite not synced to the other devices; putting the old list back"
                );
                let _ = this.update(_cx, |list, _cx| {
                    list.send(Input::Change(ChatChange::Favorites(before)));
                });
            }
        })
        .detach();
    }

    /// Whether `row` is a person who can be blocked: not a group, a
    /// channel or this account itself.
    #[must_use]
    pub fn can_block(&self, row: &ChatRow, cx: &App) -> bool {
        let protocol = self.protocol.read(cx);
        !row.id.is_group()
            && row.id.is_conversation()
            && !row.addresses.iter().any(|address| protocol.is_own(address))
    }

    /// Whether the person behind `row` is blocked.
    #[must_use]
    pub fn is_blocked(&self, row: &ChatRow) -> bool {
        row.addresses
            .iter()
            .any(|address| self.blocked.contains(address))
    }

    /// Blocks the person behind `row`, or unblocks them; the list shows it
    /// at once, and follows WhatsApp's answer.
    pub fn set_blocked(&mut self, row: &ChatRow, blocked: bool, cx: &mut Context<Self>) {
        for address in row.addresses.iter() {
            if blocked {
                self.blocked.insert(address.clone());
            } else {
                self.blocked.remove(address);
            }
        }
        cx.notify();
        let blocking = self.protocol.read(cx).block(&row.id, blocked, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = blocking.await {
                tracing::warn!(%error, blocked, "block not changed");
            }
            // WhatsApp's list says what actually happened, under every
            // address the person goes by.
            let _ = this.update(cx, Self::refresh_blocklist);
        })
        .detach();
    }

    /// Reads what the groups are called when one shows that has no name: a
    /// group the history sync did not bring says none in its messages, so
    /// it would stay "Group" until opened or renamed.
    pub(crate) fn name_new_groups(&mut self, cx: &mut Context<Self>) {
        let nameless: Vec<ChatId> = self
            .rows()
            .iter()
            .chain(self.archived().iter())
            .chain(self.snoozed().iter())
            .chain(self.locked().iter())
            .filter(|row| {
                row.id.is_group()
                    && row.title.as_ref() == "Group"
                    && !self.group_names_asked.contains(&row.id)
            })
            .map(|row| row.id.clone())
            .collect();
        if !nameless.is_empty() {
            self.group_names_asked.extend(nameless);
            self.refresh_group_names(cx);
        }
    }

    /// Reads what every group is called now. A rename is not activity:
    /// rows keep their place, only their names follow.
    fn refresh_group_names(&mut self, cx: &mut Context<Self>) {
        // One at a time and minutes apart: this asks for every
        // group at once, and bursts of group questions beside an
        // add-member can tip a watched session into unlinking.
        if self.group_names_asking
            || self
                .group_names_at
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(300))
        {
            return;
        }
        self.group_names_asking = true;
        self.group_names_at = Some(std::time::Instant::now());
        let reading = self.protocol.read(cx).group_names(cx);
        cx.spawn(async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |list, _| list.group_names_asking = false);
            match result {
                Ok(names) => {
                    let _ = this.update(cx, |list, _| {
                        for (group, name) in names {
                            if !name.trim().is_empty() {
                                list.send(Input::Change(ChatChange::Renamed(group, name)));
                            }
                        }
                    });
                }
                // Asked again on the next connection.
                Err(error) => tracing::debug!(%error, "could not read the groups' names"),
            }
        })
        .detach();
    }

    /// Reads who is blocked, what the groups are called, and files the
    /// account's own chat under both its addresses, each time the
    /// connection comes up.
    pub(crate) fn follow_connections(
        protocol: &Entity<Protocol>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let connects = protocol.read(cx).subscribe(&[EventKind::Connected]);
        cx.spawn(async move |this, cx| {
            while connects.recv().await.is_ok() {
                let updated = this.update(cx, |list, cx| {
                    list.link_own(cx);
                    list.refresh_blocklist(cx);
                    // Groups renamed while YAYAChats was away,
                    // read once a run: every reconnect asking
                    // again is needless load on the session.
                    if !list.group_names_read {
                        list.group_names_read = true;
                        list.refresh_group_names(cx);
                    }
                    // A pairing WhatsApp would not disclose before
                    // may disclose now the connection is up, even
                    // if no snapshot lands to ask again.
                    list.lid_retry_now(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    fn refresh_blocklist(&mut self, cx: &mut Context<Self>) {
        let reading = self.protocol.read(cx).blocklist(cx);
        cx.spawn(async move |this, cx| match reading.await {
            Ok(blocked) => {
                let _ = this.update(cx, |list, cx| {
                    list.blocked = blocked.into_iter().collect::<HashSet<_>>();
                    cx.notify();
                });
            }
            Err(error) => tracing::warn!(%error, "could not read who is blocked"),
        })
        .detach();
    }
}

/// `before`, the phone's favorites whole, with the chat going
/// by `addresses` taken out under every one of them and, when
/// `favorite`, put back at the end as `named`. Every other
/// entry keeps its place and its address as sent, a favorite
/// whose chat is not known here included.
fn favorites_with(
    before: &[ChatId],
    addresses: &[ChatId],
    named: &ChatId,
    favorite: bool,
) -> Vec<ChatId> {
    let mut after: Vec<ChatId> = before
        .iter()
        .filter(|kept| !addresses.contains(kept))
        .cloned()
        .collect();
    if favorite {
        after.push(named.clone());
    }
    after
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<ChatId> {
        list.iter().map(|id| ChatId::new(id)).collect()
    }

    #[test]
    fn adding_a_favorite_keeps_the_rest_of_the_phones_list() {
        // A group, a person under their LID, and a favorite
        // whose chat this computer does not know: none of them
        // moves or goes when another chat is added.
        let before = ids(&["120363@g.us", "111@lid", "unknown@s.whatsapp.net"]);
        let after = favorites_with(
            &before,
            &ids(&["222@lid", "222@s.whatsapp.net"]),
            &ChatId::new("222@s.whatsapp.net"),
            true,
        );
        assert_eq!(
            after,
            ids(&[
                "120363@g.us",
                "111@lid",
                "unknown@s.whatsapp.net",
                "222@s.whatsapp.net",
            ])
        );
    }

    #[test]
    fn removing_a_favorite_takes_it_out_under_every_address() {
        // Kept under the LID on the phone, listed under the
        // number here: removing sweeps both, and the last one
        // out leaves the empty list WhatsApp expects.
        let before = ids(&["111@lid", "120363@g.us"]);
        let after = favorites_with(
            &before,
            &ids(&["111@s.whatsapp.net", "111@lid"]),
            &ChatId::new("111@s.whatsapp.net"),
            false,
        );
        assert_eq!(after, ids(&["120363@g.us"]));
        let after = favorites_with(
            &after,
            &ids(&["120363@g.us"]),
            &ChatId::new("120363@g.us"),
            false,
        );
        assert!(after.is_empty());
    }

    #[test]
    fn adding_a_favorite_already_kept_under_an_alias_keeps_it_once() {
        let before = ids(&["111@lid"]);
        let after = favorites_with(
            &before,
            &ids(&["111@s.whatsapp.net", "111@lid"]),
            &ChatId::new("111@s.whatsapp.net"),
            true,
        );
        assert_eq!(after, ids(&["111@s.whatsapp.net"]));
    }
}
