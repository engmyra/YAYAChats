//! PDFs shown in the app: a document read once, its pages drawn one at a
//! time, off the UI thread.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use gpui::{Bounds, Entity, FocusHandle, Pixels, Point, ScrollHandle};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt as _, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::RgbaImage;
use natizap_ui::TextInput;

/// How wide a page is drawn at fit width, in points: a comfortable reading
/// column that the zoom scales from.
pub(crate) const FIT_WIDTH: f32 = 900.0;

/// The narrowest and widest a page is drawn, in points.
pub(crate) const MIN_WIDTH: f32 = 240.0;
pub(crate) const MAX_WIDTH: f32 = 3600.0;

/// The tallest a page is drawn, in points: a very tall page is drawn
/// narrower rather than into an unbounded picture.
const MAX_HEIGHT: f32 = 6000.0;

/// Why a PDF cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PdfError {
    #[error("the file could not be read")]
    Unreadable,
    #[error("the PDF is damaged or needs a password")]
    Damaged,
    #[error("the PDF has no pages")]
    Empty,
    #[error("drawing the page failed")]
    Drawing,
}

impl PdfError {
    /// What the viewer says went wrong, in the reader's words.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Unreadable => "The file could not be read.",
            Self::Damaged => {
                "This PDF is damaged or needs a password, so its pages cannot be drawn here."
            }
            Self::Empty => "This PDF has no pages.",
            Self::Drawing => "This page could not be drawn.",
        }
    }
}

/// A PDF open for reading: the file read whole, and its pages drawn on
/// demand.
pub(crate) struct PdfDocument {
    pdf: Pdf,
}

impl PdfDocument {
    /// Opens the PDF at `path`, reading the whole file.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read, or is not a PDF this build can
    /// parse: damaged, or locked behind a password.
    pub(crate) fn open(path: &std::path::Path) -> Result<Self, PdfError> {
        let bytes = std::fs::read(path).map_err(|_| PdfError::Unreadable)?;
        Self::from_bytes(bytes)
    }

    /// Reads the PDF in `bytes`.
    ///
    /// # Errors
    ///
    /// Fails when the bytes are not a PDF this build can parse.
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Result<Self, PdfError> {
        // The PDF comes from whoever sent it: parsing it must not take
        // the app down with it, any more than drawing it may.
        let pdf = catch_unwind(AssertUnwindSafe(|| Pdf::new(bytes)))
            .map_err(|_| PdfError::Damaged)?
            .map_err(|_| PdfError::Damaged)?;
        Ok(Self { pdf })
    }

    /// How many pages it has.
    pub(crate) fn pages(&self) -> usize {
        catch_unwind(AssertUnwindSafe(|| self.pdf.pages().len())).unwrap_or(0)
    }

    /// The text written on page `index`, line by line as it is laid out.
    /// Empty when the page holds no written text, as a scanned page does
    /// not: its words are a picture, and only reading the picture (OCR)
    /// could get them. Blocks while it reads; run it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when there is no such page, or reading it trips over the file.
    pub(crate) fn page_text(&self, index: usize) -> Result<String, PdfError> {
        let cache = InterpreterCache::new();
        self.text_of(index, &cache)
    }

    /// The text written on every page, pages apart by a blank line. A page
    /// with no written text contributes nothing. Blocks while it reads;
    /// run it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when reading a page trips over the file.
    pub(crate) fn all_text(&self) -> Result<String, PdfError> {
        let cache = InterpreterCache::new();
        let mut pages = Vec::new();
        for index in 0..self.pages() {
            let text = self.text_of(index, &cache)?;
            if !text.trim().is_empty() {
                pages.push(text);
            }
        }
        Ok(pages.join("\n\n"))
    }

    /// The written characters of page `index` with their places, and
    /// the page's size in points, for selecting text over the drawn
    /// page. Blocks while it reads; run it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when there is no such page, or reading it trips over the file.
    pub(crate) fn page_words(&self, index: usize) -> Result<(f32, f32, Vec<Written>), PdfError> {
        let cache = InterpreterCache::new();
        let (width, height, collector) = self.collect(index, &cache)?;
        Ok((width, height, collector.written))
    }

