//! What the user does to messages already in a chat: react, vote, delete,
//! star and pin. Each applies locally at once and is sent on in the background.

use chrono::Local;
use gpui::{AppContext as _, Context};
use std::path::PathBuf;

use natizap_protocol::{ChatId, ContentKind, Extra, Media, PinFor};

use super::Pane;
use super::sending::send_note;
use super::{Input, MessageDeleted, MessageLog};
use crate::items::Item;
use crate::message::{Delivery, MessageChange};
use crate::poll::Ballot;
use crate::send_preview::SendAs;

impl MessageLog {
    /// Deletes a message in the open chat for everyone: this account's
    /// own, or another member's where this account is a group admin
    /// (fix353b).
    pub(crate) fn delete_for_everyone(
        &mut self,
        pane: Pane,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        // Its file goes with it: a download still running or queued
        // must not put the file back after the store removes it.
        self.stop_download(&message_id, cx);
        self.stopped.insert(message_id.clone());
        self.background
            .waiting
            .retain(|waiting| waiting.message_id != message_id);
        self.saved_files.remove(&message_id);
        let deleting = self.protocol.read(cx).delete_for_everyone(
            &chat,
            message_id.clone(),
            from_me,
            sender,
            cx,
        );
        cx.emit(MessageDeleted {
            chat: chat.clone(),
            id: message_id.clone(),
        });
        self.send_input(Input::from(MessageChange::Deleted {
            chat,
            id: message_id,
        }));
        cx.background_spawn(async move {
            if let Err(error) = deleting.await {
                tracing::warn!(%error, "message not deleted for everyone");
            }
        })
        .detach();
    }

    /// Sends the text of `message_id`, a message WhatsApp did not take,
    /// again in the open chat, in place of the failed one.
    pub(crate) fn send_again(
        &mut self,
        pane: Pane,
        message_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        send_note(
            "retry",
            &chat,
            ContentKind::Text,
            &format!("failed_id={message_id}"),
        );
        self.send_input(Input::from(MessageChange::Removed {
            chat,
            id: message_id,
        }));
        let mention_all =
            self.mention_all_allowed(pane) == Some(true) && crate::view::mentions::typed_all(&text);
        self.send(pane, text, None, &[], mention_all, cx);
    }

    /// Sends a failed scheduled-call invitation again as itself
    /// (fix389), in place of the failed one. Its title is kept as
    /// the bubble's text for previews, and sending that text again
    /// is what put a plain message with only the call's name on
    /// the invited phone: no card, no Join, no Upcoming row.
    pub(crate) fn send_extra_again(
        &mut self,
        pane: Pane,
        message_id: String,
        extra: Extra,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        send_note(
            "retry",
            &chat,
            ContentKind::Text,
            &format!("failed_id={message_id} scheduled_call=1"),
        );
        self.send_input(Input::from(MessageChange::Removed {
            chat: chat.clone(),
            id: message_id,
        }));
        self.send_extra_to(chat, extra, cx).detach();
    }

    /// Sends a failed file again from its kept copy in the Sent
    /// folder, with its caption, in place of the failed bubble
    /// (fix269): a failed photo used to offer no Send again at all,
    /// so the user re-picked the file by hand. View-once never
    /// comes here; its menu offers nothing.
    pub(crate) fn send_file_again(
        &mut self,
        pane: Pane,
        message_id: String,
        file: PathBuf,
        caption: Option<String>,
        kind: ContentKind,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        send_note(
            "retry",
            &chat,
            kind,
            &format!("failed_id={message_id} file_kept={}", file.is_file()),
        );
        self.send_input(Input::from(MessageChange::Removed {
            chat: chat.clone(),
            id: message_id,
        }));
        let send_as = if kind == ContentKind::Document {
            SendAs::Document
        } else {
            SendAs::Media
        };
        self.send_file_to(chat, file, caption, None, send_as, false, cx);
    }

