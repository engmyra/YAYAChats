//! Opening photos, videos and stickers large, and the window of a chat's
//! media, links and docs they can be opened from.

use gpui::prelude::*;
use gpui::{AnyElement, AppContext as _, Context, SharedString, Window};
use natizap_protocol::{ChatId, ContentKind};

use super::ConversationView;
use crate::carousel::Carousel;
use crate::items::MediaView;
use crate::media_browser::{
    BrowserClosed, MediaBatchChosen, MediaBrowser, MediaChosen, MediaUse, MessageWanted, Tab,
};
use crate::overview::MediaTile;

/// The media, links and docs window opened or closed. The shell
/// draws it over the whole window, so it must redraw when this
/// changes: drawn inside the conversation, it never showed while
/// no chat was open, nor over the channels place.
pub struct MediaBrowserChanged;

impl ConversationView {
    /// The media, links and docs window now open, for the shell to
    /// draw over the window.
    pub fn media_browser(&self) -> Option<AnyElement> {
        self.browsing
            .clone()
            .map(|browser| browser.into_any_element())
    }

    /// A thumbnail in a bubble was clicked: open it, unless a second
    /// click follows at once, which replies to its message instead
    /// (the bubble's double-click handler cancels this). The short
    /// wait is what tells the two apart.
    pub(crate) fn open_thumbnail(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if let Some((_, pending)) = &self.pending_thumbnail {
            if pending.fetch.message_id == media.fetch.message_id {
                // The second click of a double click: the reply is
                // already set, and nothing opens.
                self.pending_thumbnail = None;
                self.thumbnail_generation += 1;
                return;
            }
            // A different thumbnail: the first click was single.
            let (_, pending) = self.pending_thumbnail.take().expect("checked above");
            self.open_thumbnail_now(&pending, cx);
        }
        self.thumbnail_generation += 1;
        let generation = self.thumbnail_generation;
        self.pending_thumbnail = Some((generation, media.clone()));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(260))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some((waiting, media)) = this.pending_thumbnail.take()
                    && waiting == generation
                {
                    this.open_thumbnail_now(&media, cx);
                }
            });
        })
        .detach();
    }

    /// Gives up opening a clicked thumbnail: a double click replied
    /// to its message instead.
    pub(crate) fn cancel_thumbnail(&mut self) {
        self.pending_thumbnail = None;
        self.thumbnail_generation += 1;
    }

    fn open_thumbnail_now(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        // A sticker with a sound plays it on click, as on the phone,
        // rather than opening large; one without opens as before.
        if media.fetch.kind == ContentKind::Sticker && media.fetch.media.sound.is_some() {
            self.toggle_sticker_sound(media, cx);
        } else if matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Sticker) {
            self.view_picture(media, cx);
        } else {
            self.open_media(media, cx);
        }
    }

    /// Shows a photo in the carousel, or a sticker large, downloading it
    /// if only its preview is here.
    pub(crate) fn view_picture(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if media.fetch.kind != ContentKind::Sticker {
            self.view_media(media, cx);
            return;
        }
        if !media.file.as_deref().is_some_and(std::path::Path::exists) {
            let fetch = media.fetch.clone();
            self.log.update(cx, |log, cx| log.download(fetch, cx));
        }
        self.viewing = Some(media.clone());
        cx.notify();
    }

    /// Opens a photo or video that opens only once, alone in the carousel;
    /// closing it is the last of it.
    pub(crate) fn open_sealed(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        self.carousel = Some(Carousel::sealed(media.clone(), cx.focus_handle()));
        self.preload_carousel(cx);
        self.settle_carousel(cx);
        cx.notify();
    }

    /// A view-once stub was clicked: ask the phone to resend its
    /// content here, where it then opens like any sealed message.
    pub(crate) fn request_sealed(
        &mut self,
        chat: ChatId,
        id: String,
        sender: Option<ChatId>,
        sent_at: i64,
        kind: ContentKind,
        cx: &mut Context<Self>,
    ) {
        self.log.update(cx, |log, cx| {
            log.request_view_once(chat, id, sender, sent_at, kind, cx)
        });
    }

    /// Opens a photo or video from a chat's profile.
    pub fn show_tile(&mut self, tile: &MediaTile, cx: &mut Context<Self>) {
        if let Some(media) = &tile.media {
            self.show_media(media, cx);
        }
    }

    /// Opens an attachment: photos and videos in the carousel, anything
    /// else as its bubble would.
    fn show_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if media.fetch.kind == ContentKind::Photo {
            self.view_media(media, cx);
        } else {
            self.open_media(media, cx);
        }
    }

    /// Opens the window of everything `chats` shared: media, docs and
    /// links, under the chat's `title`.
    pub fn browse_media(
        &mut self,
        chats: Vec<ChatId>,
        title: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.browse(chats, title, Tab::Media, cx);
    }

    /// Opens the same window on the messages this account starred in
    /// `chats`, each a way to the message.
    pub fn browse_starred(
        &mut self,
        chats: Vec<ChatId>,
        title: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.browse(chats, title, Tab::Starred, cx);
    }

    /// Whether a window over the conversation is open (the media
    /// browser, a photo or video, the photo editor): with no chat
    /// open the app shows this view for it instead of its empty
    /// state, so the rail's media and star buttons work then too.
    #[must_use]
    pub fn has_overlay(&self) -> bool {
        self.browsing.is_some()
            || self.carousel.is_some()
            || self.editing_photo.is_some()
            || self.viewing.is_some()
            || self.pdf.is_some()
    }

    /// Opens the all-chats window: every chat's downloaded media,
    /// docs and links, the locked chats filed under `excluded` left
    /// out. Select, Download selected and Save selected to… work as
    /// in a chat's own window.
    pub fn browse_all_media(
        &mut self,
        excluded: Vec<ChatId>,
        starred: bool,
        recordings_folder: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let library = self
            .log
            .read(cx)
            .library_all(excluded, recordings_folder, cx);
        let tab = if starred { Tab::Starred } else { Tab::Media };
        let browser = cx.new(|cx| MediaBrowser::new_global("All chats".into(), library, tab, cx));
        self.open_browser(browser, cx);
    }

    fn browse(
        &mut self,
        chats: Vec<ChatId>,
        title: SharedString,
        tab: Tab,
        cx: &mut Context<Self>,
    ) {
        let library = self.log.read(cx).library(chats.clone(), cx);
        let browser = cx.new(|cx| MediaBrowser::new(title, chats, library, tab, cx));
        self.open_browser(browser, cx);
    }

    /// Shows `browser` over the conversation, answering what is
    /// chosen in it.
    fn open_browser(&mut self, browser: gpui::Entity<MediaBrowser>, cx: &mut Context<Self>) {
        cx.subscribe(
            &browser,
            |this, _, MediaChosen(media, how, chats), cx| match how {
                MediaUse::Open => {
                    // A photo opens in the carousel among its own
                    // chat's (or the status shelf's) photos and
                    // videos, not whatever chat happens to be open.
                    if matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Video)
                        && !chats.is_empty()
                    {
                        this.open_carousel(media, chats.clone(), cx);
                    } else {
                        this.show_media(media, cx);
                    }
                }
                MediaUse::SaveAs => Self::save_media_as(media, cx),
                MediaUse::CopyImage => this.copy_media_image(media, cx),
            },
        )
        .detach();
        cx.subscribe(&browser, |this, _, batch: &MediaBatchChosen, cx| {
            this.act_on_batch(batch.clone(), cx);
        })
        .detach();
        cx.subscribe(&browser, |this, _, wanted: &MessageWanted, cx| {
            let MessageWanted { id, sent_at, chats } = wanted.clone();
            this.go_to(id, sent_at, chats, cx);
        })
        .detach();
        cx.subscribe(&browser, |this, _, _: &BrowserClosed, cx| {
            this.browsing = None;
            cx.emit(MediaBrowserChanged);
            this.refocus = true;
            cx.notify();
        })
        .detach();
        self.browsing = Some(browser);
        cx.emit(MediaBrowserChanged);
        cx.notify();
    }

    /// The sticker being viewed large.
    pub(super) fn picture_viewer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let media = self.viewing.as_ref()?;
        Some(self.sticker_viewer(media, window, cx))
    }
}
