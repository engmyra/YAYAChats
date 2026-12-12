//! The Channels place: the channels followed beside, the open one's posts
//! in the chat's area, and forwarding a post through the chats' picker.

use gpui::prelude::*;
use gpui::{Context, Window};
use natizap_channels::{
    ChannelFeed, ChannelPlayRequested, ChannelsPane, EditedPhotoForwardRequested,
    PostForwardRequested,
};
use natizap_chats::{ChatPicker, ChatsPicked, PickerDismissed};
use natizap_player::PlayerView;
use natizap_ui::Tr as _;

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
            // An edited channel photo forwards, shares or sends to a
            // chat the user picks, as a chat message forwards: the
            // edited file goes there as a new photo, with a caption
            // the picker offers, since the channel itself cannot be
            // posted to from here.
            cx.subscribe_in(
                &feed,
                window,
                |root, _, request: &EditedPhotoForwardRequested, window, cx| {
                    let picker = cx.new(|cx| {
                        ChatPicker::with_caption(
                            cx.tr("Forward to"),
                            root.chats.clone(),
                            root.pictures.clone(),
                            Some(String::new()),
                            window,
                            cx,
                        )
                    });
                    let file = request.file.clone();
                    cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                        let caption = picked
                            .caption
                            .clone()
                            .map(|caption| caption.trim().to_owned())
                            .filter(|caption| !caption.is_empty());
                        root.messages.update(cx, |log, cx| {
                            log.send_file_to(picked.chats.clone(), file.clone(), caption, cx);
                        });
                        root.picker = None;
                        cx.notify();
                    })
                    .detach();
                    cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
                        root.picker = None;
                        cx.notify();
                    })
                    .detach();
                    root.picker = Some(picker);
                    cx.notify();
                },
            )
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
        self.own_shown = false;
        self.place = Place::Channels;
        cx.notify();
    }
}
