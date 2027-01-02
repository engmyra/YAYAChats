//! Opening photos, videos and stickers large, and the window of a chat's
//! media, links and docs they can be opened from.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, SharedString, Window, anchored, deferred,
    div, point, px, rgb,
};
use natizap_protocol::{ChatId, ContentKind, Reply};
use natizap_ui::Tr as _;
use natizap_ui::motion::fade_in;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{PictureSize, preload_picture};

use super::ConversationView;
use crate::carousel::Carousel;
use crate::items::{Body, Bubble, MediaView};
use crate::library::LibraryQuery;
use crate::media_browser::{
    BrowserClosed, GlobalLoader, MediaBatchChosen, MediaBrowser, MediaChosen, MediaUse,
    MessageWanted, Tab,
};
use crate::message::Delivery;
use crate::overview::MediaTile;

/// The media, links and docs window opened or closed. The shell
/// draws it over the whole window, so it must redraw when this
/// changes: drawn inside the conversation, it never showed while
/// no chat was open, nor over the channels place.
pub struct MediaBrowserChanged;

/// How long the floating message for a file that would not open
/// stays shown.
const MEDIA_NOTICE_SHOWN: Duration = Duration::from_secs(4);

impl ConversationView {
    /// Whether `media` cannot open because its download already
    /// failed and no file is here: the reason floats over the chat
    /// for a few seconds and no viewer opens over a preview that
    /// would do nothing. A file on disk, or one never tried (or
    /// trying again), opens as before; retrying stays with the
    /// bubble's download button and the Downloads page.
    pub(super) fn media_refused(&mut self, media: &MediaView, cx: &mut Context<Self>) -> bool {
        let log = self.log.read(cx);
        if media.file.as_deref().is_some_and(std::path::Path::exists)
            || log.saved_file(&media.fetch).is_some()
        {
            return false;
        }
        // The failed set is in memory only: after a restart, or a
        // reconnect clearing it, a refused file reads as never
        // tried and the viewer opened over its preview again. An
        // expired link with no file here is that same dead end at
        // click time — recovery stays with the download button /
        // Downloads page, which ask the phone to upload it again.
        let error = match log.download_failure(&media.fetch.message_id) {
            Some(error) => error,
            None if media.fetch.media.link_expired() => "WhatsApp refused this file".to_owned(),
            None => return false,
        };
        self.show_media_notice(super::carousel::refusal_message(&error), cx);
        true
    }