    /// The text of one page, read with `cache` shared across the document.
    fn text_of<'a>(
        &'a self,
        index: usize,
        cache: &InterpreterCache<'a>,
    ) -> Result<String, PdfError> {
        Ok(self.collect(index, cache)?.2.into_text())
    }

    /// The written characters of one page, read with `cache` shared
    /// across the document, with the page's size in points.
    fn collect<'a>(
        &'a self,
        index: usize,
        cache: &InterpreterCache<'a>,
    ) -> Result<(f32, f32, TextCollector), PdfError> {
        let page = catch_unwind(AssertUnwindSafe(|| self.pdf.pages().get(index)))
            .map_err(|_| PdfError::Drawing)?
            .ok_or(PdfError::Empty)?;
        let (width, height) = catch_unwind(AssertUnwindSafe(|| page.render_dimensions()))
            .map_err(|_| PdfError::Drawing)?;
        let mut collector = TextCollector::default();
        // The PDF comes from whoever sent it: reading its text must not
        // take the app down with it, any more than drawing it may.
        catch_unwind(AssertUnwindSafe(|| {
            let mut context = Context::new(
                page.initial_transform(true).to_kurbo(),
                Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
                cache,
                page.xref(),
                InterpreterSettings::default(),
            );
            interpret_page(page, &mut context, &mut collector);
        }))
        .map_err(|_| PdfError::Drawing)?;
        Ok((width, height, collector))
    }

    /// Draws page `index` about `width` points wide, on white. Blocks while
    /// it draws; run it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when there is no such page, or drawing it trips over the file.
    pub(crate) fn draw(&self, index: usize, width: f32) -> Result<RgbaImage, PdfError> {
        let page = catch_unwind(AssertUnwindSafe(|| self.pdf.pages().get(index)))
            .map_err(|_| PdfError::Drawing)?
            .ok_or(PdfError::Empty)?;
        let (page_width, page_height) = catch_unwind(AssertUnwindSafe(|| page.render_dimensions()))
            .map_err(|_| PdfError::Drawing)?;
        let scale = (width / page_width.max(1.0)).min(MAX_HEIGHT / page_height.max(1.0));
        let settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
        // The PDF comes from whoever sent it: a renderer still missing pieces
        // may trip over a file made to break it, and that must not take the
        // app down with it.
        let pixmap = catch_unwind(AssertUnwindSafe(|| {
            render(
                page,
                &RenderCache::new(),
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &settings,
            )
        }))
        .map_err(|_| PdfError::Drawing)?;
        // Drawn on white, so every pixel is opaque and premultiplying changed
        // nothing.
        RgbaImage::from_raw(
            u32::from(pixmap.width()),
            u32::from(pixmap.height()),
            pixmap.data_as_u8_slice().to_vec(),
        )
        .ok_or(PdfError::Drawing)
    }
}

/// One written character of a page, where it stands and how big it is
/// written, so the page's lines and words can be put back together.
#[derive(Debug, Clone)]
pub(crate) struct Written {
    /// Where the character starts, across the page.
    pub(crate) x: f64,
    /// Where the character stands, down the page.
    pub(crate) y: f64,
    /// Where the character ends, across the page.
    pub(crate) end: f64,
    /// How big it is written, in points.
    pub(crate) size: f64,
    /// The character itself, or the few a ligature stands for.
    pub(crate) text: String,
}

/// The characters between two places in `written`, as text with its
/// lines and word gaps put back, for copying a selection.
pub(crate) fn selected_text(written: &[Written]) -> String {
    text_of_written(written)
}

/// Characters as text: a new line where the writing drops to another
/// line, a space where a word gap stands with no space written in it.
fn text_of_written(written: &[Written]) -> String {
    let mut text = String::new();
    let mut before: Option<&Written> = None;
    for written in written {
        if let Some(before) = before {
            let size = written.size.max(before.size).max(1.0);
            if (written.y - before.y).abs() > size * 0.5 {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            } else if written.x - before.end > size * 0.25
                && !text.ends_with([' ', '\n'])
                && !written.text.starts_with(' ')
            {
                text.push(' ');
            }
        }
        text.push_str(&written.text);
        before = Some(written);
    }
    text.trim().to_owned()
}

