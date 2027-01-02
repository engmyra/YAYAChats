//! Sending text, contacts, polls and forwards, and settling what WhatsApp
//! answers.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Local;
use gpui::{App, AppContext as _, Context, Entity, Task};
use natizap_protocol::{
    ActionError, Answer, ChatId, ContentKind, Extra, Forward, Forwarding, Quote, Reply, Sent,
    Sticker,
};

use super::Pane;
use super::{FileSendRequested, ForwardRequested, Forwarded, Input, MessageLog, MessageAccepted, MessageSent};
use crate::items::with_sent;
use crate::message::{Delivery, Message, MessageChange};
use crate::send_preview::SendAs;

/// What kind of chat a send goes to, for the send log: never the
/// address itself, so a shared log names no chat.
pub(crate) fn chat_kind(chat: &ChatId) -> &'static str {
    if chat.is_group() {
        "group"
    } else if chat.is_bot() {
        "bot"
    } else if chat.as_str().ends_with("@newsletter") {
        "channel"
    } else if chat.as_str().ends_with("@broadcast") {
        "broadcast"
    } else {
        "direct"
    }
}

/// One send-diagnostics line in yayachats.log (fix269): stage, chat
/// kind, content kind and ids only — never message text or captions,
/// so Boss can share the log and the failing stage is named.
pub(super) fn send_note(stage: &str, chat: &ChatId, kind: ContentKind, detail: &str) {
    natizap_ui::log_note(&format!(
        "send: stage={stage} chat_kind={} kind={} {detail}",
        chat_kind(chat),
        kind.label()
    ));
}

impl MessageLog {
    /// Sends `text` to the open chat, optionally replying to a message and
    /// naming `mentions` (see [`natizap_protocol::Protocol::send_text`]).
    /// It shows at once and is marked as failed if WhatsApp does not
    /// accept it.
    pub fn send(
        &mut self,
        pane: Pane,
        text: String,
        reply: Option<Reply>,
        mentions: &[ChatId],
        mention_all: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        self.send_text(chat, text, reply, mentions, mention_all, cx)
            .detach();
    }

    /// Sends `text` to `chat`, whether it is on screen or not, as
    /// [`MessageLog::send`] does.
    ///
    /// # Errors
    ///
    /// The task fails when WhatsApp does not accept the message; it
    /// resolves to the id WhatsApp gave it otherwise.
    pub fn send_to(
        &mut self,
        chat: ChatId,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, ActionError>> {
        self.send_text(chat, text, None, &[], false, cx)
    }

    pub(super) fn send_text(
        &mut self,
        chat: ChatId,
        text: String,
        reply: Option<Reply>,
        mentions: &[ChatId],
        mention_all: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, ActionError>> {
        let (local_id, sent_at) = (self.next_local_id(), Local::now().timestamp());
        send_note(
            "start",
            &chat,
            ContentKind::Text,
            &format!(
                "local_id={local_id} connected={} reply={} mentions={} mention_all={mention_all} text_len={}",
                self.protocol.read(cx).connected(),
                reply.is_some(),
                mentions.len(),
                text.chars().count()
            ),
        );
        let mut message = outgoing_message(&chat, &local_id, sent_at, reply.as_ref());
        message.text = Some(text.clone());
        self.file_sending(message, cx);
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: ContentKind::Text,
            text: text.clone(),
            sent_at,
            local_id: local_id.clone(),
        });

        let sending =
            self.protocol
                .read(cx)
                .send_text(&chat, text, reply, mentions, mention_all, cx);
        self.settle(chat, local_id, ContentKind::Text, sending, cx)
    }

    /// Files `message`, just sent from this computer, and shows it at once
    /// in the chats on screen it belongs to. The worker would show it only
    /// once it has stored it and read the chat again, which waits behind
    /// whatever else it is doing; what it reads replaces these rows.
    pub(super) fn file_sending(&mut self, message: Message, cx: &mut Context<Self>) {
        let mut shown = false;
        for thread in self.threads.values_mut().filter(|thread| {
            thread.open.id == message.chat || thread.open.addresses.contains(&message.chat)
        }) {
            thread.items = with_sent(&thread.items, &message, &thread.open.title).into();
            shown = true;
        }
        if shown {
            cx.notify();
        }
        self.send_input(Input::from(MessageChange::Sending(message)));
    }

