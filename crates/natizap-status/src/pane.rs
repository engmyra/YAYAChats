//! The Status place: your own status first, then the people whose status
//! holds something unseen, then those whose status was all seen.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    AnyView, App, Context, Div, Entity, EventEmitter, FontWeight, MouseButton, MouseDownEvent,
    Pixels, Point, SharedString, Window, div, px, rgb,
};
use natizap_profiles::ProfilePictures;
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Menu, Tr as _, avatar, fill, status_ring};

use crate::book::StatusBook;
use crate::post::Poster;

/// Side of an avatar in the list.
const AVATAR: f32 = 44.0;

/// The user opened someone's status, or their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusOpened(pub ChatId);

/// The user wants to post a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostRequested;

/// A saved video is open in the gallery; the app answers with a
/// player through [`StatusPane::show_saved_player`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPlayRequested {
    /// The saved post, to hand the player back with.
    pub id: SharedString,
    pub file: std::path::PathBuf,
}

/// The list of status updates, in place of the chat list.
pub struct StatusPane {
    pub(crate) book: Entity<StatusBook>,
    pictures: Entity<ProfilePictures>,
    /// This account's address and name, for its own row.
    me: Option<(ChatId, SharedString)>,
    /// The row menu open: whose row, and where it was right-clicked.
    pub(crate) menu: Option<(ChatId, Point<Pixels>)>,
    /// The saved statuses gallery shows instead of the list.
    pub(crate) gallery: bool,
    /// The saved copy open in the gallery's viewer, by poster and id.
    pub(crate) viewing: Option<(ChatId, String)>,
    /// The player for the saved video open, by post id.
    pub(crate) saved_player: Option<(String, AnyView)>,
    /// The saved copy a player was asked for, so it is asked once.
    pub(crate) asked_saved: Option<String>,
    /// The tile menu open: which copy, and where it was right-clicked.
    pub(crate) tile_menu: Option<(crate::saver::SavedStatus, Point<Pixels>)>,
}

impl std::fmt::Debug for StatusPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusPane").finish_non_exhaustive()
    }
}

impl EventEmitter<StatusOpened> for StatusPane {}
impl EventEmitter<PostRequested> for StatusPane {}
impl EventEmitter<SavedPlayRequested> for StatusPane {}

impl StatusPane {
    /// Lists `book`'s status updates; `me` is this account's address and
    /// name, once linked.
    pub fn new(
        book: Entity<StatusBook>,
        pictures: Entity<ProfilePictures>,
        me: Option<(ChatId, SharedString)>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self {
            book,
            pictures,
            me,
            menu: None,
            gallery: false,
            viewing: None,
            saved_player: None,
            asked_saved: None,
            tile_menu: None,
        }
    }

