//! A channel's photos and videos over the whole window, as a chat's
//! open in its carousel: the same bar of actions, stage, strip of
//! small pictures and zoom, walking the channel's media with the
//! arrow keys or the side buttons. A video plays on the app's player,
//! handed back through [`ChannelFeed::show_player`]; replying is the
//! one chat action with no channel meaning, so it is not offered.

use std::path::PathBuf;

use chrono::{Datelike as _, Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, Context, Div, EventEmitter, FocusHandle, Focusable as _, KeyDownEvent,
    Pixels, Point, ScrollHandle, Window, anchored, deferred, div, point, px, rgb,
};
use natizap_protocol::ContentKind;
use natizap_ui::i18n::month_name;
use natizap_ui::motion::fade_in;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonVariant, EditClosed, EditForward, EditSend, Icon, PhotoEdit, Tr as _, Vec2, Zoom,
    fill,
};

use crate::feed::ChannelFeed;
use crate::media::Then;
use crate::menu::{EditedPhotoSendRequested, post_text};
use crate::post_media::picture_ratio;
use crate::store::Post;

mod menu;
mod stage;

use stage::Geometry;

/// Height of the bar over the stage, as in the chat carousel.
const TOP_BAR: f32 = 56.0;
/// Room the side buttons take on each side of the stage.
const SIDE: f32 = 72.0;
/// Height the strip of small pictures takes under the stage.
const STRIP: f32 = 76.0;
/// Side of one small picture in the strip.
const TILE: f32 = 52.0;
/// How far an item slides in from the side it comes from.
const SLIDE: f32 = 80.0;
/// Pixels the wheel moves for one notch of zoom.
const NOTCH_PIXELS: f32 = 40.0;

/// Which way the viewer last moved, to slide the next item in from
/// that side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    Opened,
    Older,
    Newer,
}

/// The viewer over the open channel's photos and videos.
pub(crate) struct Viewer {
    /// The channel's picture posts, oldest first, as shown.
    ids: Vec<u64>,
    /// Where what shows sits among them.
    at: usize,
    moved: Moved,
    zoom: Zoom,
    dragging: Option<Point<Pixels>>,
    menu: Option<Point<Pixels>>,
    /// The video playing, by post, as the app handed it over.
    player: Option<(u64, AnyView)>,
    /// The video a player was last asked for, so it is asked once.
    asked: Option<u64>,
    focus: FocusHandle,
    strip: ScrollHandle,
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewer")
            .field("at", &self.at)
            .field("of", &self.ids.len())
            .finish_non_exhaustive()
    }
}

impl Viewer {
    fn current(&self) -> u64 {
        // `at` is kept inside `ids` by every move; the fallback is
        // a post that does not exist, which shows nothing.
        self.ids.get(self.at).copied().unwrap_or_default()
    }
}

/// The viewer landed on a downloaded video; the app answers with a
/// player through [`ChannelFeed::show_player`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPlayRequested {
    /// The post the video came in, to hand the player back with.
    pub server_id: u64,
    /// The downloaded file.
    pub file: PathBuf,
}

impl EventEmitter<ChannelPlayRequested> for ChannelFeed {}

impl ChannelFeed {
    /// Opens the viewer on post `server_id`, among the channel's
    /// photos and videos. Opening is a press, so what shows downloads
    /// even where the channel's rule waits for one.
    pub(crate) fn open_viewer(&mut self, server_id: u64, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .shown
            .iter()
            .filter(|post| picture_ratio(post).is_some())
            .map(|post| post.server_id)
            .collect();
        let Some(at) = ids.iter().position(|id| *id == server_id) else {
            return;
        };
        self.viewer = Some(Viewer {
            ids,
            at,
            moved: Moved::Opened,
            zoom: Zoom::default(),
            dragging: None,
            menu: None,
            player: None,
            asked: None,
            focus: cx.focus_handle(),
            strip: ScrollHandle::new(),
        });
        let place = self.strip_place(at, cx);
        if let Some(viewer) = &self.viewer {
            viewer.strip.scroll_to_item(place);
        }
        self.settle_viewer(cx);
        cx.notify();
    }

    /// Plays `player`, the app's answer to a [`ChannelPlayRequested`]
    /// for post `server_id`, if the viewer still shows it.
    pub fn show_player(&mut self, server_id: u64, player: AnyView, cx: &mut Context<Self>) {
        if let Some(viewer) = self.viewer.as_mut()
            && viewer.current() == server_id
        {
            viewer.player = Some((server_id, player));
            cx.notify();
        }
    }

