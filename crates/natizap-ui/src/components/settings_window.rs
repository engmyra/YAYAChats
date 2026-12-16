//! The settings window: categories down a sidebar, the chosen one's page
//! beside them. Each feature brings its page; the window only arranges.

use gpui::prelude::*;
use gpui::{
    AnyView, Context, Entity, EventEmitter, Focusable as _, FontWeight, KeyDownEvent, SharedString,
    Window, div, px, rgb, svg,
};

use crate::TextInput;
use crate::assets::Icon;
use crate::components::button::{Button, ButtonVariant};
use crate::components::dialog::dialog;
use crate::i18n::Tr as _;
use crate::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};

/// The user closed the settings.
#[derive(Debug, Clone, Copy)]
pub struct SettingsClosed;

/// One category of settings: its place in the sidebar and its page.
pub struct SettingsPage {
    icon: Icon,
    title: SharedString,
    view: AnyView,
    /// The page's settings as the search finds them: each one's name and
    /// what it means (or words it is also known by), in English.
    rows: Vec<(&'static str, &'static str)>,
}

impl std::fmt::Debug for SettingsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsPage")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl SettingsPage {
    /// A category named `title`, marked by `icon`, showing `view`.
    pub fn new(icon: Icon, title: impl Into<SharedString>, view: impl Into<AnyView>) -> Self {
        Self {
            icon,
            title: title.into(),
            view: view.into(),
            rows: Vec::new(),
        }
    }

    /// The page's category name, in English as it was given.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Lists the page's settings for the search box, as `(name, what it
    /// means)` pairs; a match jumps to this page naming the setting.
    #[must_use]
    pub fn searchable(mut self, rows: &[(&'static str, &'static str)]) -> Self {
        self.rows = rows.to_vec();
        self
    }
}

/// One search match: a page, and the setting on it when a row matched.
struct Hit {
    page: usize,
    row: Option<&'static str>,
}

/// Every feature's settings, one category at a time; emits
/// [`SettingsClosed`].
pub struct SettingsWindow {
    pages: Vec<SettingsPage>,
    shown: usize,
    search: Entity<TextInput>,
    /// The setting a search jump landed on, named over the page until
    /// the search is cleared or another category is picked by hand.
    landed: Option<&'static str>,
    /// Whether the search has taken the keyboard, as it opens, so
    /// Escape answers inside the settings before what lies under.
    focused: bool,
}

impl std::fmt::Debug for SettingsWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsWindow")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<SettingsClosed> for SettingsWindow {}

impl SettingsWindow {
    /// Shows `pages`, the first one open.
    #[must_use]
    pub fn new(pages: Vec<SettingsPage>, cx: &mut Context<Self>) -> Self {
        Self::showing(pages, 0, cx)
    }

    /// Shows `pages` with the one titled `shown` open, for going
    /// straight to a category; the first one when there is none such.
    #[must_use]
    pub fn new_showing(pages: Vec<SettingsPage>, shown: &str, cx: &mut Context<Self>) -> Self {
        let shown = pages
            .iter()
            .position(|page| page.title == shown)
            .unwrap_or(0);
        Self::showing(pages, shown, cx)
    }

    fn showing(pages: Vec<SettingsPage>, shown: usize, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search settings", cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            pages,
            shown,
            search,
            landed: None,
            focused: false,
        }
    }

    /// The pages and settings the search text finds, best first: a
    /// setting whose name starts with the text, then names holding it,
    /// then pages and meanings. Every word typed must be found.
    fn hits(&self, cx: &gpui::App) -> Vec<Hit> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let words: Vec<&str> = query.split_whitespace().collect();
        let found = |haystack: &str| {
            let haystack = haystack.to_lowercase();
            words.iter().all(|word| haystack.contains(word))
        };
        let mut ranked: Vec<(u8, Hit)> = Vec::new();
        for (page, settings) in self.pages.iter().enumerate() {
            let title = cx.tr_text(&settings.title);
            if found(title) || found(&settings.title) {
                ranked.push((2, Hit { page, row: None }));
            }
            for (name, meaning) in &settings.rows {
                let seen = format!("{} {} {title}", cx.tr(name), cx.tr(meaning));
                let english = format!("{name} {meaning} {}", settings.title);
                if found(&seen) || found(&english) {
                    let rank = if cx.tr(name).to_lowercase().starts_with(&query)
                        || name.to_lowercase().starts_with(&query)
                    {
                        0
                    } else if found(cx.tr(name)) || found(name) {
                        1
                    } else {
                        3
                    };
                    ranked.push((
                        rank,
                        Hit {
                            page,
                            row: Some(*name),
                        },
                    ));
                }
            }
        }
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, hit)| hit).take(40).collect()
    }
}

