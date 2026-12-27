//! The GIFs the tray offers: reading them, keeping favorites and sending
//! one again.

use std::path::PathBuf;

use gpui::{App, AppContext as _, Context, Task};
use natizap_protocol::{ContentKind, Media};

use super::sending::outgoing_message;
use super::{Input, MessageLog, MessageAccepted, MessageSent, Pane};
use crate::gifs::GifShelf;
use crate::message::MessageChange;
use crate::store::MessageStore;

impl MessageLog {
    /// Every GIF sent and received, and the favorites, read off the UI
    /// thread.
    pub(crate) fn gifs(&self, cx: &App) -> Task<GifShelf> {
        let (path, names) = (self.store_path.clone(), self.names.clone());
        cx.background_spawn(async move { GifShelf::read(&path, &names) })
    }

    /// Keeps the GIF of message `message_id` among favorites, or takes it
    /// out, on this computer.
    pub(crate) fn set_gif_favorite(&self, message_id: String, favorite: bool, cx: &App) {
        let path = self.store_path.clone();
        let at = chrono::Utc::now().timestamp();
        cx.background_spawn(async move {
            let kept = MessageStore::open(&path)
                .and_then(|store| store.set_gif_favorite(&message_id, favorite, at));
            if let Err(error) = kept {
                tracing::warn!(%error, "could not keep a GIF among favorites");
            }
        })
        .detach();
    }

    /// Sends the GIF `media` to the chat open in `pane`. One whose link
    /// expired goes up again from `file`, this computer's copy.
    pub(crate) fn send_gif(
        &mut self,
        pane: Pane,
        media: Media,
        file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some((chat, local_id, sent_at)) = self.next_outgoing(pane) else {
            return;
        };
        let mut message = outgoing_message(&chat, &local_id, sent_at, None);
        message.kind = ContentKind::Video;
        message.media = Some(Media {
            gif: true,
            ..media.clone()
        });
        message.media_file.clone_from(&file);
        self.file_sending(message, cx);
        cx.emit(MessageSent {
            chat: chat.clone(),
            kind: ContentKind::Video,
            text: String::new(),
            sent_at,
            local_id: local_id.clone(),
        });
        let sent_copy = self.sent_copy(
            &chat,
            sent_at,
            ContentKind::Video,
            false,
            file.clone(),
            Some("WhatsApp GIF.mp4".to_owned()),
            cx,
        );
        let sending = self.protocol.read(cx).send_gif(&chat, media, file, cx);
        let inputs = self.inputs.clone();
        cx.spawn(async move |this, cx| {
            let change = match sending.await {
                Ok(sent) => {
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
                    tracing::warn!(%error, "GIF not sent");
                    MessageChange::Rejected { chat, local_id }
                }
            };
            // Only fails while shutting down, when nothing is left to update.
            let _ = inputs.send(Input::from(change)).await;
        })
        .detach();
    }
}
