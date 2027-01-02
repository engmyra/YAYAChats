//! The photo editor, opened on a photo before it is sent or from a
//! viewer: cut it down, turn or mirror it, filter and adjust it, draw,
//! shape, highlight, write, stamp and number on it, hide parts of it,
//! frame or watermark it, with undo over every step. A small copy is
//! edited on screen; the full photo gets the same steps when the user
//! is done, written to a file of its own.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::TextInput;
use gpui::prelude::*;
use gpui::{
    Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels, RenderImage, Task,
    Window, actions,
};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageReader, RgbaImage, imageops};

actions!(
    image_editor,
    [
        /// Takes back the last change to a photo being edited.
        UndoEdit,
        /// Makes again the change to a photo last taken back.
        RedoEdit
    ]
);

use burn::Fonts;
use edit::{Area, Op, ShapeKind, Spot, apply, float, whole};

mod burn;
mod choices;
mod edit;
mod pointer;
mod render;

/// The longest side of the copy edited on screen.
const WORKING_SIDE: u32 = 1600;
/// The longest side of the photo the edit is written to: WhatsApp's HD
/// photos are no bigger, and larger ones would take hundreds of
/// megabytes to edit.
const SENT_SIDE: u32 = 4096;
/// How far from a corner of the crop a press still takes that corner.
const CORNER_REACH: f32 = 16.0;
/// The editor frame's heights, shared with the Done preview
/// (`photo_edit`) so the edited copy shows at the very size it was
/// edited at, not stretched over the room the bars took: the top
/// bar (a 36px button with 12px above and below), the margin
/// around the stage, and the tools below it (a 34px choices row,
/// an 8px gap, a 36px tools row, 16px under it).
pub(crate) const TOP_BAR: f32 = 60.0;
pub(crate) const STAGE_MARGIN: f32 = 24.0;
pub(crate) const TOOLS_BAR: f32 = 94.0;
/// The stage never grows past this, however large the window: the
/// photo stays a small working size with its bars in reach, inside
/// the small centered panel `photo_edit` puts it in. The Done
/// preview is capped smaller still (`photo_edit`).
pub(crate) const STAGE_MAX_W: f32 = 640.0;
pub(crate) const STAGE_MAX_H: f32 = 400.0;
/// The stage's cap while expanded (fix604): the photo takes the
/// room its host gives it, bars still in reach, instead of the
/// small working size above.
pub(crate) const STAGE_EXPANDED_W: f32 = 1920.0;
pub(crate) const STAGE_EXPANDED_H: f32 = 1200.0;

/// The colors lines and words are drawn in. They are the photo's content,
/// not the interface's, so they stay the same whatever theme is in use.
pub(crate) const INKS: [u32; 7] = [
    0x00ff_ffff,
    0x0016_1616,
    0x00e5_3935,
    0x00fd_d835,
    0x0043_a047,
    0x001e_88e5,
    0x008e_24aa,
];

/// The user is done: the edited photo is at this path.
#[derive(Debug, Clone)]
pub struct EditDone(pub PathBuf);

/// The user left the editor without changing the photo.
#[derive(Debug, Clone, Copy)]
pub struct EditCancelled;

/// The editor was expanded to the room its host can give, or
/// shrunk back to its small working size (fix604): a host that
/// caps the editor in a panel grows or shrinks the panel with it.
#[derive(Debug, Clone, Copy)]
pub struct EditExpanded(pub bool);

/// What a press on the photo does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Crop,
    Draw,
    Shape,
    Highlight,
    Text,
    Stamp,
    Marker,
    Mosaic,
    Hide,
    Eraser,
    Eyedropper,
    Adjust,
    Filter,
    Border,
    Watermark,
    Export,
}

/// The emoji offered as stamps.
pub(crate) const STAMPS: [&str; 10] = [
    "\u{1f600}",
    "\u{2764}\u{fe0f}",
    "\u{1f44d}",
    "\u{1f525}",
    "\u{2b50}",
    "\u{2705}",
    "\u{274c}",
    "\u{26a0}\u{fe0f}",
    "\u{1f389}",
    "\u{1f4cd}",
];

/// How the edited photo is written: its format, longest side (0 keeps
/// the photo's, up to the sent cap) and JPEG quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Export {
    pub(crate) png: Option<bool>,
    pub(crate) max_side: u32,
    pub(crate) quality: u8,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            png: None,
            max_side: 0,
            quality: 92,
        }
    }
}

