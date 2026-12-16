//! Settings → Status: the status saver — auto-saving favourite
//! contacts' statuses, who the favourites are, and where the copies
//! go. The saved copies themselves are in the Status place's gallery.

use gpui::prelude::*;
use gpui::{Context, Entity, FontWeight, SharedString, Window, div, px, rgb};
use natizap_protocol::ChatId;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Switch, TextInput, Tr as _, fill};

use crate::book::StatusBook;

/// Most chooser rows built at once: building a row (and its
/// button) for every known contact made opening the droplist
/// hang; the rest are a search away, and a footer says so.
const MAX_CHOOSING_ROWS: usize = 100;

/// The Status settings page.
pub struct StatusSettings {
    book: Entity<StatusBook>,
    /// The droplist of contacts to choose favourites from is open.
    choosing: bool,
    /// Who can be chosen, named, as they were when the droplist
    /// opened, each with its lowercased search key made once;
    /// reading every name again on each keystroke of the search
    /// would walk the day's posts for each of them, and
    /// lowercasing every name again would redo that work too.
    candidates: Vec<(ChatId, SharedString, String)>,
    search: Entity<TextInput>,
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
        let search = cx.new(|cx| TextInput::new("Search contacts", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            book,
            choosing: false,
            candidates: Vec::new(),
            search,
        }
    }

    /// Opens or closes the droplist, taking a fresh list of who
    /// can be chosen, by name, each time it opens.
    fn toggle_choosing(&mut self, cx: &mut Context<Self>) {
        self.choosing = !self.choosing;
        if self.choosing {
            let mut candidates: Vec<(ChatId, SharedString, String)> = self
                .book
                .read(cx)
                .known_people_titled()
                .into_iter()
                .map(|(chat, title)| {
                    let key = title.to_lowercase();
                    (chat, title, key)
                })
                .collect();
            candidates.sort_by(|(_, _, a), (_, _, b)| a.cmp(b));
            self.candidates = candidates;
        }
        cx.notify();
    }
}

impl Render for StatusSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // This page is the status saver whole; while the owner's
        // remote switch disables saving statuses it shows
        // nothing (and the settings list leaves the page out).
        if !natizap_ui::status_download_enabled() {
            return div().into_any_element();
        }
        let theme = *cx.theme();
        let (on, favourites, saved, folder) = {
            let book = self.book.read(cx);
            (
                book.auto_save(),
                book.favourite_choices(),
                book.saved_statuses().len(),
                book.saver_folder(cx).display().to_string(),
            )
        };
        let chosen: Vec<ChatId> = favourites.iter().map(|(chat, _)| chat.clone()).collect();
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
            .child(note(
                cx.tr("Saved copies stay after expiry. Not marked seen.")
                    .to_owned(),
            ))
            .child(note(fill(
                cx.tr("{count} saved in {folder}"),
                &[("folder", &folder), ("count", &saved.to_string())],
            )))
            .child(
                div()
                    .pt_2()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Favourite contacts")),
            )
            // Adding and removing favourites is the droplist's job:
            // one press opens it, each contact in it is starred or
            // unstarred there, and it stays open for the next one.
            .child(
                Button::new("choose-favourite-contacts")
                    .icon(if self.choosing {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    })
                    .label(format!(
                        "{} · {}",
                        cx.tr("Choose contacts"),
                        favourites.len()
                    ))
                    .variant(ButtonVariant::Secondary)
                    .selected(self.choosing)
                    .on_click(cx.listener(|settings, _, _, cx| settings.toggle_choosing(cx))),
            );
        if self.choosing {
            page = page.child(self.choosing_list(&chosen, cx));
        }
        if favourites.is_empty() {
            page = page.child(note(
                cx.tr("Choose contacts above to add favourites").to_owned(),
            ));
        } else {
            page = page.child(note(
                cx.tr("Auto-download chooses which favourites save on their own.")
                    .to_owned(),
            ));
        }
        for (chat, auto_save) in favourites {
            let title = self.book.read(cx).title(&chat);
            let toggle_chat = chat.clone();
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("Auto-download")),
                    )
                    .child(
                        Switch::new(
                            SharedString::from(format!("favourite-autodownload-{}", chat.as_str())),
                            auto_save,
                        )
                        .on_toggle({
                            let view = view.clone();
                            move |on, _, cx| {
                                let chat = toggle_chat.clone();
                                let _ = view.update(cx, |settings, cx| {
                                    settings.book.update(cx, |book, cx| {
                                        book.set_favourite_auto_save(&chat, on, cx);
                                    });
                                });
                            }
                        }),
                    ),
            );
        }
        page.into_any_element()
    }
}

impl StatusSettings {
    /// The open droplist: a search over the contacts known, then
    /// each of them with a star that adds or removes them as a
    /// favourite without closing the list.
    fn choosing_list(&self, chosen: &[ChatId], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = *cx.theme();
        let query = self.search.read(cx).text().trim().to_lowercase();
        // Count every match for the footer, but only keep the
        // first rows to build; the search key was lowercased
        // once when the droplist opened.
        let mut matching = 0usize;
        let mut shown: Vec<&(ChatId, SharedString, String)> = Vec::new();
        for candidate in &self.candidates {
            if query.is_empty() || candidate.2.contains(&query) {
                matching += 1;
                if shown.len() < MAX_CHOOSING_ROWS {
                    shown.push(candidate);
                }
            }
        }
        let mut list = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(rgb(theme.line))
            .child(self.search.clone());
        if shown.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No contacts match")),
            );
            return list;
        }
        let mut rows = div()
            .id("status-favourite-choices")
            .max_h(px(260.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (chat, title, _) in shown.iter().copied() {
            let chat = chat.clone();
            let title = title.clone();
            let favourite = chosen.contains(&chat);
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        Button::new(SharedString::from(format!(
                            "choose-favourite-{}",
                            chat.as_str()
                        )))
                        .icon(Icon::Star)
                        .label(cx.tr(if favourite { "Remove" } else { "Add" }))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .selected(favourite)
                        .on_click(cx.listener(
                            move |settings, _, _, cx| {
                                settings.book.update(cx, |book, cx| {
                                    book.set_favourite(&chat, !favourite, cx)
                                });
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        list = list.child(rows);
        if matching > MAX_CHOOSING_ROWS {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(fill(
                        cx.tr("Showing {shown} of {total} — search to narrow the list"),
                        &[
                            ("shown", &MAX_CHOOSING_ROWS.to_string()),
                            ("total", &matching.to_string()),
                        ],
                    )),
            );
        }
        list
    }
}