/// A device that draws nothing and keeps only the written characters,
/// for copying a page's text. Selectable text over the drawn page would
/// need every character's place kept and hit-tested against the picture;
/// copying the page or the whole document is the first step instead.
#[derive(Default)]
struct TextCollector {
    /// Every character read, in the order the page writes them.
    written: Vec<Written>,
    /// The run read last, so a run drawn twice (filled and stroked)
    /// is kept once.
    last_run: Option<(i64, i64, String)>,
}

impl TextCollector {
    /// The characters as text: a new line where the writing drops to
    /// another line, a space where a word gap stands with no space
    /// written in it.
    fn into_text(self) -> String {
        text_of_written(&self.written)
    }
}

impl Device<'_> for TextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}

    fn draw_glyph_run(&mut self, glyph_run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        let mut run = Vec::new();
        for glyph in glyph_run.glyphs() {
            let Some(text) = glyph.as_unicode().map(|unicode| match unicode {
                BfString::Char(character) => character.to_string(),
                BfString::String(text) => text,
            }) else {
                continue;
            };
            if text.chars().all(|character| character == '\0') {
                continue;
            }
            let transform = props.transform * glyph.transform();
            let [a, b, _, _, x, y] = transform.as_coeffs();
            // The glyph transform carries the font size scaled down by
            // the units per em, so the size comes back by scaling up.
            let size = (a.hypot(b) * 1000.0).max(1.0);
            let advance = match &**glyph {
                Glyph::Outline(outline) => outline.advance_width(),
                Glyph::Type3(type3) => type3.advance_width(),
            };
            let end = match advance {
                Some(advance) if (0.0..=2000.0).contains(&advance) => {
                    x + f64::from(advance) * size / 1000.0
                }
                _ => x + size * 0.5,
            };
            run.push(Written {
                x,
                y,
                end,
                size,
                text,
            });
        }
        if run.is_empty() {
            return;
        }
        // Text both filled and stroked is drawn as the same run twice;
        // keep it once, or every such word would copy doubled.
        let key = (
            (run[0].x * 10.0) as i64,
            (run[0].y * 10.0) as i64,
            run.iter().map(|written| written.text.as_str()).collect(),
        );
        if self.last_run.as_ref() == Some(&key) {
            return;
        }
        self.last_run = Some(key);
        self.written.extend(run);
    }

    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {}

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// The viewer open over a conversation: which page shows, how wide it is
/// drawn, and the page drawn last.
#[derive(Debug)]
pub(crate) struct PdfView {
    /// What the document is called, for the header.
    pub(crate) name: String,
    /// Where it is on disk, for opening it outside.
    pub(crate) path: PathBuf,
    /// Where its drawn pages are kept.
    pub(crate) dir: PathBuf,
    /// How many pages it has.
    pub(crate) pages: usize,
    /// The page shown, from zero.
    pub(crate) page: usize,
    /// How wide a page is drawn, in points.
    pub(crate) width: f32,
    /// The page drawn, with the width it was drawn at.
    pub(crate) drawn: Option<(usize, f32)>,
    /// The file the page was drawn into, once it is.
    pub(crate) image: Option<PathBuf>,
    /// A page is being drawn.
    pub(crate) drawing: bool,
    /// Why the document, or the page, cannot be shown.
    pub(crate) error: Option<PdfError>,
    /// Counts the drawings asked for, so a late one is dropped.
    pub(crate) generation: u64,
    /// The field a page number is typed into, once asked for.
    pub(crate) jump: Option<Entity<TextInput>>,
    /// The page's or the document's text is being read for copying.
    pub(crate) copying: bool,
    /// What copying last did, in the reader's words, once it did.
    pub(crate) copy_notice: Option<&'static str>,
    /// The keyboard while the viewer shows, so Left and Right turn
    /// pages instead of moving the composer caret behind it.
    pub(crate) focus: FocusHandle,
    /// The shown page's written characters with their places, once
    /// read, for selecting text over the drawn page.
    pub(crate) words: Vec<Written>,
    /// The shown page's size in points, for placing the selection
    /// over the drawn page at any zoom.
    pub(crate) page_size: (f32, f32),
    /// The selected characters, anchor and moving end as places in
    /// `words`, while text is selected.
    pub(crate) selection: Option<(usize, usize)>,
    /// A press on the page being followed: a click turns the page, a
    /// drag past a few points selects text instead.
    pub(crate) drag: Option<PdfDrag>,
    /// Where the drawn page stands in the window, last painted, so a
    /// press can be placed on the page.
    pub(crate) bounds: Option<Bounds<Pixels>>,
    /// The page body's scroll, so zooming can keep the point under
    /// the cursor where it is.
    pub(crate) scroll: ScrollHandle,
}