    /// Opens post `server_id`'s photo in the editor, downloading it
    /// first if it is not here yet. A channel cannot be posted to from
    /// here, so Send and Forward on the edited copy ask which chats
    /// to send it to instead.
    pub(crate) fn edit_photo(
        &mut self,
        server_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let caption = self
            .shown
            .iter()
            .find(|post| post.server_id == server_id)
            .and_then(post_text);
        let file = self
            .book
            .read(cx)
            .file_of(server_id)
            .map(|path| path.to_owned());
        match file {
            Some(file) => self.open_editor(file, caption, window, cx),
            None => {
                self.book
                    .update(cx, |book, cx| book.download(server_id, Then::Keep, cx));
                cx.spawn_in(window, async move |this, cx| {
                    for _ in 0..240 {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        let opened = this.update_in(cx, |feed, window, cx| {
                            if feed.editing_photo.is_some() {
                                return true;
                            }
                            let file = feed
                                .book
                                .read(cx)
                                .file_of(server_id)
                                .map(|path| path.to_owned());
                            match file {
                                Some(file) => {
                                    feed.open_editor(file, caption.clone(), window, cx);
                                    true
                                }
                                None => false,
                            }
                        });
                        if !matches!(opened, Ok(false)) {
                            return;
                        }
                    }
                })
                .detach();
            }
        }
    }

    fn open_editor(
        &mut self,
        file: PathBuf,
        caption: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(viewer) = self.viewer.as_mut() {
            viewer.menu = None;
        }
        // Send is offered: it asks which chats, as Forward does,
        // because the channel itself cannot be posted to from here.
        let editor = cx.new(|cx| PhotoEdit::new(file, true, false, cx));
        for forward in [false, true] {
            let caption = caption.clone();
            if forward {
                cx.subscribe_in(
                    &editor,
                    window,
                    move |feed, _, send: &EditForward, _, cx| {
                        feed.editing_photo = None;
                        feed.close_viewer(cx);
                        cx.emit(EditedPhotoSendRequested {
                            file: send.0.clone(),
                            caption: caption.clone(),
                            forward,
                        });
                    },
                )
                .detach();
            } else {
                cx.subscribe_in(&editor, window, move |feed, _, send: &EditSend, _, cx| {
                    feed.editing_photo = None;
                    feed.close_viewer(cx);
                    cx.emit(EditedPhotoSendRequested {
                        file: send.0.clone(),
                        caption: caption.clone(),
                        forward,
                    });
                })
                .detach();
            }
        }
        cx.subscribe_in(&editor, window, |feed, _, _: &EditClosed, _, cx| {
            feed.editing_photo = None;
            cx.notify();
        })
        .detach();
        window.focus(&editor.focus_handle(cx), cx);
        self.editing_photo = Some(editor);
        cx.notify();
    }

    /// The editor's small centered panel over the window, when a
    /// photo is being edited.
    pub(crate) fn photo_editor_view(
        &self,
        window: &Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.editing_photo.clone()?;
        let viewport = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .w(viewport.width)
                        .h(viewport.height)
                        .overflow_hidden()
                        .occlude()
                        .child(editor),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    fn close_viewer(&mut self, cx: &mut Context<Self>) {
        if self.viewer.take().is_some() {
            cx.notify();
        }
    }

    /// Moves the viewer to the item at `at`, if it is another one.
    fn go_viewer(&mut self, at: usize, cx: &mut Context<Self>) {
        let place = self.strip_place(at, cx);
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        if at >= viewer.ids.len() || at == viewer.at {
            return;
        }
        viewer.moved = if at < viewer.at {
            Moved::Older
        } else {
            Moved::Newer
        };
        viewer.at = at;
        viewer.zoom = Zoom::default();
        viewer.dragging = None;
        viewer.menu = None;
        viewer.player = None;
        viewer.asked = None;
        viewer.strip.scroll_to_item(place);
        self.settle_viewer(cx);
        cx.notify();
    }

    /// Where a step `toward` lands: the nearest downloaded post
    /// that way. Not-downloaded posts between downloaded ones are
    /// skipped, never landed on: stepping onto one only showed
    /// its download banner between two pictures that open, as in
    /// the chat carousel. Downloading one stays an explicit press
    /// on its post in the feed, which opens it directly; what
    /// shows now may itself be not downloaded yet, opened that
    /// way. A pick from the all-chats media browser lands here on
    /// a downloaded post and steps from there.
    pub(super) fn next_downloaded(&self, toward: Moved, cx: &Context<Self>) -> Option<usize> {
        let viewer = self.viewer.as_ref()?;
        let book = self.book.read(cx);
        step_to(viewer.at, viewer.ids.len(), toward, |index| {
            book.file_of(viewer.ids[index]).is_some()
        })
    }

    /// Where the post at `at` sits on the strip, which keeps
    /// downloaded posts and what shows only: the downloaded posts
    /// before it.
    fn strip_place(&self, at: usize, cx: &Context<Self>) -> usize {
        let Some(viewer) = self.viewer.as_ref() else {
            return 0;
        };
        let book = self.book.read(cx);
        viewer.ids[..at.min(viewer.ids.len())]
            .iter()
            .filter(|server_id| book.file_of(**server_id).is_some())
            .count()
    }

    fn step_viewer(&mut self, toward: Moved, cx: &mut Context<Self>) {
        if let Some(at) = self.next_downloaded(toward, cx) {
            self.go_viewer(at, cx);
        }
    }

    /// Gets what the viewer shows ready: downloads it if it is not
    /// here (a failed download waits for the Download button, so a
    /// failure does not retry itself), and asks the app for a player
    /// once a video is.
    pub(crate) fn settle_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let server_id = viewer.current();
        let video = self
            .shown
            .iter()
            .find(|post| post.server_id == server_id)
            .is_some_and(|post| post.kind == Some(ContentKind::Video));
        let (file, busy, failed) = {
            let book = self.book.read(cx);
            (
                book.file_of(server_id).map(|path| path.to_owned()),
                book.downloading(server_id),
                book.download_failed(server_id),
            )
        };
        match file {
            Some(file) if video => {
                if viewer.asked != Some(server_id) {
                    viewer.asked = Some(server_id);
                    cx.emit(ChannelPlayRequested { server_id, file });
                }
            }
            None if !busy && !failed => {
                self.book
                    .update(cx, |book, cx| book.download(server_id, Then::Keep, cx));
            }
            _ => {}
        }
    }

