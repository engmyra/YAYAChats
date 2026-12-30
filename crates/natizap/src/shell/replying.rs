//! Answering a notification in natizap's small reply window, which opens
//! in the screen's corner whether the main window is open or not.

use gpui::{
    App, AppContext as _, Bounds, Context, Subscription, WindowBounds, WindowHandle, point, px,
    size,
};
use natizap_accounts::AccountId;
use natizap_notifications::{QuickReply, QuickReplyDismissed, QuickReplySent, ReplyRequested};
use natizap_protocol::ChatId;

use super::Shell;

/// The reply window while it is open, and what the shell hears from it.
pub(super) struct Replying {
    window: WindowHandle<QuickReply>,
    _heard: [Subscription; 2],
}

impl Shell {
    /// Opens the reply window `asked` for, on `account`, in place of one
    /// already open.
    pub(super) fn open_reply(
        &mut self,
        account: AccountId,
        asked: &ReplyRequested,
        cx: &mut Context<Self>,
    ) {
        self.close_reply(cx);
        let open = size(px(380.0), px(300.0));
        let mut options =
            crate::window_options("YAYAChats reply", open, size(px(300.0), px(200.0)), cx);
        // Near the notifications, where the desktop lets a window choose.
        if let Some(display) = cx.primary_display() {
            let area = display.bounds();
            let corner = point(
                area.right() - open.width - px(24.0),
                area.bottom() - open.height - px(64.0),
            );
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(corner, open)));
        }
        let mut made = None;
        let opened = cx.open_window(options, |window, cx| {
            let reply = cx.new(|cx| QuickReply::new(asked, window, cx));
            made = Some(reply.clone());
            reply
        });
        let (window, reply) = match (opened, made) {
            (Ok(window), Some(reply)) => (window, reply),
            (Err(error), _) => {
                tracing::error!(?error, "could not open the reply window");
                return;
            }
            (Ok(_), None) => return,
        };
        let chat = asked.chat.clone();
        let sent = cx.subscribe(&reply, move |shell, _, QuickReplySent(text), cx| {
            shell.send_reply(account, &chat, text, cx);
            shell.close_reply(cx);
        });
        let dismissed = cx.subscribe(&reply, |shell, _, _: &QuickReplyDismissed, cx| {
            shell.close_reply(cx);
        });
        self.reply = Some(Replying {
            window,
            _heard: [sent, dismissed],
        });
    }

    /// Sends `text` to `chat` on `account`, and reads the chat, as
    /// answering from the phone's notification does.
    pub(super) fn send_reply(
        &self,
        account: AccountId,
        chat: &ChatId,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(features) = self.features(account) else {
            return;
        };
        let sending = features
            .messages
            .update(cx, |log, cx| log.send_to(chat.clone(), text.to_owned(), cx));
        Self::mark_read(&features.chats, chat, cx);
        cx.spawn(async move |_, _| {
            if let Err(error) = sending.await {
                tracing::warn!(%error, "could not send the reply");
            }
        })
        .detach();
    }

    fn close_reply(&mut self, cx: &mut App) {
        let Some(Replying { window, _heard }) = self.reply.take() else {
            return;
        };
        // GPUI tells the window's closing to its observers at once, the
        // shell among them: closed now, from inside the shell's own
        // update, that would update it again and panic.
        cx.defer(move |cx| {
            // Already closed by the user, when this fails.
            natizap_ui::window_update!(window, cx, |_, window, _| window.remove_window());
        });
    }
}
