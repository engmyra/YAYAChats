//! How the document reader is drawn: its tab strip, the showing
//! document's header, its search row, and its body — a PDF's pages
//! stacked, or a text document's blocks.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, MouseButton, ObjectFit, PinchEvent, ScrollEvent, SharedString, Window,
    canvas, div, img, px, rgb,
};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{PictureSize, Tooltip, dialog_viewer, pictures};

use super::super::ConversationView;
use crate::pdf::{PAGE_GAP, PdfView, ReaderError, page_at, stack};
use text::notice;

mod header;
mod text;

impl ConversationView {
    /// The document reader, while it is open.
    pub(crate) fn pdf_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The page number follows the scroll: a scroll the reader
        // made since the last showing moves it, and the pages around
        // the new place are drawn. A jump sets both together, so it
        // is never read back as a scroll.
        if let Some(tab) = self.reader_tab_mut()
            && tab.kind.is_pdf()
            && tab.pages > 0
        {
            let scrolled = -f32::from(tab.scroll.offset().y);
            if (scrolled - tab.scrolled_to).abs() > 1.0 {
                let (tops, _) = stack(&tab.page_sizes, tab.pages, tab.width);
                let viewport = f32::from(tab.scroll.bounds().size.height).max(600.0);
                tab.page = page_at(&tops, scrolled + viewport * 0.35);
                tab.scrolled_to = scrolled;
            }
        }
        self.ensure_pdf_pages(cx);
        // The reader takes the keyboard as it opens, so Left and
        // Right turn pages; while a page number or search words are
        // typed, their field keeps the keyboard.
        if let Some(tab) = self.reader_tab()
            && tab.jump.is_none()
            && tab.search.is_none()
            && !tab.focus.contains_focused(window, cx)
        {
            window.focus(&tab.focus, cx);
        }
        let reader = self.pdf.as_ref()?;
        let tab = reader.tab()?;
        let theme = *cx.theme();
        let tabs = self.tab_strip(theme, cx);
        let header = self.reader_header(tab, theme, cx);
        let search = self.search_row(tab, theme, cx);
        let body = if let Some(error) = &tab.error {
            notice(
                match error {
                    ReaderError::Pdf(error) => cx.tr(error.reason()).to_owned(),
                    ReaderError::Text(reason) => reason.clone(),
                },
                theme,
            )
        } else if tab.loading {
            notice(
                cx.tr(if tab.kind.is_pdf() {
                    "Opening the document…"
                } else {
                    "Reading the document…"
                })
                .to_owned(),
                theme,
            )
        } else if tab.kind.is_pdf() {
            self.pdf_body(tab, theme, cx)
        } else {
            self.text_body(tab, theme, cx)
        };
        let mut panel = div()
            .id("pdf-viewer")
            .track_focus(&tab.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.pdf_key(event, window, cx)))
            // Arrow keys as actions too: a focused field's Left/
            // Right binding otherwise eats them before key-down.
            // While a page number or search words are typed, the
            // field keeps them.
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Left, _, cx| {
                    if this
                        .reader_tab()
                        .is_some_and(|tab| tab.jump.is_none() && tab.search.is_none())
                    {
                        this.step_pdf_page(-1, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Right, _, cx| {
                    if this
                        .reader_tab()
                        .is_some_and(|tab| tab.jump.is_none() && tab.search.is_none())
                    {
                        this.step_pdf_page(1, cx);
                    }
                }),
            )
            .occlude()
            .when(self.reader_in_tab, |panel| panel.size_full())
            .when(!self.reader_in_tab, |panel| panel.w(px(880.0)).h(px(760.0)))
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .child(tabs)
            .child(header);
        if let Some(search) = search {
            panel = panel.child(search);
        }
        if let Some(notice) = tab.copy_notice {
            panel = panel.child(
                div()
                    .flex_none()
                    .px_3()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(notice)),
            );
        }
        let panel = panel.child(body);
        let closing = cx.weak_entity();
        // Priority 3, above a dialog's 2: opened from the media,
        // links and docs window, the reader must come in front of
        // it, not behind it; closing it leaves that window
        // showing again, as the photo viewer does.
        if self.reader_in_tab {
            // In a main tab the reader is the pane itself: no
            // dialog, no dimmed chat behind it.
            return Some(panel.into_any_element());
        }
        Some(
            dialog_viewer(
                window,
                panel,
                move |_, cx| {
                    let _ = closing.update(cx, |this, cx| this.close_reader(cx));
                },
                theme,
            )
            .into_any_element(),
        )
    }

    /// A PDF's body: its pages stacked for continuous scrolling, only
    /// the pages around the showing one drawn as elements, spacers
    /// holding the rest of the stack's height.
    fn pdf_body(&self, tab: &PdfView, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let (tops, heights) = stack(&tab.page_sizes, tab.pages, tab.width);
        let viewport = f32::from(tab.scroll.bounds().size.height).max(600.0);
        let scrolled = -f32::from(tab.scroll.offset().y);
        let first = page_at(&tops, scrolled).saturating_sub(3);
        let last = (page_at(&tops, scrolled + viewport) + 3).min(tab.pages.saturating_sub(1));
        let total =
            tops.last().copied().unwrap_or(0.0) + heights.last().copied().unwrap_or(0.0) + PAGE_GAP;
        let mut column = div()
            .w_full()
            .min_w(px(tab.width + 32.0))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(PAGE_GAP));
        if first > 0 {
            column = column.child(div().flex_none().h(px(tops[first])));
        }
        for index in first..=last {
            column = column.child(self.pdf_page(tab, index, heights[index], theme, cx));
        }
        let below = total - (tops[last] + heights[last] + PAGE_GAP);
        if below > 0.0 {
            column = column.child(div().flex_none().h(px(below)));
        }
        div()
            .id("pdf-pages")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_x_scroll()
            .overflow_y_scroll()
            .track_scroll(&tab.scroll)
            // Ctrl+wheel zooms at the cursor; plain wheel keeps
            // scrolling the stack, untouched.
            .on_scroll_wheel(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if event.modifiers.control {
                    let delta = event.delta.pixel_delta(px(20.0)).y;
                    if delta != px(0.0) {
                        let factor = (-f32::from(delta) * 0.002).exp();
                        this.zoom_pdf_at(factor, Some(event.position), cx);
                    }
                    cx.stop_propagation();
                }
            }))
            // Pinch zooms at its centre, where the platform
            // reports the gesture.
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                if event.delta != 0.0 {
                    this.zoom_pdf_at(1.0 + event.delta, Some(event.position), cx);
                    cx.stop_propagation();
                }
            }))
            .child(column)
            .into_any_element()
    }

    /// One stacked page: its drawing when it has one, a named place
    /// while it draws, its selection and search hits lit over it, and
    /// the surface a click turns it by and a drag selects on.
    fn pdf_page(
        &self,
        tab: &PdfView,
        index: usize,
        height: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = tab
            .page_sizes
            .get(index)
            .filter(|(width, _)| *width > 0.0)
            .map_or(1.0, |(width, _)| tab.width / width);
        let mut highlights: Vec<AnyElement> = Vec::new();
        if let Some(words) = tab.words.get(&index) {
            let mut light = |from: usize, to: usize, opacity: f32, highlights: &mut Vec<_>| {
                for word in words.iter().skip(from).take(to.saturating_sub(from) + 1) {
                    highlights.push(
                        div()
                            .absolute()
                            .left(px(word.x as f32 * scale))
                            .top(px((word.y - word.size) as f32 * scale))
                            .w(px(((word.end - word.x).max(1.0)) as f32 * scale))
                            .h(px(word.size as f32 * 1.25 * scale))
                            .bg(rgb(theme.accent))
                            .opacity(opacity)
                            .into_any_element(),
                    );
                }
            };
            // Every hit on this page faintly, the one standing on
            // strongly; a page of hits is capped so lighting them
            // cannot bury the page in elements.
            for (at, hit) in tab
                .search_hits
                .iter()
                .enumerate()
                .filter(|(_, hit)| hit.page == index)
                .take(200)
            {
                let opacity = if tab.search_at == Some(at) {
                    0.55
                } else {
                    0.25
                };
                light(hit.from, hit.to, opacity, &mut highlights);
            }
            if let Some((page, anchor, focus)) = tab.selection
                && page == index
            {
                light(anchor.min(focus), anchor.max(focus), 0.35, &mut highlights);
            }
        }
        let drawn = tab.drawn.get(&index).map(|(_, file)| file.clone());
        let inner: AnyElement = match drawn {
            Some(file) => pictures(PictureSize::Page)
                .size_full()
                .child(
                    img(file)
                        .id(SharedString::from(format!("pdf-page-{index}")))
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
                .into_any_element(),
            None => {
                let text = match tab.page_errors.get(&index) {
                    Some((_, error)) => cx.tr(error.reason()).to_owned(),
                    None => format!("{} {}", cx.tr("Drawing page"), index + 1),
                };
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.muted))
                    .child(text)
                    .into_any_element()
            }
        };
        let measuring = cx.weak_entity();
        div()
            .flex_none()
            .pb(px(PAGE_GAP))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(tab.width))
                    .h(px(height))
                    .bg(rgb(0xffffff))
                    .child(inner)
                    .children(highlights)
                    .child(
                        div()
                            .absolute()
                            .bottom_2()
                            .right_2()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(theme.scrim)
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text))
                            .child(format!("{} / {}", index + 1, tab.pages)),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ = measuring.update(cx, |this, _| {
                                    if let Some(tab) = this.reader_tab_mut() {
                                        tab.bounds.insert(index, bounds);
                                    }
                                });
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pdf-page-surface-{index}")))
                            .absolute()
                            .inset_0()
                            .cursor_pointer()
                            .tooltip(Tooltip::text(cx.tr(
                                "Scroll to read; drag to select text; click a side to turn \
                                 the page",
                            )))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event, _, cx| {
                                    this.pdf_press(index, event, cx);
                                }),
                            )
                            .on_mouse_move(
                                cx.listener(|this, event, _, cx| this.pdf_drag(event, cx)),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, event, _, cx| this.pdf_release(event, cx)),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, event, _, cx| this.pdf_release(event, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}