/// The sliders being moved, not yet put on the photo: each -1 to 1 (0
/// neutral), sharpen and blur 0 to 1, straighten in degrees.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Adjusting {
    pub(crate) brightness: f32,
    pub(crate) contrast: f32,
    pub(crate) saturation: f32,
    pub(crate) sharpen: f32,
    pub(crate) blur: f32,
    pub(crate) straighten: f32,
}

impl Adjusting {
    fn pending(self) -> Vec<Op> {
        let mut ops = Vec::new();
        if self.straighten != 0.0 {
            ops.push(Op::Straighten(self.straighten));
        }
        if self.brightness != 0.0
            || self.contrast != 0.0
            || self.saturation != 0.0
            || self.sharpen != 0.0
            || self.blur != 0.0
        {
            ops.push(Op::Adjust {
                brightness: self.brightness,
                contrast: self.contrast,
                saturation: self.saturation,
                sharpen: self.sharpen,
                blur: self.blur,
            });
        }
        ops
    }
}

/// The shape a crop keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ratio {
    Free,
    Square,
    Classic,
    Wide,
}

impl Ratio {
    pub(crate) const ALL: [Self; 4] = [Self::Free, Self::Square, Self::Classic, Self::Wide];

    /// Width over height.
    fn value(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Square => Some(1.0),
            Self::Classic => Some(4.0 / 3.0),
            Self::Wide => Some(16.0 / 9.0),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Square => "1:1",
            Self::Classic => "4:3",
            Self::Wide => "16:9",
        }
    }
}

/// How thick lines are and how big words are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Weight {
    Thin,
    Medium,
    Thick,
}

impl Weight {
    pub(crate) const ALL: [Self; 3] = [Self::Thin, Self::Medium, Self::Thick];

    /// A line's width, as a fraction of the photo's shorter side.
    pub(crate) fn line(self) -> f32 {
        match self {
            Self::Thin => 0.006,
            Self::Medium => 0.012,
            Self::Thick => 0.024,
        }
    }

    /// Words' height, as a fraction of the photo's shorter side.
    pub(crate) fn text(self) -> f32 {
        match self {
            Self::Thin => 0.045,
            Self::Medium => 0.07,
            Self::Thick => 0.1,
        }
    }
}

/// A press being dragged.
#[derive(Debug, Clone)]
enum Drag {
    Line(Vec<Spot>),
    Mosaic(Vec<Spot>),
    Erase(Vec<Spot>),
    Shape { from: Spot, to: Spot },
    Hide { from: Spot, to: Spot },
    CropNew { from: Spot },
    CropCorner { fixed: Spot },
    CropMove { last: Spot },
    Text,
}

/// Where the photo was last drawn, in window pixels: the photo itself and
/// the stage it is fitted into.
#[derive(Debug, Clone, Copy, Default)]
struct Placed {
    photo: Bounds<Pixels>,
    stage: Bounds<Pixels>,
}

/// Words being written, not yet put on the photo.
#[derive(Debug)]
struct Writing {
    at: Spot,
    input: Entity<TextInput>,
}

/// The photo editor.
#[derive(Debug)]
pub struct ImageEditor {
    source: PathBuf,
    fonts: Fonts,
    /// The small copy edited on screen, once read.
    base: Option<Arc<RgbaImage>>,
    ops: Vec<Op>,
    /// The steps as they were before each change, for undo; snapshots,
    /// so erasing several marks at once undoes as one.
    past: Vec<Vec<Op>>,
    future: Vec<Vec<Op>>,
    /// The small copy with every step applied, ready to draw.
    shown: Option<Arc<RenderImage>>,
    /// The shown picture's pixels, for the eyedropper.
    shown_pixels: Option<Arc<RgbaImage>>,
    /// Pictures drawn before, to free from the GPU at the next frame.
    retired: Vec<Arc<RenderImage>>,
    /// The shown picture's width over its height.
    aspect: f32,
    rendering: Option<Task<()>>,
    tool: Tool,
    /// The color marks are drawn in (0xRRGGBB): an ink, or one picked
    /// from the photo.
    color: u32,
    weight: Weight,
    ratio: Ratio,
    shape: ShapeKind,
    filled: bool,
    stamp: &'static str,
    pill: bool,
    adjusting: Adjusting,
    watermark: Entity<TextInput>,
    watermark_corner: u8,
    watermark_opacity: f32,
    export: Export,
    /// The crop being chosen, while cropping.
    crop: Area,
    drag: Option<Drag>,
    writing: Option<Writing>,
    placed: Rc<Cell<Placed>>,
    saving: Option<Task<()>>,
    failed: bool,
    /// Asking whether to throw the changes away, after Escape or
    /// the close button with changes made.
    asking_discard: bool,
    /// The stage fills the room the host gives it (fix604).
    expanded: bool,
    focus: FocusHandle,
}

