//! How the media, docs and links window is drawn.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Focusable as _, FontWeight, ObjectFit, SharedString, Stateful,
    WeakEntity, Window, div, img, list, px, rgb, svg,
};
use natizap_protocol::ContentKind;
use natizap_ui::Tr as _;
use natizap_ui::motion::rise_in_after;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tooltip, dialog};

use super::menu::{RIGHT, on_right_click};
use super::select::{choose_click, select_box};
use super::{
    BrowserClosed, COLUMNS, Cell, Entrance, Line, MediaBrowser, MediaChosen, MediaUse, Pick, Tab,
};
use crate::day::{month_heading, short_day};
use crate::items::MediaView;
use crate::library::{Library, RecordingFile, SharedLink, Shelved};

/// Lines that rise in one after another; the rest are off screen.
const ENTERING_LINES: usize = 16;
/// How far each line rises, in pixels.
const LINE_RISE: f32 = 10.0;
/// How much later each line starts rising than the one above.
const LINE_STAGGER: Duration = Duration::from_millis(28);

/// Side of a photo or video in the grid.
const TILE: f32 = 128.0;
/// Space between tiles.
const GAP: f32 = 6.0;
/// Padding inside the window.
pub(super) const INSET: f32 = 20.0;

impl Render for MediaBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        // The Recordings tab is hidden while the owner's remote
        // switch disables recording, and the Status tab while it
        // disables status downloading; a browser left open on
        // either falls back to Media rather than showing them,
        // and any status items chosen meanwhile are unchosen.
        if (self.tab == Tab::Recordings && !natizap_ui::recording_enabled())
            || (self.tab == Tab::Status && !natizap_ui::status_download_enabled())
        {
            self.tab = Tab::Media;
            self.arrange(cx);
        }
        if !natizap_ui::status_download_enabled()
            && self
                .selected
                .iter()
                .any(|pick| matches!(pick, Pick::Status(_)))
        {
            self.selected
                .retain(|pick| !matches!(pick, Pick::Status(_)));
            if self.selected.is_empty() {
                self.selecting = false;
                self.select_anchor = None;
            }
        }
        if !std::mem::replace(&mut self.focused, true) {
            window.focus(&self.search.focus_handle(cx), cx);
        }
        let viewport = window.viewport_size();
        #[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
        let grid = COLUMNS as f32 * TILE + (COLUMNS - 1) as f32 * GAP;
        let width = (grid + 2.0 * INSET).min(f32::from(viewport.width) * 0.94);
        let height = 720.0_f32.min(f32::from(viewport.height) * 0.88);
        let panel = div()
            .id("media-browser")
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            // Escape cancels choosing first; pressed again, it
            // reaches the dialog and closes the browser.
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.removing.is_some() {
                    // The remove question is answered no; the
                    // window under it stays.
                    cx.stop_propagation();
                    this.removing = None;
                    cx.notify();
                } else if event.keystroke.key == "escape" && this.contact_panel.is_some() {
                    cx.stop_propagation();
                    this.contact_panel = None;
                    cx.notify();
                } else if event.keystroke.key == "escape" && this.date_panel.is_some() {
                    cx.stop_propagation();
                    this.date_panel = None;
                    cx.notify();
                } else if event.keystroke.key == "escape" && this.selecting {
                    cx.stop_propagation();
                    this.toggle_selecting(cx);
                }
            }))
            .text_color(rgb(theme.text))
            .child(self.header(cx))
            .child(self.toolbar(cx))
            .children(self.filter_bar(cx))
            .children(self.selection_bar(cx))
            .child(self.body(cx));
        // The contacts droplist floats over the body; opening it
        // moves nothing under it.
        let panel = panel
            .children(self.contact_picker(cx))
            .children(self.date_picker_panel(cx))
            .children(self.menu(cx))
            .children(self.remove_dialog(cx));
        let browser = cx.weak_entity();
        dialog(
            window,
            panel,
            move |_, cx| {
                let _ = browser.update(cx, |_, cx| cx.emit(BrowserClosed));
            },
            theme,
        )
    }
}

