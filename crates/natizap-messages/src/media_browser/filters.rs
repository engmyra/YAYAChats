//! The all-chats browser's filters: which contacts' things show
//! (only contacts who have something on the chosen tab in the
//! chosen dates — every such contact, however old, found by a
//! search box in a droplist over the window and ticked several
//! at a time), on the Media tab whether photos, videos or both
//! show, which dates show, and which page of them. Every change
//! reads that page from the store under the new filters; the
//! window never holds more than the page it shows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    ClickEvent, Context, Div, Focusable as _, FontWeight, MouseDownEvent, Pixels, Point,
    SharedString, Window, anchored, deferred, div, point, px, rgb, svg,
};
use natizap_protocol::{ChatId, ContentKind};
use natizap_ui::Icon;
use natizap_ui::Tr as _;
use natizap_ui::motion::rise_in;
use natizap_ui::theme::{ActiveTheme as _, Theme};

use super::render::INSET;
use super::select::select_box;
use super::{MediaBrowser, Tab};
use crate::log::DateFilter;

/// Which of the Media and Status tabs' two kinds show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KindFilter {
    All,
    Images,
    Videos,
}

impl KindFilter {
    const ALL: [Self; 3] = [Self::All, Self::Images, Self::Videos];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Images => "Images",
            Self::Videos => "Videos",
        }
    }

    pub(super) fn keeps(self, kind: ContentKind) -> bool {
        match self {
            Self::All => matches!(kind, ContentKind::Photo | ContentKind::Video),
            Self::Images => kind == ContentKind::Photo,
            Self::Videos => kind == ContentKind::Video,
        }
    }
}

/// One contact who has something on the chosen tab, and how much.
struct ContactChoice {
    chat: ChatId,
    title: SharedString,
    number: Option<String>,
    count: usize,
}

/// The contacts in `items` (chat, chat title), each once with
/// their count, by name: only contacts who have something, never
/// the whole address book.
fn contact_choices<'a>(
    items: impl Iterator<Item = (&'a ChatId, &'a SharedString)>,
) -> Vec<ContactChoice> {
    let mut by_chat: HashMap<ChatId, ContactChoice> = HashMap::new();
    for (chat, title) in items {
        let choice = by_chat
            .entry(chat.clone())
            .or_insert_with(|| ContactChoice {
                chat: chat.clone(),
                title: if title.is_empty() {
                    chat.phone_number()
                        .unwrap_or_else(|| chat.as_str().to_owned())
                        .into()
                } else {
                    title.clone()
                },
                number: chat.phone_number(),
                count: 0,
            });
        choice.count += 1;
    }
    let mut choices: Vec<ContactChoice> = by_chat.into_values().collect();
    choices.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.chat.cmp(&b.chat))
    });
    choices
}

impl MediaBrowser {
    /// Whether any filter narrows the all-chats browser.
    pub(super) fn filtering(&self) -> bool {
        // Recordings are filed by contact folder name, not chat:
        // the search covers them, the contact filter does not.
        self.global
            && self.tab != Tab::Recordings
            && (!self.contact_filter.is_empty()
                || self.kind_filter != KindFilter::All
                || self.date_quick.is_some()
                || self.date_custom.is_some())
    }

    /// Whether `chat`'s things show under the contact filter:
    /// every chat while none is ticked.
    pub(super) fn contact_kept(&self, chat: &ChatId) -> bool {
        !self.global || self.contact_filter.is_empty() || self.contact_filter.contains(chat)
    }

