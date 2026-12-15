//! Photos, videos and voice messages that open only once: once seen,
//! their file goes and they cannot be opened again, as on the phone.

use gpui::{AppContext as _, Context};
use natizap_protocol::Unread;

use super::{Input, MessageLog};
use crate::media::Fetch;
use crate::message::MessageChange;

impl MessageLog {
    /// Marks the view-once message `fetch` downloaded as opened, and
    /// deletes its file and any still taken of it. WhatsApp is told
    /// it was read, as opening the chat tells it: there is no
    /// separate viewed receipt to send, and this is the moment it
    /// was actually seen, whether or not the chat was read first.
    pub(crate) fn opened_once(&mut self, fetch: Fetch, cx: &mut Context<Self>) {
        // The recorded file wherever it landed, and the media
        // folder's name for it: neither may outlive the opening.
        let mut files = vec![
            fetch.path_in(&self.media_dir),
            fetch.poster_path_in(&self.media_dir),
        ];
        if let Some(saved) = &fetch.saved
            && !files.contains(saved)
        {
            files.push(saved.clone());
        }
        if !fetch.origin.from_me {
            let marking = self.protocol.read(cx).mark_read(
                &fetch.origin.chat,
                vec![Unread {
                    id: fetch.origin.message_id.clone(),
                    sender: fetch.origin.sender.clone(),
                }],
                cx,
            );
            cx.background_spawn(async move {
                if let Err(error) = marking.await {
                    tracing::warn!(%error, "could not mark what opened once as read");
                }
            })
            .detach();
        }
        self.send_input(Input::from(MessageChange::OpenedOnce {
            message_id: fetch.message_id,
        }));
        cx.background_spawn(async move {
            for gone in files {
                match std::fs::remove_file(&gone) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        tracing::warn!(%error, file = %gone.display(), "could not delete what opened once");
                    }
                }
            }
        })
        .detach();
    }
}