    fn row(
        &self,
        poster: &Poster,
        title: SharedString,
        unseen: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&poster.poster, cx));
        let chat = poster.poster.clone();
        let menu_chat = poster.poster.clone();
        let favourite = self.book.read(cx).is_favourite(&poster.poster);
        let count = poster.posts.len();
        let detail = if count > 1 {
            fill(
                cx.tr("{when} · {count} updates"),
                &[
                    ("when", &when(poster.latest(), cx)),
                    ("count", &count.to_string()),
                ],
            )
        } else {
            when(poster.latest(), cx)
        };
        div()
            .id(SharedString::from(format!(
                "status-{}",
                poster.poster.as_str()
            )))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(StatusOpened(chat.clone()))))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |pane, event: &MouseDownEvent, _, cx| {
                    pane.menu = Some((menu_chat.clone(), event.position));
                    cx.notify();
                }),
            )
            .child(status_ring(
                avatar(poster.poster.as_str(), &title, picture, px(AVATAR)),
                Some(unseen),
                theme,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    ),
            )
            .children(self.favourite_button(&poster.poster, favourite, cx))
    }

    /// The star on a row: lit for a saver favourite, plain otherwise;
    /// a press adds or removes them without opening the status.
    /// Hidden while the owner's remote switch disables saving
    /// statuses, as every other saver surface is.
    fn favourite_button(
        &self,
        chat: &ChatId,
        favourite: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !natizap_ui::status_download_enabled() {
            return None;
        }
        let chat = chat.clone();
        // The press is the star's own: it must not reach the row,
        // whose click opens the status.
        Some(
            div()
                .id(SharedString::from(format!(
                    "status-favourite-wrap-{}",
                    chat.as_str()
                )))
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Button::new(SharedString::from(format!(
                        "status-favourite-{}",
                        chat.as_str()
                    )))
                    .icon(Icon::Star)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(favourite)
                    .tooltip(cx.tr(if favourite {
                        "Remove from status saver favourites"
                    } else {
                        "Add to status saver favourites"
                    }))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.book
                            .update(cx, |book, cx| book.set_favourite(&chat, !favourite, cx));
                        cx.notify();
                    })),
                ),
        )
    }

    /// A favourite with no status today: still shown, so the list
    /// can be seen and trimmed here, not only in the settings.
    fn favourite_row(&self, chat: &ChatId, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let title = self.book.read(cx).title(chat);
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(chat, cx));
        div()
            .id(SharedString::from(format!(
                "status-favourite-row-{}",
                chat.as_str()
            )))
            .mx_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .child(status_ring(
                avatar(chat.as_str(), &title, picture, px(AVATAR)),
                None,
                theme,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("No status today")),
                    ),
            )
            .children(self.favourite_button(chat, true, cx))
    }

    /// The menu a right click on a poster's row opens: favourite
    /// them for the saver, or keep copies of their statuses now.
    fn row_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !natizap_ui::status_download_enabled() {
            return None;
        }
        let (chat, at) = self.menu.clone()?;
        let book = self.book.read(cx);
        let favourite = book.is_favourite(&chat);
        let posts: Vec<_> = book
            .others()
            .into_iter()
            .find(|poster| poster.poster == chat)
            .map(|poster| poster.posts)
            .unwrap_or_default();
        let view = cx.weak_entity();
        let menu = Menu::new()
            .on_dismiss({
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.menu = None;
                        cx.notify();
                    });
                }
            })
            .action(
                Icon::Star,
                if favourite {
                    cx.tr("Remove from status saver favourites")
                } else {
                    cx.tr("Add to status saver favourites")
                },
                {
                    let view = view.clone();
                    let chat = chat.clone();
                    move |_, cx| {
                        let _ = view.update(cx, |pane, cx| {
                            pane.menu = None;
                            pane.book
                                .update(cx, |book, cx| book.set_favourite(&chat, !favourite, cx));
                            cx.notify();
                        });
                    }
                },
            )
            .action(Icon::Download, cx.tr("Save their statuses now"), {
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.menu = None;
                        pane.book.update(cx, |book, cx| book.save_posts(&posts, cx));
                        cx.notify();
                    });
                }
            });
        Some(menu.at(at))
    }

    fn mine(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = *cx.theme();
        let (me, name) = self.me.clone()?;
        let mine = self.book.read(cx).mine();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&me, cx));
        let detail = mine.as_ref().map_or_else(
            || cx.tr("Tap to add a status update").to_owned(),
            |mine| when(mine.latest(), cx),
        );
        let posted = mine.is_some();
        Some(
            div()
                .id("status-mine")
                .mx_2()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .cursor_pointer()
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |_, _, _, cx| {
                    if posted {
                        cx.emit(StatusOpened(me.clone()));
                    } else {
                        cx.emit(PostRequested);
                    }
                }))
                .child(status_ring(
                    avatar(
                        self.me.as_ref().map_or("", |(me, _)| me.as_str()),
                        &name,
                        picture,
                        px(AVATAR),
                    ),
                    posted.then_some(false),
                    theme,
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(cx.tr("My status")),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(detail),
                        ),
                ),
        )
    }
}