impl SettingsWindow {
    /// The search box, then the categories (the open one lit) or, while
    /// searching, the settings the text finds.
    fn sidebar(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let searching = !self.search.read(cx).text().trim().is_empty();
        let body: Vec<gpui::Stateful<gpui::Div>> = if searching {
            let hits = self.hits(cx);
            if hits.is_empty() {
                vec![
                    div()
                        .id("settings-no-match")
                        .px_2()
                        .py_2()
                        .text_size(px(13.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("No settings match")),
                ]
            } else {
                hits.into_iter()
                    .enumerate()
                    .map(|(index, hit)| {
                        let page = &self.pages[hit.page];
                        let on = hit.page == self.shown && hit.row == self.landed;
                        let label = hit.row.map_or_else(
                            || cx.tr_text(&page.title).to_owned(),
                            |row| cx.tr(row).to_owned(),
                        );
                        let under = hit.row.map(|_| cx.tr_text(&page.title).to_owned());
                        div()
                            .id(("settings-hit", index))
                            .px_2()
                            .py_1p5()
                            .flex()
                            .flex_col()
                            .rounded_lg()
                            .cursor_pointer()
                            .text_size(px(13.5))
                            .text_color(rgb(if on { theme.text } else { theme.muted }))
                            .when(on, |item| item.bg(rgb(theme.raised)))
                            .when(!on, |item| item.hover(|item| item.bg(theme.hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.shown = hit.page;
                                this.landed = hit.row;
                                cx.notify();
                            }))
                            .child(div().truncate().child(label))
                            .children(under.map(|under| {
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.muted))
                                    .child(under)
                            }))
                    })
                    .collect()
            }
        } else {
            self.pages
                .iter()
                .enumerate()
                .map(|(index, page)| {
                    let on = index == self.shown;
                    div()
                        .id(("settings-page", index))
                        .h(px(34.0))
                        .px_2()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .rounded_lg()
                        .cursor_pointer()
                        .text_size(px(13.5))
                        .text_color(rgb(if on { theme.text } else { theme.muted }))
                        .when(on, |item| {
                            theme.glass_low(
                                item.bg(rgb(theme.raised)).font_weight(FontWeight::MEDIUM),
                            )
                        })
                        .when(!on, |item| item.hover(|item| item.bg(theme.hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shown = index;
                            this.landed = None;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path(page.icon.path())
                                .size(px(16.0))
                                .flex_none()
                                .text_color(rgb(if on { theme.accent } else { theme.muted })),
                        )
                        .child(SharedString::from(cx.tr_text(&page.title).to_owned()))
                })
                .collect()
        };
        div()
            .w(px(200.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_0p5()
            .p_3()
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_2()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(17.0))
                    .font_weight(FontWeight::BOLD)
                    .child(cx.tr("Settings")),
            )
            .child(
                div()
                    .mb_2()
                    .px_3()
                    .h(px(34.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(13.0))
                    .child(
                        svg()
                            .path(Icon::Search.path())
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(
                div()
                    .id("settings-sidebar-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(body),
            )
    }

    /// The open category: its title, a close button, and its page.
    fn content(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let page = self.pages.get(self.shown);
        div()
            .flex_1()
            .min_w_0()
            .m_2()
            .ml_0()
            .flex()
            .flex_col()
            // The page lies on a sheet of its own, lower than the window's
            // glass, as the conversation does beside the chat list.
            .rounded(px(18.0))
            .bg(rgb(theme.pane))
            .map(|sheet| theme.glass_low(sheet))
            .child(
                div()
                    .h(px(56.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_5()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .children(page.map(|page| {
                                SharedString::from(cx.tr_text(&page.title).to_owned())
                            })),
                    )
                    .child(
                        Button::new("close-settings")
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .round()
                            .tooltip(cx.tr("Close"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsClosed))),
                    ),
            )
            .children(self.landed.map(|row| {
                div()
                    .mx_5()
                    .mb_1()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(rgb(theme.raised))
                    .text_size(px(12.5))
                    .text_color(rgb(theme.accent))
                    .child(format!("{}: {}", cx.tr("Setting"), cx.tr(row)))
            }))
            .child(
                div()
                    .id("settings-page-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py_2()
                    // Each page fades in as it is picked, so the change
                    // reads as a move rather than a flicker.
                    .children(page.map(|page| {
                        crate::motion::fade_in(
                            ("settings-page", self.shown),
                            div().child(page.view.clone()),
                        )
                    })),
            )
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.focused, true) {
            window.focus(&self.search.focus_handle(cx), cx);
        }
        let theme = *cx.theme();
        let height = (window.viewport_size().height * 0.85).min(px(600.0));
        let sidebar = self.sidebar(theme, cx);
        let content = self.content(theme, cx);
        let panel = div()
            .w(px(720.0))
            .max_w(window.viewport_size().width * 0.92)
            .h(height)
            .flex()
            .rounded(px(26.0))
            .overflow_hidden()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !this.search.read(cx).text().is_empty() {
                    cx.stop_propagation();
                    this.landed = None;
                    this.search
                        .update(cx, |search, cx| search.clear(window, cx));
                    cx.notify();
                }
            }))
            .text_size(px(14.0))
            .text_color(rgb(theme.text))
            .child(sidebar)
            .child(content);
        let settings = cx.weak_entity();
        dialog(
            window,
            panel,
            move |_, cx| {
                let _ = settings.update(cx, |_, cx| cx.emit(SettingsClosed));
            },
            theme,
        )
    }
}
