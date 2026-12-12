//! How the media, docs and links window is drawn.

use std::collections::HashMap;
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
use natizap_ui::{Button, ButtonVariant, Icon, Menu, Switch, dialog};

use super::global::Filter;
use super::menu::{RIGHT, on_right_click};
use super::{
    BrowserClosed, COLUMNS, Entrance, Line, MediaBrowser, MediaChosen, MediaUse, Pick, Tab,
};
use crate::day::{month_heading, short_day};
use crate::items::MediaView;
use crate::library::{Library, SharedLink, Shelved};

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
const INSET: f32 = 20.0;

impl Render for MediaBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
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
            .text_color(rgb(theme.text))
            .child(self.header(cx))
            .child(self.toolbar(cx))
            .children(self.filters(cx))
            .child(self.body(cx));
        let panel = panel.children(self.menu(cx)).children(self.filter_menu(cx));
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
                            .child(self.title.clone()),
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
        let library = self.library.clone();
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .px(px(INSET))
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme.line))
            .children(Tab::ALL.into_iter().map(|tab| {
                let on = tab == self.tab;
                let label: SharedString = match &library {
                    Some(_) => format!("{} {}", cx.tr(tab.label()), self.count(tab)).into(),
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
            }))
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
                cx.tr(if self.is_global() {
                    "Reading every chat…"
                } else {
                    "Reading the chat…"
                }),
                theme,
            );
        };
        if self.lines.is_empty() {
            let searching = !self.search.read(cx).text().trim().is_empty();
            return notice(
                cx.tr(match (searching, self.tab) {
                    (true, _) => "Nothing matches the search",
                    (false, Tab::Media) => "No photos or videos yet",
                    (false, Tab::Docs) => "No documents yet",
                    (false, Tab::Links) => "No links yet",
                    (false, Tab::Starred) => "No starred messages",
                }),
                theme,
            );
        }
        let (lines, made) = (Arc::clone(&self.lines), Arc::clone(&self.made));
        let global = self.global.clone();
        let browser = cx.weak_entity();
        let entering = self
            .entrance
            .filter(|entrance| entrance.at.elapsed() < Entrance::LASTS)
            .map(|entrance| entrance.count);
        list(self.list.clone(), move |index, _, cx| {
            let Some(line) = lines.get(index) else {
                return div().into_any_element();
            };
            let shown = render_line(line, &library, &made, &global, &browser, theme, cx);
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
    made: &HashMap<usize, PathBuf>,
    global: &Option<super::global::Global>,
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
        Line::Tiles(indices) => div()
            .flex()
            .gap(px(GAP))
            .pb(px(GAP))
            .children(indices.iter().filter_map(|&index| {
                let item = library.media.get(index)?;
                Some(tile(
                    item,
                    made.get(&index),
                    global,
                    browser,
                    Pick::Media(index),
                    theme,
                ))
            }))
            .into_any_element(),
        Line::Doc(index) => library.docs.get(*index).map_or_else(
            || div().into_any_element(),
            |item| doc(item, global, browser, Pick::Doc(*index), theme, cx),
        ),
        Line::Link(index) => library.links.get(*index).map_or_else(
            || div().into_any_element(),
            |shown| link(shown, global, browser, Pick::Link(*index), theme, cx),
        ),
        Line::Starred(index) => library.starred.get(*index).map_or_else(
            || div().into_any_element(),
            |starred| super::starred::row(starred, global, browser, theme, cx),
        ),
    }
}

fn choose(browser: &WeakEntity<MediaBrowser>, pick: Pick, media: &MediaView, cx: &mut App) {
    let media = media.clone();
    let _ = browser.update(cx, |browser, cx| {
        if browser.is_global() {
            browser.open_global(pick, cx);
        } else {
            cx.emit(MediaChosen(media, MediaUse::Open));
        }
    });
}