impl Render for StatusPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let others = self.book.read(cx).others();
        let (unseen, seen): (Vec<Poster>, Vec<Poster>) =
            others.into_iter().partition(Poster::unseen);
        let rows = |posters: &[Poster], unseen: bool, pane: &Self, cx: &mut Context<Self>| {
            posters
                .iter()
                .map(|poster| {
                    let title = pane.book.read(cx).title(&poster.poster);
                    pane.row(poster, title, unseen, cx).into_any_element()
                })
                .collect::<Vec<_>>()
        };
        let recent = rows(&unseen, true, self, cx);
        let viewed = rows(&seen, false, self, cx);
        // Favourites with nothing posted today would otherwise be
        // invisible here; those with a post already show above.
        // Saver favourites are not listed while the owner's
        // remote switch disables saving statuses.
        let idle_favourites: Vec<_> = if natizap_ui::status_download_enabled() {
            self.book.read(cx).favourites()
        } else {
            Vec::new()
        }
        .into_iter()
        .filter(|chat| {
            !unseen
                .iter()
                .chain(&seen)
                .any(|poster| poster.poster == *chat)
        })
        .map(|chat| self.favourite_row(&chat, cx).into_any_element())
        .collect();
        let empty = recent.is_empty() && viewed.is_empty();
        // The saved copies' gallery is hidden while the owner's
        // remote switch disables saving statuses, even if it was
        // open when the switch went off.
        if self.gallery && natizap_ui::status_download_enabled() {
            return self.gallery_view(window, cx).into_any_element();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_5()
                    .pt_4()
                    .pb_2()
                    .child(
                        div()
                            .flex_1()
                            .font_family(DISPLAY_FONT)
                            .text_size(px(24.0))
                            .font_weight(FontWeight::BOLD)
                            .child(cx.tr("Status")),
                    )
                    .children(natizap_ui::status_download_enabled().then(|| {
                        Button::new("saved-statuses")
                            .icon(Icon::Archive)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .selected(self.gallery)
                            .tooltip(cx.tr("Saved statuses"))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.gallery = !pane.gallery;
                                pane.viewing = None;
                                pane.saved_player = None;
                                pane.asked_saved = None;
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("post-status")
                            .icon(Icon::Plus)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Add status"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PostRequested))),
                    ),
            )
            .child(
                div()
                    .id("status-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_3()
                    .children(self.mine(cx))
                    .when(!idle_favourites.is_empty(), |list| {
                        list.child(heading(cx.tr("Favourite contacts"), theme))
                            .children(idle_favourites)
                    })
                    .when(!recent.is_empty(), |list| {
                        list.child(heading(cx.tr("Recent updates"), theme))
                            .children(recent)
                    })
                    .when(!viewed.is_empty(), |list| {
                        list.child(heading(cx.tr("Viewed updates"), theme))
                            .children(viewed)
                    })
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_5()
                                .pt_6()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(
                                    cx.tr("No status updates from your contacts in the last day."),
                                ),
                        )
                    }),
            )
            .children(self.row_menu(cx))
            .into_any_element()
    }
}

fn heading(label: &'static str, theme: Theme) -> Div {
    div()
        .px_5()
        .pt_4()
        .pb_1()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.muted))
        .child(label)
}

/// When a post went up: the time today, else "Yesterday" and the time.
pub(crate) fn when(sent_at: i64, cx: &App) -> String {
    let Some(sent) = Local.timestamp_opt(sent_at, 0).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    if sent.date_naive() == today {
        fill(
            cx.tr("Today, {time}"),
            &[("time", &sent.format("%H:%M").to_string())],
        )
    } else {
        fill(
            cx.tr("Yesterday, {time}"),
            &[("time", &sent.format("%H:%M").to_string())],
        )
    }
}
