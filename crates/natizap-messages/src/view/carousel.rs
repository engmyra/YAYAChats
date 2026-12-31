//! The open photo or video over the whole window, with the chat's other
//! photos and videos a step away: the arrow keys or the side buttons walk
//! through them, and a strip of small pictures shows where it is.

use std::path::PathBuf;

use chrono::{Datelike as _, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, ClipboardItem, Context, Div, EventEmitter, ImageSource, KeyDownEvent,
    MouseButton, MouseDownEvent, ObjectFit, SharedString, Stateful, Window, anchored, deferred,
    div, img, point, px, rgb, svg,
};
use natizap_ocr::MODELS_MEGABYTES;
use natizap_protocol::{ChatId, ContentKind};
use natizap_ui::Tr as _;
use natizap_ui::i18n::month_name;
use natizap_ui::motion::slide_in;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Menu, TextInput, fill};
use natizap_ui::{
    PictureSize, Zoom, picture_ready, pictures, preload_picture, release_pictures, trim_memory_now,
};

use super::ConversationView;
use crate::carousel::{Carousel, Moved, Scan, ScanState, Toward};
use crate::items::MediaView;
use crate::library::{Library, Shelved};
use crate::thumbs;

mod strip;
mod zoom;

/// Height of the bar over the stage.
const TOP_BAR: f32 = 56.0;
/// Room the side buttons take on each side of the stage.
const SIDE: f32 = 72.0;
/// How far an item slides in from the side it comes from.
const SLIDE: f32 = 80.0;
/// Scanned-text panel width: a share of the window, so a wide
/// window shows long lines whole instead of wrapping them in a
/// fixed narrow column, while the stage keeps usable room.
fn scan_panel_width(window: &Window) -> f32 {
    let width = f32::from(window.viewport_size().width);
    (width * 0.42)
        .clamp(360.0, 640.0)
        .min((width - 360.0).max(280.0))
}

/// The carousel landed on a downloaded video; the app answers with a
/// player through [`ConversationView::show_player`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayRequested {
    /// The message the video came in, to hand the player back with.
    pub message_id: SharedString,
    /// The downloaded file.
    pub file: PathBuf,
}

impl EventEmitter<PlayRequested> for ConversationView {}

/// The room the stage really has: the window less the scan
/// panel while it shows, so the photo fits beside it instead
/// of pushing the panel off the right edge.
fn stage_viewport(carousel: &Carousel, window: &Window) -> gpui::Size<gpui::Pixels> {
    let mut viewport = window.viewport_size();
    if carousel.scan.is_some() {
        viewport.width = (viewport.width - px(scan_panel_width(window))).max(px(0.0));
    }
    viewport
}

/// Drops the items whose file is not on this computer, keeping
/// `current` itself: it was opened by an explicit press, so it
/// shows (and can be retried) even undownloaded, while the
/// viewer around it holds downloaded items only.
fn keep_downloaded(items: &mut Vec<Shelved>, current: &str) {
    items.retain(|item| item.downloaded || item.media.fetch.message_id == current);
}

impl ConversationView {
    /// Opens saved wallet messages in the normal viewer over
    /// the Wallet (fix508, scoped fix510): an album (`ids`
    /// several) shows this album's photos only, standing on
    /// `at`; one file shows just this file -- never the rest
    /// of its chat's media, and never a trip to Chats.
    pub fn view_saved(
        &mut self,
        ids: Vec<String>,
        at: String,
        chats: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        self.wallet_preview = true;
        let library = self.log.read(cx).library(chats.clone(), cx);
        cx.spawn(async move |this, cx| {
            let library = library.await;
            let _ = this.update(cx, |this, cx| {
                let mut shelf = library.media;
                shelf.extend(library.docs);
                let Some(open) = shelf
                    .iter()
                    .find(|item| item.media.fetch.message_id == at)
                    .map(|item| item.media.clone())
                else {
                    return;
                };
                if matches!(open.fetch.kind, ContentKind::Photo | ContentKind::Video) {
                    // Exactly the saved item is the strip
                    // (fix510): the album's photos in album
                    // order, or the one file alone.
                    let mut album: Vec<Shelved> = Vec::new();
                    for id in &ids {
                        if let Some(item) = shelf
                            .iter()
                            .find(|item| &item.media.fetch.message_id == id)
                        {
                            album.push(item.clone());
                        }
                    }
                    this.open_carousel_on(&open, chats, album, cx);
                } else {
                    this.open_media(&open, cx);
                }
            });
        })
        .detach();
    }