    /// The contacts who have something on the chosen tab (on
    /// Media and Status, of the kind the kind filter keeps;
    /// on Status, the contact who posted it), by name.
    fn choices(&self) -> Vec<ContactChoice> {
        if self.global {
            // Every contact with something on this shelf, of
            // this kind, in these dates, counted in the store
            // over the whole range: an older contact is listed
            // even while the newest page shows, and ticking
            // them reads their page.
            return self
                .contacts
                .iter()
                .map(|contact| ContactChoice {
                    chat: contact.chat.clone(),
                    title: if contact.title.is_empty() {
                        contact
                            .chat
                            .phone_number()
                            .unwrap_or_else(|| contact.chat.as_str().to_owned())
                            .into()
                    } else {
                        contact.title.clone()
                    },
                    number: contact.chat.phone_number(),
                    count: contact.count,
                })
                .collect();
        }
        let Some(library) = &self.library else {
            return Vec::new();
        };
        match self.tab {
            Tab::Media => contact_choices(
                library
                    .media
                    .iter()
                    .filter(|item| item.downloaded && self.kind_filter.keeps(item.media.fetch.kind))
                    .map(|item| (&item.chat, &item.chat_title)),
            ),
            Tab::Docs => contact_choices(
                library
                    .docs
                    .iter()
                    .filter(|item| item.downloaded)
                    .map(|item| (&item.chat, &item.chat_title)),
            ),
            Tab::Links => contact_choices(
                library
                    .links
                    .iter()
                    .map(|link| (&link.chat, &link.chat_title)),
            ),
            Tab::Status => contact_choices(
                library
                    .status
                    .iter()
                    .filter(|item| self.kind_filter.keeps(item.media.fetch.kind))
                    .map(|item| (&item.chat, &item.chat_title)),
            ),
            Tab::Recordings => Vec::new(),
            Tab::Starred => contact_choices(
                library
                    .starred
                    .iter()
                    .map(|starred| (&starred.chat, &starred.chat_title)),
            ),
        }
    }