impl MediaBrowser {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px(px(INSET))
            .pt_4()
            .pb_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(cx.tr("Media, links and docs")),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(if self.global {
                                cx.tr_text(&self.title).into()
                            } else {
                                self.title.clone()
                            }),
                    ),
            )
            .child(
                Button::new("close-media-browser")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Close"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(BrowserClosed))),
            )
    }

    /// The tabs, each with how many it holds, and the search field.
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .px(px(INSET))
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme.line))
            .children(
                Tab::ALL
                    .into_iter()
                    .filter(|tab| match tab {
                        // Recordings and Status are all-chats
                        // tabs, each hidden while its remote
                        // switch is off.
                        Tab::Recordings => self.global && natizap_ui::recording_enabled(),
                        Tab::Status => self.global && natizap_ui::status_download_enabled(),
                        _ => true,
                    })
                    .map(|tab| {
                        let on = tab == self.tab;
                        let label: SharedString = match self.tab_count(tab) {
                            Some(count) => format!("{} {}", cx.tr(tab.label()), count).into(),
                            None => cx.tr(tab.label()).into(),
                        };
                        div()
                            .id(tab.label())
                            .px_3()
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .map(|chip| {
                                if on {
                                    chip.bg(rgb(theme.accent))
                                        .border_color(rgb(theme.accent))
                                        .text_color(rgb(theme.accent_ink))
                                } else {
                                    chip.border_color(rgb(theme.line))
                                        .text_color(rgb(theme.muted))
                                        .hover(|chip| chip.text_color(rgb(theme.text)))
                                }
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_tab(tab, window, cx);
                            }))
                            .child(label)
                    }),
            )
            .when(self.can_select(), |bar| {
                bar.child(
                    div()
                        .id("toggle-selecting")
                        .px_3()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .border_1()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .map(|chip| {
                            if self.selecting {
                                chip.bg(rgb(theme.accent))
                                    .border_color(rgb(theme.accent))
                                    .text_color(rgb(theme.accent_ink))
                            } else {
                                chip.border_color(rgb(theme.line))
                                    .text_color(rgb(theme.muted))
                                    .hover(|chip| chip.text_color(rgb(theme.text)))
                            }
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_selecting(cx)))
                        .child(cx.tr("Select")),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .w(px(240.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(13.5))
                    .child(
                        svg()
                            .path(Icon::Search.path())
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
    }

    /// The chosen tab's items, or why there are none.
    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let Some(library) = self.library.clone() else {
            return notice(
                cx.tr(if self.global {
                    "Reading…"
                } else {
                    "Reading the chat…"
                }),
                theme,
            );
        };
        if self.loading && self.lines.is_empty() {
            return notice(cx.tr("Reading…"), theme);
        }
        if self.lines.is_empty() {
            let searching = !self.search.read(cx).text().trim().is_empty();
            return notice(
                cx.tr(match (searching, self.filtering(), self.tab) {
                    (_, true, _) => "Nothing matches the filters",
                    (true, _, _) => "Nothing matches the search",
                    (false, _, Tab::Media) => "No photos or videos yet",
                    (false, _, Tab::Docs) => "No documents yet",
                    (false, _, Tab::Links) => "No links yet",
                    (false, _, Tab::Status) => "No status photos or videos yet",
                    (false, _, Tab::Starred) => "No starred messages",
                    (false, _, Tab::Recordings) => "No recordings yet.",
                }),
                theme,
            );
        }
        let (lines, made) = (Arc::clone(&self.lines), Arc::clone(&self.made));
        let choosing = self.selecting.then(|| Arc::new(self.selected.clone()));
        let browser = cx.weak_entity();
        let entering = self
            .entrance
            .filter(|entrance| entrance.at.elapsed() < Entrance::LASTS)
            .map(|entrance| entrance.count);
        list(self.list.clone(), move |index, _, cx| {
            let Some(line) = lines.get(index) else {
                return div().into_any_element();
            };
            let shown = render_line(line, &library, &made, &choosing, &browser, theme, cx);
            match entering {
                Some(count) if index < ENTERING_LINES => rise_in_after(
                    SharedString::from(format!("line-{count}-{index}")),
                    div().w_full().child(shown),
                    LINE_RISE,
                    LINE_STAGGER * u32::try_from(index).unwrap_or(0),
                )
                .into_any_element(),
                _ => shown,
            }
        })
        .flex_1()
        .min_h_0()
        .px(px(INSET))
        .pb_4()
        .into_any_element()
    }
}

fn notice(text: &'static str, theme: Theme) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(14.0))
        .text_color(rgb(theme.muted))
        .child(text)
        .into_any_element()
}

fn render_line(
    line: &Line,
    library: &Library,
    made: &HashMap<Pick, PathBuf>,
    choosing: &Option<Arc<HashSet<Pick>>>,
    browser: &WeakEntity<MediaBrowser>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    match line {
        Line::Month(month) => div()
            .pt_4()
            .pb_2()
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(month_heading(*month, cx))
            .into_any_element(),
        Line::Tiles(cells) => div()
            .flex()
            .gap(px(GAP))
            .pb(px(GAP))
            .children(cells.iter().filter_map(|cell| {
                match cell {
                    // The month heading as a grid cell: same size
                    // as a tile, so the row it stands in stays
                    // filled across the date change.
                    Cell::Month(month) => Some(
                        div()
                            .flex_none()
                            .size(px(TILE))
                            .flex()
                            .items_end()
                            .pb_2()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.muted))
                            .child(month_heading(*month, cx))
                            .into_any_element(),
                    ),
                    Cell::Tile(index) => {
                        let item = library.media.get(*index)?;
                        Some(tile(
                            item,
                            made.get(&Pick::Media(*index)),
                            browser,
                            Pick::Media(*index),
                            choosing
                                .as_ref()
                                .map(|set| set.contains(&Pick::Media(*index))),
                            theme,
                            cx,
                        ))
                    }
                }
            }))
            .into_any_element(),
        Line::Doc(index) => library.docs.get(*index).map_or_else(
            || div().into_any_element(),
            |item| {
                doc(
                    item,
                    browser,
                    Pick::Doc(*index),
                    choosing
                        .as_ref()
                        .map(|set| set.contains(&Pick::Doc(*index))),
                    theme,
                    cx,
                )
            },
        ),
        Line::Link(index) => library.links.get(*index).map_or_else(
            || div().into_any_element(),
            |shown| {
                link(
                    shown,
                    browser,
                    Pick::Link(*index),
                    choosing
                        .as_ref()
                        .map(|set| set.contains(&Pick::Link(*index))),
                    theme,
                    cx,
                )
            },
        ),
        Line::Status(index) => library.status.get(*index).map_or_else(
            || div().into_any_element(),
            |item| {
                status_row(
                    item,
                    made.get(&Pick::Status(*index)),
                    browser,
                    Pick::Status(*index),
                    choosing
                        .as_ref()
                        .map(|set| set.contains(&Pick::Status(*index))),
                    theme,
                    cx,
                )
            },
        ),
        Line::Starred(index) => library.starred.get(*index).map_or_else(
            || div().into_any_element(),
            |starred| super::starred::row(starred, browser, theme, cx),
        ),
        Line::Recording(index) => library.recordings.get(*index).map_or_else(
            || div().into_any_element(),
            |recording| {
                recording_row(
                    recording,
                    browser,
                    Pick::Recording(*index),
                    choosing
                        .as_ref()
                        .map(|set| set.contains(&Pick::Recording(*index))),
                    theme,
                    cx,
                )
            },
        ),
    }
}

