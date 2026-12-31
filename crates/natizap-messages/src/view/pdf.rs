//! The document reader: tabs of documents over a conversation. A PDF's
//! pages stack for continuous scrolling and are drawn lazily near the
//! ones showing, off the UI thread; Office, Markdown and text documents
//! are read as text into the same tabs. Clicking a page's half still
//! turns the page, as readers do, and a drag still selects its text.

use std::io::BufWriter;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{Context, KeyDownEvent, PathPromptOptions, Pixels, Point, Window, point, px};
use image::codecs::jpeg::JpegEncoder;
use natizap_ui::Tr as _;
use natizap_ui::{PictureSize, release_pictures, trim_memory_now};

use super::{ConversationView, DocumentMedia, DocumentTabRequested};
use crate::items::MediaView;
use crate::office::{DocumentKind, TextDocument, read_text_document};
use crate::pdf::{
    FIT_WIDTH, MAX_WIDTH, MIN_WIDTH, PdfDocument, PdfError, PdfView, Reader, ReaderError, page_at,
    stack,
};

mod interact;
mod render;

/// What reading a document open came back with.
enum Opened {
    Pdf {
        sizes: Vec<(f32, f32)>,
        first: Option<Result<PathBuf, PdfError>>,
    },
    Text(Result<TextDocument, String>),
}

impl ConversationView {
    /// The reader's tab showing, when the reader is open.
    pub(super) fn reader_tab(&self) -> Option<&PdfView> {
        self.pdf.as_ref().and_then(Reader::tab)
    }

    /// The reader's tab showing, to change.
    fn reader_tab_mut(&mut self) -> Option<&mut PdfView> {
        self.pdf.as_mut().and_then(Reader::tab_mut)
    }