    /// Clears the date filter and its typed days, without
    /// reading yet: the caller reads under whatever else it
    /// changed at the same press.
    fn clear_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.date_quick = None;
        self.date_custom = None;
        self.date_panel = None;
        for input in [&self.date_from, &self.date_to] {
            input.update(cx, |input, cx| input.clear(&mut *window, cx));
        }
    }

    /// Applies the typed From/To days (either may be left
    /// empty for an open end) and reads the first page in
    /// them. A day that does not read as YYYY-MM-DD applies
    /// nothing, rather than guessing.
    fn apply_dates(&mut self, cx: &mut Context<Self>) {
        let day = |input: &gpui::Entity<natizap_ui::TextInput>| {
            let text = input.read(cx).text().trim().to_owned();
            if text.is_empty() {
                Some(None)
            } else {
                chrono::NaiveDate::parse_from_str(&text, "%Y-%m-%d")
                    .ok()
                    .map(Some)
            }
        };
        let (Some(from), Some(to)) = (day(&self.date_from), day(&self.date_to)) else {
            return;
        };
        self.date_quick = None;
        self.date_custom = (from.is_some() || to.is_some()).then_some((from, to));
        self.page = 0;
        self.reload(true, cx);
    }

    /// Opens the small From/To calendars panel under the chip
    /// press at `at`, or shuts it while open. The calendars
    /// start on the custom range in force, else the typed
    /// days, else the last thirty days to today.
    fn toggle_date_panel(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.date_panel.take().is_some() {
            cx.notify();
            return;
        }
        if let Some((when, pressed)) = self.date_dismissed.take()
            && when.elapsed() < Duration::from_millis(500)
            && f32::from(at.x - pressed.x).abs() < 6.0
            && f32::from(at.y - pressed.y).abs() < 6.0
        {
            return;
        }
        let typed = |input: &gpui::Entity<natizap_ui::TextInput>| {
            chrono::NaiveDate::parse_from_str(input.read(cx).text().trim(), "%Y-%m-%d").ok()
        };
        let (custom_from, custom_to) = self.date_custom.unwrap_or((None, None));
        let today = chrono::Local::now().date_naive();
        let to = custom_to.or_else(|| typed(&self.date_to)).unwrap_or(today);
        let from = custom_from
            .or_else(|| typed(&self.date_from))
            .unwrap_or(to - chrono::Duration::days(30));
        self.date_from_picker
            .update(cx, |picker, cx| picker.set_day(from, cx));
        self.date_to_picker
            .update(cx, |picker, cx| picker.set_day(to, cx));
        self.date_panel = Some(at + point(px(-12.0), px(20.0)));
        cx.notify();
    }

    /// Applies the small calendars' From/To days, whole days
    /// both included, writes them into the typed fields so
    /// the bar shows the range in force, and reads the first
    /// page in them. Picked backwards, the ends swap.
    fn apply_calendar_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.date_from_picker.read(cx).picked_day();
        let to = self.date_to_picker.read(cx).picked_day();
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        self.date_from.update(cx, |input, cx| {
            input.set_text(&from.format("%Y-%m-%d").to_string(), window, cx);
        });
        self.date_to.update(cx, |input, cx| {
            input.set_text(&to.format("%Y-%m-%d").to_string(), window, cx);
        });
        self.date_quick = None;
        self.date_custom = Some((Some(from), Some(to)));
        self.date_panel = None;
        self.page = 0;
        self.reload(true, cx);
    }

    /// Opens the contacts droplist under the chip press at `at`,
    /// or shuts it while it is open. A press outside shuts it on
    /// the way down; the click that follows that same press on
    /// the chip must not reopen it.
    fn toggle_contact_panel(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.contact_panel.take().is_some() {
            cx.notify();
            return;
        }
        if let Some((when, pressed)) = self.contact_dismissed.take()
            && when.elapsed() < Duration::from_millis(500)
            && f32::from(at.x - pressed.x).abs() < 6.0
            && f32::from(at.y - pressed.y).abs() < 6.0
        {
            return;
        }
        self.contact_panel = Some(at + point(px(-12.0), px(20.0)));
        window.focus(&self.contact_search.focus_handle(cx), cx);
        cx.notify();
    }

    /// The filter row under the tabs, in the all-chats browser
    /// only: the contacts picker, the Media tab's kind chips,
    /// the date ranges and typed From/To days, the page before
    /// and after with where this one stands, and clearing the
    /// filters. Recordings keep only the pager: they are filed
    /// by folder, and the search covers them.
    pub(super) fn filter_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.global {
            return None;
        }
        let theme = *cx.theme();
        let recordings = self.tab == Tab::Recordings;
        let ticked = self.contact_filter.len();
        let contacts: SharedString = if ticked == 0 {
            cx.tr("Contacts").into()
        } else {
            format!("{} · {ticked}", cx.tr("Contacts")).into()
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
                .when(!recordings, |bar| {
                    bar.child(
                        chip(
                            "filter-contacts",
                            contacts,
                            self.contact_panel.is_some() || ticked > 0,
                            theme,
                        )
                        .child(
                            svg()
                                .path(
                                    if self.contact_panel.is_some() {
                                        Icon::ChevronUp
                                    } else {
                                        Icon::ChevronDown
                                    }
                                    .path(),
                                )
                                .size(px(13.0)),
                        )
                        .on_click(cx.listener(
                            |this, event: &ClickEvent, window, cx| {
                                this.toggle_contact_panel(event.position(), window, cx);
                            },
                        )),
                    )
                })
                .when(matches!(self.tab, Tab::Media | Tab::Status), |bar| {
                    bar.children(KindFilter::ALL.into_iter().map(|kind| {
                        chip(
                            kind.label(),
                            cx.tr(kind.label()).into(),
                            self.kind_filter == kind,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.kind_filter != kind {
                                this.kind_filter = kind;
                                this.page = 0;
                                this.reload(true, cx);
                            }
                        }))
                    }))
                })
                .when(!recordings, |bar| {
                    bar.child(
                        chip(
                            "date-all",
                            cx.tr("All dates").into(),
                            self.date_quick.is_none() && self.date_custom.is_none(),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_dates(window, cx);
                            this.page = 0;
                            this.reload(true, cx);
                        })),
                    )
                    .children(
                        [
                            ("date-today", DateFilter::Today),
                            ("date-yesterday", DateFilter::Yesterday),
                            ("date-last7", DateFilter::Last7),
                            ("date-last30", DateFilter::Last30),
                            ("date-month", DateFilter::ThisMonth),
                        ]
                        .into_iter()
                        .map(|(id, quick)| {
                            chip(
                                id,
                                cx.tr_text(&quick.label()).into(),
                                self.date_quick == Some(quick),
                                theme,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.clear_dates(window, cx);
                                    this.date_quick = Some(quick);
                                    this.page = 0;
                                    this.reload(true, cx);
                                },
                            ))
                        }),
                    )
                    .child(date_input(self.date_from.clone(), theme))
                    .child(date_input(self.date_to.clone(), theme))
                    .child(
                        chip(
                            "date-calendar",
                            cx.tr("Custom range").into(),
                            self.date_panel.is_some() || self.date_custom.is_some(),
                            theme,
                        )
                        .child(svg().path(Icon::Calendar.path()).size(px(13.0)))
                        .on_click(cx.listener(
                            |this, event: &ClickEvent, _, cx| {
                                this.toggle_date_panel(event.position(), cx);
                            },
                        )),
                    )
                    .child(
                        chip("date-apply", cx.tr("Apply dates").into(), false, theme)
                            .on_click(cx.listener(|this, _, _, cx| this.apply_dates(cx))),
                    )
                    .when(
                        self.date_quick.is_some() || self.date_custom.is_some(),
                        |bar| {
                            bar.child(
                                chip("date-reset", cx.tr("Reset dates").into(), false, theme)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_dates(window, cx);
                                        this.page = 0;
                                        this.reload(true, cx);
                                    })),
                            )
                        },
                    )
                })
                .child(div().flex_1())
                .child(
                    chip_enabled(
                        "page-prev",
                        cx.tr("Previous").into(),
                        false,
                        self.page > 0 && !self.loading,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_page(this.page.saturating_sub(1), cx);
                    })),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(page_label(self, cx)),
                )
                .child(
                    chip_enabled(
                        "page-next",
                        cx.tr("Next").into(),
                        false,
                        self.page + 1 < self.pages() && !self.loading,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_page(this.page + 1, cx);
                    })),
                )
                .when(self.filtering(), |bar| {
                    bar.child(
                        chip("clear-filters", cx.tr("Clear filters").into(), false, theme)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.contact_filter.clear();
                                this.kind_filter = KindFilter::All;
                                this.clear_dates(window, cx);
                                this.page = 0;
                                this.reload(true, cx);
                            })),
                    )
                }),
        )
    }

    /// The small From/To calendars, floating over the window
    /// under the Custom range chip: two small date-only
    /// calendars side by side, Apply reads the first page in
    /// those whole days, Clear drops the date filter. A
    /// press outside or Escape shuts it.
    pub(super) fn date_picker_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let at = self.date_panel?;
        if !self.global {
            return None;
        }
        let theme = *cx.theme();
        let side = |text: &'static str, picker: gpui::Entity<natizap_ui::DateTimePicker>| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr(text)),
                )
                .child(picker)
        };
        let panel = div()
            .id("date-calendars")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_xl()
            .bg(rgb(theme.raised))
            .map(|surface| theme.glass(surface))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.date_panel = None;
                this.date_dismissed = Some((Instant::now(), event.position));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(side("From", self.date_from_picker.clone()))
                    .child(side("To", self.date_to_picker.clone())),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1p5()
                    .child(
                        chip("date-calendar-clear", cx.tr("Clear").into(), false, theme).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.clear_dates(window, cx);
                                this.page = 0;
                                this.reload(true, cx);
                            }),
                        ),
                    )
                    .child(
                        chip(
                            "date-calendar-apply",
                            cx.tr("Apply dates").into(),
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_calendar_dates(window, cx);
                        })),
                    ),
            );
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.0))
                    .child(rise_in("date-calendars-in", panel, 6.0)),
            )
            .with_priority(2),
        )
    }

    /// The contacts droplist, floating over the window under the
    /// Contacts chip (the things under it stay put): a search
    /// box, then every contact who has something on this tab
    /// with a checkbox and their count; several can be ticked.
    /// A press outside it, the chip again, or Escape shuts it.
    pub(super) fn contact_picker(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let at = self.contact_panel?;
        if !self.global {
            return None;
        }
        let theme = *cx.theme();
        let query = self.contact_search.read(cx).text().trim().to_lowercase();
        let shown: Vec<ContactChoice> = self
            .choices()
            .into_iter()
            .filter(|choice| {
                query.is_empty()
                    || choice.title.to_lowercase().contains(&query)
                    || choice.number.as_deref().is_some_and(|number| {
                        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
                        let wanted: String = query.chars().filter(char::is_ascii_digit).collect();
                        !wanted.is_empty() && digits.contains(&wanted)
                    })
            })
            .collect();
        let shown_chats: Vec<ChatId> = shown.iter().map(|choice| choice.chat.clone()).collect();
        let panel = div()
            .id("contacts-droplist")
            .w(px(460.0))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_xl()
            .bg(rgb(theme.raised))
            .map(|surface| theme.glass(surface))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.contact_panel = None;
                this.contact_dismissed = Some((Instant::now(), event.position));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1p5()
                            .rounded_full()
                            .bg(rgb(theme.panel))
                            .text_size(px(13.5))
                            .child(
                                svg()
                                    .path(Icon::Search.path())
                                    .size(px(14.0))
                                    .flex_none()
                                    .text_color(rgb(theme.muted)),
                            )
                            .child(div().flex_1().min_w_0().child(self.contact_search.clone())),
                    )
                    .child(
                        chip(
                            "contacts-select-shown",
                            cx.tr("Select all").into(),
                            false,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.contact_filter.extend(shown_chats.iter().cloned());
                            this.page = 0;
                            this.reload(false, cx);
                        })),
                    )
                    .child(
                        chip(
                            "contacts-clear",
                            cx.tr("Clear").into(),
                            !self.contact_filter.is_empty(),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.contact_filter.is_empty() {
                                this.contact_filter.clear();
                                this.page = 0;
                                this.reload(false, cx);
                            }
                        })),
                    ),
            )
            .child(if shown.is_empty() {
                div()
                    .py_2()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No contacts match"))
                    .into_any_element()
            } else {
                div()
                    .id("contact-choices")
                    .max_h(px(260.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(shown.into_iter().map(|choice| {
                        let ticked = self.contact_filter.contains(&choice.chat);
                        let chat = choice.chat.clone();
                        let number = choice
                            .number
                            .clone()
                            .filter(|number| number.as_str() != choice.title.as_ref());
                        div()
                            .id(SharedString::from(format!(
                                "contact-filter-{}",
                                choice.chat.as_str()
                            )))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1p5()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|row| row.bg(theme.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.contact_filter.remove(&chat) {
                                    this.contact_filter.insert(chat.clone());
                                }
                                this.page = 0;
                                this.reload(false, cx);
                            }))
                            .child(select_box(ticked, theme))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .child(choice.title),
                            )
                            .when_some(number, |row, number| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.0))
                                        .text_color(rgb(theme.muted))
                                        .child(number),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(choice.count.to_string()),
                            )
                    }))
                    .into_any_element()
            });
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.0))
                    .child(rise_in("contacts-droplist-in", panel, 6.0)),
            )
            // Over the window, which is a dialog; under its menu.
            .with_priority(2),
        )
    }
}