    /// Resends this computer's unsent messages by themselves
    /// when the connection returns (fix549): `failed` rows
    /// from the last day, and `sending` rows that hung on the
    /// connection that dropped. Each goes again as itself —
    /// text, kept file with caption, or extra — in place of
    /// the unsent bubble. A `sending` row younger than the
    /// drop may still be uploading and is left alone; the
    /// right-click Resend covers it by hand. View-once never
    /// resends itself.
    pub(crate) fn resend_unsent(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        let Ok(store) = crate::store::MessageStore::open_reading(&self.store_path) else {
            return;
        };
        let unsent: Vec<_> = store
            .unsent_local(now - 24 * 60 * 60)
            .into_iter()
            .filter(|message| {
                message.view_once.is_none()
                    && match message.delivery {
                        Delivery::Failed => true,
                        Delivery::Sending => self
                            .last_disconnected
                            .is_some_and(|dropped| message.sent_at < dropped),
                        _ => false,
                    }
            })
            .collect();
        if unsent.is_empty() {
            return;
        }
        natizap_ui::log_note(&format!(
            "send: stage=resend-queue count={}",
            unsent.len()
        ));
        for message in unsent {
            send_note(
                "resend-queue",
                &message.chat,
                message.kind,
                &format!("failed_id={}", message.id),
            );
            self.send_input(Input::from(MessageChange::Removed {
                chat: message.chat.clone(),
                id: message.id.clone(),
            }));
            if let Some(extra) = message.extra {
                self.send_extra_to(message.chat, extra, cx).detach();
            } else if let Some(file) = message.media_file.filter(|file| file.is_file()) {
                let send_as = if message.kind == ContentKind::Document {
                    SendAs::Document
                } else {
                    SendAs::Media
                };
                self.send_file_to(message.chat, file, message.text, None, send_as, false, cx);
            } else if let Some(text) = message.text.filter(|text| !text.is_empty()) {
                self.send_text(message.chat, text, None, &[], false, cx)
                    .detach();
            }
        }
    }

