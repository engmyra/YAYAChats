//! The all-chats media browser on the rail: every account's media,
//! docs, links and starred messages in one window, and answering
//! what the user picks there, in whichever account it lives.

use gpui::{AppContext as _, Context, Window};
use natizap_accounts::AccountId;
use natizap_messages::{BrowserClosed, GlobalMediaKind, GlobalMediaWanted, MediaBrowser};

use super::{Place, Root};

impl Root {
    /// Opens the all-chats media browser over the window, or closes
    /// it if it shows.
    pub(super) fn toggle_all_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.all_media.take().is_some() {
            cx.notify();
            return;
        }
        let accounts = self.shared.media_accounts.borrow().clone();
        let blur_names = self.shared.lock.read(cx).blur_mode().obscures_names();
        let browser = cx.new(|cx| MediaBrowser::new_global(accounts, blur_names, cx));
        cx.subscribe_in(
            &browser,
            window,
            |root, _, wanted: &GlobalMediaWanted, window, cx| {
                root.media_wanted(wanted.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe(&browser, |root, _, _: &BrowserClosed, cx| {
            root.all_media = None;
            cx.notify();
        })
        .detach();
        self.all_media = Some(browser);
        cx.notify();
    }

    /// Answers a pick in the all-chats browser: in this account at
    /// once, or after switching to the account it belongs to, the
    /// pick kept in what the accounts share until its window opens.
    fn media_wanted(
        &mut self,
        wanted: GlobalMediaWanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.all_media = None;
        if wanted.account != self.account_id {
            *self.shared.pending_media.borrow_mut() = Some(wanted.clone());
            let accounts = self.shared.accounts.clone();
            accounts.update(cx, |book, cx| {
                book.choose(AccountId::numbered(wanted.account), cx);
            });
            cx.notify();
            return;
        }
        self.answer_media(wanted, window, cx);
    }

    /// Answers the pick kept while its account was switched to, once
    /// this window shows that account.
    pub(crate) fn apply_pending_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.shared.pending_media.borrow_mut().take();
        if let Some(wanted) = pending.filter(|wanted| wanted.account == self.account_id) {
            self.answer_media(wanted, window, cx);
        }
    }

    fn answer_media(
        &mut self,
        wanted: GlobalMediaWanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match wanted.kind {
            GlobalMediaKind::Forward => {
                if let Some((forward, file)) = wanted.forward {
                    self.messages
                        .update(cx, |log, cx| log.forward_request(forward, file, cx));
                }
            }
            GlobalMediaKind::Open | GlobalMediaKind::GoTo => {
                if let Some(post) = wanted.channel_post {
                    // A channel post opens in its channel's viewer,
                    // as a click there does.
                    self.show_channels_place(window, cx);
                    self.channels
                        .update(cx, |book, cx| book.open(wanted.chat.clone(), cx));
                    if let Some((_, feed)) = &self.places.channels {
                        feed.update(cx, |feed, cx| feed.open_post(post, cx));
                    }
                    return;
                }
                self.place = Place::Chats;
                self.own_shown = false;
                match wanted.kind {
                    GlobalMediaKind::Open => {
                        let title = self
                            .chats
                            .read(cx)
                            .titles()
                            .get(&wanted.chat)
                            .cloned()
                            .unwrap_or_else(|| wanted.chat.as_str().into());
                        self.chat_with(&wanted.chat, title, cx);
                        if let Some(media) = wanted.media {
                            self.focused_view()
                                .update(cx, |view, cx| view.show_global_media(media, cx));
                        }
                    }
                    _ => {
                        self.focused_view().update(cx, |view, cx| {
                            view.go_to(
                                wanted.message_id.clone(),
                                wanted.sent_at,
                                vec![wanted.chat.clone()],
                                cx,
                            );
                        });
                    }
                }
            }
        }
        cx.notify();
    }
}