/// Where the page stands: "Page 2 of 9 · 843 items", and
/// whether the next page is still being read.
fn page_label(browser: &MediaBrowser, cx: &Context<MediaBrowser>) -> SharedString {
    let label = format!(
        "{} {} {} {} · {} {}",
        cx.tr("Page"),
        browser.page + 1,
        cx.tr("of"),
        browser.pages(),
        browser.total,
        cx.tr("items"),
    );
    if browser.loading {
        format!("{label} · {}", cx.tr("Loading…")).into()
    } else {
        label.into()
    }
}

/// A typed day, From or To, in the filter row.
fn date_input(input: gpui::Entity<natizap_ui::TextInput>, theme: Theme) -> Div {
    div()
        .w(px(132.0))
        .flex_none()
        .flex()
        .items_center()
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
        .text_size(px(12.5))
        .child(div().flex_1().min_w_0().child(input))
}

/// A pill in the filter row, lit while it is the choice in force.
fn chip(id: &'static str, label: SharedString, on: bool, theme: Theme) -> gpui::Stateful<Div> {
    chip_enabled(id, label, on, true, theme)
}

/// The same pill, dimmed and unpressable at the first or last
/// page, or while a page is being read.
fn chip_enabled(
    id: &'static str,
    label: SharedString,
    on: bool,
    enabled: bool,
    theme: Theme,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px_3()
        .flex()
        .items_center()
        .gap_1()
        .rounded_full()
        .border_1()
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .map(|chip| {
            if enabled {
                chip.cursor_pointer()
            } else {
                chip.opacity(0.45)
            }
        })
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
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{KindFilter, contact_choices};
    use gpui::SharedString;
    use natizap_protocol::{ChatId, ContentKind};

    #[test]
    fn lists_only_contacts_with_items_once_with_counts() {
        let ana = ChatId::new("5511@s.whatsapp.net");
        let bob = ChatId::new("5522@s.whatsapp.net");
        let ana_name: SharedString = "Ana".into();
        let bob_name: SharedString = "Bob".into();
        let items = [(&ana, &ana_name), (&bob, &bob_name), (&ana, &ana_name)];
        let choices = contact_choices(items.into_iter());
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].title.as_ref(), "Ana");
        assert_eq!(choices[0].count, 2);
        assert_eq!(choices[1].title.as_ref(), "Bob");
        assert_eq!(choices[1].count, 1);
    }

    #[test]
    fn kind_filter_keeps_only_its_kind() {
        assert!(KindFilter::All.keeps(ContentKind::Photo));
        assert!(KindFilter::All.keeps(ContentKind::Video));
        assert!(KindFilter::Images.keeps(ContentKind::Photo));
        assert!(!KindFilter::Images.keeps(ContentKind::Video));
        assert!(KindFilter::Videos.keeps(ContentKind::Video));
        assert!(!KindFilter::Videos.keeps(ContentKind::Photo));
    }
}
