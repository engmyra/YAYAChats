//! Settings → Status: the status saver — auto-saving favourite
//! contacts' statuses, who the favourites are, and where the copies
//! go. The saved copies themselves are in the Status place's gallery.

use gpui::prelude::*;
use gpui::{Context, Entity, FontWeight, Window, div, px, rgb};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Switch, Tr as _, fill};

use crate::book::StatusBook;

/// The Status settings page.
pub struct StatusSettings {
    book: Entity<StatusBook>,
}

impl std::fmt::Debug for StatusSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusSettings").finish_non_exhaustive()
    }
}

impl StatusSettings {
    /// Shows the status saver settings of `book`.
    pub fn new(book: Entity<StatusBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        Self { book }
    }
}

impl Render for StatusSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let (on, favourites, saved, folder) = {
            let book = self.book.read(cx);
            (
                book.auto_save(),
                book.favourites(),
                book.saved_statuses().len(),
                book.saver_folder(cx).display().to_string(),
            )
        };
        let view = cx.weak_entity();
        let note = |text: String| {
            div()
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let mut page = div()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.5))
                            .child(cx.tr("Save favourite contacts' statuses automatically")),
                    )
                    .child(Switch::new("status-autosave", on).on_toggle({
                        let view = view.clone();
                        move |on, _, cx| {
                            let _ = view.update(cx, |settings, cx| {
                                settings
                                    .book
                                    .update(cx, |book, cx| book.set_auto_save(on, cx));
                            });
                        }
                    })),
            )
            .child(note(cx.tr(
                "Status photos and videos already download in the background; saving only copies the file into your download folder, under your number, the contact's name, Status and the date. It does not mark a status as seen — only watching it does. A saved copy stays after the status expires (24 hours) or is deleted. Only statuses WhatsApp sends this account can be saved.",
            ).to_owned()))
            .child(note(fill(
                cx.tr("Copies go to {folder}. {count} saved so far; see them in the Status place's Saved statuses gallery."),
                &[("folder", &folder), ("count", &saved.to_string())],
            )))
            .child(
                div()
                    .pt_2()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Favourite contacts")),
            );
        if favourites.is_empty() {
            page = page.child(note(
                cx.tr("None yet. Right-click a person in the Status list to add them.")
                    .to_owned(),
            ));
        }
        for chat in favourites {
            let title = self.book.read(cx).title(&chat);
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        Button::new(gpui::SharedString::from(format!(
                            "unfavourite-{}",
                            chat.as_str()
                        )))
                        .icon(Icon::Trash)
                        .label(cx.tr("Remove"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(
                            move |settings, _, _, cx| {
                                settings
                                    .book
                                    .update(cx, |book, cx| book.set_favourite(&chat, false, cx));
                            },
                        )),
                    ),
            );
        }
        page
    }
}