fn choose(
    browser: &WeakEntity<MediaBrowser>,
    media: &MediaView,
    chats: Vec<natizap_protocol::ChatId>,
    cx: &mut App,
) {
    let media = media.clone();
    let _ = browser.update(cx, |this, cx| {
        // In a chat's own browser the strip is that chat's; in
        // the all-chats one it is the item's own chat (or
        // `status@broadcast` for a status item).
        let chats = if this.global {
            chats
        } else {
            this.chats.clone()
        };
        let shelf = this.viewer_shelf();
        cx.emit(MediaChosen(media, MediaUse::Open, chats, shelf));
    });
}

fn tile(
    item: &Shelved,
    made: Option<&PathBuf>,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    chosen: Option<bool>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let media = item.media.clone();
    let chat = item.chat.clone();
    let browser = browser.clone();
    let video = media.fetch.kind == ContentKind::Video;
    div()
        .id(SharedString::from(media.fetch.message_id.clone()))
        .relative()
        .size(px(TILE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded_lg()
        .bg(rgb(theme.deep))
        .cursor_pointer()
        .hover(|tile| tile.opacity(0.85))
        .active(|tile| tile.opacity(0.7))
        .child(match item.tile_picture(made) {
            Some(picture) => img(picture)
                .size(px(TILE))
                .flex_none()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            // Only downloaded media show here; one with no picture
            // to show yet (a video with no still, say) carries its
            // kind's mark instead of sitting blank grey.
            None => svg()
                .path(if video { Icon::Video } else { Icon::Camera }.path())
                .size(px(28.0))
                .text_color(rgb(theme.muted))
                .into_any_element(),
        })
        .when(video, |tile| {
            tile.child(
                div()
                    .absolute()
                    .bottom_1()
                    .left_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .rounded_md()
                    .bg(theme.scrim)
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text))
                    .child(
                        svg()
                            .path(Icon::Video.path())
                            .size(px(11.0))
                            .text_color(rgb(theme.text)),
                    )
                    .children(media.detail.clone()),
            )
        })
        .when(!item.downloaded, |tile| {
            tile.child(
                div()
                    .absolute()
                    .top_1()
                    .right_1()
                    .child(download_pill(theme, cx)),
            )
        })
        .when(item.from_me, |tile| {
            tile.child(
                div()
                    .absolute()
                    .bottom_1()
                    .right_1()
                    .px_1()
                    .rounded_md()
                    .bg(theme.scrim)
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text))
                    .child(format!("{} · {}", cx.tr("You"), cx.tr("Sent"))),
            )
        })
        .when_some(chosen, |tile, chosen| {
            tile.child(
                div()
                    .absolute()
                    .top_1()
                    .left_1()
                    .child(select_box(chosen, theme)),
            )
            .when(chosen, |tile| {
                tile.border_2().border_color(rgb(theme.accent))
            })
        })
        .on_mouse_down(RIGHT, right_click)
        .on_click(move |event, _, cx| {
            if !choose_click(&browser, pick, event.modifiers().shift, cx) {
                choose(&browser, &media, vec![chat.clone()], cx);
            }
        })
        .into_any_element()
}

