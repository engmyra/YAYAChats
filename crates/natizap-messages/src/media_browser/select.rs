//! Choosing several things in the window together: checkboxes on
//! the tiles, document rows and link rows, a bar with the count,
//! and the batch actions — download the chosen files where
//! downloads live, save copies into a folder the user picks
//! (links go as a text file), or copy the chosen links. Adapted
//! from the all-chats browser's selection on all-updates-arabic,
//! for a chat's own media, links and docs.

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, Div, FontWeight, SharedString, WeakEntity, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon};

use super::render::INSET;
use super::{Cell, Line, MediaBatchChosen, MediaBrowser, Pick, Tab};

impl MediaBrowser {
    /// Whether items can be chosen on this tab: media, docs,
    /// links and recordings have batch actions; starred
    /// messages do not.
    pub(super) fn can_select(&self) -> bool {
        matches!(
            self.tab,
            Tab::Media | Tab::Docs | Tab::Links | Tab::Status | Tab::Recordings
        )
    }

    /// The picks on screen, top to bottom, as the search leaves
    /// them.
    fn visible_picks(&self) -> Vec<Pick> {
        let mut picks = Vec::new();
        for line in self.lines.iter() {
            match line {
                Line::Tiles(cells) => {
                    picks.extend(cells.iter().filter_map(|cell| match cell {
                        Cell::Tile(index) => Some(Pick::Media(*index)),
                        Cell::Month(_) => None,
                    }));
                }
                Line::Doc(index) => picks.push(Pick::Doc(*index)),
                Line::Link(index) => picks.push(Pick::Link(*index)),
                Line::Status(index) => picks.push(Pick::Status(*index)),
                Line::Recording(index) => picks.push(Pick::Recording(*index)),
                Line::Month(_) | Line::Starred(_) => {}
            }
        }
        picks
    }

    /// Starts or stops choosing; stopping forgets the selection.
    pub(super) fn toggle_selecting(&mut self, cx: &mut Context<Self>) {
        self.selecting = !self.selecting;
        if !self.selecting {
            self.selected.clear();
            self.select_anchor = None;
        }
        cx.notify();
    }

    /// Chooses or unchooses `pick`; with Shift, everything between
    /// the last chosen item and this one is chosen too.
    pub(super) fn toggle_pick(&mut self, pick: Pick, shift: bool, cx: &mut Context<Self>) {
        if shift
            && let Some(anchor) = self.select_anchor
            && anchor != pick
        {
            let visible = self.visible_picks();
            if let (Some(from), Some(to)) = (
                visible.iter().position(|seen| *seen == anchor),
                visible.iter().position(|seen| *seen == pick),
            ) {
                let (low, high) = if from < to { (from, to) } else { (to, from) };
                self.selected.extend(&visible[low..=high]);
                self.select_anchor = Some(pick);
                cx.notify();
                return;
            }
        }
        if !self.selected.remove(&pick) {
            self.selected.insert(pick);
        }
        self.select_anchor = Some(pick);
        cx.notify();
    }

    /// What is chosen, split into files, link addresses and how
    /// many recordings, each in shelf order (newest first) and
    /// each address once. Recordings are only counted: they
    /// have no download or save-as batch, only Remove selected.
    fn chosen(&self) -> (Vec<crate::items::MediaView>, Vec<SharedString>, usize) {
        let Some(library) = &self.library else {
            return (Vec::new(), Vec::new(), 0);
        };
        let mut picks: Vec<Pick> = self.selected.iter().copied().collect();
        picks.sort_by_key(|pick| match *pick {
            Pick::Media(index) => (0, index),
            Pick::Doc(index) => (1, index),
            Pick::Link(index) => (2, index),
            Pick::Status(index) => (3, index),
            Pick::Recording(index) => (4, index),
        });
        let mut items = Vec::new();
        let mut links: Vec<SharedString> = Vec::new();
        let mut recordings = 0;
        for pick in picks {
            match pick {
                Pick::Media(index) => {
                    if let Some(item) = library.media.get(index) {
                        items.push(item.media.clone());
                    }
                }
                Pick::Doc(index) => {
                    if let Some(item) = library.docs.get(index) {
                        items.push(item.media.clone());
                    }
                }
                Pick::Status(index) => {
                    // Never batch a status item while status
                    // downloading is disabled.
                    if natizap_ui::status_download_enabled()
                        && let Some(item) = library.status.get(index)
                    {
                        items.push(item.media.clone());
                    }
                }
                Pick::Link(index) => {
                    if let Some(link) = library.links.get(index)
                        && !links.contains(&link.target)
                    {
                        links.push(link.target.clone());
                    }
                }
                Pick::Recording(index) => {
                    if library
                        .recordings
                        .get(index)
                        .is_some_and(|recording| !recording.removed)
                    {
                        recordings += 1;
                    }
                }
            }
        }
        (items, links, recordings)
    }