fn tile(
    item: &Shelved,
    made: Option<&PathBuf>,
    global: &Option<super::global::Global>,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    theme: Theme,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let media = item.media.clone();
    let browser = browser.clone();
    let video = media.fetch.kind == ContentKind::Video;
    div()
        .id(SharedString::from(format!(
            "{}-{}",
            item.origin.account, media.fetch.message_id
        )))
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
            None => svg()
                .path(if video { Icon::Video } else { Icon::Camera }.path())
                .size(px(24.0))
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
        .children(global.as_ref().and_then(|global| {
            let archived = global
                .chat_of(&item.origin)
                .is_some_and(|chat| chat.archived);
            let channel = item.origin.channel_post.is_some();
            (archived || channel).then(|| {
                div()
                    .absolute()
                    .top_1()
                    .left_1()
                    .px_1()
                    .rounded_md()
                    .bg(theme.scrim)
                    .text_size(px(10.5))
                    .text_color(rgb(theme.text))
                    .child(if channel { "Channel" } else { "Archived" })
            })
        }))
        .on_mouse_down(RIGHT, right_click)
        .on_click(move |_, _, cx| choose(&browser, pick, &media, cx))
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

fn doc(
    item: &Shelved,
    global: &Option<super::global::Global>,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
    let media = item.media.clone();
    let browser = browser.clone();
    let audio = media.fetch.kind == ContentKind::Audio;
    let title = media
        .name
        .clone()
        .unwrap_or_else(|| cx.tr(if audio { "Audio" } else { "Document" }).into());
    let origin = global
        .as_ref()
        .and_then(|global| global.origin_line(&item.origin))
        .map(|line| line.to_string());
    let below = [
        media.detail_in(cx).map(|detail| detail.to_string()),
        Some(short_day(item.sent_at, cx)),
        origin,
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    entry(
        SharedString::from(format!(
            "{}-{}",
            item.origin.account, media.fetch.message_id
        )),
        badge(if audio { Icon::Waveform } else { Icon::File }, 40.0, theme),
        title,
        theme.text,
        vec![below.into()],
        theme,
    )
    .on_mouse_down(RIGHT, right_click)
    .on_click(move |_, _, cx| choose(&browser, pick, &media, cx))
    .into_any_element()
}

/// Side of a link's picture.
const LINK_PICTURE: f32 = 56.0;

/// A link as the phone lists it: the page's picture and title, what it
/// says about itself, and where it leads; a link without a preview shows
/// itself and the message it came in.
fn link(
    link: &SharedLink,
    global: &Option<super::global::Global>,
    browser: &WeakEntity<MediaBrowser>,
    pick: Pick,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let right_click = on_right_click(browser, pick);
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
    let place = format!("{} · {}", link.site, short_day(link.sent_at, cx)).into();
    let origin = global
        .as_ref()
        .and_then(|global| global.origin_line(&link.origin));
    let below = about.into_iter().chain([place]).chain(origin).collect();
    entry(
        SharedString::from(format!("{}-{}", link.sent_at, link.target)),
        leading,
        title.clone().unwrap_or_else(|| link.shown.clone()),
        if title.is_some() {
            theme.text
        } else {
            theme.link
        },
        below,
        theme,
    )
    .on_mouse_down(RIGHT, right_click)
    .on_click(move |_, _, cx| cx.open_url(&target))
    .into_any_element()
}

impl MediaBrowser {
    /// The all-chats filters under the tabs: the account and chat
    /// dropdowns, the selected chats as chips, and the channels
    /// switch. Nothing in a chat's own browser.
    fn filters(&self, cx: &mut Context<Self>) -> Option<Div> {
        let global = self.global.as_ref()?;
        let theme = *cx.theme();
        let account_label: SharedString = match global.account {
            None => cx.tr("All accounts").into(),
            Some(id) => global
                .accounts
                .iter()
                .find(|account| account.id == id)
                .map_or_else(
                    || cx.tr("All accounts").into(),
                    |account| format!("{} · {}", account.name, account.number).into(),
                ),
        };
        let chat_title = |account_id: u32, chat_id: &natizap_protocol::ChatId| {
            global
                .accounts
                .iter()
                .find(|account| account.id == account_id)
                .and_then(|account| {
                    account
                        .chats
                        .iter()
                        .find(|chat| chat.id == *chat_id)
                        .map(|chat| chat.title.clone())
                })
        };
        let chat_label: SharedString = match global.chats.as_slice() {
            [] => cx.tr("All chats").into(),
            [(account_id, chat_id)] => {
                chat_title(*account_id, chat_id).unwrap_or_else(|| cx.tr("All chats").into())
            }
            many => format!("{} {}", many.len(), cx.tr("chats")).into(),
        };
        let dropdown = |id: &'static str, label: SharedString, filter: Filter| {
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
                .text_color(rgb(theme.text))
                .cursor_pointer()
                .hover(|chip| chip.bg(theme.hover))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        if let Some(global) = &mut this.global {
                            if filter == Filter::Chat {
                                global.pending_chats = global.chats.clone();
                            }
                            global.filter = Some((event.position, filter));
                        }
                        if filter == Filter::Chat {
                            window.focus(&this.picker_search.focus_handle(cx), cx);
                        }
                        cx.notify();
                    }),
                )
                .child(div().max_w(px(220.0)).truncate().child(label))
                .child(
                    svg()
                        .path(Icon::ChevronDown.path())
                        .size(px(12.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
        };
        let chips: Vec<_> = global
            .chats
            .iter()
            .filter_map(|(account_id, chat_id)| {
                chat_title(*account_id, chat_id).map(|title| (*account_id, chat_id.clone(), title))
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px(px(INSET))
                        .py_2()
                        .child(dropdown(
                            "global-account-filter",
                            account_label,
                            Filter::Account,
                        ))
                        .child(dropdown("global-chat-filter", chat_label, Filter::Chat))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Channels"))
                                .child(Switch::new("global-channels", global.channels).on_toggle(
                                    {
                                        let browser = cx.weak_entity();
                                        move |on, _, cx| {
                                            let _ = browser.update(cx, |this, cx| {
                                                if let Some(global) = &mut this.global {
                                                    global.channels = on;
                                                }
                                                this.arrange(cx);
                                            });
                                        }
                                    },
                                )),
                        ),
                )
                .when(!chips.is_empty(), |bar| {
                    bar.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .px(px(INSET))
                            .pb_2()
                            .children(chips.into_iter().map(|(account_id, chat_id, title)| {
                                div()
                                    .id(SharedString::from(format!(
                                        "chat-chip-{account_id}-{}",
                                        chat_id.as_str()
                                    )))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_full()
                                    .bg(rgb(theme.raised))
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.text))
                                    .cursor_pointer()
                                    .hover(|chip| chip.bg(theme.hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(global) = &mut this.global {
                                            global.chats.retain(|(account, chat)| {
                                                !(*account == account_id && *chat == chat_id)
                                            });
                                        }
                                        this.arrange(cx);
                                    }))
                                    .child(div().max_w(px(180.0)).truncate().child(title))
                                    .child(
                                        svg()
                                            .path(Icon::Close.path())
                                            .size(px(11.0))
                                            .flex_none()
                                            .text_color(rgb(theme.muted)),
                                    )
                            })),
                    )
                }),
        )
    }

    /// The open filter list: every account, or the chat picker —
    /// searchable, multi-select, only chats already in the chat
    /// list, most recent first, in a bounded scrolling panel.
    fn filter_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let global = self.global.as_ref()?;
        let (position, filter) = global.filter?;
        let browser = cx.weak_entity();
        let dismiss = browser.clone();
        let theme = *cx.theme();
        let panel: AnyElement = match filter {
            Filter::Account => {
                let mut menu = Menu::new();
                let pick = browser.clone();
                menu = menu.action(Icon::Contact, cx.tr("All accounts"), move |_, cx| {
                    let _ = pick.update(cx, |this, cx| {
                        if let Some(global) = &mut this.global {
                            global.account = None;
                            global.filter = None;
                        }
                        this.arrange(cx);
                    });
                });
                for account in &global.accounts {
                    let pick = browser.clone();
                    let id = account.id;
                    menu = menu.action(
                        Icon::Contact,
                        format!("{} · {}", account.name, account.number),
                        move |_, cx| {
                            let _ = pick.update(cx, |this, cx| {
                                if let Some(global) = &mut this.global {
                                    global.account = Some(id);
                                    global.chats.retain(|(chat_account, _)| *chat_account == id);
                                    global.filter = None;
                                }
                                this.arrange(cx);
                            });
                        },
                    );
                }
                menu.on_dismiss(move |_, cx| {
                    let _ = dismiss.update(cx, |this, cx| {
                        if let Some(global) = &mut this.global {
                            global.filter = None;
                        }
                        cx.notify();
                    });
                })
                .into_any_element()
            }
            Filter::Chat => self.chat_picker(cx).into_any_element(),
        };
        let _ = theme;
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(panel),
            )
            .with_priority(3),
        )
    }

    /// The chat picker panel: its own search, checkboxes over the
    /// existing chats (recent first, name with number small, group
    /// icon), and Clear / Apply over the working selection.
    fn chat_picker(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let global = self.global.as_ref().expect("chat picker is global");
        let theme = *cx.theme();
        let query = self.picker_search.read(cx).text().trim().to_lowercase();
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let mut chats: Vec<(u32, super::global::GlobalMediaChat)> = global
            .accounts
            .iter()
            .filter(|account| global.account.is_none_or(|wanted| wanted == account.id))
            .flat_map(|account| {
                account
                    .chats
                    .iter()
                    .cloned()
                    .map(move |chat| (account.id, chat))
            })
            .filter(|(_, chat)| {
                query.is_empty()
                    || chat.title.to_lowercase().contains(&query)
                    || (!digits.is_empty()
                        && chat
                            .addresses
                            .iter()
                            .any(|address| address.as_str().contains(&digits)))
            })
            .collect();
        chats.sort_by(|a, b| {
            b.1.active_at
                .cmp(&a.1.active_at)
                .then_with(|| a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase()))
        });
        let shown = chats.len();
        chats.truncate(200);
        let pending = global.pending_chats.clone();
        let rows: Vec<AnyElement> = if chats.is_empty() {
            vec![
                div()
                    .px_3()
                    .py_3()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No chats match"))
                    .into_any_element(),
            ]
        } else {
            chats
                .into_iter()
                .map(|(account_id, chat)| {
                    let chosen = pending
                        .iter()
                        .any(|(account, id)| *account == account_id && *id == chat.id);
                    let number = chat
                        .addresses
                        .iter()
                        .find_map(|address| address.phone_number());
                    let small = match (chat.group, chat.archived, number) {
                        (true, true, _) => {
                            Some(format!("{} · {}", cx.tr("Group"), cx.tr("Archived")))
                        }
                        (true, false, _) => Some(cx.tr("Group").to_owned()),
                        (false, true, Some(number)) => {
                            Some(format!("{number} · {}", cx.tr("Archived")))
                        }
                        (false, false, Some(number)) if number != chat.title.as_ref() => {
                            Some(number)
                        }
                        _ => None,
                    };
                    let chat_id = chat.id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "chat-pick-{account_id}-{}",
                            chat.id.as_str()
                        )))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .py_1p5()
                        .cursor_pointer()
                        .hover(|row| row.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(global) = &mut this.global {
                                if let Some(at) =
                                    global.pending_chats.iter().position(|(account, id)| {
                                        *account == account_id && *id == chat_id
                                    })
                                {
                                    global.pending_chats.remove(at);
                                } else {
                                    global.pending_chats.push((account_id, chat_id.clone()));
                                }
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(18.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .border_1()
                                .map(|box_| {
                                    if chosen {
                                        box_.bg(rgb(theme.accent))
                                            .border_color(rgb(theme.accent))
                                            .text_color(rgb(theme.accent_ink))
                                            .child(svg().path(Icon::Check.path()).size(px(12.0)))
                                    } else {
                                        box_.border_color(rgb(theme.line))
                                    }
                                }),
                        )
                        .child(
                            svg()
                                .path(
                                    if chat.group {
                                        Icon::Community
                                    } else {
                                        Icon::Contact
                                    }
                                    .path(),
                                )
                                .size(px(16.0))
                                .flex_none()
                                .text_color(rgb(theme.muted)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.5))
                                        .text_color(rgb(theme.text))
                                        .child(chat.title.clone()),
                                )
                                .children(small.map(|small| {
                                    div()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(rgb(theme.muted))
                                        .child(small)
                                })),
                        )
                        .into_any_element()
                })
                .collect()
        };
        let selected = pending.len();
        div()
            .id("chat-picker")
            .w(px(340.0))
            .flex()
            .flex_col()
            .rounded_xl()
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(global) = &mut this.global {
                    global.filter = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mx_3()
                    .mt_3()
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
                    .child(div().flex_1().min_w_0().child(self.picker_search.clone())),
            )
            .child(
                div()
                    .id("chat-picker-list")
                    .mt_2()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .when(shown > 200, |panel| {
                panel.child(
                    div()
                        .px_3()
                        .pt_1()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.muted))
                        .child(format!("{} {shown}", cx.tr("Showing first 200 of"))),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(if selected == 0 {
                                cx.tr("All chats").to_owned()
                            } else {
                                format!("{selected} {}", cx.tr("selected"))
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("chat-picker-clear")
                            .px_3()
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(theme.line))
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text))
                            .cursor_pointer()
                            .hover(|chip| chip.bg(theme.hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(global) = &mut this.global {
                                    global.pending_chats.clear();
                                }
                                let picker = this.picker_search.clone();
                                picker.update(cx, |input, cx| input.clear(window, cx));
                                cx.notify();
                            }))
                            .child(cx.tr("Clear")),
                    )
                    .child(
                        div()
                            .id("chat-picker-apply")
                            .px_3()
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(theme.accent))
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.accent_ink))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(global) = &mut this.global {
                                    global.chats = global.pending_chats.clone();
                                    global.filter = None;
                                }
                                this.arrange(cx);
                            }))
                            .child(cx.tr("Apply")),
                    ),
            )
    }
}
