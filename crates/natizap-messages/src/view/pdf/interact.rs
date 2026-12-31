//! Pressing, dragging, searching and copying in the document reader:
//! a click turns the page, a drag selects its text, and search steps
//! through the written words.

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Focusable as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Window, point, px,
};
use natizap_ui::Tr as _;
use natizap_ui::{Submitted, TextInput};

use super::super::ConversationView;
use crate::pdf::{PdfDocument, PdfDrag, SearchHit, selected_text};

impl ConversationView {
    /// The character nearest a press at `at` in the window, on page
    /// `page`, as a place in that page's words.
    fn pdf_word_at(&self, page: usize, at: Point<Pixels>) -> Option<usize> {
        let tab = self.reader_tab()?;
        let bounds = tab.bounds.borrow().get(&page).copied()?;
        let words = tab.words.get(&page)?;
        let (page_width, _) = tab.page_sizes.get(page).copied()?;
        if words.is_empty() || page_width <= 0.0 {
            return None;
        }
        let scale = f64::from(tab.width / page_width);
        let x = f64::from(at.x - bounds.origin.x) / scale;
        let y = f64::from(at.y - bounds.origin.y) / scale;
        words
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = (a.y - y).abs() * 4.0 + (a.x - x).abs();
                let db = (b.y - y).abs() * 4.0 + (b.x - x).abs();
                da.total_cmp(&db)
            })
            .map(|(index, _)| index)
    }

    /// A press on a page: remembered, so a click can turn the page
    /// and a drag can select text instead. Scrolling stays the
    /// wheel's and the trackpad's, untouched by the press.
    pub(super) fn pdf_press(
        &mut self,
        page: usize,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let anchor = self.pdf_word_at(page, event.position).unwrap_or(0);
        if let Some(tab) = self.reader_tab_mut() {
            tab.drag = Some(PdfDrag {
                page,
                start: event.position,
                anchor,
                moved: false,
            });
        }
        cx.stop_propagation();
    }

    /// The press moving: past a few points it is a text selection,
    /// highlighted as it goes.
    pub(super) fn pdf_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        let Some(drag) = tab.drag.as_mut() else {
            return;
        };
        let far = (event.position.x - drag.start.x).abs() > px(4.0)
            || (event.position.y - drag.start.y).abs() > px(4.0);
        if !far && !drag.moved {
            return;
        }
        drag.moved = true;
        let (page, anchor) = (drag.page, drag.anchor);
        if let Some(focus) = self.pdf_word_at(page, event.position)
            && let Some(tab) = self.reader_tab_mut()
        {
            tab.selection = Some((page, anchor, focus));
            cx.notify();
        }
    }

    /// The press lifting: a click (no drag) turns the page by the
    /// half pressed, as readers do; a drag leaves the selection
    /// standing for Ctrl+C or the copy button.
    pub(super) fn pdf_release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        let Some(drag) = tab.drag.take() else {
            return;
        };
        cx.stop_propagation();
        if drag.moved {
            return;
        }
        // A plain click clears any selection and turns the page.
        tab.selection = None;
        let Some(bounds) = tab.bounds.borrow().get(&drag.page).copied() else {
            return;
        };
        let step = if event.position.x < bounds.origin.x + bounds.size.width / 2.0 {
            -1_isize
        } else {
            1
        };
        let page = drag.page.saturating_add_signed(step);
        self.go_to_pdf_page(page, cx);
    }

    /// Copies the selected text, when there is a selection.
    pub(super) fn copy_pdf_selection(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        let Some((page, anchor, focus)) = tab.selection else {
            return;
        };
        let Some(words) = tab.words.get(&page) else {
            return;
        };
        if words.is_empty() {
            return;
        }
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        let text = selected_text(&words[from..=to.min(words.len() - 1)]);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            tab.copy_notice = Some("Selected text copied.");
            cx.notify();
        }
    }

    /// Asks for a page number to jump to, or stops asking.
    pub(super) fn ask_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        if tab.jump.take().is_some() {
            cx.notify();
            return;
        }
        let input = cx.new(|cx| TextInput::new("Page", cx));
        cx.subscribe(&input, |this, _, _: &Submitted, cx| this.jump_pdf_page(cx))
            .detach();
        if let Some(tab) = self.reader_tab_mut() {
            tab.jump = Some(input);
        }
        cx.notify();
    }

    /// Goes to the page number typed in, counted from one as a page is
    /// numbered on paper.
    fn jump_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        let Some(input) = tab.jump.clone() else {
            return;
        };
        let typed = input.read(cx).text().trim().to_owned();
        let Ok(page) = typed.parse::<usize>() else {
            return;
        };
        self.go_to_pdf_page(page.max(1) - 1, cx);
    }

    /// Opens the search field, or closes it and its hits.
    pub(super) fn toggle_pdf_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        if tab.search.take().is_some() {
            tab.search_hits.clear();
            tab.search_at = None;
            tab.search_query.clear();
            tab.searched = false;
            tab.searching = false;
            tab.search_generation += 1;
            cx.notify();
            return;
        }
        let input = cx.new(|cx| TextInput::new(cx.tr("Search in document"), cx));
        cx.observe(&input, |this, _, cx| this.search_typed(cx))
            .detach();
        cx.subscribe(&input, |this, _, _: &Submitted, cx| {
            this.step_pdf_search(1, cx);
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        if let Some(tab) = self.reader_tab_mut() {
            tab.search = Some(input);
        }
        cx.notify();
    }

    /// Searches again as the words are typed: the whole document's
    /// written text, off the UI thread, the first hit shown.
    fn search_typed(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        let Some(input) = tab.search.clone() else {
            return;
        };
        let query = input.read(cx).text().trim().to_owned();
        if query == tab.search_query {
            return;
        }
        let (id, path) = (tab.id, tab.path.clone());
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        tab.search_query.clone_from(&query);
        tab.search_hits.clear();
        tab.search_at = None;
        tab.searched = false;
        tab.search_generation += 1;
        let generation = tab.search_generation;
        if query.is_empty() {
            tab.searching = false;
            cx.notify();
            return;
        }
        tab.searching = true;
        let searching = cx.background_spawn(async move {
            PdfDocument::open(&path).and_then(|document| document.search(&query))
        });
        cx.spawn(async move |this, cx| {
            let found = searching.await;
            let _ = this.update(cx, |this, cx| {
                let Some(reader) = this.pdf.as_mut() else {
                    return;
                };
                let Some(tab) = reader.tab_by_id(id) else {
                    return;
                };
                if tab.search_generation != generation {
                    return;
                }
                tab.searching = false;
                tab.searched = true;
                tab.search_hits = found.unwrap_or_default();
                tab.search_at = (!tab.search_hits.is_empty()).then_some(0);
                if let Some(hit) = tab.search_hits.first().copied() {
                    this.scroll_to_hit(hit, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Steps to the next or previous search hit, wrapping around.
    pub(super) fn step_pdf_search(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        if tab.search_hits.is_empty() {
            return;
        }
        let count = tab.search_hits.len();
        let at = match tab.search_at {
            Some(at) => (at as isize + step).rem_euclid(count as isize) as usize,
            None => 0,
        };
        tab.search_at = Some(at);
        let hit = tab.search_hits[at];
        self.scroll_to_hit(hit, cx);
        cx.notify();
    }

    /// Scrolls the stack to a search hit, drawing its page and
    /// reading its words so the hit lights up there.
    fn scroll_to_hit(&mut self, hit: SearchHit, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        tab.page = hit.page;
        let scale = tab
            .page_sizes
            .get(hit.page)
            .filter(|(width, _)| *width > 0.0)
            .map_or(1.0, |(width, _)| tab.width / width);
        let top = (tab.page_top(hit.page) + hit.y as f32 * scale - 140.0).max(0.0);
        let offset = tab.scroll.offset();
        tab.scroll.set_offset(point(offset.x, px(-top)));
        tab.scrolled_to = top;
        self.ensure_pdf_pages(cx);
    }

    /// Copies the showing page's written text, or the whole
    /// document's when `all`, to the clipboard, reading it off the UI
    /// thread. A scanned page holds no written text, and the reader
    /// says so instead of copying nothing in silence. A text
    /// document copies what it was read as.
    pub(super) fn copy_pdf_text(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        if tab.copying {
            return;
        }
        if !tab.kind.is_pdf() {
            if let Some(document) = &tab.text {
                let text = document.plain_text();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    tab.copy_notice = Some("All the document's text copied.");
                    cx.notify();
                }
            }
            return;
        }
        if tab.pages == 0 {
            return;
        }
        tab.copying = true;
        tab.copy_notice = Some("Copying the text…");
        let (id, path, page) = (tab.id, tab.path.clone(), tab.page);
        let reading = cx.background_spawn(async move {
            PdfDocument::open(&path).and_then(|document| {
                if all {
                    document.all_text()
                } else {
                    document.page_text(page)
                }
            })
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(reader) = this.pdf.as_mut() else {
                    return;
                };
                let Some(tab) = reader.tab_by_id(id) else {
                    return;
                };
                tab.copying = false;
                tab.copy_notice = Some(match read {
                    Ok(text) if text.trim().is_empty() => {
                        "No written text here: a scanned page's words are a picture."
                    }
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        if all {
                            "All the document's text copied."
                        } else {
                            "Page text copied."
                        }
                    }
                    Err(_) => "The text could not be read from this PDF.",
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the document in the system's app for it, for what this
    /// reader cannot do.
    pub(super) fn open_pdf_external(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        cx.open_with_system(&tab.path);
    }
}