impl EventEmitter<EditDone> for ImageEditor {}
impl EventEmitter<EditCancelled> for ImageEditor {}
impl EventEmitter<EditExpanded> for ImageEditor {}

impl Focusable for ImageEditor {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImageEditor {
    /// Opens the photo at `source`, reading it off the UI thread.
    pub fn new(source: PathBuf, cx: &mut Context<Self>) -> Self {
        let path = source.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let mut image = open(&path)?;
                    if image.width().max(image.height()) > WORKING_SIDE {
                        image = DynamicImage::ImageRgba8(image)
                            .thumbnail(WORKING_SIDE, WORKING_SIDE)
                            .into_rgba8();
                    }
                    Ok::<_, image::ImageError>(image)
                })
                .await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(image) => {
                    this.base = Some(Arc::new(image));
                    this.refresh(cx);
                }
                Err(error) => {
                    tracing::warn!(%error, "could not open a photo to edit");
                    this.failed = true;
                    cx.notify();
                }
            });
        })
        .detach();
        Self {
            source,
            fonts: Fonts::new(),
            base: None,
            ops: Vec::new(),
            past: Vec::new(),
            future: Vec::new(),
            shown: None,
            shown_pixels: None,
            retired: Vec::new(),
            aspect: 1.0,
            rendering: None,
            // The rectangular box is the tool the editor opens with.
            tool: Tool::Shape,
            color: INKS[2],
            weight: Weight::Medium,
            ratio: Ratio::Free,
            shape: ShapeKind::Rectangle,
            filled: false,
            stamp: STAMPS[0],
            pill: false,
            adjusting: Adjusting::default(),
            watermark: cx.new(|cx| TextInput::new("Watermark text", cx)),
            watermark_corner: 3,
            watermark_opacity: 0.7,
            export: Export::default(),
            crop: Area::WHOLE,
            drag: None,
            writing: None,
            placed: Rc::new(Cell::new(Placed::default())),
            saving: None,
            failed: false,
            asking_discard: false,
            expanded: false,
            focus: cx.focus_handle(),
        }
    }

    /// Expands the stage to the room the host gives it, or shrinks
    /// it back to the small working size (fix604).
    pub(crate) fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.emit(EditExpanded(self.expanded));
        cx.notify();
    }

    /// Draws the small copy again with every step, off the UI thread.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.base.clone() else {
            return;
        };
        let mut ops = self.ops.clone();
        ops.extend(self.adjusting.pending());
        let fonts = self.fonts.clone();
        self.rendering = Some(cx.spawn(async move |this, cx| {
            let picture = cx
                .background_spawn(async move {
                    let image = apply((*base).clone(), &ops, &fonts);
                    let aspect = float(image.width()) / float(image.height().max(1));
                    let pixels = Arc::new(image);
                    let mut bgra = (*pixels).clone();
                    // GPUI takes pictures as BGRA.
                    for pixel in bgra.pixels_mut() {
                        pixel.0.swap(0, 2);
                    }
                    (
                        Arc::new(RenderImage::new(vec![Frame::new(bgra)])),
                        pixels,
                        aspect,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (picture, pixels, aspect) = picture;
                this.retired.extend(this.shown.replace(picture));
                this.shown_pixels = Some(pixels);
                this.aspect = aspect;
                cx.notify();
            });
        }));
    }

    fn push(&mut self, op: Op, cx: &mut Context<Self>) {
        let mut ops = self.ops.clone();
        ops.push(op);
        self.commit(ops, cx);
    }

    /// Takes `ops` as the steps, remembering what they replace for undo.
    fn commit(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) {
        if ops == self.ops {
            return;
        }
        self.past.push(std::mem::replace(&mut self.ops, ops));
        self.future.clear();
        self.refresh(cx);
    }

    /// Puts what is being chosen or written on the photo: the crop and the
    /// words. Whether anything was.
    fn settle(&mut self, cx: &mut Context<Self>) -> bool {
        let mut ops = self.ops.clone();
        if self.tool == Tool::Crop && self.crop != Area::WHOLE && !self.crop.is_speck() {
            ops.push(Op::Crop(self.crop));
        }
        self.crop = Area::WHOLE;
        if let Some(writing) = self.writing.take() {
            let text = writing.input.read(cx).text().trim().to_owned();
            if !text.is_empty() {
                ops.push(Op::Text {
                    at: writing.at,
                    text,
                    color: self.color,
                    size: self.weight.text(),
                    pill: self.pill,
                });
            }
        }
        ops.extend(self.adjusting.pending());
        self.adjusting = Adjusting::default();
        let settled = ops != self.ops;
        if settled {
            self.commit(ops, cx);
        }
        settled
    }

    pub(crate) fn cancel(cx: &mut Context<Self>) {
        cx.emit(EditCancelled);
    }

    /// Whether anything would be lost by leaving: steps put on the
    /// photo, sliders or a crop not yet put on, words being written
    /// or a watermark typed, or an export choice.
    fn changed(&self, cx: &gpui::App) -> bool {
        !self.ops.is_empty()
            || !self.adjusting.pending().is_empty()
            || (self.tool == Tool::Crop && self.crop != Area::WHOLE && !self.crop.is_speck())
            || self
                .writing
                .as_ref()
                .is_some_and(|writing| !writing.input.read(cx).text().trim().is_empty())
            || !self.watermark.read(cx).text().trim().is_empty()
            || self.export != Export::default()
    }

    /// Leaving the editor: with changes made it asks first, so
    /// Escape or the close button never throws work away silently.
    fn ask_cancel(&mut self, cx: &mut Context<Self>) {
        if self.changed(cx) {
            self.asking_discard = true;
            cx.notify();
        } else {
            Self::cancel(cx);
        }
    }

    /// Escape answers the discard question by keeping the changes,
    /// or else leaves the editor at once when nothing was changed
    /// and asks first only when changes were made (words being
    /// written count as a change, an empty writing field does not).
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.asking_discard) {
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            self.ask_cancel(cx);
        }
    }

    /// Applies the edit to the full photo, off the UI thread, and hands
    /// back the file it is written to.
    pub(crate) fn done(&mut self, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        self.settle(cx);
        // Nothing changed and the export is as it was: leave the photo
        // as it is. A size, format or quality choice alone still writes
        // the copy it asks for.
        if self.ops.is_empty() && self.export == Export::default() {
            cx.emit(EditCancelled);
            return;
        }
        let source = self.source.clone();
        let ops = self.ops.clone();
        let fonts = self.fonts.clone();
        let export = self.export;
        self.saving = Some(cx.spawn(async move |this, cx| {
            let written = cx
                .background_spawn(async move { write_edited(&source, &ops, &fonts, export) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saving = None;
                match written {
                    Ok(path) => cx.emit(EditDone(path)),
                    Err(error) => {
                        tracing::warn!(%error, "could not write an edited photo");
                        this.failed = true;
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }
}

/// Reads a photo the right way up, as its camera tagged it.
fn open(path: &Path) -> Result<RgbaImage, image::ImageError> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

/// Applies `ops` to the full photo at `source` and writes it as
/// `export` says, in the temp folder under a dated name: PNG keeps
/// transparency, JPEG takes the quality chosen.
fn write_edited(
    source: &Path,
    ops: &[Op],
    fonts: &Fonts,
    export: Export,
) -> Result<PathBuf, image::ImageError> {
    let mut image = open(source)?;
    let cap = if export.max_side == 0 {
        SENT_SIDE
    } else {
        export.max_side.min(SENT_SIDE)
    };
    if image.width().max(image.height()) > cap {
        let (width, height) = image.dimensions();
        let scale = float(cap) / float(width.max(height));
        image = imageops::resize(
            &image,
            whole(float(width) * scale).max(1),
            whole(float(height) * scale).max(1),
            imageops::FilterType::Triangle,
        );
    }
    let image = apply(image, ops, fonts);
    let png = export.png.unwrap_or_else(|| {
        source
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    });
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let path = std::env::temp_dir().join(format!(
        "yayachats-edited-{stamp}.{}",
        if png { "png" } else { "jpg" }
    ));
    if png {
        image.save(&path)?;
    } else {
        let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        DynamicImage::ImageRgba8(image)
            .to_rgb8()
            .write_with_encoder(JpegEncoder::new_with_quality(file, export.quality))?;
    }
    Ok(path)
}
