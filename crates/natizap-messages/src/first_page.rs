//! A still of a downloaded document for its card: the top of a PDF's
//! first page, drawn here, or of a picture sent as a document. Senders'
//! phones draw one only sometimes, and computers never do.

use std::fs::File;
use std::io::BufWriter;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbaImage};

/// How wide a still is drawn: twice the card, for high-density screens.
const WIDTH: u32 = 600;
/// How tall it is: the card's window onto the page, twice over.
const HEIGHT: u32 = 300;

/// What kind of still a document gives, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Pdf,
    Picture,
}

impl Shown {
    fn of(document: &Path) -> Option<Self> {
        let extension = document.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "pdf" => Some(Self::Pdf),
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(Self::Picture),
            _ => None,
        }
    }
}

/// Whether the document at `document` gives a still, by its name.
pub(crate) fn has_still(document: &Path) -> bool {
    Shown::of(document).is_some()
}

/// Why a document's still could not be made.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StillError {
    #[error("this kind of document has no still")]
    Unsupported,
    #[error("the PDF could not be read")]
    UnreadablePdf,
    #[error("the PDF has no pages")]
    NoPages,
    #[error("drawing the PDF's page failed")]
    Drawing,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Image(#[from] image::ImageError),
}

/// Writes `document`'s still to `still` as a JPEG the card's
/// width: a PDF's first-page top, a picture whole. Blocks while it reads and draws; run it off the UI
/// thread.
///
/// # Errors
///
/// Fails when the document is not a PDF or a picture, cannot be read or
/// drawn, or the still cannot be written. A failed attempt leaves no file
/// at `still`.
pub(crate) fn save_still(document: &Path, still: &Path) -> Result<(), StillError> {
    let page = match Shown::of(document).ok_or(StillError::Unsupported)? {
        Shown::Pdf => window_onto(&first_page(&std::fs::read(document)?)?),
        // A picture sent as a document shows whole, never cut to
        // its top half: the card is its only preview.
        Shown::Picture => image::open(document)?.thumbnail(WIDTH, HEIGHT),
    };
    let top = page.to_rgb8();
    if let Some(dir) = still.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Written aside and renamed, so a half-written still never shows.
    let partial = still.with_extension("part");
    {
        let mut out = BufWriter::new(File::create(&partial)?);
        JpegEncoder::new_with_quality(&mut out, 85).encode_image(&top)?;
    }
    std::fs::rename(&partial, still)?;
    Ok(())
}

/// The first page of the PDF in `bytes`, drawn on white about the still's
/// width.
fn first_page(bytes: &[u8]) -> Result<DynamicImage, StillError> {
    let pdf = Pdf::new(bytes.to_vec()).map_err(|_| StillError::UnreadablePdf)?;
    let page = pdf.pages().first().ok_or(StillError::NoPages)?;
    let (width, _) = page.render_dimensions();
    #[expect(
        clippy::cast_precision_loss,
        reason = "the still's width is a small count"
    )]
    let scale = WIDTH as f32 / width.max(1.0);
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
    .map_err(|_| StillError::Drawing)?;
    // Drawn on white, so every pixel is opaque and premultiplying changed
    // nothing.
    let rgba = RgbaImage::from_raw(
        u32::from(pixmap.width()),
        u32::from(pixmap.height()),
        pixmap.data_as_u8_slice().to_vec(),
    )
    .ok_or(StillError::Drawing)?;
    Ok(DynamicImage::ImageRgba8(rgba))
}

/// The top of `page`, scaled to the still's width and cut to its height:
/// a document's title and opening lines are what tell it apart.
fn window_onto(page: &DynamicImage) -> DynamicImage {
    let scaled = page.resize(WIDTH, u32::MAX, image::imageops::FilterType::Triangle);
    let height = scaled.height().min(HEIGHT);
    scaled.crop_imm(0, 0, scaled.width(), height)
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT, WIDTH, has_still, save_still};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A one-page PDF of a black square on a page wider than tall.
    const SQUARE: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 4 0 R >> endobj
4 0 obj << /Length 25 >> stream
0 0 0 rg 0 300 100 100 re f
endstream endobj
trailer << /Root 1 0 R >>
%%EOF";

    #[test]
    fn draws_the_top_of_a_pdfs_first_page() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-first-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let (pdf, still) = (dir.join("square.pdf"), dir.join("square.jpg"));
        std::fs::write(&pdf, SQUARE)?;
        save_still(&pdf, &still)?;
        let drawn = image::open(&still)?.to_rgb8();
        assert_eq!((drawn.width(), drawn.height()), (WIDTH, HEIGHT));
        // The square sits in the page's top left corner, on white.
        assert!(
            drawn
                .get_pixel(20, 20)
                .0
                .iter()
                .all(|channel| *channel < 60)
        );
        assert!(
            drawn
                .get_pixel(WIDTH - 20, 20)
                .0
                .iter()
                .all(|channel| *channel > 200)
        );
        Ok(())
    }

    #[test]
    fn gives_a_still_only_for_pdfs_and_pictures() {
        assert!(has_still(std::path::Path::new("a/Report.PDF")));
        assert!(has_still(std::path::Path::new("scan.jpeg")));
        assert!(!has_still(std::path::Path::new("budget.xlsx")));
        assert!(!has_still(std::path::Path::new("README")));
    }
}
