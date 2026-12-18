//! The PDF viewer: a document's pages drawn one at a time off the UI
//! thread, scrolled, zoomed, jumped through, and openable in the system's
//! own app.

use std::io::BufWriter;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, ClipboardItem, Context, KeyDownEvent, Window, div, img, px, relative, rgb, svg,
};
use image::codecs::jpeg::JpegEncoder;
use natizap_ui::Tr as _;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Submitted, TextInput, Tooltip, dialog_viewer,
};

use super::ConversationView;
use crate::pdf::{FIT_WIDTH, MAX_WIDTH, MIN_WIDTH, PdfDocument, PdfError, PdfView};

impl ConversationView {
    /// Opens `file` in the PDF viewer: its page count is read first, then
    /// its first page is drawn.
    pub(crate) fn open_pdf(&mut self, name: String, file: PathBuf, cx: &mut Context<Self>) {
        let path = file.clone();
        let reading = cx.background_spawn(async move {
            PdfDocument::open(&path).map(|document| document.pages())
        });
        let opened = file.clone();
        let dir = pages_dir(&file);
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
                    Ok(pages) if pages > 0 => {
                        view.pages = pages;
                        this.draw_pdf_page(cx);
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

    /// Closes the viewer.
    pub(crate) fn close_pdf(&mut self, cx: &mut Context<Self>) {
        if self.pdf.take().is_some() {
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
        self.draw_pdf_page(cx);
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
                // Clicking the page turns it, as readers do: the
                // right half goes on, the left half goes back. The
                // zones sit over the picture only, so the wheel
                // still scrolls, the header buttons still work, and
                // the first and last page simply have nowhere to go.
                let can_back = view.page > 0;
                let can_on = view.page + 1 < view.pages;
                div()
                    .relative()
                    .flex_none()
                    .child(img(file).id("pdf-page").flex_none())
                    .child(
                        div()
                            .id("pdf-page-prev-zone")
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(relative(0.5))
                            .tooltip(Tooltip::text(cx.tr(if can_back {
                                "Previous page"
                            } else {
                                "First page"
                            })))
                            .when(can_back, |zone| {
                                zone.cursor_pointer().on_click(
                                    cx.listener(|this, _, _, cx| this.step_pdf_page(-1, cx)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("pdf-page-next-zone")
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(relative(0.5))
                            .tooltip(Tooltip::text(cx.tr(if can_on {
                                "Next page"
                            } else {
                                "Last page"
                            })))
                            .when(can_on, |zone| {
                                zone.cursor_pointer().on_click(
                                    cx.listener(|this, _, _, cx| this.step_pdf_page(1, cx)),
                                )
                            }),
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
            .justify_center()
            .overflow_x_scroll()
            .overflow_y_scroll()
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
    let image = PdfDocument::open(path).and_then(|document| document.draw(page, width))?;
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