/// A row: something to know it by on the left, a title, and muted lines
/// below. It lights up on hover and dims while pressed.
pub(super) fn entry(
    id: SharedString,
    leading: AnyElement,
    title: SharedString,
    title_color: u32,
    below: Vec<SharedString>,
    trailing: Option<AnyElement>,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        // The full width: the hover fills the row, and long titles are cut
        // at the window's edge instead of running past it.
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_2()
        .rounded_lg()
        .cursor_pointer()
        .hover(|row| row.bg(theme.hover))
        .active(|row| row.bg(rgb(theme.raised)))
        .child(leading)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.0))
                        .text_color(rgb(title_color))
                        .child(title),
                )
                .children(below.into_iter().map(|line| {
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(line)
                })),
        )
        .children(trailing)
}

/// The one download mark a tile or row carries: a Download
/// pill while its file is not on this computer, and nothing
/// once it is — a "Downloaded" badge on every row says
/// nothing (Boss, 2026-12-31). Pressing the tile or row
/// downloads it. `downloaded` is only true for a real,
/// non-empty file (see `library::is_downloaded`).
fn download_pill(theme: Theme, cx: &App) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .bg(rgb(theme.raised))
        .border_color(rgb(theme.line))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.muted))
        .child(
            svg()
                .path(Icon::Download.path())
                .size(px(11.0))
                .flex_none(),
        )
        .child(cx.tr("Download"))
        .into_any_element()
}

/// A rounded square holding `icon`, `side` pixels wide.
pub(super) fn badge(icon: Icon, side: f32, theme: Theme) -> AnyElement {
    div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(rgb(theme.raised))
        .child(
            svg()
                .path(icon.path())
                .size(px(18.0))
                .text_color(rgb(theme.muted)),
        )
        .into_any_element()
}

/// A row's leading picture, with its checkbox beside it while
/// choosing.
fn marked(leading: AnyElement, chosen: Option<bool>, theme: Theme) -> AnyElement {
    match chosen {
        Some(chosen) => div()
            .flex()
            .items_center()
            .gap_2()
            .child(select_box(chosen, theme))
            .child(leading)
            .into_any_element(),
        None => leading,
    }
}