    /// One more unsent sweep two minutes after a reconnect
    /// (fix549): a hung send may turn `failed` only once the
    /// restarted client settles it.
    pub(crate) fn sweep_unsent_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(120))
                .await;
            let _ = this.update(cx, |log, cx| log.resend_unsent(cx));
        })
        .detach();
    }

    /// Puts `text` in place of the text of this account's message
    /// `message_id` in the open chat. The bubble changes at once;
    /// when WhatsApp refuses, it is put back to `original` and
    /// `on_failed` runs (fix443), instead of the new text standing
    /// as if sent with only a log line to say otherwise.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn edit_text(
        &mut self,
        pane: Pane,
        message_id: String,
        original: String,
        text: String,
        on_failed: impl FnOnce(&mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        let editing = self
            .protocol
            .read(cx)
            .edit_text(&chat, message_id.clone(), text.clone(), cx);
        self.send_input(Input::from(MessageChange::Edited {
            chat: chat.clone(),
            id: message_id.clone(),
            text: Some(text.clone()),
        }));
        cx.spawn(async move |this, cx| {
            if let Err(error) = editing.await {
                tracing::warn!(%error, "message not edited");
                let _ = this.update(cx, |log, cx| {
                    log.revert_edit(pane, &chat, &message_id, &text, original);
                    on_failed(cx);
                });
            }
        })
        .detach();
    }

    /// Puts `caption` in place of the caption of this account's photo,
    /// video or document `message_id` in the open chat. The attachment
    /// is rebuilt from `media` as the same kind of message, so it is
    /// not re-uploaded and does not become a text bubble. A refusal
    /// puts the caption back to `original` and runs `on_failed`,
    /// as `edit_text` does (fix443).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn edit_caption(
        &mut self,
        pane: Pane,
        message_id: String,
        original: String,
        kind: ContentKind,
        media: Media,
        caption: String,
        on_failed: impl FnOnce(&mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        let editing = self.protocol.read(cx).edit_caption(
            &chat,
            message_id.clone(),
            kind,
            media,
            caption.clone(),
            cx,
        );
        self.send_input(Input::from(MessageChange::Edited {
            chat: chat.clone(),
            id: message_id.clone(),
            text: Some(caption.clone()),
        }));
        cx.spawn(async move |this, cx| {
            if let Err(error) = editing.await {
                tracing::warn!(%error, "message caption not edited");
                let _ = this.update(cx, |log, cx| {
                    log.revert_edit(pane, &chat, &message_id, &caption, original);
                    on_failed(cx);
                });
            }
        })
        .detach();
    }

    /// Puts a refused edit's bubble back to `original` (fix443).
    /// Skipped only when the bubble on screen no longer shows the
    /// refused `attempted` text — a newer edit of the same message
    /// stands, and must not be overwritten by this one's failure.
    /// A bubble not on screen (another chat open) still reverts in
    /// the store. The edited mark the optimistic change set stays;
    /// the text, which is what was wrong, is the original again.
    fn revert_edit(
        &mut self,
        pane: Pane,
        chat: &ChatId,
        message_id: &str,
        attempted: &str,
        original: String,
    ) {
        let superseded = self.items(pane).iter().any(|item| match item {
            Item::Bubble(bubble) => {
                bubble.id.as_str() == message_id && bubble.source_text.as_deref() != Some(attempted)
            }
            Item::Day(_) | Item::PinnedNotice(_) | Item::Note(_) => false,
        });
        if superseded {
            return;
        }
        self.send_input(Input::from(MessageChange::Edited {
            chat: chat.clone(),
            id: message_id.to_owned(),
            text: Some(original),
        }));
    }

    /// Deletes a message in the open chat from this account's devices.
    /// `sender` wrote it, in groups, unless `from_me`.
    pub(crate) fn delete_for_me(
        &mut self,
        pane: Pane,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        let deleting =
            self.protocol
                .read(cx)
                .delete_for_me(&chat, message_id.clone(), from_me, sender, cx);
        self.send_input(Input::from(MessageChange::Removed {
            chat,
            id: message_id,
        }));
        cx.background_spawn(async move {
            if let Err(error) = deleting.await {
                tracing::warn!(%error, "message not deleted from the other devices");
            }
        })
        .detach();
    }

    /// Pins a message in the open chat for everyone for `pin`, or unpins it
    /// when `pin` is `None`. `sender` wrote it, in groups, unless `from_me`.
    pub(crate) fn set_pinned(
        &mut self,
        pane: Pane,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        pin: Option<PinFor>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        let pinning =
            self.protocol
                .read(cx)
                .pin(&chat, message_id.clone(), from_me, sender, pin, cx);
        let now = Local::now().timestamp();
        let until = pin.map(|pin| now + pin.seconds());
        self.send_input(Input::from(MessageChange::Pinned {
            chat,
            message_id,
            until,
            at: now,
            by_me: true,
            actor: None,
        }));
        cx.background_spawn(async move {
            if let Err(error) = pinning.await {
                tracing::warn!(%error, "pin not sent");
            }
        })
        .detach();
    }

    /// Stars or unstars a message in the open chat on all of this account's
    /// devices. `sender` wrote it, in groups, unless `from_me`.
    pub(crate) fn set_starred(
        &mut self,
        pane: Pane,
        message_id: String,
        from_me: bool,
        sender: Option<&ChatId>,
        starred: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        let starring =
            self.protocol
                .read(cx)
                .star(&chat, message_id.clone(), from_me, sender, starred, cx);
        self.send_input(Input::from(MessageChange::Starred {
            message_id,
            starred,
        }));
        cx.background_spawn(async move {
            if let Err(error) = starring.await {
                tracing::warn!(%error, "star not synced to the other devices");
            }
        })
        .detach();
    }

    /// Adds, edits or deletes (`None`) the local note beside a
    /// file bubble (fix263). This computer only: nothing is sent
    /// to WhatsApp, and the other side never sees it.
    pub(crate) fn set_local_note(&mut self, message_id: String, note: Option<String>) {
        let note = note
            .map(|note| note.trim().chars().take(120).collect::<String>())
            .filter(|note| !note.is_empty());
        self.send_input(Input::from(MessageChange::LocalNote { message_id, note }));
    }

    /// Reacts to a message in the open chat with `emoji`, or takes this
    /// account's reaction back when `emoji` is `None`.
    pub(crate) fn react(
        &mut self,
        pane: Pane,
        message_id: String,
        sender: Option<ChatId>,
        emoji: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        self.send_input(Input::from(MessageChange::Reacted {
            chat: chat.clone(),
            message_id: message_id.clone(),
            reactor: None,
            emoji: emoji.clone(),
        }));
        let reacting = self
            .protocol
            .read(cx)
            .react(&chat, message_id, sender, emoji, cx);
        cx.background_spawn(async move {
            if let Err(error) = reacting.await {
                tracing::warn!(%error, "reaction not sent");
            }
        })
        .detach();
    }

    /// Votes for `options` on the poll `ballot` is for, replacing this
    /// account's earlier vote; no options take it back.
    pub(crate) fn vote(&mut self, ballot: &Ballot, options: Vec<String>, cx: &mut Context<Self>) {
        self.send_input(Input::from(MessageChange::Voted {
            poll_id: ballot.poll_id.clone(),
            voter: None,
            options: options.clone(),
            cast_at: Local::now().timestamp_millis(),
        }));
        let voting = self.protocol.read(cx).vote(
            &ballot.chat,
            ballot.poll_id.clone(),
            ballot.creator.as_ref(),
            ballot.secret.to_vec(),
            options,
            cx,
        );
        cx.background_spawn(async move {
            if let Err(error) = voting.await {
                tracing::warn!(%error, "vote not sent");
            }
        })
        .detach();
    }
}
