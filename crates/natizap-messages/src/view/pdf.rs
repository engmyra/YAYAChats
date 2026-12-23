//! The PDF viewer: a document's pages drawn one at a time off the UI
//! thread, scrolled, zoomed, jumped through, and openable in the system's
//! own app.

use std::io::BufWriter;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, ClipboardItem, Context, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, PinchEvent, Pixels, Point, ScrollEvent, Window, canvas, div, img,
    point, px, rgb, svg,
};
use image::codecs::jpeg::JpegEncoder;
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, PictureSize, Submitted, TextInput, Tooltip,
    dialog_viewer, pictures, release_pictures, trim_memory_now,
};

use super::ConversationView;
use crate::items::MediaView;
use crate::pdf::{
    FIT_WIDTH, MAX_WIDTH, MIN_WIDTH, PdfDocument, PdfDrag, PdfError, PdfView, selected_text,
};

impl ConversationView {
    /// Opens `file` in the PDF viewer: one background read of
    /// the document gives the page count and draws the first
    /// page. Reading it once for the count and again to draw
    /// (the whole file parsed twice in series) sat in front of
    /// the first page showing. `media` is the attachment it
    /// came in, when known, for the header's Reply, Forward
    /// and Go to message.
    pub(crate) fn open_pdf(
        &mut self,
        name: String,
        file: PathBuf,
        media: Option<MediaView>,
        cx: &mut Context<Self>,
    ) {
        self.pdf_media = media;
        let opened_at = std::time::Instant::now();
        // Replacing a shown document deletes its drawn pages:
        // they are private content in the temp folder.
        if let Some(old) = self.pdf.take() {
            delete_pages_dir(old.dir.clone(), cx);
        }
        let path = file.clone();
        let dir = pages_dir(&file);
        let drawing_dir = dir.clone();
        let reading = cx.background_spawn(async move {
            let document = PdfDocument::open(&path)?;
            let pages = document.pages();
            let first =
                (pages > 0).then(|| draw_document_into(&document, 0, FIT_WIDTH, &drawing_dir));
            Ok::<_, PdfError>((pages, first))
        });
        let opened = file.clone();
        self.pdf = Some(PdfView::new(name, file, dir, cx.focus_handle()));
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this.pdf.as_mut() else {
                    return;
                };
                // Another document was opened while this one was read.
                if view.path != opened {
                    return;
                }
                match read {
                    Ok((pages, first)) if pages > 0 => {
                        view.pages = pages;
                        tracing::info!(
                            first_page_ms = opened_at.elapsed().as_millis(),
                            pages,
                            "pdf viewer first page"
                        );
                        match first {
                            // Still on the first page at fit
                            // width, as opened: show what the
                            // opening read drew. Zoomed meanwhile,
                            // draw at the width now showing.
                            Some(Ok(file))
                                if view.page == 0 && (view.width - FIT_WIDTH).abs() < 0.5 =>
                            {
                                view.drawn = Some((0, FIT_WIDTH));
                                view.image = Some(file);
                            }
                            Some(Err(error)) if view.page == 0 => {
                                view.error = Some(error);
                            }
                            _ => this.draw_pdf_page(cx),
                        }
                        this.load_pdf_words(cx);
                    }
                    Ok(_) => view.error = Some(PdfError::Empty),
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Closes the viewer and deletes its drawn pages from the
    /// temp folder: they are private content, kept only while
    /// the document shows.
    pub(crate) fn close_pdf(&mut self, cx: &mut Context<Self>) {
        self.pdf_media = None;
        if let Some(view) = self.pdf.take() {
            delete_pages_dir(view.dir.clone(), cx);
            release_pictures(PictureSize::Page, cx);
            trim_memory_now();
            cx.notify();
        }
    }

    /// Draws the page the viewer shows at the width it is drawn, off the UI
    /// thread, into the page's own file. A page drawn at that width before
    /// is shown again as it is.
    fn draw_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let (pages, page, width, dir) = (view.pages, view.page, view.width, view.dir.clone());
        if pages == 0 || view.is_drawn(page, width) {
            return;
        }
        view.generation += 1;
        let generation = view.generation;
        let path = view.path.clone();
        let drawn_for = path.clone();
        view.drawing = true;
        view.error = None;
        let drawing = cx.background_spawn(async move { draw_into(&path, page, width, &dir) });
        cx.spawn(async move |this, cx| {
            let drawn = drawing.await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this.pdf.as_mut() else {
                    return;
                };
                // A drawing asked for later answers for this one.
                if view.generation != generation || view.path != drawn_for {
                    return;
                }
                view.drawing = false;
                match drawn {
                    Ok(file) => {
                        view.drawn = Some((page, width));
                        view.image = Some(file);
                    }
                    Err(error) => {
                        view.drawn = None;
                        view.image = None;
                        view.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows page `page`, counting from zero, and draws it.
    fn go_to_pdf_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        if view.pages == 0 {
            return;
        }
        let page = page.min(view.pages - 1);
        if page != view.page {
            // The old page must not show under the new page's number
            // while the new one draws.
            view.image = None;
            view.drawn = None;
        }
        view.page = page;
        view.jump = None;
        view.copy_notice = None;
        view.words.clear();
        view.selection = None;
        view.drag = None;
        self.draw_pdf_page(cx);
        self.load_pdf_words(cx);
    }

    /// Shows the page before or after the one shown.
    fn step_pdf_page(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_ref() else {
            return;
        };
        let page = view.page.saturating_add_signed(step);
        self.go_to_pdf_page(page, cx);
    }

    /// Left and Right turn pages while the viewer holds the
    /// keyboard; while a page number is being typed, they keep
    /// moving its caret instead.
    fn pdf_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.pdf.as_ref().is_none_or(|view| view.jump.is_some()) {
            return;
        }
        if event.keystroke.modifiers.control && event.keystroke.key.as_str() == "c" {
            self.copy_pdf_selection(cx);
            cx.stop_propagation();
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            _ => return,
        };
        self.step_pdf_page(step, cx);
        cx.stop_propagation();
    }

    /// Draws the page wider or narrower, by `factor`.
    fn zoom_pdf(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(view) = self.pdf.as_mut() {
            view.width = (view.width * factor).clamp(MIN_WIDTH, MAX_WIDTH);
        }
        self.draw_pdf_page(cx);
    }

    /// Draws the page as wide as a comfortable reading column.
    fn fit_pdf_width(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.pdf.as_mut() {
            view.width = FIT_WIDTH;
        }
        self.draw_pdf_page(cx);
    }

    /// Reads the shown page's written characters off the UI thread,
    /// so text can be selected over the drawn page.
    fn load_pdf_words(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_ref() else {
            return;
        };
        if view.pages == 0 {
            return;
        }
        let (path, page) = (view.path.clone(), view.page);
        let read_for = path.clone();
        let reading = cx.background_spawn(async move {
            PdfDocument::open(&path).and_then(|document| document.page_words(page))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this.pdf.as_mut() else {
                    return;
                };
                if view.path != read_for || view.page != page {
                    return;
                }
                if let Ok((width, height, words)) = read {
                    view.page_size = (width, height);
                    view.words = words;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Zooms by `factor`, keeping the point under `at` (in the
    /// window) where it is when there is one: Ctrl+wheel and pinch
    /// zoom into what the reader is pointing at, not the corner.
    fn zoom_pdf_at(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let before = view.width;
        view.width = (view.width * factor).clamp(MIN_WIDTH, MAX_WIDTH);
        let actual = view.width / before;
        if let Some(at) = at
            && (actual - 1.0).abs() > f32::EPSILON
        {
            let body = view.scroll.bounds();
            let cursor = point(at.x - body.origin.x, at.y - body.origin.y);
            let offset = view.scroll.offset();
            // The content point under the cursor, scaled, put back
            // under the cursor: offsets run negative as content
            // scrolls up and left.
            view.scroll.set_offset(point(
                cursor.x - (cursor.x - offset.x) * actual,
                cursor.y - (cursor.y - offset.y) * actual,
            ));
        }
        self.draw_pdf_page(cx);
    }

    /// The character nearest a press at `at` in the window, as a
    /// place in the page's words.
    fn pdf_word_at(&self, at: Point<Pixels>) -> Option<usize> {
        let view = self.pdf.as_ref()?;
        let bounds = view.bounds?;
        if view.words.is_empty() || view.page_size.0 <= 0.0 {
            return None;
        }
        let scale = f64::from(view.width / view.page_size.0);
        let x = f64::from(at.x - bounds.origin.x) / scale;
        let y = f64::from(at.y - bounds.origin.y) / scale;
        view.words
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = (a.y - y).abs() * 4.0 + (a.x - x).abs();
                let db = (b.y - y).abs() * 4.0 + (b.x - x).abs();
                da.total_cmp(&db)
            })
            .map(|(index, _)| index)
    }

    /// A press on the page: remembered, so a click can turn the
    /// page and a drag can select text instead.
    fn pdf_press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let anchor = self.pdf_word_at(event.position).unwrap_or(0);
        if let Some(view) = self.pdf.as_mut() {
            view.drag = Some(PdfDrag {
                start: event.position,
                anchor,
                moved: false,
            });
        }
        cx.stop_propagation();
    }

    /// The press moving: past a few points it is a text selection,
    /// highlighted as it goes.
    fn pdf_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let Some(drag) = view.drag.as_mut() else {
            return;
        };
        let far = (event.position.x - drag.start.x).abs() > px(4.0)
            || (event.position.y - drag.start.y).abs() > px(4.0);
        if !far && !drag.moved {
            return;
        }
        drag.moved = true;
        let anchor = drag.anchor;
        if let Some(focus) = self.pdf_word_at(event.position)
            && let Some(view) = self.pdf.as_mut()
        {
            view.selection = Some((anchor, focus));
            cx.notify();
        }
    }

    /// The press lifting: a click (no drag) turns the page by the
    /// half pressed, as readers do; a drag leaves the selection
    /// standing for Ctrl+C or the copy button.
    fn pdf_release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let Some(drag) = view.drag.take() else {
            return;
        };
        cx.stop_propagation();
        if drag.moved {
            return;
        }
        // A plain click clears any selection and turns the page.
        view.selection = None;
        let Some(bounds) = view.bounds else {
            return;
        };
        let step = if event.position.x < bounds.origin.x + bounds.size.width / 2.0 {
            -1
        } else {
            1
        };
        self.step_pdf_page(step, cx);
    }

    /// Copies the selected text, when there is a selection.
    fn copy_pdf_selection(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let Some((anchor, focus)) = view.selection else {
            return;
        };
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        let text = selected_text(&view.words[from..=to.min(view.words.len().saturating_sub(1))]);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            view.copy_notice = Some("Selected text copied.");
            cx.notify();
        }
    }

    /// Asks for a page number to jump to, or stops asking.
    fn ask_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        if view.jump.take().is_some() {
            cx.notify();
            return;
        }
        let input = cx.new(|cx| TextInput::new("Page", cx));
        cx.subscribe(&input, |this, _, _: &Submitted, cx| this.jump_pdf_page(cx))
            .detach();
        if let Some(view) = self.pdf.as_mut() {
            view.jump = Some(input);
        }
        cx.notify();
    }

    /// Goes to the page number typed in, counted from one as a page is
    /// numbered on paper.
    fn jump_pdf_page(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        let Some(input) = view.jump.clone() else {
            return;
        };
        let typed = input.read(cx).text().trim().to_owned();
        let Ok(page) = typed.parse::<usize>() else {
            return;
        };
        self.go_to_pdf_page(page.max(1) - 1, cx);
    }

    /// Copies the shown page's written text, or the whole document's
    /// when `all`, to the clipboard, reading it off the UI thread. A
    /// scanned page holds no written text, and the viewer says so
    /// instead of copying nothing in silence.
    fn copy_pdf_text(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_mut() else {
            return;
        };
        if view.copying || view.pages == 0 {
            return;
        }
        view.copying = true;
        view.copy_notice = Some("Copying the text…");
        let (path, page) = (view.path.clone(), view.page);
        let copied_for = path.clone();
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
                let Some(view) = this.pdf.as_mut() else {
                    return;
                };
                // Another document was opened while this one was read.
                if view.path != copied_for {
                    return;
                }
                view.copying = false;
                view.copy_notice = Some(match read {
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

    /// Opens the document in the system's app for PDFs, for what this
    /// viewer cannot do.
    fn open_pdf_external(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_ref() else {
            return;
        };
        cx.open_with_system(&view.path);
    }

    /// The PDF viewer, while one is open.
    pub(super) fn pdf_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The viewer takes the keyboard as it opens, so Left and
        // Right turn pages; while a page number is typed, its field
        // keeps the keyboard.
        if let Some(view) = self.pdf.as_ref()
            && view.jump.is_none()
            && !view.focus.contains_focused(window, cx)
        {
            window.focus(&view.focus, cx);
        }
        let view = self.pdf.as_ref()?;
        let theme = *cx.theme();
        let page = view.page + 1;
        let pages = view.pages.max(1);
        let label = gpui::SharedString::from(format!("{page} / {pages}"));
        let zoom = gpui::SharedString::from(format!(
            "{}%",
            (view.width / FIT_WIDTH * 100.0).round().max(1.0)
        ));
        // Reply, Forward and Go to message act on the message
        // the document came in, as in the photo and video
        // viewer: from the all-chats Docs tab that message is
        // in another chat, so Reply and Go to message open
        // that chat first. No known message, no buttons.
        let bubble = self.pdf_media.as_ref().and_then(|media| {
            let mut media = media.clone();
            if media.file.is_none() {
                media.file = Some(view.path.clone());
            }
            self.media_bubble(&media, cx)
        });
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .child(
                svg()
                    .path(Icon::File.path())
                    .size(px(16.0))
                    .flex_none()
                    .text_color(rgb(theme.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.0))
                    .text_color(rgb(theme.text))
                    .child(view.name.clone()),
            )
            .children(bubble.clone().map(|bubble| {
                Button::new("pdf-reply")
                    .icon(Icon::Reply)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Reply"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_pdf(cx);
                        this.reply_from_viewer(&bubble, window, cx);
                    }))
            }))
            .children(
                bubble
                    .clone()
                    .filter(|bubble| bubble.forwardable())
                    .map(|bubble| {
                        Button::new("pdf-forward")
                            .icon(Icon::Forward)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .tooltip(cx.tr("Forward"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_pdf(cx);
                                this.forward(&bubble, cx);
                            }))
                    }),
            )
            .children(bubble.map(|bubble| {
                Button::new("pdf-go")
                    .icon(Icon::Chats)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Go to message"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to(
                            bubble.id.clone(),
                            bubble.sent_at,
                            vec![bubble.chat.clone()],
                            cx,
                        );
                    }))
            }))
            .child(
                Button::new("pdf-out")
                    .icon(Icon::Minus)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_pdf(0.8, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(zoom),
            )
            .child(
                Button::new("pdf-in")
                    .icon(Icon::Plus)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_pdf(1.25, cx))),
            )
            .child(
                Button::new("pdf-fit")
                    .label(cx.tr("Fit width"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.fit_pdf_width(cx))),
            )
            .child(
                Button::new("pdf-prev")
                    .icon(Icon::ChevronLeft)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.step_pdf_page(-1, cx))),
            )
            .child(
                Button::new("pdf-next")
                    .icon(Icon::ChevronRight)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.step_pdf_page(1, cx))),
            )
            .child(
                Button::new("pdf-page")
                    .label(label)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.ask_pdf_page(cx))),
            );
        if let Some(input) = view.jump.clone() {
            header = header.child(div().w(px(64.0)).flex_none().child(input));
        }
        let header = header
            .when(view.selection.is_some(), |header| {
                header.child(
                    Button::new("pdf-copy-selection")
                        .label(cx.tr("Copy selection"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_selection(cx))),
                )
            })
            .child(
                Button::new("pdf-copy-page")
                    .label(cx.tr("Copy page text"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_text(false, cx))),
            )
            .child(
                Button::new("pdf-copy-all")
                    .label(cx.tr("Copy all text"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_text(true, cx))),
            )
            .child(
                Button::new("pdf-external")
                    .label(cx.tr("Open external"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.open_pdf_external(cx))),
            )
            .child(
                Button::new("pdf-close")
                    .icon(Icon::Close)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.close_pdf(cx))),
            );
        let shown: AnyElement = match (view.image.clone(), view.error) {
            (_, Some(error)) => notice(error.reason(), theme, cx),
            (Some(file), None) => {
                // One surface over the picture: a click turns the
                // page by the half pressed, a drag selects the
                // written text under it. The surface sits over the
                // picture only, so plain wheel still scrolls the
                // body and the header buttons still work.
                let scale = if view.page_size.0 > 0.0 {
                    view.width / view.page_size.0
                } else {
                    1.0
                };
                let highlights: Vec<AnyElement> = match view.selection {
                    Some((anchor, focus)) => {
                        let (from, to) = (anchor.min(focus), anchor.max(focus));
                        view.words
                            .iter()
                            .skip(from)
                            .take(to - from + 1)
                            .map(|word| {
                                div()
                                    .absolute()
                                    .left(px((word.x as f32) * scale))
                                    .top(px(((word.y - word.size) as f32) * scale))
                                    .w(px(((word.end - word.x).max(1.0) as f32) * scale))
                                    .h(px((word.size as f32) * 1.25 * scale))
                                    .bg(rgb(theme.accent))
                                    .opacity(0.35)
                                    .into_any_element()
                            })
                            .collect()
                    }
                    None => Vec::new(),
                };
                let measuring = cx.weak_entity();
                // The page is shown at exactly the zoom width: without
                // an explicit size the flex body constrains the picture
                // to the panel, so the percent changed while the page
                // did not, and the leftover box painted black below it.
                // Height follows the page ratio; the old drawing scales
                // at once while the sharper one is drawn.
                let shown_height = if view.page_size.0 > 0.0 && view.page_size.1 > 0.0 {
                    view.width * view.page_size.1 / view.page_size.0
                } else {
                    view.width * 1.3
                };
                div()
                    .relative()
                    .flex_none()
                    .w(px(view.width))
                    .h(px(shown_height))
                    .bg(rgb(0xffffff))
                    .child(
                        pictures(PictureSize::Page).size_full().child(
                            img(file)
                                .id("pdf-page")
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        ),
                    )
                    .children(highlights)
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ = measuring.update(cx, |this, _| {
                                    if let Some(view) = this.pdf.as_mut() {
                                        view.bounds = Some(bounds);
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
                            .id("pdf-page-surface")
                            .absolute()
                            .inset_0()
                            .cursor_pointer()
                            .tooltip(Tooltip::text(
                                cx.tr("Drag to select text; click a side to turn the page"),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event, _, cx| this.pdf_press(event, cx)),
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
                    )
                    .into_any_element()
            }
            (None, None) => notice(
                if view.drawing {
                    "Drawing the page…"
                } else {
                    "Opening the document…"
                },
                theme,
                cx,
            ),
        };
        let body = div()
            .id("pdf-pages")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_start()
            .overflow_x_scroll()
            .overflow_y_scroll()
            .track_scroll(&view.scroll)
            // Ctrl+wheel zooms at the cursor; plain wheel keeps
            // scrolling the page, untouched.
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
            .child(shown);
        let mut panel = div()
            .id("pdf-viewer")
            .track_focus(&view.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.pdf_key(event, cx)))
            // Arrow keys as actions too: a focused field's Left/
            // Right binding otherwise eats them before key-down.
            // While a page number is typed, pdf_key leaves them.
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Left, _, cx| {
                    if this.pdf.as_ref().is_some_and(|view| view.jump.is_none()) {
                        this.step_pdf_page(-1, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &natizap_ui::text_input::Right, _, cx| {
                    if this.pdf.as_ref().is_some_and(|view| view.jump.is_none()) {
                        this.step_pdf_page(1, cx);
                    }
                }),
            )
            .occlude()
            .w(px(880.0))
            .h(px(760.0))
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .child(header);
        if let Some(notice) = view.copy_notice {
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
        // links and docs window, the viewer must come in front of
        // it, not behind it; closing it leaves that window
        // showing again, as the photo viewer does.
        Some(
            dialog_viewer(
                window,
                panel,
                move |_, cx| {
                    let _ = closing.update(cx, |this, cx| this.close_pdf(cx));
                },
                theme,
            )
            .into_any_element(),
        )
    }
}

/// Where the drawn pages of `document` are kept: a folder of its own, so a
/// page is drawn once and shown again at once.
fn pages_dir(document: &std::path::Path) -> PathBuf {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash as _, Hasher as _};

    let mut name = document
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".to_owned());
    name.retain(|character| character.is_ascii_alphanumeric() || character == '.');
    // Two documents can share a name, and one can be replaced under the
    // same name: the folder is keyed by which file it is, not its name
    // alone, or the second would show the first's pages.
    let mut hasher = DefaultHasher::new();
    document.hash(&mut hasher);
    if let Ok(meta) = std::fs::metadata(document) {
        meta.len().hash(&mut hasher);
        if let Ok(modified) = meta.modified()
            && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            since.as_nanos().hash(&mut hasher);
        }
    }
    std::env::temp_dir().join("yayachats-pdf").join(format!(
        "{}-{:x}-{}",
        std::process::id(),
        hasher.finish(),
        name
    ))
}