    /// Answers `offered`, a business's message in the open chat, by tapping
    /// its quick-reply button `answer`; the label shows as a reply to it.
    pub fn send_answer(
        &mut self,
        pane: Pane,
        label: String,
        answer: Answer,
        offered: Reply,
        cx: &mut Context<Self>,
    ) {
        let Some((chat, local_id, sent_at)) = self.next_outgoing(pane) else {
            return;
        };
        let mut message = outgoing_message(&chat, &local_id, sent_at, Some(&offered));
        message.text = Some(label.clone());
        self.file_sending(message, cx);
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: ContentKind::Text,
            text: label.clone(),
            sent_at,
            local_id: local_id.clone(),
        });
        let sending = self
            .protocol
            .read(cx)
            .send_answer(&chat, label, answer, offered, cx);
        self.settle(chat, local_id, ContentKind::Text, sending, cx)
            .detach();
    }

    /// Sends shared contacts, a poll or a scheduled-call invitation
    /// to the open chat.
    pub fn send_extra(&mut self, pane: Pane, extra: Extra, cx: &mut Context<Self>) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        self.send_extra_to(chat, extra, cx).detach();
    }

    /// Sends `extra` to `chat`, whether it is on screen or not: a
    /// scheduled call created in the Calls place invites each chat
    /// picked this way (fix382).
    pub fn send_extra_to(
        &mut self,
        chat: ChatId,
        extra: Extra,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, ActionError>> {
        let (local_id, sent_at) = (self.next_local_id(), Local::now().timestamp());
        let mut message = outgoing_message(&chat, &local_id, sent_at, None);
        message.kind = match extra {
            Extra::Cards(_) => ContentKind::Contact,
            Extra::Poll(_) => ContentKind::Poll,
            Extra::Buttons(_) => ContentKind::Text,
            Extra::ScheduledCall(_) => ContentKind::Text,
            // Never sent: an invitation comes from the phone.
            Extra::GroupInvite(_) => ContentKind::Text,
            Extra::Place(_) => ContentKind::Location,
            // Never sent: a call in a chat is natizap's record of it.
            Extra::Call(_) => ContentKind::VoiceCall,
        };
        if let Extra::ScheduledCall(call) = &extra {
            message.text = Some(call.title.clone()).filter(|title| !title.is_empty());
        }
        message.extra = Some(extra.clone());
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: message.kind,
            text: message.text.clone().unwrap_or_default(),
            sent_at,
            local_id: local_id.clone(),
        });
        let kind = message.kind;
        send_note(
            "start",
            &chat,
            kind,
            &format!(
                "local_id={local_id} connected={}",
                self.protocol.read(cx).connected()
            ),
        );
        self.file_sending(message, cx);
        let sending = self.protocol.read(cx).send_extra(&chat, extra, cx);
        // Handed back, not detached here (fix394): a caller that
        // created the thing being sent -- a scheduled call from
        // the Calls place -- waits for WhatsApp's answer per
        // invitee before calling it sent. The bubble settles
        // the same either way; the open chat detaches it, as
        // before, and a dropped task would cancel the settling.
        self.settle(chat, local_id, kind, sending, cx)
    }

    /// Files what becomes of the message sent as `local_id` once WhatsApp
    /// answers `sending`, then hands on WhatsApp's id for it.
    pub(super) fn settle(
        &self,
        chat: ChatId,
        local_id: String,
        kind: ContentKind,
        sending: Task<Result<Sent, ActionError>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, ActionError>> {
        let inputs = self.inputs.clone();
        cx.spawn(async move |this, cx| {
            let sent = sending.await;
            if let Ok(sent) = &sent {
                let accepted = MessageAccepted {
                    chat: chat.clone(),
                    local_id: local_id.clone(),
                    id: sent.id.clone(),
                };
                let _ = this.update(cx, |_, cx| cx.emit(accepted));
            }
            match &sent {
                Ok(sent) => {
                    send_note(
                        "accepted",
                        &chat,
                        kind,
                        &format!("local_id={local_id} id={}", sent.id),
                    );
                    // The decisive fields line (fix394), in
                    // yayachats.log where Boss can send it back:
                    // tracing from the protocol crate goes to
                    // stderr, which a Windows window drops.
                    if let Some(note) = &sent.note {
                        natizap_ui::log_note(&format!(
                            "send: stage=accepted id={} {note}",
                            sent.id
                        ));
                    }
                }
                Err(error) => send_note(
                    "rejected",
                    &chat,
                    kind,
                    &format!("local_id={local_id} error={error}"),
                ),
            }
            let change = match &sent {
                Ok(sent) => MessageChange::Accepted {
                    chat,
                    local_id,
                    id: sent.id.clone(),
                    media: None,
                    secret: sent.secret.clone(),
                },
                Err(error) => {
                    tracing::warn!(%error, "message not sent");
                    MessageChange::Rejected { chat, local_id }
                }
            };
            // Only fails while shutting down, when nothing is left to update.
            let _ = inputs.send(Input::from(change)).await;
            sent.map(|sent| sent.id)
        })
    }

    /// The open chat, a fresh local id and the time, for a message about to
    /// be sent; `None` when no chat is open.
    pub(super) fn next_outgoing(&mut self, pane: Pane) -> Option<(ChatId, String, i64)> {
        let chat = self.open_chat(pane)?.id.clone();
        Some((chat, self.next_local_id(), Local::now().timestamp()))
    }

    /// An id for a message until WhatsApp gives it its own.
    pub(super) fn next_local_id(&mut self) -> String {
        self.sent_count += 1;
        format!("local-{}-{}", unix_nanos(), self.sent_count)
    }

    /// Asks the app, through `log`, to pick chats to forward `messages`
    /// to.
    pub(crate) fn request_forward(log: &Entity<Self>, messages: Vec<Forwarded>, cx: &mut App) {
        if messages.is_empty() {
            return;
        }
        log.update(cx, |_, cx| {
            cx.emit(ForwardRequested {
                messages,
                note: None,
            })
        });
    }

    /// Asks the app to pick chats to forward `forward` to, as a
    /// message forwards: a channel post, which lives outside the
    /// message store, comes in this way. `file` is its downloaded
    /// file, when it is here, so forwarded copies show it at once.
    /// Forwards a stored message by chat and id (fix501: a
    /// wallet item's Forward button), through the same picker
    /// a bubble's Forward opens. The forward is rebuilt from
    /// the stored row, media and file included.
    pub fn forward_saved(
        &mut self,
        chat: ChatId,
        message_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(store) = crate::store::MessageStore::open_reading(&self.store_path) else {
            return;
        };
        // An album forwards whole in one picker (fix508).
        let messages: Vec<Forwarded> = message_ids
            .iter()
            .filter_map(|message_id| store.saved_message(&chat, message_id))
            .map(|message| Forwarded {
                forward: Forward {
                    kind: message.kind,
                    text: message.text,
                    media: message.media,
                    extra: None,
                },
                file: message.media_file,
                view_once: false,
            })
            .collect();
        if messages.is_empty() {
            return;
        }
        cx.emit(ForwardRequested {
            messages,
            note: None,
        });
    }

    /// Asks the app to pick chats to forward `forwards` to, in
    /// order, in the one picker: a channel post, or every
    /// picture of a channel album card (fix539), which lives
    /// outside the message store. Each file is its downloaded
    /// copy, when it is here, so forwarded copies show at once.
    pub fn forward_requests(
        &mut self,
        forwards: Vec<(Forward, Option<PathBuf>)>,
        cx: &mut Context<Self>,
    ) {
        if forwards.is_empty() {
            return;
        }
        cx.emit(ForwardRequested {
            messages: forwards
                .into_iter()
                .map(|(forward, file)| Forwarded {
                    forward,
                    file,
                    view_once: false,
                })
                .collect(),
            note: None,
        });
    }

    /// Asks the app to pick chats to send the file at `file` to, as
    /// a forward picks them. An edited photo comes in this way: it
    /// is only on this computer, so it goes up as a new photo to
    /// each chat picked, with `caption` editable in the picker.
    pub fn request_file_send(
        &mut self,
        file: PathBuf,
        caption: Option<String>,
        forward: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(FileSendRequested {
            file,
            caption,
            forward,
        });
    }

    /// Sends the file at `file` to each of `chats` as a new photo,
    /// uploaded from this computer. Text the user added in the
    /// picker rides in the caption, after it, so it cannot arrive
    /// before the photo it belongs with.
    pub fn send_file_to_chats(
        &mut self,
        file: PathBuf,
        caption: Option<String>,
        note: Option<String>,
        chats: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        let caption = match (caption.filter(|text| !text.trim().is_empty()), note) {
            (Some(caption), Some(note)) => Some(format!("{caption}\n{note}")),
            (caption, note) => caption.or(note),
        };
        for chat in chats {
            self.send_file_to(chat, file.clone(), caption.clone(), None, SendAs::Media, false, cx);
        }
    }

    /// Sends `request`'s messages to each of `chats`, marked as
    /// forwarded. Every copy shows in its chat at once, before WhatsApp
    /// has it; each chat gets them one after the other, so they arrive in
    /// order.
    pub fn forward(
        &mut self,
        request: &ForwardRequested,
        chats: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        let sent_at = Local::now().timestamp();
        // The added text goes last, as the user's own message, not
        // marked forwarded; it queues behind the forwards per chat.
        let mut items: Vec<(Forwarded, bool)> = request
            .messages
            .iter()
            .cloned()
            .map(|forwarded| (forwarded, false))
            .collect();
        if let Some(note) = &request.note {
            items.push((
                Forwarded {
                    forward: Forward {
                        kind: ContentKind::Text,
                        text: Some(note.clone()),
                        media: None,
                        extra: None,
                    },
                    file: None,
                    view_once: false,
                },
                true,
            ));
        }
        for chat in chats {
            let mut queued = Vec::new();
            for (forwarded, is_note) in &items {
                let local_id = self.next_local_id();
                let mut message = outgoing_message(&chat, &local_id, sent_at, None);
                message.kind = forwarded.forward.kind;
                message.text.clone_from(&forwarded.forward.text);
                message.media.clone_from(&forwarded.forward.media);
                // A forwarded scheduled-call invitation shows as
                // the card in its new chat too (fix394), not as
                // a text bubble carrying only the call's name.
                message.extra.clone_from(&forwarded.forward.extra);
                message.media_file.clone_from(&forwarded.file);
                // The copy wears the forwarded sign from the moment it
                // shows, as WhatsApp marks it; the added note is the
                // user's own words and stays unmarked.
                message.forwarding = (!is_note).then_some(Forwarding::Once);
                self.file_sending(message, cx);
                cx.emit(MessageSent {
                    chat: chat.clone(),
                    kind: forwarded.forward.kind,
                    text: forwarded.forward.text.clone().unwrap_or_default(),
                    sent_at,
                    local_id: local_id.clone(),
                });
                // A forwarded file is sent media too: its copy
                // belongs in this chat's Sent folder once WhatsApp
                // accepts it, as a picked file's does. Text has
                // no file to keep and decides nothing.
                let sent_copy = forwarded.forward.media.as_ref().map(|media| {
                    self.sent_copy(
                        &chat,
                        sent_at,
                        forwarded.forward.kind,
                        forwarded.view_once,
                        forwarded.file.clone(),
                        media.file_name.clone(),
                        cx,
                    )
                });
                // A forward of media not downloaded here has no
                // local file to copy; carry its reference so it can
                // be fetched into Sent once WhatsApp accepts.
                let fetch_after = match &sent_copy {
                    Some(copy) if copy.needs_fetch() => forwarded
                        .forward
                        .media
                        .clone()
                        .map(|media| (forwarded.forward.kind, forwarded.view_once, media)),
                    _ => None,
                };
                queued.push((
                    local_id,
                    forwarded.forward.kind,
                    forwarded.forward.clone(),
                    forwarded.file.clone(),
                    sent_copy,
                    fetch_after,
                    *is_note,
                ));
            }
            let inputs = self.inputs.clone();
            cx.spawn(async move |log, cx| {
                for (local_id, forward_kind, forward, file, sent_copy, fetch_after, is_note) in
                    queued
                {
                    let Ok(sending) = log.update(cx, |log, cx| {
                        if is_note {
                            log.protocol.read(cx).send_text(
                                &chat,
                                forward.text.clone().unwrap_or_default(),
                                None,
                                &[],
                                false,
                                cx,
                            )
                        } else if let Some(extra @ Extra::ScheduledCall(_)) = &forward.extra {
                            // Forwarded as a rebuilt invitation
                            // (fix394): WhatsApp does not forward
                            // an event into another chat, so this
                            // sends the event again -- with a
                            // fresh join link, cleared when the
                            // copy was made -- and the other chat
                            // gets the card and its Upcoming row,
                            // never the title as plain text.
                            log.protocol.read(cx).send_extra(&chat, extra.clone(), cx)
                        } else {
                            log.protocol.read(cx).forward(&chat, forward, file, cx)
                        }
                    }) else {
                        return;
                    };
                    let accepted = sending.await;
                    if let (Ok(sent), Some((kind, view_once, media))) = (&accepted, fetch_after) {
                        // The forwarded file was not on this
                        // computer, so no Sent copy could be decided
                        // before sending. Fetch it now that WhatsApp
                        // accepted the forward and keep it in this
                        // chat's Sent folder, or log why not.
                        let sent_id = sent.id.clone();
                        // The fetched forward is written straight
                        // into this chat's Sent folder (a sticker's
                        // Sent/Stickers), not AppData with a copy
                        // after it; the media folder only while no
                        // Sent folder can be named yet.
                        let started = log.update(cx, |log, cx| {
                            let name = media
                                .file_name
                                .clone()
                                .unwrap_or_else(|| format!("WhatsApp {} {sent_id}", kind.label()));
                            (
                                log.protocol.read(cx).download(kind, media.clone(), cx),
                                log.sent_target(&chat, sent_at, kind, view_once, &name, cx),
                                log.media_dir.clone(),
                            )
                        });
                        match started {
                            Ok((downloading, sent_target, media_dir)) => match downloading.await {
                                Ok(bytes) => {
                                    let kept = sent_target.unwrap_or_else(|| {
                                        media_dir.join(format!("{sent_id}-forwarded"))
                                    });
                                    let written = cx
                                        .background_spawn(async move {
                                            if let Some(folder) = kept.parent() {
                                                std::fs::create_dir_all(folder)?;
                                            }
                                            std::fs::write(&kept, &bytes).map(|()| kept)
                                        })
                                        .await;
                                    match written {
                                        Ok(kept) => {
                                            let name = media.file_name.clone().or_else(|| {
                                                let extension = media
                                                    .mime
                                                    .as_deref()
                                                    .and_then(|mime| mime.rsplit('/').next())
                                                    .map(|part| {
                                                        part.chars()
                                                            .take_while(char::is_ascii_alphanumeric)
                                                            .collect::<String>()
                                                    })
                                                    .filter(|part| !part.is_empty())
                                                    .unwrap_or_else(|| "bin".to_owned());
                                                Some(format!(
                                                    "WhatsApp {} {sent_id}.{extension}",
                                                    kind.label()
                                                ))
                                            });
                                            if let Ok(sent_copy) = log.update(cx, |log, cx| {
                                                log.sent_copy(
                                                    &chat,
                                                    sent_at,
                                                    kind,
                                                    view_once,
                                                    Some(kept),
                                                    name,
                                                    cx,
                                                )
                                            }) {
                                                cx.background_spawn(
                                                    async move { sent_copy.keep() },
                                                )
                                                .await;
                                            }
                                        }
                                        Err(error) => natizap_ui::log_note(&format!(
                                            "sent file not copied to the Sent folder: \
                                             forwarded file could not be written: {error}"
                                        )),
                                    }
                                }
                                Err(error) => natizap_ui::log_note(&format!(
                                    "sent file not copied to the Sent folder: \
                                     forwarded file could not be fetched: {error}"
                                )),
                            },
                            Err(_) => {}
                        }
                    } else if accepted.is_ok()
                        && let Some(sent_copy) = sent_copy
                    {
                        cx.background_spawn(async move { sent_copy.keep() }).await;
                    }
                    match &accepted {
                        Ok(sent) => {
                            send_note(
                                "accepted",
                                &chat,
                                forward_kind,
                                &format!("local_id={local_id} id={} forward=true", sent.id),
                            );
                            if let Some(note) = &sent.note {
                                natizap_ui::log_note(&format!(
                                    "send: stage=accepted id={} forward=true {note}",
                                    sent.id
                                ));
                            }
                        }
                        Err(error) => send_note(
                            "rejected",
                            &chat,
                            forward_kind,
                            &format!("local_id={local_id} forward=true error={error}"),
                        ),
                    }
                    if let Ok(sent) = &accepted {
                        let event = MessageAccepted {
                            chat: chat.clone(),
                            local_id: local_id.clone(),
                            id: sent.id.clone(),
                        };
                        let _ = log.update(cx, |_, cx| cx.emit(event));
                    }
                    let change = match accepted {
                        Ok(sent) => MessageChange::Accepted {
                            chat: chat.clone(),
                            local_id,
                            id: sent.id,
                            media: None,
                            secret: sent.secret,
                        },
                        Err(error) => {
                            tracing::warn!(%error, "message not forwarded");
                            MessageChange::Rejected {
                                chat: chat.clone(),
                                local_id,
                            }
                        }
                    };
                    // Only fails while shutting down, when nothing is left to update.
                    let _ = inputs.send(Input::from(change)).await;
                }
            })
            .detach();
        }
    }

    /// Sends `sticker` to the open chat, showing it at once from `file`,
    /// where it already is on disk.
    pub fn send_sticker(
        &mut self,
        pane: Pane,
        sticker: Sticker,
        file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some((chat, local_id, sent_at)) = self.next_outgoing(pane) else {
            return;
        };
        let mut message = outgoing_message(&chat, &local_id, sent_at, None);
        message.kind = ContentKind::Sticker;
        message.media = Some(sticker.media.clone());
        message.media_file.clone_from(&file);
        self.file_sending(message, cx);
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: ContentKind::Sticker,
            text: String::new(),
            sent_at,
            local_id: local_id.clone(),
        });
        // A sent sticker is kept like any sent file: a copy in
        // the chat's Sent/Stickers once WhatsApp accepts it, not
        // only the favorite's file in AppData.
        let sent_copy = self.sent_copy(
            &chat,
            sent_at,
            ContentKind::Sticker,
            false,
            file.clone(),
            Some("WhatsApp Sticker.webp".to_owned()),
            cx,
        );
        send_note(
            "start",
            &chat,
            ContentKind::Sticker,
            &format!(
                "local_id={local_id} connected={}",
                self.protocol.read(cx).connected()
            ),
        );
        let shelf_file = file.clone();
        let sending = self
            .protocol
            .read(cx)
            .send_sticker(&chat, sticker, file, cx);
        let inputs = self.inputs.clone();
        cx.spawn(async move |this, cx| {
            let change = match sending.await {
                // Gone up again when its link had expired: it now lives
                // somewhere else.
                Ok(sent) => {
                    send_note(
                        "accepted",
                        &chat,
                        ContentKind::Sticker,
                        &format!("local_id={local_id} id={}", sent.id),
                    );
                    let sent_target = sent_copy.keep_target();
                    // Materialize the sound where the bubble
                    // looks for it: `<id>-sound.*` beside the
                    // sticker file. Nobody wrote that file for
                    // a sent sticker, so its badge could never
                    // play (received stickers download theirs).
                    if let Some(shelf) = &shelf_file
                        && let (Some(dir), Some(stem)) =
                            (shelf.parent(), shelf.file_stem())
                    {
                        let stem = stem.to_string_lossy().into_owned();
                        let id: String = sent
                            .id
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .collect();
                        let mut placed = false;
                        for extension in ["m4a", "ogg", "mp3", "opus", "aac"] {
                            let from = dir.join(format!("{stem}-sound.{extension}"));
                            if from.is_file()
                                && from.metadata().is_ok_and(|meta| meta.len() > 0)
                            {
                                // Beside the shelf file and beside
                                // the Sent copy: media_file may
                                // point at either when the badge
                                // is pressed (fix335).
                                let mut dirs = vec![dir.to_owned()];
                                if let Some(parent) =
                                    sent_target.as_ref().and_then(|t| t.parent())
                                {
                                    dirs.push(parent.to_owned());
                                }
                                // Only the extension the found
                                // file actually carries: copying
                                // ogg bytes under a mime-derived
                                // .m4a name mislabels them, and
                                // every lookup scans the real
                                // extensions (fix337). Only call
                                // it placed where a verified copy
                                // stands.
                                for place in dirs {
                                    let to = place
                                        .join(format!("{id}-sound.{extension}"));
                                    let stands = to
                                        .metadata()
                                        .is_ok_and(|meta| meta.len() > 0);
                                    if !stands
                                        && std::fs::copy(&from, &to).is_ok()
                                        && to.metadata()
                                            .is_ok_and(|meta| meta.len() > 0)
                                    {
                                        placed = true;
                                    } else if stands {
                                        placed = true;
                                    }
                                }
                                break;
                            }
                        }
                        natizap_ui::log_note(&format!(
                            "sent sticker sound materialize: id={id} placed={placed} sound_metadata={}",
                            sent.media.sound.is_some()
                        ));
                    }
                    let accepted = MessageAccepted {
                        chat: chat.clone(),
                        local_id: local_id.clone(),
                        id: sent.id.clone(),
                    };
                    let _ = this.update(cx, |_, cx| cx.emit(accepted));
                    MessageChange::Accepted {
                        chat,
                        local_id,
                        id: sent.id,
                        media: Some(sent.media),
                        secret: None,
                    }
                }
                Err(error) => {
                    send_note(
                        "rejected",
                        &chat,
                        ContentKind::Sticker,
                        &format!("local_id={local_id} error={error}"),
                    );
                    MessageChange::Rejected { chat, local_id }
                }
            };
            // Only fails while shutting down, when nothing is left to update.
            let _ = inputs.send(Input::from(change)).await;
        })
        .detach();
    }
}

/// A message this computer is sending, as it shows until WhatsApp accepts
/// it; the caller fills in what it carries.
pub(super) fn outgoing_message(
    chat: &ChatId,
    local_id: &str,
    sent_at: i64,
    reply: Option<&Reply>,
) -> Message {
    Message {
        chat: chat.clone(),
        id: local_id.to_owned(),
        from_me: true,
        sender: None,
        author: None,
        sent_at,
        kind: ContentKind::Text,
        text: None,
        edited: false,
        deleted: false,
        delivery: Delivery::Sending,
        media: None,
        media_file: None,
        media_poster: None,
        starred: false,
        pinned_until: None,
        sender_phone: None,
        extra: None,
        forwarding: None,
        link: None,
        secret: None,
        view_once: None,
        local_note: None,
        separate: false,
        quote: reply.map(|reply| Quote {
            id: reply.id.clone(),
            sender: reply.sender.clone(),
            summary: Some(reply.text.clone()),
        }),
    }
}

fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos())
}