fn doc(
    item: &Shelved,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    chosen: Option<bool>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let media = item.media.clone();
    let chat = item.chat.clone();
    let browser = browser.clone();
    let audio = media.fetch.kind == ContentKind::Audio;
    let title = media
        .name
        .clone()
        .unwrap_or_else(|| cx.tr(if audio { "Audio" } else { "Document" }).into());
    // The group or chat first, so a long detail cannot push
    // its name past the row's edge where the line is cut.
    let below = [
        // Sent by me: "You · Sent", never the receiver the
        // file was sent to (Boss, 2026-12-31).
        if item.from_me {
            Some(format!("{} · {}", cx.tr("You"), cx.tr("Sent")))
        } else {
            (!item.chat_title.is_empty()).then(|| item.chat_title.to_string())
        },
        media.detail_in(cx).map(|detail| detail.to_string()),
        Some(short_day(item.sent_at, cx)),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    entry(
        SharedString::from(media.fetch.message_id.clone()),
        marked(
            badge(if audio { Icon::Waveform } else { Icon::File }, 40.0, theme),
            chosen,
            theme,
        ),
        title,
        theme.text,
        vec![below.into()],
        (!item.downloaded).then(|| download_pill(theme, cx)),
        theme,
    )
    .on_mouse_down(RIGHT, right_click)
    .on_click(move |event, _, cx| {
        if !choose_click(&browser, pick, event.modifiers().shift, cx) {
            choose(&browser, &media, vec![chat.clone()], cx);
        }
    })
    .into_any_element()
}

/// Side of a link's picture.
const LINK_PICTURE: f32 = 56.0;

/// A link as the phone lists it: the page's picture and title, what it
/// says about itself, and where it leads; a link without a preview shows
/// itself and the message it came in.
fn link(
    link: &SharedLink,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    chosen: Option<bool>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let browser = browser.clone();
    let target = link.target.clone();
    let preview = link.preview.as_ref();
    let leading = match preview.and_then(|preview| preview.picture.clone()) {
        Some(picture) => img(picture)
            .size(px(LINK_PICTURE))
            .flex_none()
            .rounded_lg()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => badge(Icon::Link, LINK_PICTURE, theme),
    };
    let title = preview.and_then(|preview| preview.title.clone());
    let about = preview
        .and_then(|preview| preview.description.clone())
        .or_else(|| {
            // A message that is just the link would only repeat it.
            let message = link.message.replace('\n', " ");
            (message.trim() != link.shown.as_ref()).then(|| message.into())
        });
    // The group or chat first, as on a document row.
    let place = if link.chat_title.is_empty() {
        format!("{} · {}", link.site, short_day(link.sent_at, cx))
    } else {
        format!(
            "{} · {} · {}",
            link.chat_title,
            link.site,
            short_day(link.sent_at, cx)
        )
    }
    .into();
    let below = about.into_iter().chain([place]).collect();
    entry(
        SharedString::from(format!("{}-{}", link.sent_at, link.target)),
        marked(leading, chosen, theme),
        title.clone().unwrap_or_else(|| link.shown.clone()),
        if title.is_some() {
            theme.text
        } else {
            theme.link
        },
        below,
        // A link has no file to be downloaded or not.
        None,
        theme,
    )
    .on_mouse_down(RIGHT, right_click)
    .on_click(move |event, _, cx| {
        if !choose_click(&browser, pick, event.modifiers().shift, cx) {
            if natizap_protocol::safe_sender_url(&target) { cx.open_url(&target); }
        }
    })
    .into_any_element()
}

/// A status photo or video: its thumbnail, who posted it, when,
/// its caption or kind, and a Download pill while its file
/// is not downloaded. A
/// click opens it in the viewer (among the other status items);
/// a right click offers Open, Select, Copy image / Save as… and
/// Remove file, as on a media tile. There is no message to go
/// to: a status is not in a chat.
fn status_row(
    item: &Shelved,
    made: Option<&PathBuf>,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    chosen: Option<bool>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let media = item.media.clone();
    let browser = browser.clone();
    let video = media.fetch.kind == ContentKind::Video;
    // The preview that came with the status shows even before
    // its file is downloaded, so the row is a picture with a
    // Download pill, not a placeholder.
    let leading = match item.strip_picture(made) {
        Some(picture) => div()
            .relative()
            .size(px(LINK_PICTURE))
            .flex_none()
            .overflow_hidden()
            .rounded_lg()
            .bg(rgb(theme.deep))
            .child(
                img(picture)
                    .size(px(LINK_PICTURE))
                    .flex_none()
                    .object_fit(ObjectFit::Cover),
            )
            .when(video, |thumb| {
                thumb.child(
                    div()
                        .absolute()
                        .bottom_1()
                        .left_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .rounded_md()
                        .bg(theme.scrim)
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text))
                        .child(
                            svg()
                                .path(Icon::Video.path())
                                .size(px(11.0))
                                .text_color(rgb(theme.text)),
                        )
                        .children(media.detail.clone()),
                )
            })
            .into_any_element(),
        None => badge(
            if video { Icon::Video } else { Icon::Camera },
            LINK_PICTURE,
            theme,
        ),
    };
    let title = if item.chat_title.is_empty() {
        cx.tr("Status").into()
    } else if item.chat_title.as_ref() == "My status" {
        cx.tr("My status").into()
    } else {
        item.chat_title.clone()
    };
    let caption = item.caption.clone();
    let below = [
        Some(short_day(item.sent_at, cx)),
        caption.map(|caption| caption.replace('\n', " ")),
        media.detail_in(cx).map(|detail| detail.to_string()),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    entry(
        SharedString::from(format!("status-{}", media.fetch.message_id)),
        marked(leading, chosen, theme),
        title,
        theme.text,
        vec![below.into()],
        (!item.downloaded).then(|| download_pill(theme, cx)),
        theme,
    )
    .on_mouse_down(RIGHT, right_click)
    .on_click(move |event, _, cx| {
        if !choose_click(&browser, pick, event.modifiers().shift, cx) {
            choose(
                &browser,
                &media,
                vec![natizap_protocol::ChatId::new("status@broadcast")],
                cx,
            );
        }
    })
    .into_any_element()
}