/// How many drawn pages one document keeps: older ones are dropped, so
/// reading a long PDF at several zooms does not fill the temp folder.
const KEPT_PAGES: usize = 24;

/// Drops all but the newest [`KEPT_PAGES`] drawn pages under `dir`.
fn prune_pages(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut pages: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    if pages.len() <= KEPT_PAGES {
        return;
    }
    pages.sort_by_key(|(modified, _)| *modified);
    for (_, stale) in &pages[..pages.len() - KEPT_PAGES] {
        let _ = std::fs::remove_file(stale);
    }
}

/// Draws page `page` of the PDF at `path` about `width` points wide, into
/// the page's own file under `dir`, and hands back where it is. Blocks while
/// it reads and draws; run it off the UI thread.
fn draw_into(
    path: &std::path::Path,
    page: usize,
    width: f32,
    dir: &std::path::Path,
) -> Result<PathBuf, PdfError> {
    let file = dir.join(format!("page-{page}-{width}.jpg"));
    if file.exists() {
        return Ok(file);
    }
    let document = PdfDocument::open(path)?;
    draw_document_into(&document, page, width, dir)
}

/// Draws `page` of an already-open `document` into its file
/// under `dir`, as [`draw_into`] does from a path.
fn draw_document_into(
    document: &PdfDocument,
    page: usize,
    width: f32,
    dir: &std::path::Path,
) -> Result<PathBuf, PdfError> {
    let file = dir.join(format!("page-{page}-{width}.jpg"));
    if file.exists() {
        return Ok(file);
    }
    let image = document.draw(page, width)?;
    std::fs::create_dir_all(dir).map_err(|_| PdfError::Drawing)?;
    // Written aside and renamed, so a half-written page never shows.
    let partial = file.with_extension("part");
    {
        let mut out =
            BufWriter::new(std::fs::File::create(&partial).map_err(|_| PdfError::Drawing)?);
        JpegEncoder::new_with_quality(&mut out, 88)
            .encode_image(&image)
            .map_err(|_| PdfError::Drawing)?;
    }
    std::fs::rename(&partial, &file).map_err(|_| PdfError::Drawing)?;
    prune_pages(dir);
    Ok(file)
}

/// A line where the page would be: what is happening, or what went wrong.
fn notice(
    text: &'static str,
    theme: natizap_ui::theme::Theme,
    cx: &Context<ConversationView>,
) -> AnyElement {
    div()
        .py_16()
        .text_size(px(13.5))
        .text_color(rgb(theme.muted))
        .child(cx.tr(text))
        .into_any_element()
}

/// Deletes a closed document's drawn pages off the UI thread.
/// The folder is renamed aside first: reopening the same
/// document at once draws into the same folder name, and the
/// deletion must never take the new pages with the old.
fn delete_pages_dir(dir: PathBuf, cx: &mut Context<ConversationView>) {
    let aside = dir.with_extension(format!(
        "gone-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    let target = if std::fs::rename(&dir, &aside).is_ok() {
        aside
    } else {
        dir
    };
    cx.background_spawn(async move {
        let _ = std::fs::remove_dir_all(target);
    })
    .detach();
}
