//! PDFs shown in the app: a document read once, its pages drawn one at a
//! time, off the UI thread.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use gpui::Entity;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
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
        let (page_width, page_height) =
            catch_unwind(AssertUnwindSafe(|| page.render_dimensions()))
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
}

impl PdfView {
    /// The viewer for the PDF at `path`, showing its first page at fit
    /// width, with nothing drawn yet; `dir` is where its pages are kept.
    pub(crate) fn new(name: String, path: PathBuf, dir: PathBuf) -> Self {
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
        }
    }

    /// Whether page `index` is the one shown and already drawn at the width
    /// it would be drawn at.
    pub(crate) fn is_drawn(&self, index: usize, width: f32) -> bool {
        self.image.as_ref().is_some_and(std::path::Path::exists)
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

    #[test]
    fn a_file_that_is_not_a_pdf_says_so() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-pdf-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("notes.pdf");
        std::fs::write(&file, b"this is not a pdf")?;
        assert_eq!(PdfDocument::open(&file).unwrap_err(), PdfError::Damaged);
        assert_eq!(
            PdfDocument::open(&dir.join("gone.pdf")).unwrap_err(),
            PdfError::Unreadable
        );
        Ok(())
    }
}
