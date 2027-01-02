//! Sending files the user picked.

use std::path::PathBuf;

use gpui::{AppContext as _, Context};
use natizap_playback::{Heard, NoteTake, save_recording};
use natizap_protocol::{ChatId, ContentKind, Media, MediaOrigin, Outgoing, Reply};

use super::Pane;
use super::sending::{outgoing_message, send_note};
use super::{Input, MessageLog, MessageAccepted, MessageSent, SendFailed};
use crate::media::Fetch;
use crate::message::{MessageChange, ViewOnce};
use crate::send_preview::SendAs;
use natizap_outbox::{prepare, video_note};

impl MessageLog {
    /// Sends each file to the open chat as a message of its own, with its
    /// caption, the first replying to `reply`, as the phone does. Each
    /// shows in the chat as soon as it is read, before WhatsApp has it.
    pub(crate) fn send_files(
        &mut self,
        pane: Pane,
        files: Vec<(PathBuf, Option<String>)>,
        mut reply: Option<Reply>,
        send_as: SendAs,
        separately: bool,
        cx: &mut Context<Self>,
    ) {
        for (path, caption) in files {
            let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
                return;
            };
            let reply = reply.take();
            self.send_file_to(chat, path, caption, reply, send_as, separately, cx);
        }
    }

    /// Sends the file at `path` to `chat`, open or not, as a message
    /// of its own with its caption, replying to `reply` when given.
    /// It shows in the chat as soon as it is read, before WhatsApp
    /// has it.
    pub(crate) fn send_file_to(
        &mut self,
        chat: ChatId,
        path: PathBuf,
        caption: Option<String>,
        reply: Option<Reply>,
        send_as: SendAs,
        separately: bool,
        cx: &mut Context<Self>,
    ) {
        {
            let (local_id, sent_at) = (self.next_local_id(), chrono::Local::now().timestamp());
            let media_dir = self.media_dir.clone();
            let (id, origin_chat) = (local_id.clone(), chat.clone());
            // The picked file's own name: a photo's outgoing name
            // is empty, so without this its Sent file was named
            // after the local message id and could not be found
            // by the name the user sent.
            let picked_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            // Where the sent file itself is written: the chat's
            // Sent folder, decided now (the account refreshed
            // first), not natizap's media folder with a copy made
            // later. The kind is not known until the file is
            // prepared, and no picked file is a sticker, so the
            // folder is named for a photo and only its shape —
            // account/chat/date/Sent — is used. View-once is
            // decided by the preview's send-as, known already.
            let sent_target = picked_name.as_deref().and_then(|name| {
                self.sent_target(
                    &chat,
                    sent_at,
                    ContentKind::Photo,
                    send_as == SendAs::ViewOnce,
                    name,
                    cx,
                )
            });
            if sent_target.is_none() && send_as != SendAs::ViewOnce {
                natizap_ui::log_note(
                    "sent file kept in the media folder: no Sent folder could be named \
                     (download root or account number unknown yet)",
                );
            }
            cx.spawn(async move |this, cx| {
                let prepared = cx
                    .background_spawn(async move {
                        let mut outgoing = prepare(&path, caption, send_as == SendAs::Document)
                            .map_err(|error| {
                                // The reserved Sent name goes with
                                // the file that never was.
                                if let Some(target) = &sent_target {
                                    let _ = std::fs::remove_file(target);
                                }
                                error.to_string()
                            })?;
                        outgoing.view_once = send_as == SendAs::ViewOnce;
                        // The bubble shows and plays this file, the very
                        // bytes sent, from the start: in the chat's
                        // Sent folder when one could be named, else
                        // natizap's media folder.
                        let kept = match sent_target {
                            Some(target) => target,
                            None => Fetch {
                                message_id: id.clone(),
                                kind: outgoing.kind,
                                sent_at: 0,
                                view_once: false,
                                caption: None,
                                media: describe(&outgoing),
                                saved: None,
                                sender_phone: None,
                                origin: MediaOrigin {
                                    chat: origin_chat,
                                    message_id: id,
                                    from_me: true,
                                    sender: None,
                                },
                            }
                            .path_in(&media_dir),
                        };
                        if let Some(folder) = kept.parent() {
                            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                        }
                        std::fs::write(&kept, &outgoing.bytes)
                            .map_err(|error| error.to_string())?;
                        Ok::<_, String>((outgoing, kept))
                    })
                    .await;
                match prepared {
                    Ok((outgoing, kept)) => {
                        let _ = this.update(cx, |log, cx| {
                            log.send_prepared(
                                chat,
                                local_id,
                                sent_at,
                                reply,
                                outgoing,
                                kept,
                                picked_name,
                                separately,
                                cx,
                            );
                        });
                    }
                    Err(error) => {
                        send_note(
                            "prepare-error",
                            &chat,
                            ContentKind::Document,
                            &format!("local_id={local_id} error={error}"),
                        );
                        let _ = this.update(cx, |_, cx| {
                            cx.emit(SendFailed { reason: error });
                        });
                    }
                }
            })
            .detach();
        }
    }

    /// Sends what the microphone heard as a voice note to the open chat,
    /// replying to `reply`. It is encoded off the UI thread.
    pub fn send_voice(
        &mut self,
        pane: Pane,
        heard: Heard,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.open_chat(pane).map(|open| open.id.clone()) else {
            return;
        };
        self.send_voice_to(chat, heard, reply, cx);
    }

    /// Sends what the microphone heard as a voice note to `chat` — the chat
    /// the recording was started in, which need not be the one open at Send
    /// — replying to `reply`. It is encoded off the UI thread.
    pub fn send_voice_to(
        &mut self,
        chat: ChatId,
        heard: Heard,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        let local_id = self.next_local_id();
        let sent_at = chrono::Local::now().timestamp();
        let media_dir = self.media_dir.clone();
        let id = local_id.clone();
        // The recording itself lands in the chat's Sent folder,
        // not AppData; the media folder only while no Sent folder
        // can be named yet.
        let sent_target = self.sent_target(
            &chat,
            sent_at,
            ContentKind::VoiceMessage,
            false,
            "WhatsApp voice note.ogg",
            cx,
        );
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn(async move {
                    let recorded = match sent_target {
                        Some(target) => target,
                        None => media_dir.join(format!("{id}.ogg")),
                    };
                    if let Some(folder) = recorded.parent() {
                        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                    }
                    let recording =
                        save_recording(&heard, &recorded).map_err(|error| error.to_string())?;
                    let bytes = std::fs::read(&recorded).map_err(|error| error.to_string())?;
                    let outgoing = Outgoing {
                        kind: ContentKind::VoiceMessage,
                        bytes,
                        mime: "audio/ogg; codecs=opus".to_owned(),
                        file_name: None,
                        caption: None,
                        thumbnail: None,
                        width: None,
                        height: None,
                        seconds: Some(recording.seconds),
                        waveform: Some(recording.waveform),
                        view_once: false,
                        gif: false,
                        round: false,
                        sound: None,
                    };
                    Ok::<_, String>((outgoing, recorded))
                })
                .await;
            match prepared {
                Ok((outgoing, kept)) => {
                    let _ = this.update(cx, |log, cx| {
                        log.send_prepared(
                            chat,
                            local_id,
                            sent_at,
                            reply,
                            outgoing,
                            kept,
                            Some("WhatsApp voice note.ogg".to_owned()),
                            false,
                            cx,
                        );
                    });
                }
                Err(error) => {
                    send_note(
                        "prepare-error",
                        &chat,
                        ContentKind::VoiceMessage,
                        &format!("local_id={local_id} error={error}"),
                    );
                    let _ = this.update(cx, |_, cx| {
                        cx.emit(SendFailed { reason: error });
                    });
                }
            }
        })
        .detach();
    }

    /// Sends the video note `take` to the open chat, replying to `reply`.
    /// It is encoded off the UI thread.
    pub(crate) fn send_note(
        &mut self,
        pane: Pane,
        take: NoteTake,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        let Some((chat, local_id, sent_at)) = self.next_outgoing(pane) else {
            return;
        };
        let media_dir = self.media_dir.clone();
        let id = local_id.clone();
        let sent_target = self.sent_target(
            &chat,
            sent_at,
            ContentKind::Video,
            false,
            "WhatsApp video note.mp4",
            cx,
        );
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn(async move {
                    let recorded = match sent_target {
                        Some(target) => target,
                        None => media_dir.join(format!("{id}.mp4")),
                    };
                    if let Some(folder) = recorded.parent() {
                        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                    }
                    let outgoing =
                        video_note(&take, &recorded).map_err(|error| error.to_string())?;
                    Ok::<_, String>((outgoing, recorded))
                })
                .await;
            match prepared {
                Ok((outgoing, kept)) => {
                    let _ = this.update(cx, |log, cx| {
                        log.send_prepared(
                            chat,
                            local_id,
                            sent_at,
                            reply,
                            outgoing,
                            kept,
                            Some("WhatsApp video note.mp4".to_owned()),
                            false,
                            cx,
                        );
                    });
                }
                Err(error) => {
                    send_note(
                        "prepare-error",
                        &chat,
                        ContentKind::Video,
                        &format!("local_id={local_id} error={error}"),
                    );
                    let _ = this.update(cx, |_, cx| {
                        cx.emit(SendFailed { reason: error });
                    });
                }
            }
        })
        .detach();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one message's parts, gathered once by send_files"
    )]
    fn send_prepared(
        &mut self,
        chat: ChatId,
        local_id: String,
        sent_at: i64,
        reply: Option<Reply>,
        outgoing: Outgoing,
        kept: PathBuf,
        picked_name: Option<String>,
        separately: bool,
        cx: &mut Context<Self>,
    ) {
        let mut message = outgoing_message(&chat, &local_id, sent_at, reply.as_ref());
        message.kind = outgoing.kind;
        message.text.clone_from(&outgoing.caption);
        message.media = Some(describe(&outgoing));
        message.media_file = Some(kept.clone());
        message.view_once = outgoing.view_once.then_some(ViewOnce::Sent);
        message.separate = separately;
        self.file_sending(message, cx);
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: outgoing.kind,
            text: outgoing.caption.clone().unwrap_or_default(),
            sent_at,
            local_id: local_id.clone(),
        });

        // The file already sits in the chat's Sent folder (or,
        // while none could be named, the media folder); this
        // decides the Sent copy once WhatsApp accepts it, which
        // for a file already there is that same file, and for a
        // media-folder file copies it into Sent. Never for
        // view-once media the keep setting says not to keep.
        let sent_copy = self.sent_copy(
            &chat,
            sent_at,
            outgoing.kind,
            outgoing.view_once,
            Some(kept),
            outgoing.file_name.clone().or(picked_name),
            cx,
        );
        send_note(
            "prepared",
            &chat,
            outgoing.kind,
            &format!(
                "local_id={local_id} connected={} size={} mime={} width={:?} height={:?} seconds={:?} caption_len={} reply={} view_once={}",
                self.protocol.read(cx).connected(),
                outgoing.bytes.len(),
                outgoing.mime,
                outgoing.width,
                outgoing.height,
                outgoing.seconds,
                outgoing
                    .caption
                    .as_deref()
                    .map_or(0, |caption| caption.chars().count()),
                reply.is_some(),
                outgoing.view_once
            ),
        );
        let kind = outgoing.kind;
        let sending = self
            .protocol
            .read(cx)
            .send_media(&chat, outgoing, reply, cx);
        let inputs = self.inputs.clone();
        cx.spawn(async move |this, cx| {
            let change = match sending.await {
                Ok(sent) => {
                    send_note(
                        "accepted",
                        &chat,
                        kind,
                        &format!("local_id={local_id} id={}", sent.id),
                    );
                    sent_copy.keep();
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
                        kind,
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

/// What the bubble shows of a file being sent, before WhatsApp says where it
/// lives.
fn describe(outgoing: &Outgoing) -> Media {
    Media {
        mime: Some(outgoing.mime.clone()),
        file_name: outgoing.file_name.clone(),
        size: u64::try_from(outgoing.bytes.len()).ok(),
        width: outgoing.width,
        height: outgoing.height,
        seconds: outgoing.seconds,
        thumbnail: outgoing.thumbnail.clone(),
        waveform: outgoing.waveform.clone(),
        gif: outgoing.gif,
        round: outgoing.round,
        ..Media::default()
    }
}
