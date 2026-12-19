//! The Status place and what it opens: the list in place of the chats,
//! the viewer over the window, the composer, replies sent to the poster's
//! chat, and the rings the chat list draws around people with a status.

use gpui::{AppContext as _, Context, Entity, SharedString, Window};
use natizap_chats::{ChatList, ChatListView, StatusRequested};
use natizap_messages::MessageLog;
use natizap_player::PlayerView;
use natizap_protocol::ChatId;
use natizap_status::{
    ComposerClosed, PostRequested, ReplyBody, SavedPlayRequested, StatusBook, StatusClosed,
    StatusComposer, StatusOpened, StatusPane, StatusPlayRequested, StatusReply, StatusViewer,
};

use super::{Place, Root};

impl Root {
    /// Keeps the status book told who people are and who sees this
    /// account's posts, the chat list told who has a status, and opens a
    /// status from a ringed avatar.
    pub(super) fn follow_status(
        status: &Entity<StatusBook>,
        chats: &Entity<ChatList>,
        chat_list: &Entity<ChatListView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let book = status.clone();
        cx.observe(chats, move |_, chats, cx| {
            let chats = chats.read(cx);
            // People without a chat go by their names, so a status from a
            // contact only known by their LID still shows who posted it.
            // Each title carries where it came from, for the log.
            let mut titles: std::collections::HashMap<ChatId, (SharedString, &'static str)> = chats
                .titles()
                .into_iter()
                .map(|(id, title)| (id, (title, "chat title")))
                .collect();
            for (id, name) in chats.names().iter() {
                let named = name
                    .saved
                    .as_deref()
                    .map(|name| (name, "saved name"))
                    .or_else(|| name.chosen.as_deref().map(|name| (name, "chosen name")))
                    .filter(|(name, _)| !name.trim().is_empty());
                if let Some((name, source)) = named {
                    // A chat known only by LID titles itself
                    // "Unknown contact"; the saved or chosen name
                    // for that address is who posted the status.
                    let entry = titles
                        .entry(id.clone())
                        .or_insert_with(|| (SharedString::default(), source));
                    if entry.0.as_ref().trim().is_empty()
                        || entry.0.as_ref().trim() == "Unknown contact"
                    {
                        *entry = (name.trim().to_owned().into(), source);
                    }
                }
            }
            // "My contacts": the people saved in the address book, by their
            // phone numbers, which status updates are sent to.
            let audience: Vec<ChatId> = chats
                .names()
                .iter()
                .filter(|(id, name)| name.saved.is_some() && id.phone_number().is_some())
                .map(|(id, _)| id.clone())
                .collect();
            // Every address each chat goes by, grouped, so a
            // favourite chosen by phone number still matches a
            // status that arrived under their LID.
            let aliases: Vec<Vec<ChatId>> = chats
                .rows()
                .iter()
                .chain(chats.archived().iter())
                .chain(chats.snoozed().iter())
                .chain(chats.locked().iter())
                .map(|row| {
                    row.addresses
                        .iter()
                        .chain([&row.id])
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect();
            book.update(cx, |book, cx| {
                book.set_titles(titles, cx);
                book.set_audience(audience);
                book.set_aliases(aliases, cx);
            });
        })
        .detach();

        let list = chat_list.clone();
        cx.observe(status, move |_, status, cx| {
            let rings = status.read(cx).rings();
            list.update(cx, |list, cx| list.set_status_rings(rings, cx));
        })
        .detach();

        cx.subscribe_in(
            chat_list,
            window,
            |root, _, StatusRequested(chat), window, cx| {
                root.open_status(chat, window, cx);
            },
        )
        .detach();
    }

    /// Shows the Status place in place of the chat list.
    pub(super) fn show_status_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.status.is_none() {
            let me = self.protocol.read(cx).me().map(|me| {
                let name = me.name.clone().unwrap_or_default();
                (me.phone, SharedString::from(name))
            });
            let (book, pictures) = (self.status.clone(), self.pictures.clone());
            let pane = cx.new(|cx| StatusPane::new(book, pictures, me, cx));
            cx.subscribe_in(&pane, window, |root, _, StatusOpened(chat), window, cx| {
                root.open_status(chat, window, cx);
            })
            .detach();
            cx.subscribe_in(&pane, window, |root, _, _: &PostRequested, window, cx| {
                root.compose_status(window, cx);
            })
            .detach();
            cx.subscribe_in(
                &pane,
                window,
                |_, pane, play: &SavedPlayRequested, window, cx| {
                    let player = cx.new(|cx| PlayerView::new(&play.file, window, cx));
                    pane.update(cx, |pane, cx| {
                        pane.show_saved_player(&play.id, player.into(), cx);
                    });
                },
            )
            .detach();
            self.places.status = Some(pane);
        }
        self.own_shown = false;
        self.place = Place::Status;
        cx.notify();
    }

    /// Plays `chat`'s status over the window.
    pub(super) fn open_status(
        &mut self,
        chat: &ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (book, pictures) = (self.status.clone(), self.pictures.clone());
        let viewer = cx.new(|cx| StatusViewer::new(book, pictures, chat, window, cx));
        cx.subscribe(&viewer, |root, _, _: &StatusClosed, cx| {
            root.status_viewer = None;
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &viewer,
            window,
            |_, viewer, play: &StatusPlayRequested, window, cx| {
                let player = cx.new(|cx| PlayerView::new(&play.file, window, cx));
                let timing = player.read(cx).timing();
                viewer.update(cx, |viewer, cx| {
                    viewer.show_player(&play.id, player.into(), timing, cx);
                });
            },
        )
        .detach();
        let messages = self.messages.clone();
        cx.subscribe(&viewer, move |root, _, reply: &StatusReply, cx| {
            root.send_status_reply(&messages, reply, cx);
        })
        .detach();
        self.status_viewer = Some(viewer);
        cx.notify();
    }

    /// Opens the composer that posts a status.
    pub(super) fn compose_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let book = self.status.clone();
        let composer = cx.new(|cx| StatusComposer::new(book, window, cx));
        cx.subscribe(&composer, |root, _, _: &ComposerClosed, cx| {
            root.status_composer = None;
            cx.notify();
        })
        .detach();
        self.status_composer = Some(composer);
        cx.notify();
    }

    /// Sends a reply to a status to its poster's chat, opening that chat
    /// so it goes there.
    fn send_status_reply(
        &mut self,
        messages: &Entity<MessageLog>,
        reply: &StatusReply,
        cx: &mut Context<Self>,
    ) {
        let title = self.status.read(cx).title(&reply.poster);
        self.chat_with(&reply.poster, title, cx);
        let (quoted, pane) = (Some(reply.reply.clone()), self.focused_pane());
        messages.update(cx, |messages, cx| match &reply.body {
            ReplyBody::Text(text) => messages.send(pane, text.clone(), quoted, &[], false, cx),
            ReplyBody::Voice(heard) => messages.send_voice(pane, heard.clone(), quoted, cx),
        });
    }
}