    /// Opens `media` in the carousel, among the open chat's photos and
    /// videos.
    pub(crate) fn view_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let chats = self
            .log
            .read(cx)
            .open_chat(self.pane)
            .map_or_default(|chat| chat.addresses.clone());
        self.open_carousel(media, chats, cx);
    }

    /// Opens `media` in the carousel, among the photos and videos of
    /// `chats`.
    pub(super) fn open_carousel(
        &mut self,
        media: &MediaView,
        chats: Vec<ChatId>,
        cx: &mut Context<Self>,
    ) {
        self.open_carousel_on(media, chats, Vec::new(), cx);
    }

    /// Opens `media` on a shelf already read — the all-chats
    /// window's page showing (47 media) — so the count and
    /// strip are that Global Media set, not the item's own
    /// chat read again (23 of 36, Boss build 9da41c5). An
    /// empty shelf reads `chats`' library as before.
    pub(super) fn open_carousel_on(
        &mut self,
        media: &MediaView,
        chats: Vec<ChatId>,
        shelf: Vec<Shelved>,
        cx: &mut Context<Self>,
    ) {
        if self.media_refused(media, cx) {
            return;
        }
        let reading = if shelf.is_empty() {
            let library = self.log.read(cx).library(chats.clone(), cx);
            cx.spawn(async move |this, cx| {
                let library = library.await;
                let _ = this.update(cx, |this, cx| this.shelve(library, cx));
            })
        } else {
            gpui::Task::ready(())
        };
        self.carousel = Some(Carousel::new(
            media.clone(),
            chats,
            cx.focus_handle(),
            reading,
        ));
        if !shelf.is_empty() {
            self.shelve_items(shelf, cx);
        }
        // Decode what opens now, before its first frame draws it.
        self.preload_carousel(cx);
        self.note_viewer_open(cx);
        self.settle_carousel(cx);
        cx.notify();
    }

    /// Logs this opening and whether what shows was already
    /// decoded sharp (hover/click preload) or still waits: with
    /// the first-paint line in `carousel_view` and the decode
    /// line in the picture cache, the log shows where an open
    /// spent its time.
    pub(super) fn note_viewer_open(&self, cx: &mut Context<Self>) {
        let Some(carousel) = &self.carousel else {
            return;
        };
        let media = carousel.current();
        let ready = media.fetch.kind == ContentKind::Photo
            && on_disk(media).is_some_and(|file| picture_ready(PictureSize::Full, &file, cx));
        tracing::info!(
            kind = ?media.fetch.kind,
            ready,
            view_once = carousel.view_once,
            "viewer open"
        );
    }

    /// Takes the chat's photos and videos as read, and makes the small
    /// copies the strip lacks.
    fn shelve(&mut self, mut library: Library, cx: &mut Context<Self>) {
        let Some(carousel) = self.carousel.as_mut() else {
            return;
        };
        // Only the strip copies near what shows, nearest first:
        // making every missing copy decoded the whole chat
        // behind the opening picture.
        let current_id = carousel.current().fetch.message_id.clone();
        // The viewer shows downloaded items only (Boss,
        // 2026-12-28): undownloaded ones stood in the strip and
        // the count as dead camera tiles, and stepping landed
        // on files that could not be downloaded. What was
        // opened by an explicit press stays, downloaded or
        // not, so its Retry press still stands; everything
        // around it is on this computer. Filtered before the
        // place and the wanted copies are worked out, so
        // their indices are the shelf's own.
        keep_downloaded(&mut library.media, &current_id);
        keep_downloaded(&mut library.status, &current_id);
        let at = library
            .media
            .iter()
            .chain(&library.status)
            .position(|item| item.media.fetch.message_id == current_id);
        let wanted = library.small_copies_wanted_near(at, 48);
        // A status item's strip is the status shelf; a chat's
        // is its media. Only one of the two is ever filled for
        // the chats a carousel is read from.
        let mut items = library.media;
        items.extend(library.status);
        self.shelve_wanted(items, wanted, cx);
    }

    /// Takes a shelf already read (the all-chats page) and
    /// makes the small copies near what shows.
    fn shelve_items(&mut self, mut items: Vec<Shelved>, cx: &mut Context<Self>) {
        let Some(carousel) = self.carousel.as_ref() else {
            return;
        };
        let current_id = carousel.current().fetch.message_id.clone();
        // Downloaded only, as in `shelve` above: a status page
        // shelved undownloaded items too, and they do not
        // stand in the viewer around what was opened.
        keep_downloaded(&mut items, &current_id);
        let at = items
            .iter()
            .position(|item| item.media.fetch.message_id == current_id);
        let mut wanted: Vec<thumbs::Wanted> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                Some((index, item.original.clone()?, item.small_path.clone()))
            })
            .collect();
        if let Some(at) = at {
            wanted.sort_by_key(|(index, _, _)| index.abs_diff(at));
        }
        wanted.truncate(48);
        self.shelve_wanted(items, wanted, cx);
    }

    fn shelve_wanted(
        &mut self,
        items: Vec<Shelved>,
        wanted: Vec<thumbs::Wanted>,
        cx: &mut Context<Self>,
    ) {
        let Some(carousel) = self.carousel.as_mut() else {
            return;
        };
        carousel.shelve(items);
        carousel.making = cx.spawn(async move |this, cx| {
            thumbs::make_in_batches(wanted, cx, |made, cx| {
                this.update(cx, |this, cx| {
                    if let Some(carousel) = this.carousel.as_mut() {
                        carousel.made.extend(made);
                    }
                    cx.notify();
                })
                .is_ok()
            })
            .await;
        });
        tracing::info!(
            shelf_ms = carousel.opened_at.elapsed().as_millis(),
            items = carousel.shelf().len(),
            "viewer shelf read"
        );
        strip::reveal(carousel);
        // The shelf is read: preload the photo each side of what
        // shows, so the first step either way is instant.
        self.preload_carousel(cx);
        cx.notify();
    }

    /// Decodes what the carousel shows and the photo each side of it
    /// into the full-size picture cache ahead of drawing, downloaded
    /// photos only: stepping next or previous then shows at once,
    /// with no decode wait. Nothing is downloaded for this.
    pub(super) fn preload_carousel(&mut self, cx: &mut Context<Self>) {
        let Some(carousel) = &self.carousel else {
            return;
        };
        let mut items = vec![carousel.current().clone()];
        // Only the next photo is preloaded, not both neighbours:
        // three full-size decodes held at once was the viewer's RAM
        // jump; stepping back decodes on demand.
        if let Some(next) = carousel.neighbours().pop() {
            items.push(next);
        }
        for media in items {
            if media.fetch.kind == ContentKind::Photo
                && let Some(file) = on_disk(&media)
            {
                preload_picture(PictureSize::Full, file, cx);
            }
        }
    }

    /// Moves the carousel one item `toward`, if there is one.
    pub(super) fn step_carousel(&mut self, toward: Toward, cx: &mut Context<Self>) {
        if self
            .carousel
            .as_mut()
            .is_some_and(|carousel| carousel.step(toward))
        {
            self.carousel_moved(cx);
        }
    }

    /// Moves the carousel to the item at `index` on its shelf.
    pub(super) fn jump_carousel(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .carousel
            .as_mut()
            .is_some_and(|carousel| carousel.go(index))
        {
            self.carousel_moved(cx);
        }
    }

    fn carousel_moved(&mut self, cx: &mut Context<Self>) {
        if let Some(carousel) = &self.carousel {
            strip::reveal(carousel);
        }
        self.preload_carousel(cx);
        self.settle_carousel(cx);
        cx.notify();
    }

    /// Gets what the carousel shows ready: downloads it if it is not here,
    /// and asks the app for a player once a video is.
    pub(super) fn settle_carousel(&mut self, cx: &mut Context<Self>) {
        let Some(carousel) = self.carousel.as_mut() else {
            return;
        };
        let media = carousel.current().clone();
        let log = self.log.read(cx);
        let file = on_disk(&media).or_else(|| log.saved_file(&media.fetch));
        // A download this opening asked for has just failed: the
        // viewer would only sit over the preview saying so, so it
        // closes and the reason floats over the chat instead. An
        // item stepped to that was already failed before this
        // opening keeps its banner in the viewer: it was not the
        // click that opened it.
        if file.is_none() && log.download_failure(&media.fetch.message_id).is_some() {
            // A failed item landed on — by tile press, arrow or
            // opening — stays in the viewer over its preview,
            // banner and Retry press under it (fix275). Closing
            // here made not-downloaded Global Media images
            // unviewable: every press closed the viewer with a
            // floating notice, and no press inside could retry.
            // The failure rests: nothing re-asks until Retry.
            carousel.failed_shown.insert(media.fetch.message_id.clone());
            return;
        }
        match file {
            None => {
                // Asked once per opening: this runs on every
                // change in the log, including the failure of
                // the download it asked for, and asking again
                // there retried a refused file forever behind a
                // view that never stopped loading.
                if carousel
                    .download_asked
                    .insert(media.fetch.message_id.clone())
                {
                    let fetch = media.fetch.clone();
                    self.log.update(cx, |log, cx| log.download(fetch, cx));
                }
            }
            Some(file) if media.fetch.kind == ContentKind::Video => {
                let id = media.fetch.message_id.clone();
                if carousel.asked.as_deref() != Some(id.as_str()) {
                    carousel.asked = Some(id.clone());
                    cx.emit(PlayRequested {
                        message_id: id.into(),
                        file,
                    });
                }
            }
            Some(_) => {}
        }
    }

    /// Plays `player`, the app's answer to a [`PlayRequested`] for the
    /// video of message `message_id`, if the carousel still shows it.
    pub fn show_player(&mut self, message_id: &str, player: AnyView, cx: &mut Context<Self>) {
        if let Some(carousel) = self.carousel.as_mut() {
            carousel.play(message_id, player);
            cx.notify();
        }
    }

    pub(super) fn close_carousel(&mut self, cx: &mut Context<Self>) {
        if let Some(carousel) = self.carousel.take() {
            release_pictures(PictureSize::Full, cx);
            release_pictures(PictureSize::Tile, cx);
            trim_memory_now();
            if carousel.view_once {
                let fetch = carousel.current().fetch.clone();
                self.log.update(cx, |log, cx| log.opened_once(fetch, cx));
            }
            self.refocus = true;
            cx.notify();
        }
    }

    /// Reads the words in `media` on this computer and shows them in a
    /// side panel to select and copy. The first scan asks before the
    /// reading models download, unless `fetch_models` says the user
    /// just agreed in the panel.
    fn scan_text(&mut self, media: &MediaView, fetch_models: bool, cx: &mut Context<Self>) {
        let id = media.fetch.message_id.clone();
        // Pressing again while its panel shows closes it, unless it is
        // the panel's own download-and-scan press.
        if !fetch_models
            && self
                .carousel
                .as_ref()
                .and_then(|carousel| carousel.scan.as_ref())
                .is_some_and(|scan| scan.message_id == id)
        {
            if let Some(carousel) = self.carousel.as_mut() {
                carousel.scan = None;
                carousel.scan_input = None;
                carousel.scanning = gpui::Task::ready(());
            }
            cx.notify();
            return;
        }
        let file = on_disk(media).or_else(|| self.log.read(cx).saved_file(&media.fetch));
        let models = self.log.read(cx).text_models();
        let Some(carousel) = self.carousel.as_mut() else {
            return;
        };
        carousel.scan_input = None;
        let Some(file) = file else {
            carousel.scan = Some(Scan {
                message_id: id,
                state: ScanState::Failed(
                    "This photo is not downloaded yet. Wait for it, then scan again.".to_owned(),
                ),
                copied: false,
            });
            cx.notify();
            return;
        };
        if !models.is_ready() && !fetch_models {
            carousel.scan = Some(Scan {
                message_id: id,
                state: ScanState::NeedsModels,
                copied: false,
            });
            cx.notify();
            return;
        }
        carousel.scan = Some(Scan {
            message_id: id.clone(),
            state: if models.is_ready() {
                ScanState::Scanning
            } else {
                ScanState::Downloading
            },
            copied: false,
        });
        carousel.scanning = cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    models.download().map_err(|error| error.to_string())?;
                    let reader = models.load_shared().map_err(|error| error.to_string())?;
                    let read = reader.read(&file).map_err(|error| error.to_string());
                    drop(reader);
                    models.release();
                    // The scan's pages sit in the allocator until
                    // handed back; without this the process kept
                    // the OCR high-water mark after the viewer
                    // closed (the pictures trim only ran on its
                    // own five-minute tick).
                    gpui::process_memory::trim_process_memory();
                    read
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(carousel) = this.carousel.as_mut() else {
                    return;
                };
                if carousel.current().fetch.message_id != id
                    || carousel
                        .scan
                        .as_ref()
                        .is_none_or(|scan| scan.message_id != id)
                {
                    return;
                }
                let state = match read {
                    Ok(text) if text.trim().is_empty() => ScanState::Empty,
                    Ok(text) => {
                        carousel.scan_input = Some(cx.new(|cx| {
                            TextInput::new("Scanned text", cx)
                                .filling()
                                .starting_with(text.trim())
                                .caret_at_start()
                        }));
                        ScanState::Text
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a photo could not be scanned");
                        ScanState::Failed("The text in this photo could not be read.".to_owned())
                    }
                };
                carousel.scan = Some(Scan {
                    message_id: id,
                    state,
                    copied: false,
                });
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The scanned-text panel beside the stage, while a scan shows for
    /// the photo on it: the words selectable in a field, Copy all over
    /// them, and the way out of every other state.
    fn scan_panel(
        &self,
        carousel: &Carousel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = *cx.theme();
        let scan = carousel.scan.as_ref()?;
        if scan.message_id != carousel.current().fetch.message_id {
            return None;
        }
        let media = carousel.current().clone();
        let body: AnyElement = match &scan.state {
            ScanState::NeedsModels => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_size(px(13.5)).child(fill(
                    cx.tr(
                        "Reading text on this computer needs a {size} MB download, once.                          The photo stays here.",
                    ),
                    &[("size", &MODELS_MEGABYTES.to_string())],
                )))
                .child(
                    Button::new("scan-download")
                        .label(cx.tr("Download and scan"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.scan_text(&media, true, cx);
                        })),
                )
                .into_any_element(),
            ScanState::Downloading => div()
                .text_size(px(13.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Downloading the reading models…"))
                .into_any_element(),
            ScanState::Scanning => div()
                .text_size(px(13.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Scanning…"))
                .into_any_element(),
            ScanState::Empty => div()
                .text_size(px(13.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("No text found in this photo."))
                .into_any_element(),
            ScanState::Failed(reason) => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr_text(reason.as_str()).to_owned()),
                )
                .child(
                    Button::new("scan-again")
                        .label(cx.tr("Scan again"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.scan_text(&media, true, cx);
                        })),
                )
                .into_any_element(),
            ScanState::Text => {
                let input = carousel.scan_input.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .children(input),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("Select part of it, or copy it all.")),
                    )
                    .child(
                        Button::new("scan-copy-all")
                            .icon(Icon::Copy)
                            .label(if scan.copied {
                                cx.tr("Copied")
                            } else {
                                cx.tr("Copy all")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let Some(carousel) = this.carousel.as_mut() else {
                                    return;
                                };
                                if let Some(input) = &carousel.scan_input {
                                    let text = input.read(cx).text().to_owned();
                                    if !text.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    }
                                }
                                if let Some(scan) = &mut carousel.scan {
                                    scan.copied = true;
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
        };
        Some(
            div()
                .id("carousel-scan-panel")
                .flex_none()
                .w(px(scan_panel_width(window)))
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .bg(rgb(theme.panel))
                .border_l_1()
                .border_color(rgb(theme.line))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(15.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(cx.tr("Scan text")),
                        )
                        .child(
                            bar_button("scan-close", Icon::Close, cx.tr("Close")).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(carousel) = this.carousel.as_mut() {
                                        carousel.scan = None;
                                        carousel.scan_input = None;
                                        carousel.scanning = gpui::Task::ready(());
                                    }
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(div().flex_1().min_h_0().flex().flex_col().child(body)),
        )
    }

    fn carousel_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let toward = match event.keystroke.key.as_str() {
            "left" => Toward::Older,
            "right" => Toward::Newer,
            // Escape closes the scan panel first, then brings a
            // zoomed photo back to fit; with neither, it goes on to
            // the conversation, which closes the viewer.
            "escape" | "0" => {
                if event.keystroke.key == "escape"
                    && self
                        .carousel
                        .as_mut()
                        .is_some_and(|carousel| carousel.scan.take().is_some())
                {
                    if let Some(carousel) = self.carousel.as_mut() {
                        carousel.scan_input = None;
                        carousel.scanning = gpui::Task::ready(());
                    }
                    cx.stop_propagation();
                    cx.notify();
                } else if let Some(carousel) = self.carousel.as_mut().filter(|c| c.zoom.zoomed()) {
                    carousel.zoom = Zoom::default();
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            _ => return,
        };
        self.step_carousel(toward, cx);
        cx.stop_propagation();
    }

    /// The carousel over the whole window, when open.
    pub(super) fn carousel_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = *cx.theme();
        if let Some(carousel) = self.carousel.as_mut()
            && !carousel.paint_logged
        {
            carousel.paint_logged = true;
            let media = carousel.current();
            let ready = media.fetch.kind == ContentKind::Photo
                && on_disk(media).is_some_and(|file| picture_ready(PictureSize::Full, &file, cx));
            tracing::info!(
                first_paint_ms = carousel.opened_at.elapsed().as_millis(),
                ready,
                "viewer first paint"
            );
        }
        let carousel = self.carousel.as_ref()?;
        // It takes the keyboard as it opens, and back when the video
        // player that had it goes with the video.
        // While the scan panel shows, its text field may hold the
        // keyboard for selecting; do not take it back.
        if carousel.scan.is_none() && !carousel.focus.contains_focused(window, cx) {
            window.focus(&carousel.focus, cx);
        }
        let viewport = window.viewport_size();
        let layer = div()
            .id("carousel")
            .track_focus(&carousel.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.carousel_key(event, cx)))
            // Arrow keys as actions too: a focused field's Left/
            // Right binding otherwise eats them before key-down.
            // While the scan text field edits, it keeps them.
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Left, _, cx| {
                    this.step_carousel(Toward::Older, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Right, _, cx| {
                    this.step_carousel(Toward::Newer, cx);
                }),
            )
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .flex_col()
            .bg(rgb(theme.deep))
            .text_color(rgb(theme.text))
            .occlude()
            .child(self.carousel_bar(carousel, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.carousel_stage(carousel, window, cx))
                    .children(self.scan_panel(carousel, window, cx)),
            )
            .when(!carousel.view_once, |layer| {
                layer
                    .child(strip::strip(carousel, cx))
                    .children(Self::carousel_menu(carousel, cx))
            });
        // Priority 3, above a dialog's 2: opened from the media,
        // links and docs window (itself a dialog, drawn by the
        // shell after the conversation), the viewer must come in
        // front of it, not behind it; closing it leaves that
        // window showing again, its state kept. The viewer's own
        // menu (4), the photo editor (4) and a question over a
        // dialog (5) still draw over the viewer.
        Some(
            // No fade-in over the whole viewer: a preloaded
            // picture is sharp at open and shows at once.
            deferred(anchored().position(point(px(0.0), px(0.0))).child(layer))
                .with_priority(3)
                .into_any_element(),
        )
    }

    /// Where it is among the chat's photos and videos and when it was
    /// sent, then what can be done with it.
    fn carousel_bar(&self, carousel: &Carousel, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let media = carousel.current().clone();
        let items = carousel.shelf();
        let place = carousel.at().map(|at| {
            let sent = items
                .get(at)
                .and_then(|item| Local.timestamp_opt(item.sent_at, 0).single())
                .map_or_else(String::new, |sent| {
                    let day = fill(
                        cx.tr("{day} {month} {year}"),
                        &[
                            ("day", &sent.day().to_string()),
                            ("month", cx.tr(month_name(sent.month()))),
                            ("year", &sent.year().to_string()),
                        ],
                    );
                    format!(" · {day}, {}", sent.format("%H:%M"))
                });
            let place = fill(
                cx.tr("{at} of {total}"),
                &[
                    ("at", &(items.len() - at).to_string()),
                    ("total", &items.len().to_string()),
                ],
            );
            format!("{place}{sent}")
        });
        // Nothing of what opens only once may be kept.
        let keepable = !carousel.view_once;
        let place = if carousel.view_once {
            Some(cx.tr("View once: it goes once closed").to_owned())
        } else {
            place
        };
        let photo = media.fetch.kind == ContentKind::Photo && keepable;
        // Reply and Forward act on the message it came in: the
        // open chat's bubble when it is loaded there, else one
        // made from the attachment, so a photo or video opened
        // from the all-chats window (or a profile, or older
        // than the loaded part of its chat) offers them too.
        let bubble = keepable.then(|| self.media_bubble(&media, cx)).flatten();
        // Go to message likewise: the shelf names its chat once
        // read, and the attachment's own origin names it before
        // that. A status item has no message in a chat to go to.
        let going_to = (keepable && !self.wallet_preview)
            .then(|| {
                carousel
                    .at()
                    .and_then(|at| items.get(at))
                    .map(|item| {
                        (
                            SharedString::from(item.media.fetch.message_id.clone()),
                            item.sent_at,
                            carousel.chats.clone(),
                        )
                    })
                    .or_else(|| {
                        media.fetch.origin.chat.is_conversation().then(|| {
                            (
                                SharedString::from(media.fetch.message_id.clone()),
                                media.fetch.sent_at,
                                vec![media.fetch.origin.chat.clone()],
                            )
                        })
                    })
            })
            .flatten()
            .filter(|(_, _, chats)| chats.iter().any(ChatId::is_conversation));
        div()
            .flex_none()
            .h(px(TOP_BAR))
            .px_4()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.muted))
                    .children(place),
            )
            .children(bubble.clone().filter(|_| !self.wallet_preview).map(|bubble| {
                bar_button("carousel-reply", Icon::Reply, cx.tr("Reply")).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.close_carousel(cx);
                        this.reply_from_viewer(&bubble, window, cx);
                    },
                ))
            }))
            .children(bubble.filter(|bubble| bubble.forwardable()).map(|bubble| {
                bar_button("carousel-forward", Icon::Forward, cx.tr("Forward")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.close_carousel(cx);
                        this.forward(&bubble, cx);
                    }),
                )
            }))
            .when(photo, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button("carousel-copy", Icon::Copy, cx.tr("Copy image")).on_click(
                        cx.listener(move |this, _, _, cx| this.copy_media_image(&media, cx)),
                    ),
                )
            })
            .when(photo, |bar| {
                let media = media.clone();
                let scanning = carousel
                    .scan
                    .as_ref()
                    .is_some_and(|scan| scan.message_id == media.fetch.message_id);
                bar.child(
                    Button::new("carousel-scan-text")
                        .icon(Icon::Text)
                        .label(cx.tr("Scan text"))
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .selected(scanning)
                        .tooltip(cx.tr("Scan text in this photo"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.scan_text(&media, false, cx);
                        })),
                )
            })
            .when(photo, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button("carousel-edit", Icon::Edit, cx.tr("Edit")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.edit_photo(&media, false, window, cx);
                        },
                    )),
                )
            })
            .when(photo, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button("carousel-edit-resend", Icon::Send, cx.tr("Edit and resend"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_photo(&media, true, window, cx);
                        })),
                )
            })
            .when(keepable, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button("carousel-folder", Icon::Archive, cx.tr("Show in folder")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.show_media_in_folder(&media, cx);
                        }),
                    ),
                )
            })
            .when(keepable, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button("carousel-open", Icon::PopOut, cx.tr("Open in other app")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.open_media_external(&media, cx);
                        }),
                    ),
                )
            })
            .when(keepable, |bar| {
                let media = media.clone();
                bar.child(
                    bar_button(
                        "carousel-save",
                        Icon::Archive,
                        cx.tr("Save as… to a folder you pick"),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| Self::save_media_as(&media, cx))),
                )
            })
            .children(going_to.map(|(id, sent_at, chats)| {
                bar_button("carousel-go", Icon::Chats, cx.tr("Go to message")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.close_carousel(cx);
                        this.go_to(id.clone(), sent_at, chats.clone(), cx);
                    }),
                )
            }))
            .when(media.fetch.kind == ContentKind::Photo, |bar| {
                let geometry = zoom::Geometry::of(&media, stage_viewport(carousel, window));
                let percent = (carousel.zoom.scale * 100.0).round() as i32;
                bar.child(
                    bar_button("carousel-zoom-out", Icon::Minus, cx.tr("Zoom out")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(carousel) = this.carousel.as_mut() {
                                carousel.zoom = zoom::stepped(carousel.zoom, -2.0, geometry);
                                cx.notify();
                            }
                        }),
                    ),
                )
                .child(
                    Button::new("carousel-zoom-reset")
                        .label(format!("{percent}%"))
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Reset zoom"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(carousel) = this.carousel.as_mut() {
                                carousel.zoom = Zoom::default();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    bar_button("carousel-zoom-in", Icon::Plus, cx.tr("Zoom in")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(carousel) = this.carousel.as_mut() {
                                carousel.zoom = zoom::stepped(carousel.zoom, 2.0, geometry);
                                cx.notify();
                            }
                        }),
                    ),
                )
            })
            .child(
                bar_button("carousel-close", Icon::Close, cx.tr("Close (Esc)"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_carousel(cx))),
            )
    }

    /// What shows, as large as the stage allows, sliding in from the side
    /// it came from, between the buttons to step to its neighbors.
    fn carousel_stage(
        &self,
        carousel: &Carousel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let media = carousel.current();
        let id = SharedString::from(format!("carousel-{}", media.fetch.message_id));
        let content = match carousel.player() {
            Some(player) => div()
                .size_full()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(player.clone()),
            None => self.still(carousel, media, window, cx),
        };
        let content = content.id(id.clone()).on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if let Some(carousel) = this.carousel.as_mut() {
                    carousel.menu = Some(event.position);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let content = match carousel.moved {
            // Opening shows at once, sharp when preloaded: the
            // fade-in held a ready picture at partial opacity
            // for its whole run, which read as a slow open.
            Moved::Opened => content.into_any_element(),
            Moved::Older => slide_in(id, content, -SLIDE).into_any_element(),
            Moved::Newer => slide_in(id, content, SLIDE).into_any_element(),
        };
        div()
            .id("carousel-stage")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .px(px(SIDE))
            // A click beside what shows closes it, as on the dimmed window
            // a photo used to open over.
            .on_click(cx.listener(|this, _, _, cx| this.close_carousel(cx)))
            .child(content)
            .child(side_button(carousel, Toward::Older, cx))
            .child(side_button(carousel, Toward::Newer, cx))
    }

    /// A photo, or a video's still while it downloads or its player comes.
    fn still(
        &self,
        carousel: &Carousel,
        media: &MediaView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = *cx.theme();
        let video = media.fetch.kind == ContentKind::Video;
        let file = on_disk(media).or_else(|| self.log.read(cx).saved_file(&media.fetch));
        // A download WhatsApp refused stands failed: the view
        // says so over the preview instead of loading forever.
        let failure = file
            .is_none()
            .then(|| self.log.read(cx).download_failure(&media.fetch.message_id))
            .flatten();
        let on_disk = file.is_some();
        let source: Option<ImageSource> = match file {
            Some(file) if !video => Some(file.into()),
            _ => media
                .poster
                .clone()
                .filter(|poster| poster.exists())
                .map(Into::into)
                .or_else(|| media.preview.clone().map(Into::into)),
        };
        let geometry = zoom::Geometry::of(media, stage_viewport(carousel, window));
        if failure.is_none()
            && let (Some(source), false) = (&source, video)
        {
            return zoom::photo(source.clone(), carousel.zoom, geometry, cx);
        }
        let frame = div()
            .relative()
            .w(px(geometry.fit.x))
            .h(px(geometry.fit.y))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_center();
        let frame = match source {
            Some(source) => frame.child(
                pictures(PictureSize::Full).size_full().child(
                    img(source)
                        .size_full()
                        .rounded(px(8.0))
                        .object_fit(ObjectFit::Contain),
                ),
            ),
            None => frame.child(
                svg()
                    .path(if video { Icon::Video } else { Icon::Camera }.path())
                    .size(px(40.0))
                    .text_color(rgb(theme.muted)),
            ),
        };
        // A refused file says so over its preview, with the
        // Retry press right there (fix275): only that press
        // re-asks, so an expired file never loops — it rests
        // failed until pressed, and a gone one stays gone
        // (`download_press` refuses it). Anything else not on
        // disk is downloading: the pill names it, with how far
        // along when the size is known.
        match failure {
            Some(error) => {
                let retry_media = media.clone();
                frame.child(
                    div()
                        .absolute()
                        .left_3()
                        .right_3()
                        .bottom_3()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(theme.deep))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_center()
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(refusal_message(&error))),
                        )
                        .child(
                            Button::new("carousel-download-retry")
                                .label(cx.tr("Retry download"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(carousel) = this.carousel.as_mut() {
                                        carousel
                                            .download_asked
                                            .remove(&retry_media.fetch.message_id);
                                        carousel.failed_shown.remove(&retry_media.fetch.message_id);
                                    }
                                    let fetch = retry_media.fetch.clone();
                                    this.log.update(cx, |log, cx| log.download_press(fetch, cx));
                                    cx.notify();
                                })),
                        ),
                )
            }
            None if !on_disk => {
                let progress = self
                    .log
                    .read(cx)
                    .downloads()
                    .get(&media.fetch.message_id)
                    .filter(|download| download.size > 0)
                    .map(|download| {
                        format!(
                            " {}%",
                            download.received.saturating_mul(100) / download.size
                        )
                    })
                    .unwrap_or_default();
                frame.child(
                    div()
                        .absolute()
                        .bottom_3()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(rgb(theme.deep))
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(format!("{}{progress}", cx.tr("Downloading…"))),
                )
            }
            // On disk: a video waits here for its player.
            None => frame.when(video, |frame| {
                frame.child(
                    div()
                        .absolute()
                        .bottom_3()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(rgb(theme.deep))
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("Loading…")),
                )
            }),
        }
    }

    /// Copy image and Save as, where a right click on what shows landed.
    fn carousel_menu(carousel: &Carousel, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = carousel.menu?;
        let media = carousel.current().clone();
        let view = cx.weak_entity();
        let mut menu = Menu::new();
        if media.fetch.kind == ContentKind::Photo {
            let (copying, copying_media) = (view.clone(), media.clone());
            menu = menu.action(Icon::Copy, cx.tr("Copy image"), move |_, cx| {
                let _ = copying.update(cx, |this, cx| {
                    close_menu(this);
                    this.copy_media_image(&copying_media, cx);
                });
            });
            let (editing, editing_media) = (view.clone(), media.clone());
            menu = menu.action(Icon::Edit, cx.tr("Edit"), move |window, cx| {
                let _ = editing.update(cx, |this, cx| {
                    close_menu(this);
                    this.edit_photo(&editing_media, false, window, cx);
                });
            });
            // One Edit row (fix270), as in the bubble menu:
            // the editor preview bar offers Send when done.
        }
        let (showing, shown) = (view.clone(), media.clone());
        menu = menu.action(Icon::Archive, cx.tr("Show in folder"), move |_, cx| {
            let _ = showing.update(cx, |this, cx| {
                close_menu(this);
                this.show_media_in_folder(&shown, cx);
            });
        });
        let (opening, opened) = (view.clone(), media.clone());
        menu = menu.action(Icon::PopOut, cx.tr("Open in other app"), move |_, cx| {
            let _ = opening.update(cx, |this, cx| {
                close_menu(this);
                this.open_media_external(&opened, cx);
            });
        });
        if !media.fetch.view_once && media.file.as_deref().is_some_and(std::path::Path::exists) {
            let (renaming, renamed) = (view.clone(), media.clone());
            menu = menu.action(Icon::Edit, cx.tr("Rename file"), move |_, cx| {
                let _ = renaming.update(cx, |this, cx| {
                    close_menu(this);
                    this.ask_to_rename(renamed.clone(), cx);
                });
            });
        }
        let saving = view.clone();
        let menu = menu
            .action(
                Icon::Archive,
                cx.tr("Save as… to a folder you pick"),
                move |_, cx| {
                    let _ = saving.update(cx, |this, cx| {
                        close_menu(this);
                        Self::save_media_as(&media, cx);
                    });
                },
            )
            .on_dismiss(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    close_menu(this);
                    cx.notify();
                });
            });
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(menu),
            )
            // Over the viewer itself (priority 3).
            .with_priority(4)
            .into_any_element(),
        )
    }
}