/// A call recording: its name, when and how big, opening in the
/// system's player or showing in its folder. A right click
/// offers the same plus Select and Remove file; while choosing,
/// a click on the row chooses it (Shift for a range), as on
/// every other row here.
fn recording_row(
    recording: &RecordingFile,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    chosen: Option<bool>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let browser = browser.clone();
    let when = chrono::DateTime::from_timestamp(recording.sent_at, 0)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a recording's size, said roughly"
    )]
    let size = if recording.bytes < 100_000 {
        format!("{} KB", recording.bytes / 1_000)
    } else {
        format!("{:.1} MB", recording.bytes as f64 / 1_000_000.0)
    };
    let path = recording.path.clone();
    div()
        .id(SharedString::from(format!(
            "recording-{}",
            recording.path.display()
        )))
        // The full width, and allowed to shrink, as `entry` rows
        // are: a long recording name or path truncates instead of
        // pushing Open / Show in folder off the window.
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_2()
        .rounded_lg()
        .border_b_1()
        .border_color(rgb(theme.line))
        .when(chosen.is_some(), |row| row.cursor_pointer())
        .hover(|row| row.bg(theme.hover))
        .child(marked(
            svg()
                .path(Icon::Record.path())
                .size(px(18.0))
                .flex_none()
                .text_color(rgb(theme.muted))
                .into_any_element(),
            chosen,
            theme,
        ))
        .child(
            div()
                .id(SharedString::from(format!(
                    "recording-name-{}",
                    recording.path.display()
                )))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                // Hovering the truncated name shows its full path.
                .tooltip(Tooltip::text(recording.path.display().to_string()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.5))
                        .child(recording.name.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(format!("{when} · {size} · {}", recording.words)),
                ),
        )
        .child(
            Button::new(SharedString::from(format!(
                "open-recording-{}",
                recording.path.display()
            )))
            .label(cx.tr("Open"))
            .variant(ButtonVariant::Secondary)
            .size(ButtonSize::Small)
            .on_click({
                let path = path.clone();
                move |_, _, cx| {
                    // The row click chooses while selecting;
                    // the button is its own action.
                    cx.stop_propagation();
                    cx.open_with_system(&path);
                }
            }),
        )
        .child(
            Button::new(SharedString::from(format!(
                "show-recording-{}",
                recording.path.display()
            )))
            .label(cx.tr("Show in folder"))
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Small)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                super::reveal(&path, cx);
            }),
        )
        .on_mouse_down(RIGHT, right_click)
        .on_click(move |event, _, cx| {
            // Only choosing spends a row click; otherwise the
            // Open and Show in folder buttons are the actions.
            choose_click(&browser, pick, event.modifiers().shift, cx);
        })
        .into_any_element()
}