    /// Opens `file` in the reader as a new tab, or switches to its tab
    /// when it is already open: opening another document never throws
    /// away the one being read. `media` is the attachment it came in,
    /// when known, for the header's Reply, Forward and Go to message.
    pub(crate) fn open_document(
        &mut self,
        name: String,
        file: PathBuf,
        media: Option<MediaView>,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = DocumentKind::of_path(&file) else {
            cx.open_with_system(&file);
            return;
        };
        if let Some(reader) = &mut self.pdf
            && let Some(index) = reader.tabs.iter().position(|tab| tab.path == file)
        {
            reader.active = index;
            if media.is_some()
                && let Some(tab) = reader.tab_mut()
            {
                tab.media = media;
            }
            self.ensure_pdf_pages(cx);
            cx.notify();
            return;
        }
        let opened_at = std::time::Instant::now();
        let dir = pages_dir(&file);
        let tab = PdfView::new(
            kind,
            name,
            file.clone(),
            dir.clone(),
            media,
            cx.focus_handle(),
        );
        let id = tab.id;
        match &mut self.pdf {
            Some(reader) => {
                reader.tabs.push(tab);
                reader.active = reader.tabs.len() - 1;
            }
            None => self.pdf = Some(Reader::new(tab)),
        }
        let path = file;
        let reading = cx.background_spawn(async move {
            if kind.is_pdf() {
                let document = PdfDocument::open(&path)?;
                let sizes = document.page_sizes();
                let first =
                    (!sizes.is_empty()).then(|| draw_document_into(&document, 0, FIT_WIDTH, &dir));
                Ok::<_, PdfError>(Opened::Pdf { sizes, first })
            } else {
                Ok(Opened::Text(read_text_document(&path, kind)))
            }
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
                tab.loading = false;
                match read {
                    Ok(Opened::Pdf { sizes, first }) if !sizes.is_empty() => {
                        tab.pages = sizes.len();
                        tab.page_sizes = sizes;
                        tracing::info!(
                            first_page_ms = opened_at.elapsed().as_millis(),
                            pages = tab.pages,
                            "document reader first page"
                        );
                        match first {
                            Some(Ok(file)) => {
                                tab.drawn.insert(0, (FIT_WIDTH, file));
                            }
                            Some(Err(error)) => {
                                tab.page_errors.insert(0, (FIT_WIDTH, error));
                            }
                            None => {}
                        }
                    }
                    Ok(Opened::Pdf { .. }) => {
                        tab.error = Some(ReaderError::Pdf(PdfError::Empty));
                    }
                    Ok(Opened::Text(Ok(document))) => tab.text = Some(document),
                    Ok(Opened::Text(Err(reason))) => {
                        tab.error = Some(ReaderError::Text(reason));
                    }
                    Err(error) => tab.error = Some(ReaderError::Pdf(error)),
                }
                this.ensure_pdf_pages(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows this document filling the pane, as its main tab
    /// asks: the same reader, its tabs and controls, in place of
    /// the chat. Already open here, it keeps its page.
    pub fn show_document_in_tab(
        &mut self,
        name: String,
        file: PathBuf,
        media: Option<DocumentMedia>,
        cx: &mut Context<Self>,
    ) {
        self.reader_in_tab = true;
        self.open_document(name, file, media.map(|media| media.0), cx);
    }

    /// Opens this document in the reader dialog, for a window
    /// with no main tab to put it in.
    pub fn open_document_dialog(
        &mut self,
        name: String,
        file: PathBuf,
        media: Option<DocumentMedia>,
        cx: &mut Context<Self>,
    ) {
        self.reader_in_tab = false;
        self.open_document(name, file, media.map(|media| media.0), cx);
    }

    /// Leaves a document's main tab for a chat's: the reader
    /// closes, its drawn pages deleted, and showing the tab again
    /// reads the document afresh.
    pub fn leave_document_tab(&mut self, cx: &mut Context<Self>) {
        if self.reader_in_tab {
            self.reader_in_tab = false;
            self.close_reader(cx);
        }
    }

    /// Asks the window for a main tab holding the document
    /// showing, as the reader's Open in new tab does: the reader
    /// stays open here, so the tab shows it at the same page.
    pub(crate) fn request_document_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        let (name, file, media) = (tab.name.clone(), tab.path.clone(), tab.media.clone());
        let source = self.log.read(cx).open_chat(self.pane).cloned();
        cx.emit(DocumentTabRequested {
            name,
            file,
            media: media.map(DocumentMedia),
            source,
        });
    }

    /// Closes the reader and every tab in it, deleting their drawn
    /// pages from the temp folder: they are private content, kept only
    /// while the documents show.
    pub(crate) fn close_reader(&mut self, cx: &mut Context<Self>) {
        self.reader_in_tab = false;
        if let Some(reader) = self.pdf.take() {
            for tab in reader.tabs {
                delete_pages_dir(tab.dir, cx);
            }
            release_pictures(PictureSize::Page, cx);
            trim_memory_now();
            cx.notify();
        }
    }

    /// Shows tab `index`.
    fn switch_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(reader) = &mut self.pdf
            && index < reader.tabs.len()
        {
            reader.active = index;
            self.ensure_pdf_pages(cx);
            cx.notify();
        }
    }

    /// Closes tab `index`, deleting its drawn pages; the reader itself
    /// closes with its last tab.
    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(reader) = &mut self.pdf else {
            return;
        };
        if index >= reader.tabs.len() {
            return;
        }
        let tab = reader.tabs.remove(index);
        delete_pages_dir(tab.dir, cx);
        if reader.tabs.is_empty() {
            self.close_reader(cx);
            return;
        }
        if reader.active >= reader.tabs.len() {
            reader.active = reader.tabs.len() - 1;
        } else if index < reader.active {
            reader.active -= 1;
        }
        self.ensure_pdf_pages(cx);
        cx.notify();
    }

    /// Picks documents from disk into reader tabs, as the tab
    /// strip's "Open file\u{2026}" asks. A main tab like a chat's
    /// is the header's "Open in new tab" instead. A picked file the reader cannot read
    /// is named, not silently dropped.
    fn open_in_new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(cx.tr("Open file\u{2026}").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picking.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for files");
                    return;
                }
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                let mut refused = false;
                for path in paths {
                    if DocumentKind::of_path(&path).is_some() {
                        let name = path
                            .file_name()
                            .map(|name| {
                                crate::media::shown_name(&name.to_string_lossy()).to_owned()
                            })
                            .unwrap_or_else(|| "Document".to_owned());
                        this.open_document(name, path, None, cx);
                    } else {
                        refused = true;
                    }
                }
                if refused {
                    this.show_media_notice(
                        "That file cannot be read here. Open it external instead.",
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Draws the pages near the one showing that are not drawn yet,
    /// and reads their written characters: the stack scrolls
    /// continuously, but only the pages around the reader's eyes are
    /// ever drawn or held. Pages far behind are let go again.
    fn ensure_pdf_pages(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        if !tab.kind.is_pdf() || tab.pages == 0 {
            return;
        }
        let (id, generation, width, page, pages) =
            (tab.id, tab.generation, tab.width, tab.page, tab.pages);
        let (tops, _) = stack(&tab.page_sizes, pages, width);
        let viewport = f32::from(tab.scroll.bounds().size.height).max(600.0);
        let scrolled = -f32::from(tab.scroll.offset().y);
        let first = page_at(&tops, scrolled).saturating_sub(2);
        let last = (page_at(&tops, scrolled + viewport) + 2).min(pages - 1);
        let wanted: Vec<usize> =
            (first.min(page.saturating_sub(2))..=last.max((page + 2).min(pages - 1))).collect();
        let (path, dir) = (tab.path.clone(), tab.dir.clone());
        let mut draw = Vec::new();
        let mut read_words = Vec::new();
        if let Some(tab) = self.reader_tab_mut() {
            // Pages far from the one showing are let go: their files
            // are pruned on disk, and holding every page of a long
            // document is the memory this reader must not take.
            tab.drawn.retain(|index, _| index.abs_diff(page) <= 10);
            tab.words.retain(|index, _| index.abs_diff(page) <= 10);
            tab.bounds
                .borrow_mut()
                .retain(|index, _| index.abs_diff(page) <= 6);
            for index in wanted {
                if !tab.is_drawn(index, width)
                    && !tab.drawing.contains(&index)
                    && !tab
                        .page_errors
                        .get(&index)
                        .is_some_and(|(at, _)| (at - width).abs() < 0.5)
                {
                    tab.drawing.insert(index);
                    draw.push(index);
                }
                if !tab.words.contains_key(&index) && !tab.words_loading.contains(&index) {
                    tab.words_loading.insert(index);
                    read_words.push(index);
                }
            }
        }
        for index in draw {
            let (path, dir) = (path.clone(), dir.clone());
            let drawing = cx.background_spawn(async move { draw_into(&path, index, width, &dir) });
            cx.spawn(async move |this, cx| {
                let drawn = drawing.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(reader) = this.pdf.as_mut() else {
                        return;
                    };
                    let Some(tab) = reader.tab_by_id(id) else {
                        return;
                    };
                    tab.drawing.remove(&index);
                    // A drawing asked for at an old zoom answers for
                    // nothing: the page is drawn again at this one.
                    if tab.generation != generation {
                        return;
                    }
                    match drawn {
                        Ok(file) => {
                            tab.page_errors.remove(&index);
                            tab.drawn.insert(index, (width, file));
                        }
                        Err(error) => {
                            tab.page_errors.insert(index, (width, error));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if !read_words.is_empty() {
            let reading = cx.background_spawn(async move {
                let document = PdfDocument::open(&path);
                read_words
                    .into_iter()
                    .map(|index| {
                        let words = document
                            .as_ref()
                            .ok()
                            .and_then(|document| document.page_words(index).ok())
                            .map(|(_, _, words)| words)
                            .unwrap_or_default();
                        (index, words)
                    })
                    .collect::<Vec<_>>()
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
                    for (index, words) in read {
                        tab.words_loading.remove(&index);
                        tab.words.insert(index, words);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Goes to page `page`, counting from zero: the stack scrolls to
    /// its top and it is drawn, with its neighbours.
    fn go_to_pdf_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        if tab.pages == 0 {
            return;
        }
        let page = page.min(tab.pages - 1);
        tab.page = page;
        tab.jump = None;
        tab.copy_notice = None;
        tab.selection = None;
        tab.drag = None;
        let top = tab.page_top(page);
        let offset = tab.scroll.offset();
        tab.scroll.set_offset(point(offset.x, px(-top)));
        tab.scrolled_to = top;
        self.ensure_pdf_pages(cx);
        cx.notify();
    }

    /// Goes to the page before or after the one showing.
    fn step_pdf_page(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        let page = tab.page.saturating_add_signed(step);
        self.go_to_pdf_page(page, cx);
    }

    /// The keyboard while the reader shows: Left and Right turn pages,
    /// Ctrl+F searches, Ctrl+W closes the tab, Ctrl+Tab moves between
    /// tabs, Ctrl+C copies a selection. While a page number or search
    /// words are typed, the field keeps its keys.
    fn pdf_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab() else {
            return;
        };
        let typing = tab.jump.is_some() || tab.search.is_some();
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.control {
            match key {
                "f" if tab.kind.is_pdf() => {
                    self.toggle_pdf_search(window, cx);
                    cx.stop_propagation();
                }
                "w" => {
                    let active = self.pdf.as_ref().map_or(0, |reader| reader.active);
                    self.close_tab(active, cx);
                    cx.stop_propagation();
                }
                "tab" => {
                    if let Some(reader) = &self.pdf
                        && reader.tabs.len() > 1
                    {
                        let count = reader.tabs.len();
                        let next = if event.keystroke.modifiers.shift {
                            (reader.active + count - 1) % count
                        } else {
                            (reader.active + 1) % count
                        };
                        self.switch_tab(next, cx);
                    }
                    cx.stop_propagation();
                }
                "c" if !typing => {
                    self.copy_pdf_selection(cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if typing || !tab.kind.is_pdf() {
            return;
        }
        let step = match key {
            "left" => -1,
            "right" => 1,
            _ => return,
        };
        self.step_pdf_page(step, cx);
        cx.stop_propagation();
    }

    /// Draws the pages wider or narrower, by `factor`, keeping the
    /// page showing at the top; a text document's text scales.
    fn zoom_pdf(&mut self, factor: f32, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        tab.width = (tab.width * factor).clamp(MIN_WIDTH, MAX_WIDTH);
        tab.generation += 1;
        tab.drawing.clear();
        if tab.kind.is_pdf() && tab.pages > 0 {
            let top = tab.page_top(tab.page);
            let offset = tab.scroll.offset();
            tab.scroll.set_offset(point(offset.x, px(-top)));
            tab.scrolled_to = top;
        }
        self.ensure_pdf_pages(cx);
        cx.notify();
    }

    /// Draws the pages as wide as a comfortable reading column.
    fn fit_pdf_width(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.reader_tab() {
            let factor = FIT_WIDTH / tab.width;
            self.zoom_pdf(factor, cx);
        }
    }

    /// Zooms by `factor`, keeping the point under `at` (in the
    /// window) where it is when there is one: Ctrl+wheel and pinch
    /// zoom into what the reader is pointing at, not the corner.
    fn zoom_pdf_at(&mut self, factor: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(tab) = self.reader_tab_mut() else {
            return;
        };
        let before = tab.width;
        tab.width = (tab.width * factor).clamp(MIN_WIDTH, MAX_WIDTH);
        tab.generation += 1;
        tab.drawing.clear();
        let actual = tab.width / before;
        if let Some(at) = at
            && (actual - 1.0).abs() > f32::EPSILON
        {
            let body = tab.scroll.bounds();
            let cursor = point(at.x - body.origin.x, at.y - body.origin.y);
            let offset = tab.scroll.offset();
            // The content point under the cursor, scaled, put back
            // under the cursor: offsets run negative as content
            // scrolls up and left.
            let moved = point(
                cursor.x - (cursor.x - offset.x) * actual,
                cursor.y - (cursor.y - offset.y) * actual,
            );
            tab.scroll.set_offset(moved);
            tab.scrolled_to = -f32::from(moved.y);
        }
        self.ensure_pdf_pages(cx);
        cx.notify();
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

/// Deletes a closed tab's drawn pages off the UI thread.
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