/// What the carousel says when `error` stopped a download:
/// WhatsApp refusing the file is named as such, with the way
/// out; any other failure is said plainly.
pub(super) fn refusal_message(error: &str) -> &'static str {
    let lower = error.to_lowercase();
    if lower.contains("refused")
        || lower.contains("every media host")
        || lower.contains("expired")
        || lower.contains("upload it again")
        || lower.contains("re-upload")
    {
        "WhatsApp refused this file. Ask the sender to send it again."
    } else {
        "This file could not be downloaded. Retry from Downloads."
    }
}

fn close_menu(view: &mut ConversationView) {
    if let Some(carousel) = view.carousel.as_mut() {
        carousel.menu = None;
    }
}

/// `media`'s file, when it is on disk.
fn on_disk(media: &MediaView) -> Option<PathBuf> {
    media.file.clone().filter(|file| file.exists())
}

fn bar_button(id: &'static str, icon: Icon, tooltip: &'static str) -> Button {
    Button::new(id)
        .icon(icon)
        .variant(ButtonVariant::Ghost)
        .round()
        .tooltip(tooltip)
}

/// The button stepping `toward` a neighbor, at its side of the stage;
/// nothing at the end of the chat's photos and videos.
fn side_button(carousel: &Carousel, toward: Toward, cx: &mut Context<ConversationView>) -> Div {
    let theme = *cx.theme();
    let (id, icon, tooltip) = match toward {
        Toward::Older => ("carousel-older", Icon::ChevronLeft, "Previous (\u{2190})"),
        Toward::Newer => ("carousel-newer", Icon::ChevronRight, "Next (\u{2192})"),
    };
    let can = carousel.can_step(toward);
    let side = div().absolute().top_0().bottom_0().flex().items_center();
    let side = match toward {
        Toward::Older => side.left_4(),
        Toward::Newer => side.right_4(),
    };
    // Always shown (dim at the ends), big accent disc over the
    // photo, occluding so the stage's click-to-close and the
    // photo's drag never take the press.
    side.child(
        div()
            .id(id)
            .size(px(48.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(theme.accent))
            .border_1()
            .border_color(rgb(theme.accent_ink))
            .opacity(if can { 1.0 } else { 0.35 })
            .when(can, |button| button.cursor_pointer())
            .occlude()
            .tooltip(natizap_ui::Tooltip::text(cx.tr(tooltip)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if can {
                    this.step_carousel(toward, cx);
                }
            }))
            .child(
                svg()
                    .path(icon.path())
                    .size(px(26.0))
                    .text_color(rgb(theme.accent_ink)),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::refusal_message;

    #[test]
    fn a_refusal_is_named_as_whatsapps() {
        assert!(
            refusal_message("every media host refused the file").starts_with("WhatsApp refused")
        );
        assert!(refusal_message("the link expired").starts_with("WhatsApp refused"));
        assert_eq!(
            refusal_message("the download stalled"),
            "This file could not be downloaded. Retry from Downloads."
        );
    }
}
