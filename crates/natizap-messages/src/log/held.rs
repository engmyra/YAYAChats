//! Messages held back a moment before they go, with undo send on, so they
//! can be taken back. Held by the log, which outlives the window: closing
//! it does not lose a message on its way.

use std::time::Duration;

use gpui::{Context, Task};
use natizap_protocol::{ChatId, Reply};

use super::MessageLog;

/// How long a message waits before it goes.
const HELD_FOR: Duration = Duration::from_secs(5);

/// A message waiting to go.
#[derive(Debug)]
pub(super) struct Held {
    chat: ChatId,
    text: String,
    reply: Option<Reply>,
    mentions: Vec<ChatId>,
    mention_all: bool,
    _timer: Task<()>,
}

impl MessageLog {
    /// Holds `text` back before sending it to `chat`; a message already
    /// held goes first.
    pub(crate) fn hold(
        &mut self,
        chat: ChatId,
        text: String,
        reply: Option<Reply>,
        mentions: Vec<ChatId>,
        mention_all: bool,
        cx: &mut Context<Self>,
    ) {
        self.send_held(cx);
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HELD_FOR).await;
            let _ = this.update(cx, Self::send_held);
        });
        self.held = Some(Held {
            chat,
            text,
            reply,
            mentions,
            mention_all,
            _timer: timer,
        });
        cx.notify();
    }

    /// Sends the message held back, if one is, at once.
    pub(crate) fn send_held(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.held.take() else {
            return;
        };
        self.send_text(
            held.chat,
            held.text,
            held.reply,
            &held.mentions,
            held.mention_all,
            cx,
        )
        .detach();
        cx.notify();
    }

    /// Takes the held message back, unsent, returning its text.
    pub(crate) fn take_held(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let held = self.held.take()?;
        cx.notify();
        Some(held.text)
    }

    /// The text of the message held back, if one is.
    pub(crate) fn held_text(&self) -> Option<&str> {
        self.held.as_ref().map(|held| held.text.as_str())
    }
}