    /// Hands the selection to the conversation: download the
    /// files, or save copies into a folder it asks for. The
    /// selection is spent either way.
    fn act_on_selected(&mut self, save_as: bool, cx: &mut Context<Self>) {
        let (items, links, _) = self.chosen();
        if items.is_empty() && links.is_empty() {
            return;
        }
        cx.emit(MediaBatchChosen {
            items,
            links,
            save_as,
        });
        self.toggle_selecting(cx);
    }

    fn copy_selected_links(&mut self, cx: &mut Context<Self>) {
        let (_, links, _) = self.chosen();
        if !links.is_empty() {
            let text = links
                .iter()
                .map(SharedString::as_ref)
                .collect::<Vec<_>>()
                .join("\n");
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// The bar over the items while choosing: how many, Select
    /// all, Clear, and the batch actions.
    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.selecting || !self.can_select() {
            return None;
        }
        let theme = *cx.theme();
        let (items, links, recordings) = self.chosen();
        let count = items.len() + links.len() + recordings;
        // In the all-chats browser the selection is this page
        // only — it is spent when the page or filters change —
        // and the bar says so, so a batch is never taken for
        // everything the filters hold.
        let summary: SharedString = match (count, self.global) {
            (0, true) => cx.tr("Select one or more on this page").into(),
            (0, false) => cx.tr("Select one or more").into(),
            (_, true) => format!("{count} {}", cx.tr("selected on this page")).into(),
            (_, false) => format!("{count} {}", cx.tr("selected")).into(),
        };
        let chip = |id: &'static str, label: SharedString, enabled: bool| {
            div()
                .id(id)
                .h(px(28.0))
                .px_3()
                .flex()
                .items_center()
                .gap_1p5()
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(px(13.0))
                .text_color(rgb(if enabled { theme.text } else { theme.muted }))
                .when(enabled, |chip| {
                    chip.cursor_pointer().hover(|chip| chip.bg(theme.hover))
                })
                .child(label)
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .px(px(INSET))
                .py_2()
                .border_b_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.raised))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(summary),
                )
                .child(div().flex_1())
                .child(
                    chip(
                        "select-all-visible",
                        cx.tr(if self.global {
                            "Select page"
                        } else {
                            "Select all"
                        })
                        .into(),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected.extend(this.visible_picks());
                        cx.notify();
                    })),
                )
                .child(
                    chip("select-clear", cx.tr("Clear").into(), count > 0).on_click(cx.listener(
                        |this, _, _, cx| {
                            if !this.selected.is_empty() {
                                this.selected.clear();
                                this.select_anchor = None;
                                cx.notify();
                            }
                        },
                    )),
                )
                .when(!items.is_empty(), |bar| {
                    bar.child(
                        chip("download-selected", cx.tr("Download selected").into(), true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act_on_selected(false, cx);
                            })),
                    )
                })
                .when(!items.is_empty() || !links.is_empty(), |bar| {
                    bar.child(
                        chip("save-selected", cx.tr("Save selected to…").into(), true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.act_on_selected(true, cx);
                            }),
                        ),
                    )
                })
                .when(!links.is_empty(), |bar| {
                    bar.child(
                        chip("copy-selected-links", cx.tr("Copy links").into(), true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.copy_selected_links(cx);
                            }),
                        ),
                    )
                })
                .when(!items.is_empty() || recordings > 0, |bar| {
                    bar.child(
                        chip("remove-selected", cx.tr("Remove selected").into(), true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.ask_remove_selected(cx);
                            }),
                        ),
                    )
                })
                .child(
                    Button::new("end-selecting")
                        .icon(Icon::Close)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Done"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_selecting(cx))),
                ),
        )
    }
}

/// The checkbox a tile or row carries while choosing.
pub(super) fn select_box(chosen: bool, theme: Theme) -> Div {
    div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .map(|box_| {
            if chosen {
                box_.bg(rgb(theme.accent))
                    .border_color(rgb(theme.accent))
                    .text_color(rgb(theme.accent_ink))
                    .child(svg().path(Icon::Check.path()).size(px(14.0)))
            } else {
                box_.bg(theme.scrim).border_color(rgb(theme.line))
            }
        })
}

/// Clicking while choosing toggles `pick` (Shift for a range);
/// returns whether the click was spent choosing.
pub(super) fn choose_click(
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    shift: bool,
    cx: &mut gpui::App,
) -> bool {
    let mut spent = false;
    let _ = browser.update(cx, |this, cx| {
        if this.selecting && this.can_select() {
            this.toggle_pick(pick, shift, cx);
            spent = true;
        }
    });
    spent
}
