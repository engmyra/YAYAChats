//! The Channels place: the channels followed beside, the open one's posts
//! in the chat's area, and forwarding a post through the chats' picker.

use gpui::prelude::*;
use gpui::{Context, Window};
use natizap_channels::{
    ChannelFeed, ChannelPlayRequested, ChannelsPane, EditedPhotoSendRequested, PostForwardRequested,
};
use natizap_player::PlayerView;

use super::{Place, Root};

impl Root {
    /// Shows the Channels place in place of the chat list.
    pub(super) fn show_channels_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.channels.is_none() {
            let book = self.channels.clone();
            let list = cx.new(|cx| ChannelsPane::new(book.clone(), window, cx));
            let feed = cx.new(|cx| ChannelFeed::new(book.clone(), cx));
            // A post forwards through the same picker a chat message
            // does: the message log asks, the picker answers it.
            cx.subscribe(&feed, |root, _, request: &PostForwardRequested, cx| {
                root.messages.update(cx, |log, cx| {
                    log.forward_request(request.forward.clone(), request.file.clone(), cx);
                });
            })
            .detach();
            // An edited channel photo sends or forwards through the
            // same picker: the copy is only on this computer, so the
            // log uploads it as a new photo to the chats picked.
            cx.subscribe(&feed, |root, _, request: &EditedPhotoSendRequested, cx| {
                root.messages.update(cx, |log, cx| {
                    log.request_file_send(
                        request.file.clone(),
                        request.caption.clone(),
                        request.forward,
                        cx,
                    );
                });
            })
            .detach();
            // A video in the viewer plays on the app's player, as a
            // chat's or a status's does.
            cx.subscribe_in(
                &feed,
                window,
                |_, feed, play: &ChannelPlayRequested, window, cx| {
                    let player = cx.new(|cx| PlayerView::new(&play.file, window, cx));
                    feed.update(cx, |feed, cx| {
                        feed.show_player(play.server_id, player.into(), cx);
                    });
                },
            )
            .detach();
            // The chat's area follows the channel opened in the list.
            cx.observe(&book, |_, _, cx| cx.notify()).detach();
            self.places.channels = Some((list, feed));
        }
        // Opening Channels asks again: the refresh otherwise runs
        // only on a Connected event, which a book built after the
        // connection (or a hung first query) never sees again.
        self.channels.update(cx, |book, cx| book.refresh(cx));
        self.own_shown = false;
        self.place = Place::Channels;
        cx.notify();
    }
}
