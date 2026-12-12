//! The saved statuses gallery, in place of the status list: a grid
//! of the copies kept in the download folder, newest first. A copy
//! opens in a viewer over the window — kept copies stay after the
//! status itself expires or is deleted — and can be shown in its
//! folder or deleted from there and from its tile's right click.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, Context, FontWeight, MouseButton, ObjectFit, SharedString, Window,
    anchored, deferred, div, img, point, px, rgb, svg,
};
use natizap_protocol::ContentKind;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT};
use natizap_ui::{Button, ButtonVariant, Icon, Menu, PictureSize, Tr as _, pictures};

use crate::pane::{SavedPlayRequested, StatusPane};
use crate::saver::SavedStatus;

/// Side of a tile's thumbnail.
const TILE: f32 = 104.0;

impl StatusPane {
    /// Plays `player`, the app's answer to a [`SavedPlayRequested`],
    /// if its saved copy is still open.
    pub fn show_saved_player(&mut self, id: &str, player: AnyView, cx: &mut Context<Self>) {
        if self
            .viewing
            .as_ref()
            .is_some_and(|(_, viewing)| viewing == id)
        {
            self.saved_player = Some((id.to_owned(), player));
            cx.notify();
        }
    }

    pub(crate) fn gallery_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let saved = self.book.read(cx).saved_statuses();
        let tiles: Vec<AnyElement> = saved
            .iter()
            .map(|copy| self.tile(copy, cx).into_any_element())
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .pt_4()
                    .pb_2()
                    .gap_2()
                    .child(
                        Button::new("saved-back")
                            .icon(Icon::ChevronLeft)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Back to statuses"))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.gallery = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_family(DISPLAY_FONT)
                            .text_size(px(20.0))
                            .font_weight(FontWeight::BOLD)
                            .child(cx.tr("Saved statuses")),
                    ),
            )
            .child(
                div()
                    .px_5()
                    .pb_2()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "Copies kept in your download folder. They stay here after a status expires or is deleted.",
                    )),
            )
            .child(
                div()
                    .id("saved-grid")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_3()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .content_start()
                    .when(tiles.is_empty(), |grid| {
                        grid.child(
                            div()
                                .px_2()
                                .pt_4()
                                .text_size(px(13.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(
                                    "Nothing saved yet. Open a status and press Save, or right-click a person in the status list.",
                                )),
                        )
                    })
                    .children(tiles),
            )
            .children(self.tile_menu_view(cx))
            .children(self.saved_viewer(window, cx))
            .into_any_element()
    }

    fn tile(&self, copy: &SavedStatus, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let title = self.book.read(cx).title(&copy.poster);
        let key = (copy.poster.clone(), copy.id.clone());
        let open_key = key.clone();
        let menu_copy = copy.clone();
        let thumb: AnyElement = match copy.kind {
            ContentKind::Photo => pictures(PictureSize::Inline)
                .w(px(TILE))
                .h(px(TILE))
                .child(
                    img(copy.file.clone())
                        .w(px(TILE))
                        .h(px(TILE))
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
            _ => div()
                .w(px(TILE))
                .h(px(TILE))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme.raised))
                .child(
                    svg()
                        .path(Icon::Play.path())
                        .size(px(32.0))
                        .text_color(rgb(theme.muted)),
                )
                .into_any_element(),
        };
        div()
            .id(SharedString::from(format!(
                "saved-{}-{}",
                copy.poster.as_str(),
                copy.id
            )))
            .w(px(TILE))
            .flex()
            .flex_col()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.viewing = Some(open_key.clone());
                pane.saved_player = None;
                pane.asked_saved = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |pane, event: &gpui::MouseDownEvent, _, cx| {
                    pane.menu = None;
                    pane.tile_menu = Some((menu_copy.clone(), event.position));
                    cx.notify();
                }),
            )
            .child(div().rounded_lg().overflow_hidden().child(thumb))
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(theme.muted))
                    .child(date_of(copy.sent_at)),
            )
    }

    /// The menu a right click on a tile opens.
    pub(crate) fn tile_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (copy, at) = self.tile_menu.clone()?;
        let view = cx.weak_entity();
        let dismiss = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |pane, cx| {
                    pane.tile_menu = None;
                    cx.notify();
                });
            }
        };
        let file = copy.file.clone();
        let menu = Menu::new()
            .on_dismiss(dismiss)
            .action(Icon::Archive, cx.tr("Show in folder"), {
                let view = view.clone();
                move |_, cx| {
                    cx.reveal_path(&file);
                    let _ = view.update(cx, |pane, cx| {
                        pane.tile_menu = None;
                        cx.notify();
                    });
                }
            })
            .danger(Icon::Trash, cx.tr("Delete saved copy"), {
                let view = view.clone();
                move |_, cx| {
                    let _ = view.update(cx, |pane, cx| {
                        pane.tile_menu = None;
                        pane.book
                            .update(cx, |book, cx| book.delete_saved(&copy, cx));
                        cx.notify();
                    });
                }
            });
        Some(menu.at(at).into_any_element())
    }

    /// The saved copy open over the window, with stepping between
    /// copies, its folder and deleting it.
    fn saved_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (poster, id) = self.viewing.clone()?;
        let saved = self.book.read(cx).saved_statuses();
        let at = saved
            .iter()
            .position(|copy| copy.poster == poster && copy.id == id)?;
        let copy = saved[at].clone();
        let theme = *cx.theme();
        let title = self.book.read(cx).title(&copy.poster);
        // A video asks the app for a player once, as the status
        // viewer does.
        if copy.kind == ContentKind::Video && self.asked_saved.as_deref() != Some(&copy.id) {
            self.asked_saved = Some(copy.id.clone());
            let (id, file) = (copy.id.clone(), copy.file.clone());
            cx.defer_in(window, move |_, _, cx| {
                cx.emit(SavedPlayRequested {
                    id: id.into(),
                    file,
                });
            });
        }
        let stage: AnyElement = match (&copy.kind, &self.saved_player) {
            (ContentKind::Video, Some((asked, player))) if asked == &copy.id => {
                div().size_full().child(player.clone()).into_any_element()
            }
            (ContentKind::Photo, _) => pictures(PictureSize::Full)
                .size_full()
                .child(
                    img(copy.file.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(Icon::Video.path())
                        .size(px(48.0))
                        .text_color(rgb(theme.muted)),
                )
                .into_any_element(),
        };
        let viewport = window.viewport_size();
        let (prev, next) = (
            at.checked_sub(1).map(|to| saved[to].clone()),
            saved.get(at + 1).cloned(),
        );
        let file = copy.file.clone();
        let delete = copy.clone();
        let layer = div()
            .id("saved-viewer")
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .flex_col()
            .bg(rgb(theme.deep))
            .text_color(rgb(theme.text))
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .pt_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().font_weight(FontWeight::MEDIUM).child(title))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(date_of(copy.sent_at)),
                            ),
                    )
                    .child(
                        Button::new("saved-show-folder")
                            .icon(Icon::Archive)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Show in folder"))
                            .on_click(move |_, _, cx| cx.reveal_path(&file)),
                    )
                    .child(
                        Button::new("saved-delete")
                            .icon(Icon::Trash)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Delete saved copy"))
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.viewing = None;
                                pane.saved_player = None;
                                pane.asked_saved = None;
                                pane.book
                                    .update(cx, |book, cx| book.delete_saved(&delete, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("saved-close")
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Close (Esc)"))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.viewing = None;
                                pane.saved_player = None;
                                pane.asked_saved = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        Button::new("saved-prev")
                            .icon(Icon::ChevronLeft)
                            .variant(ButtonVariant::Secondary)
                            .round()
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                if let Some(copy) = &prev {
                                    pane.viewing = Some((copy.poster.clone(), copy.id.clone()));
                                    pane.saved_player = None;
                                    pane.asked_saved = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(stage))
                    .child(
                        Button::new("saved-next")
                            .icon(Icon::ChevronRight)
                            .variant(ButtonVariant::Secondary)
                            .round()
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                if let Some(copy) = &next {
                                    pane.viewing = Some((copy.poster.clone(), copy.id.clone()));
                                    pane.saved_player = None;
                                    pane.asked_saved = None;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .children(
                copy.text
                    .clone()
                    .filter(|text| !text.trim().is_empty())
                    .map(|caption| {
                        div()
                            .pb_5()
                            .px_6()
                            .text_center()
                            .text_size(px(15.0))
                            .child(caption)
                    }),
            );
        Some(
            deferred(anchored().position(point(px(0.0), px(0.0))).child(layer))
                .with_priority(2)
                .into_any_element(),
        )
    }
}

/// When a saved status went up, as a date and time.
fn date_of(sent_at: i64) -> String {
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| sent.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