    fn viewer_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "left" => self.step_viewer(Moved::Older, cx),
            "right" => self.step_viewer(Moved::Newer, cx),
            // Escape closes the menu, then unzooms, then closes.
            "escape" | "0" => {
                let Some(viewer) = self.viewer.as_mut() else {
                    return;
                };
                if viewer.menu.take().is_some() {
                    cx.notify();
                } else if viewer.zoom.zoomed() {
                    viewer.zoom = Zoom::default();
                    cx.notify();
                } else if event.keystroke.key == "escape" {
                    self.close_viewer(cx);
                } else {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The viewer over the whole window, when open.
    pub(crate) fn viewer_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = *cx.theme();
        let viewer = self.viewer.as_ref()?;
        if !viewer.focus.contains_focused(window, cx) {
            window.focus(&viewer.focus, cx);
        }
        let viewport = window.viewport_size();
        let layer = div()
            .id("channel-viewer")
            .track_focus(&viewer.focus)
            .on_key_down(cx.listener(|feed, event, _, cx| feed.viewer_key(event, cx)))
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .flex_col()
            .bg(rgb(theme.deep))
            .text_color(rgb(theme.text))
            .occlude()
            .child(self.viewer_bar(window, cx))
            .child(self.viewer_stage(window, cx))
            .child(self.viewer_strip(cx))
            .children(self.viewer_menu(cx));
        Some(
            deferred(
                anchored()
                    .position(point(px(0.0), px(0.0)))
                    .child(fade_in("channel-viewer-in", layer)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The post the viewer shows.
    fn viewer_post(&self) -> Option<&Post> {
        let server_id = self.viewer.as_ref()?.current();
        self.shown.iter().find(|post| post.server_id == server_id)
    }

    /// Where it is among the channel's media and when it was posted,
    /// then what can be done with it, as in the chat carousel.
    fn viewer_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let (Some(viewer), Some(post)) = (self.viewer.as_ref(), self.viewer_post()) else {
            return div();
        };
        let server_id = post.server_id;
        let photo = post.kind == Some(ContentKind::Photo);
        let (here, busy) = {
            let book = self.book.read(cx);
            (
                book.file_of(server_id).is_some(),
                book.downloading(server_id),
            )
        };
        let sent = Local
            .timestamp_opt(post.sent_at, 0)
            .single()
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
                ("at", &(viewer.at + 1).to_string()),
                ("total", &viewer.ids.len().to_string()),
            ],
        );
        let geometry = Geometry::of(post, window.viewport_size());
        let percent = (viewer.zoom.scale * 100.0).round() as i32;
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
                    .child(format!("{place}{sent}")),
            )
            .child(
                Button::new("viewer-forward")
                    .icon(Icon::Forward)
                    .label(cx.tr("Forward"))
                    .variant(ButtonVariant::Secondary)
                    .tooltip(cx.tr("Forward"))
                    .on_click(cx.listener(move |feed, _, _, cx| {
                        feed.close_viewer(cx);
                        feed.forward_post(server_id, false, cx);
                    })),
            )
            .when(photo, |bar| {
                bar.child(
                    bar_button("viewer-copy", Icon::Copy, cx.tr("Copy image")).on_click(
                        cx.listener(move |feed, _, _, cx| {
                            feed.book.update(cx, |book, cx| {
                                book.download(server_id, Then::CopyImage, cx);
                            });
                        }),
                    ),
                )
            })
            .when(photo, |bar| {
                bar.child(
                    bar_button("viewer-edit", Icon::Edit, cx.tr("Edit")).on_click(cx.listener(
                        move |feed, _, window, cx| {
                            feed.edit_photo(server_id, window, cx);
                        },
                    )),
                )
            })
            .when(!here && !busy, |bar| {
                bar.child(
                    bar_button("viewer-download", Icon::Download, cx.tr("Download")).on_click(
                        cx.listener(move |feed, _, _, cx| {
                            feed.book.update(cx, |book, cx| {
                                book.download(server_id, Then::Keep, cx);
                            });
                        }),
                    ),
                )
            })
            .child(
                bar_button("viewer-folder", Icon::Archive, cx.tr("Show in folder")).on_click(
                    cx.listener(move |feed, _, _, cx| {
                        feed.book.update(cx, |book, cx| {
                            book.download(server_id, Then::ShowInFolder, cx);
                        });
                    }),
                ),
            )
            .child(
                bar_button("viewer-open", Icon::PopOut, cx.tr("Open in other app")).on_click(
                    cx.listener(move |feed, _, _, cx| {
                        feed.book.update(cx, |book, cx| {
                            book.download(server_id, Then::Open, cx);
                        });
                    }),
                ),
            )
            .child(
                bar_button("viewer-save", Icon::Download, cx.tr("Save as…"))
                    .on_click(cx.listener(move |feed, _, _, cx| feed.save_media_as(server_id, cx))),
            )
            .when(photo, |bar| {
                bar.child(
                    bar_button("viewer-zoom-out", Icon::Minus, cx.tr("Zoom out")).on_click(
                        cx.listener(move |feed, _, _, cx| {
                            if let Some(viewer) = feed.viewer.as_mut() {
                                viewer.zoom = viewer.zoom.wheel(
                                    -2.0,
                                    Vec2::default(),
                                    geometry.fit,
                                    geometry.room,
                                );
                                cx.notify();
                            }
                        }),
                    ),
                )
                .child(
                    Button::new("viewer-zoom-reset")
                        .label(format!("{percent}%"))
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Reset zoom"))
                        .on_click(cx.listener(|feed, _, _, cx| {
                            if let Some(viewer) = feed.viewer.as_mut() {
                                viewer.zoom = Zoom::default();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    bar_button("viewer-zoom-in", Icon::Plus, cx.tr("Zoom in")).on_click(
                        cx.listener(move |feed, _, _, cx| {
                            if let Some(viewer) = feed.viewer.as_mut() {
                                viewer.zoom = viewer.zoom.wheel(
                                    2.0,
                                    Vec2::default(),
                                    geometry.fit,
                                    geometry.room,
                                );
                                cx.notify();
                            }
                        }),
                    ),
                )
            })
            .child(
                bar_button("viewer-close", Icon::Close, cx.tr("Close (Esc)"))
                    .on_click(cx.listener(|feed, _, _, cx| feed.close_viewer(cx))),
            )
    }
}

fn bar_button(id: &'static str, icon: Icon, tooltip: &'static str) -> Button {
    Button::new(id)
        .icon(icon)
        .variant(ButtonVariant::Ghost)
        .round()
        .tooltip(tooltip)
}

/// The index a step `toward` from `at` lands on: the nearest item
/// that way for which `downloaded` holds, skipping the rest, if
/// there is one.
fn step_to(
    at: usize,
    len: usize,
    toward: Moved,
    downloaded: impl Fn(usize) -> bool,
) -> Option<usize> {
    let step = |index: usize| match toward {
        Moved::Older => index.checked_sub(1),
        Moved::Newer => Some(index + 1).filter(|next| *next < len),
        Moved::Opened => None,
    };
    let mut index = step(at)?;
    while !downloaded(index) {
        index = step(index)?;
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::{Moved, step_to};

    #[test]
    fn stepping_skips_not_downloaded_posts_between_downloaded_ones() {
        // Oldest first: downloaded, missing, missing, downloaded.
        let downloaded = [true, false, false, true];
        let is_downloaded = |index: usize| downloaded[index];
        assert_eq!(step_to(0, 4, Moved::Newer, is_downloaded), Some(3));
        assert_eq!(step_to(3, 4, Moved::Older, is_downloaded), Some(0));
    }

    #[test]
    fn stepping_stops_when_only_not_downloaded_posts_remain() {
        let downloaded = [true, false, false];
        let is_downloaded = |index: usize| downloaded[index];
        assert_eq!(step_to(0, 3, Moved::Newer, is_downloaded), None);
        // What shows may itself be not downloaded, opened by an
        // explicit press: stepping away still finds downloaded.
        assert_eq!(step_to(2, 3, Moved::Older, is_downloaded), Some(0));
    }
}