    /// Floats `text` over the conversation for a few seconds, then
    /// it goes by itself; a click takes it down sooner.
    pub(super) fn show_media_notice(&mut self, text: &'static str, cx: &mut Context<Self>) {
        let seq = self.media_notice.as_ref().map_or(1, |(seq, _)| seq + 1);
        self.media_notice = Some((seq, cx.tr(text).into()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MEDIA_NOTICE_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .media_notice
                    .as_ref()
                    .is_some_and(|(shown, _)| *shown == seq)
                {
                    this.media_notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The floating message, while it shows: bottom centre of the
    /// window, over the conversation and any window over it.
    pub(super) fn media_notice_pill(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (seq, text) = self.media_notice.clone()?;
        let theme = *cx.theme();
        let viewport = window.viewport_size();
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomCenter)
                    .position(point(viewport.width / 2.0, viewport.height - px(24.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(fade_in(
                        SharedString::from(format!("media-notice-{seq}")),
                        theme
                            .glass(div())
                            .id("media-notice")
                            .max_w(px(520.0))
                            .px_4()
                            .py_2()
                            .rounded_full()
                            .bg(rgb(theme.raised))
                            .text_size(px(13.5))
                            .text_center()
                            .text_color(rgb(theme.text))
                            .child(text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.media_notice = None;
                                cx.notify();
                            })),
                    )),
            )
            // Over the viewer (3), its menu (4) and a question
            // over a dialog (5): it answers the click that just
            // happened, wherever that click was.
            .with_priority(6)
            .into_any_element(),
        )
    }

    /// The media, links and docs window now open, for the shell to
    /// draw over the window.
    pub fn media_browser(&self) -> Option<AnyElement> {
        self.browsing
            .clone()
            .map(|browser| browser.into_any_element())
    }

    /// Decodes what `media` would open at, ahead of the click:
    /// hovering its thumbnail, and the click itself before the
    /// double-click wait below. A downloaded photo decodes at
    /// viewer size (Full), a sticker at sticker size, a video's
    /// still at viewer size; nothing is downloaded for this, and
    /// what opens only once is never decoded before its press.
    /// The picture cache keeps at most the last two undrawn
    /// preloads inside its budget, so hovering across a chat
    /// cannot queue or hold every photo passed over. When the
    /// viewer then opens, it draws the sharp picture at once —
    /// no thumbnail is shown first. Not preloaded (a fast click,
    /// no hover), the viewer opens as before and the stage stays
    /// blank until the decode lands: still no thumbnail flash.
    pub(crate) fn preload_thumbnail(&self, media: &MediaView, cx: &mut Context<Self>) {
        if media.fetch.view_once {
            return;
        }
        let (size, file) = match media.fetch.kind {
            ContentKind::Photo => (PictureSize::Full, media.file.clone()),
            ContentKind::Sticker => (PictureSize::Sticker, media.file.clone()),
            ContentKind::Video => (PictureSize::Full, media.poster.clone()),
            _ => return,
        };
        if let Some(file) = file.filter(|file| file.exists()) {
            preload_picture(size, file, cx);
        }
    }

    /// A thumbnail in a bubble was clicked: open it, unless a second
    /// click follows at once, which replies to its message instead
    /// (the bubble's double-click handler cancels this). The short
    /// wait is what tells the two apart.
    pub(crate) fn open_thumbnail(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        // Decode during the double-click wait, not after it:
        // the wait alone used to sit in front of the decode, so
        // opening took the wait plus read-and-decode in series.
        self.preload_thumbnail(media, cx);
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
        if media.fetch.kind == ContentKind::Sticker
            && (media.fetch.media.sound.is_some() || media.sound_file.is_some())
        {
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
        if self.media_refused(media, cx) {
            return;
        }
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
        if self.media_refused(media, cx) {
            return;
        }
        self.carousel = Some(Carousel::sealed(media.clone(), cx.focus_handle()));
        self.preload_carousel(cx);
        self.note_viewer_open(cx);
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
    /// out, one page at a time — the window reads each page from
    /// the store under its filters and never holds them all.
    /// Select, Download selected and Save selected to… work as
    /// in a chat's own window, on the page showing.
    pub fn browse_all_media(
        &mut self,
        excluded: Vec<ChatId>,
        starred: bool,
        recordings_folder: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let log = self.log.clone();
        let loader: GlobalLoader =
            Arc::new(move |query: LibraryQuery, recordings: bool, cx: &App| {
                log.read(cx).library_page(
                    excluded.clone(),
                    recordings_folder.clone(),
                    recordings,
                    query,
                    cx,
                )
            });
        let tab = if starred { Tab::Starred } else { Tab::Media };
        let browser = cx.new(|cx| MediaBrowser::new_global("All chats".into(), loader, tab, cx));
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
            |this, _, MediaChosen(media, how, chats, shelf), cx| match how {
                MediaUse::Open => {
                    // A photo opens in the carousel among its own
                    // chat's (or the status shelf's) photos and
                    // videos, not whatever chat happens to be open.
                    if matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Video)
                        && !chats.is_empty()
                    {
                        // The all-chats page's shelf when there
                        // is one: count/strip are the Global
                        // Media set opened from (fix280).
                        this.open_carousel_on(media, chats.clone(), shelf.clone(), cx);
                    } else {
                        this.show_media(media, cx);
                    }
                }
                MediaUse::SaveAs => Self::save_media_as(media, cx),
                MediaUse::CopyImage => this.copy_media_image(media, cx),
                MediaUse::Rename => {
                    this.browsing = None;
                    this.ask_to_rename(media.clone(), cx);
                }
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

    /// The bubble Reply and Forward act on for `media` in a
    /// viewer: the open chat's own bubble when the message is
    /// loaded there (an album picture retargeted to itself, so
    /// Reply quotes and Forward sends the picture showing, not
    /// the album's first), else one made from the attachment
    /// itself. The made one is what a viewer opened from the
    /// all-chats window, a chat's media window or a profile
    /// needs: its message is in another chat, or older than the
    /// part of its chat loaded, so no bubble for it stands in
    /// the open chat and the buttons simply never showed.
    /// Nothing is made for what opens only once, nor for a
    /// status update or a channel post: those are not messages
    /// in a conversation to reply in.
    pub(super) fn media_bubble(&self, media: &MediaView, cx: &Context<Self>) -> Option<Bubble> {
        if media.fetch.view_once {
            return None;
        }
        let loaded = self
            .bubble(&SharedString::from(media.fetch.message_id.clone()), cx)
            .map(|mut bubble| {
                // Always retarget to the picture showing
                // (fix539): the album head's bubble otherwise
                // kept its album, so forwarding the first
                // picture from the viewer would send the whole
                // album while any other picture sent alone, and
                // the album's caption would ride on it.
                bubble.id = media.fetch.message_id.clone().into();
                bubble.reply.id = media.fetch.message_id.clone();
                bubble.source_text = media.fetch.caption.clone();
                bubble.media = Some(media.clone());
                bubble.album.clear();
                bubble
            });
        loaded.or_else(|| bubble_of_media(media))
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

/// A bubble carrying only what Reply and Forward read, made
/// from `media` alone: its message's id, chat and sender as
/// the attachment's origin names them, its caption, and the
/// attachment itself. `None` for what opens only once and for
/// a status update or channel post, which no reply can quote
/// in a conversation.
fn bubble_of_media(media: &MediaView) -> Option<Bubble> {
    let fetch = &media.fetch;
    if fetch.view_once || !fetch.origin.chat.is_conversation() {
        return None;
    }
    let text = match &fetch.caption {
        Some(caption) => format!("{}: {caption}", fetch.kind.label()),
        None => fetch.kind.label().to_owned(),
    };
    Some(Bubble {
        id: fetch.message_id.clone().into(),
        chat: fetch.origin.chat.clone(),
        from_me: fetch.origin.from_me,
        author: None,
        forwarding: None,
        local_note: None,
        separate: false,
        body: Body::Content {
            media: None,
            text: None,
            extra: None,
            edited: false,
        },
        kind: fetch.kind,
        media: Some(media.clone()),
        album: Vec::new(),
        quote: None,
        reply: Reply {
            id: fetch.message_id.clone(),
            // In a one-to-one chat only the other person can be
            // the sender, as a loaded bubble names them. In a
            // group an unknown sender stays unknown (fix271).
            sender: (!fetch.origin.from_me)
                .then(|| {
                    fetch.origin.sender.clone().or_else(|| {
                        (!fetch.origin.chat.is_group()).then(|| fetch.origin.chat.clone())
                    })
                })
                .flatten(),
            text,
            from_status: false,
            quoted_chat: None,
        },
        reactions: Vec::new(),
        my_reaction: None,
        sender: None,
        time: SharedString::default(),
        sent_at: fetch.sent_at,
        // It stands in a media window or a viewer, so WhatsApp
        // took it: never the failed state only a message this
        // computer could not send carries.
        delivery: Delivery::Sent,
        starred: false,
        pinned: false,
        participant: fetch
            .origin
            .sender
            .clone()
            .filter(|_| !fetch.origin.from_me),
        source_text: fetch.caption.clone(),
        starts_burst: false,
        poll: None,
        sealed: None,
        link: None,
    })
}

#[cfg(test)]
mod tests {
    use natizap_protocol::{ChatId, ContentKind, Media, MediaOrigin};

    use super::bubble_of_media;
    use crate::items::MediaView;
    use crate::media::Fetch;

    fn media(chat: &str, from_me: bool, view_once: bool) -> MediaView {
        MediaView {
            fetch: Fetch {
                message_id: "ABC123".to_owned(),
                kind: ContentKind::Document,
                sent_at: 1_700_000_000,
                view_once,
                caption: Some("the quote".to_owned()),
                media: Media::default(),
                saved: None,
                sender_phone: None,
                origin: MediaOrigin {
                    chat: ChatId::new(chat),
                    message_id: "ABC123".to_owned(),
                    from_me,
                    sender: None,
                },
            },
            file: None,
            poster: None,
            sound_file: None,
            preview: None,
            size: (0.0, 0.0),
            name: None,
            detail: None,
            pages: None,
        }
    }

    #[test]
    fn a_global_document_makes_a_replyable_forwardable_bubble() {
        let bubble = bubble_of_media(&media("5511999@s.whatsapp.net", false, false))
            .expect("a chat document");
        assert_eq!(bubble.id.as_ref(), "ABC123");
        assert_eq!(bubble.reply.id, "ABC123");
        assert_eq!(
            bubble.reply.sender.as_ref().map(ChatId::as_str),
            Some("5511999@s.whatsapp.net")
        );
        assert_eq!(bubble.reply.text, "Document: the quote");
        assert!(bubble.forwardable());
        assert_eq!(bubble.forwarded().forward.kind, ContentKind::Document);
        assert_eq!(
            bubble.forwarded().forward.text.as_deref(),
            Some("the quote")
        );
    }

    #[test]
    fn own_status_channel_and_view_once_make_none() {
        let own = bubble_of_media(&media("5511999@s.whatsapp.net", true, false))
            .expect("an own document");
        assert_eq!(own.reply.sender, None);
        assert!(bubble_of_media(&media("status@broadcast", false, false)).is_none());
        assert!(bubble_of_media(&media("123@newsletter", false, false)).is_none());
        assert!(bubble_of_media(&media("5511999@s.whatsapp.net", false, true)).is_none());
    }
}