/// A press on the drawn page, followed until it lifts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfDrag {
    /// Where the press began, in the window.
    pub(crate) start: Point<Pixels>,
    /// The character the press began on, as a place in the words.
    pub(crate) anchor: usize,
    /// The press has moved far enough to be a selection, not a click.
    pub(crate) moved: bool,
}

impl PdfView {
    /// The viewer for the PDF at `path`, showing its first page at fit
    /// width, with nothing drawn yet; `dir` is where its pages are kept.
    pub(crate) fn new(name: String, path: PathBuf, dir: PathBuf, focus: FocusHandle) -> Self {
        Self {
            name,
            path,
            dir,
            pages: 0,
            page: 0,
            width: FIT_WIDTH,
            drawn: None,
            image: None,
            drawing: false,
            error: None,
            generation: 0,
            jump: None,
            copying: false,
            copy_notice: None,
            focus,
            words: Vec::new(),
            page_size: (0.0, 0.0),
            selection: None,
            drag: None,
            bounds: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// Whether page `index` is the one shown and already drawn at the width
    /// it would be drawn at.
    pub(crate) fn is_drawn(&self, index: usize, width: f32) -> bool {
        self.image.as_ref().is_some_and(|path| path.exists())
            && self
                .drawn
                .is_some_and(|(drawn, at)| drawn == index && (at - width).abs() < 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::{PdfDocument, PdfError};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A two-page PDF of a black square on each page.
    const SQUARES: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 4 0 R >> endobj
4 0 obj << /Length 25 >> stream
0 0 0 rg 0 300 100 100 re f
endstream endobj
5 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 6 0 R >> endobj
6 0 obj << /Length 25 >> stream
0 0 0 rg 0 300 100 100 re f
endstream endobj
trailer << /Root 1 0 R >>
%%EOF";

    #[test]
    fn reads_the_pages_and_draws_any_of_them() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("squares.pdf");
        std::fs::write(&file, SQUARES)?;
        let document = PdfDocument::open(&file)?;
        assert_eq!(document.pages(), 2);
        let drawn = document.draw(1, 600.0)?;
        assert_eq!(drawn.width(), 600);
        // The square sits in the page's top left corner, on white.
        assert!(
            drawn
                .get_pixel(40, 40)
                .0
                .iter()
                .all(|channel| *channel < 60)
        );
        assert!(
            drawn
                .get_pixel(560, 40)
                .0
                .iter()
                .all(|channel| *channel > 200)
        );
        assert_eq!(document.draw(2, 600.0).unwrap_err(), PdfError::Empty);
        Ok(())
    }

    /// A one-page PDF with two written lines, in a standard font.
    const WRITTEN: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length 66 >> stream
BT /F1 24 Tf 72 720 Td (Hello PDF) Tj 0 -30 Td (Second line) Tj ET
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj
trailer << /Root 1 0 R >>
%%EOF";

    #[test]
    fn reads_the_written_text_of_a_page() -> TestResult {
        let document = PdfDocument::from_bytes(WRITTEN.as_bytes().to_vec())?;
        assert_eq!(document.page_text(0)?, "Hello PDF\nSecond line");
        assert_eq!(document.all_text()?, "Hello PDF\nSecond line");
        // A page of drawing alone holds no written text to copy.
        let drawn = PdfDocument::from_bytes(SQUARES.as_bytes().to_vec())?;
        assert_eq!(drawn.page_text(0)?, "");
        assert_eq!(drawn.all_text()?, "");
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_a_pdf_says_so() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-pdf-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("notes.pdf");
        std::fs::write(&file, b"this is not a pdf")?;
        assert_eq!(PdfDocument::open(&file).err(), Some(PdfError::Damaged));
        assert_eq!(
            PdfDocument::open(&dir.join("gone.pdf")).err(),
            Some(PdfError::Unreadable)
        );
        Ok(())
    }
}
