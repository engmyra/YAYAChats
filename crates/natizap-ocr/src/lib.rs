//! Text read from pictures on this computer, so photos are found by the
//! words in them: `ocrs` finds the lines and reads Latin letters, a
//! `PaddleOCR` PP-OCRv5 English recognition model re-reads every line
//! (it is far stronger on document scans than the ocrs recognizer), and
//! a `PaddleOCR` Arabic recognition model reads Arabic lines. The
//! models are downloaded once into natizap's models folder when the
//! user turns it on.
//!
//! [`TextModels`] fetches and checks the models; [`TextReader`], loaded
//! from them, reads a picture. Both block: run them off the UI thread.

use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ocrs::{DecodeMethod, ImageSource, OcrEngine, OcrEngineParams};
use rten::{Model, Value, ValueOrView};
use sha2::{Digest as _, Sha256};

/// About how much the models weigh, to tell the user before downloading.
pub const MODELS_MEGABYTES: u32 = 29;

/// Readers alive right now, and one reader's model bytes: the
/// memory log's `models_loaded`/`ocr_mb`, so a RAM number beside
/// `models_loaded=false` proves the models are not the holder.
static READERS_ALIVE: AtomicUsize = AtomicUsize::new(0);
static READER_MODEL_BYTES: AtomicUsize = AtomicUsize::new(0);

/// Whether any OCR reader's models are loaded, and about how many
/// megabytes those model files weigh per reader alive. Activations
/// and the prepared picture are transient on top of this; when this
/// reads `(false, 0)` the models hold nothing.
#[must_use]
pub fn ocr_state() -> (bool, usize) {
    let alive = READERS_ALIVE.load(Ordering::Relaxed);
    let bytes = READER_MODEL_BYTES.load(Ordering::Relaxed);
    (alive > 0, (alive * bytes) >> 20)
}

/// One model file: where it is kept, where it comes from, and its SHA-256.
/// The checksum makes sure a moved or replaced file is not taken for it.
struct ModelFile {
    name: &'static str,
    url: &'static str,
    sum: &'static str,
}

/// The models: the ocrs pair (detection, Latin recognition) and
/// `PaddleOCR`'s English PP-OCRv5 and `arabic_PP-OCRv3_rec` recognition
/// models (Apache-2.0, converted to ONNX; the copies fetched here are
/// the `monkt/paddleocr-onnx` mirror of them). Whoever already has the
/// earlier models downloads only the English one.
const MODELS: [ModelFile; 4] = [
    ModelFile {
        name: "text-detection.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
        sum: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
    },
    ModelFile {
        name: "text-recognition.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx",
        sum: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
    },
    ModelFile {
        name: "english-recognition.onnx",
        url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/english/rec.onnx",
        sum: "4e16deb22c4da6468bdca539b2cd3c8687825538b67109177c47d359ab994cd7",
    },
    ModelFile {
        name: "arabic-recognition.onnx",
        url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/arabic/rec.onnx",
        sum: "7982d371612785238fd99080cff36354deaec84fdc6ff7da9c82af4243fa0c9a",
    },
];

/// The Arabic model's dictionary, in class order. Its output has two more
/// classes: the CTC blank first and a space last.
// The dictionary's own order, combining marks included, is the class
// order; normalizing it would move classes.
#[allow(clippy::unicode_not_nfc)]
const ARABIC_ALPHABET: &str = "!#$%&'(+,-./0123456789:?@ABCDEFGHIJKLMNOPQRSTUVWXYZ_abcdefghijklmnopqrstuvwxyzÉéءآأؤإئابةتثجحخدذرزسشصضطظعغفقكلمنهوىيًٌٍَُِّْٰٓٔٱٹپچڈڑژکڭگںھۀہۂۃۆۇۈۋیېےۓە١٢٣٤٥٦٧٨٩";

/// The English model's dictionary, in class order (its `dict.txt`
/// joined): 436 characters, with the CTC blank before them and a space
/// after, 438 output classes. Digits and Latin first, then punctuation,
/// symbols and accented letters a document scan carries.
const ENGLISH_ALPHABET: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!\"#$%&'()*+,-./:;<=>?@[\\]_`{|}^~©®℉№Ω℮™∆✓✔✗✘✕☑☒●▪▫◼▶◀⬆¤¦§¨ª«¬¯°²³´µ¶¸¹º»¼½¾¿×‐‑‒—―‖‗‘’‚‛“”„‟†‡‣․…‧‰‴‵‶‷‸‹›※‼‽‾−₤₡₹₽₴₿¢€£¥ⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩⅪⅫⅰⅱⅲⅳⅴⅵⅶⅷⅸⅹⅺⅻ➀➁➂➃➄➅➆➇➈➉➊➋➌➍➎➏➐➑➒➓❶❷❸❹❺❻❼❽❾❿①②③④⑤⑥⑦⑧⑨⑩↑→↓↕←↔⇒⇐⇔∀∃∄∴∵∝∞∩∪∂∫∬∭∮∯∰∑∏√∛∜∱∲∳∶∷∼∖∗≈≠≡≤≥⊂⊃⊥⊾⊿□∥∋ƒ′″ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖØÙÚÛÜÝÞàáâãäåæçèéêëìíîïðñòóôõöøùúûüýþÿΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩαβγδεζηθικλμνξοπρσςτυφχψωÅℏ⌀⍺⍵𝑢𝜓०‥︽﹥•÷∕∙⋅·±∓∟∠∡∢℧☺";

/// The height the PaddleOCR models read a line at; the width follows
/// the line's shape.
const ARABIC_LINE_HEIGHT: usize = 48;

/// What can go wrong reading text from pictures.
#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    /// Reading or writing a file.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Downloading a model.
    #[error("could not download a model: {0}")]
    Download(#[from] ureq::Error),
    /// A model downloaded is not the one expected.
    #[error("{0} is not the model expected")]
    Checksum(&'static str),
    /// A model does not load.
    #[error("a model does not load: {0}")]
    Model(String),
    /// A picture does not decode.
    #[error("the picture does not decode: {0}")]
    Picture(#[from] image::ImageError),
    /// The engine failed on a picture.
    #[error("could not read the picture: {0}")]
    Reading(String),
}

impl OcrError {
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

/// The models text is read with, in a folder.
#[derive(Debug, Clone)]
pub struct TextModels {
    dir: PathBuf,
    /// The one loaded reader, shared by a scan in the viewer and the
    /// background photo reading: each used to load its own four
    /// models, so viewer + OCR held the sessions twice. Cleared by
    /// `release` when a queue empties or a scan ends; a reading
    /// under way keeps its copy alive through the `Arc`.
    reader: Arc<Mutex<Option<Arc<TextReader>>>>,
}

impl TextModels {
    /// The models kept in `dir`, whether there yet or not.
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            dir: dir.to_owned(),
            reader: Arc::new(Mutex::new(None)),
        }
    }

    /// Whether every model is downloaded.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        MODELS
            .iter()
            .all(|model| self.dir.join(model.name).is_file())
    }

    /// Downloads the models missing, checking each.
    ///
    /// # Errors
    ///
    /// Fails on the network, on the disk, or when a download is not the
    /// model expected; nothing is kept then.
    pub fn download(&self) -> Result<(), OcrError> {
        fs::create_dir_all(&self.dir).map_err(|source| OcrError::io(&self.dir, source))?;
        for model in &MODELS {
            let path = self.dir.join(model.name);
            if path.is_file() {
                // Existence is not enough: a stale or damaged file kept
                // under the right name would block the real model
                // forever, with no sign but bad reading. The checksum
                // is the version marker; a mismatch downloads again.
                let kept = fs::read(&path).map_err(|source| OcrError::io(&path, source))?;
                if format!("{:x}", Sha256::digest(&kept)) == model.sum {
                    tracing::info!(
                        model = model.name,
                        bytes = kept.len(),
                        "ocr model present and verified"
                    );
                    continue;
                }
                tracing::warn!(
                    model = model.name,
                    bytes = kept.len(),
                    "ocr model on disk is not the expected one; downloading it again"
                );
                fs::remove_file(&path).map_err(|source| OcrError::io(&path, source))?;
            }
            let mut bytes = Vec::new();
            ureq::get(model.url)
                .call()?
                .body_mut()
                .as_reader()
                .read_to_end(&mut bytes)
                .map_err(|source| OcrError::io(&path, source))?;
            if format!("{:x}", Sha256::digest(&bytes)) != model.sum {
                return Err(OcrError::Checksum(model.name));
            }
            tracing::info!(
                model = model.name,
                bytes = bytes.len(),
                "ocr model downloaded"
            );
            // Renamed only once whole, so a half download is never loaded.
            let partial = path.with_extension("part");
            File::create(&partial)
                .and_then(|mut file| file.write_all(&bytes))
                .and_then(|()| fs::rename(&partial, &path))
                .map_err(|source| OcrError::io(&path, source))?;
        }
        Ok(())
    }

    /// The reader, its models loaded.
    ///
    /// # Errors
    ///
    /// Fails when a model is missing or does not load.
    pub fn load(&self) -> Result<TextReader, OcrError> {
        let load = |name: &str| {
            Model::load_file(self.dir.join(name))
                .map_err(|error| OcrError::Model(error.to_string()))
        };
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(load(MODELS[0].name)?),
            recognition_model: Some(load(MODELS[1].name)?),
            // Beam search over the greedy default: English lines
            // read with far fewer wrong letters, for a little
            // more time on a background thread.
            decode_method: DecodeMethod::BeamSearch { width: 8 },
            ..OcrEngineParams::default()
        })
        .map_err(|error| OcrError::Model(error.to_string()))?;
        let model_bytes = MODELS
            .iter()
            .filter_map(|model| fs::metadata(self.dir.join(model.name)).ok())
            .map(|meta| usize::try_from(meta.len()).unwrap_or(0))
            .sum();
        let reader = TextReader {
            engine,
            english: load(MODELS[2].name)?,
            arabic: load(MODELS[3].name)?,
            reading: Mutex::new(()),
            model_bytes,
        };
        READER_MODEL_BYTES.store(model_bytes, Ordering::Relaxed);
        let alive = READERS_ALIVE.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::info!(
            readers = alive,
            ocr_mb = (alive * model_bytes) >> 20,
            "ocr models loaded"
        );
        Ok(reader)
    }

    /// The shared reader, loaded once for every caller.
    ///
    /// # Errors
    ///
    /// Fails when a model is missing or does not load.
    pub fn load_shared(&self) -> Result<Arc<TextReader>, OcrError> {
        let mut kept = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reader) = &*kept {
            return Ok(Arc::clone(reader));
        }
        let reader = Arc::new(self.load()?);
        *kept = Some(Arc::clone(&reader));
        Ok(reader)
    }

    /// Lets the shared reader go, so its models leave memory when
    /// nothing is being read. A reading under way finishes on its
    /// own copy.
    pub fn release(&self) {
        *self.reader.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Reads the text in pictures.
pub struct TextReader {
    engine: OcrEngine,
    english: Model,
    arabic: Model,
    /// One picture read at a time: a viewer scan and the background
    /// photo reading running together each held a prepared picture,
    /// band crops and model activations at once.
    reading: Mutex<()>,
    /// The four model files' bytes, for the memory diagnostic.
    model_bytes: usize,
}

impl Drop for TextReader {
    fn drop(&mut self) {
        let alive = READERS_ALIVE.fetch_sub(1, Ordering::Relaxed) - 1;
        tracing::info!(
            readers = alive,
            ocr_mb = (alive * self.model_bytes) >> 20,
            "ocr models unloaded"
        );
    }
}

impl std::fmt::Debug for TextReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextReader").finish_non_exhaustive()
    }
}

/// One read line with where it stood, so the result can be
/// organized (noise dropped, paragraphs spaced) instead of joined
/// raw in detection order.
#[derive(Debug, Clone)]
struct PlacedLine {
    y: f32,
    height: f32,
    text: String,
    confidence: f32,
}

impl TextReader {
    /// The text in the picture at `path`, a line of it per line, empty
    /// when it holds none. Each line is read by both recognizers and the
    /// reading that fits it wins, so Arabic and Latin lines in one picture
    /// both come out.
    ///
    /// # Errors
    ///
    /// Fails when the picture cannot be read or decoded.
    pub fn read(&self, path: &Path) -> Result<String, OcrError> {
        let _reading = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let mut picture = prepared(path)?;
        let mut best = self.read_tiled(&picture)?;
        // A dark screenshot's white-on-black text is hard for models
        // trained on dark-on-light: even when some lines read, many are
        // missed, so a mostly-dark picture is also read inverted and
        // the richer reading wins.
        if mean_luminance(&picture) < 110 {
            // In place, not a clone: the upright reading is already
            // kept, and the picture is only needed again for the
            // quarter turns when nothing read either way.
            image::imageops::invert(&mut picture);
            let lines = self.read_tiled(&picture)?;
            if score(&lines) > score(&best) {
                best = lines;
            }
        }
        if best.is_empty() {
            // Nothing found either way: a scan saved sideways with no
            // EXIF orientation reads as garbage upright, so try both
            // quarter turns before giving up. Only on empty, so the
            // extra passes never slow a picture that already read.
            // One turn at a time, dropped before the next: the array
            // held both rotated copies at once.
            for turned in [90, 270] {
                let turned = if turned == 90 {
                    image::imageops::rotate90(&picture)
                } else {
                    image::imageops::rotate270(&picture)
                };
                let lines = self.read_tiled(&turned)?;
                drop(turned);
                if score(&lines) > score(&best) {
                    best = lines;
                }
            }
        }
        Ok(best.join("\n"))
    }

    /// The lines of a picture, read in overlapping horizontal bands
    /// when it is tall. The detection model sees every picture squeezed
    /// to its fixed input (about 800x600), so on a dense A4 scan the
    /// small lines merge and vanish before recognition ever sees them;
    /// a band a third of the page tall keeps them apart. Bands overlap
    /// so a line on a seam is read whole in one of them, and the merge
    /// drops the duplicate. Short pictures read in one pass as before.
    fn read_tiled(&self, picture: &image::RgbImage) -> Result<Vec<String>, OcrError> {
        let (width, height) = picture.dimensions();
        if height < 1500 {
            let (lines, stats) = self.read_picture(picture)?;
            stats.log(width, height, 1);
            return Ok(organize(lines));
        }
        let bands = (height / 900).clamp(2, 3);
        let band = height / bands;
        let overlap = band / 5;
        let mut placed: Vec<PlacedLine> = Vec::new();
        let mut stats = ScanStats::default();
        for index in 0..bands {
            let top = (index * band).saturating_sub(if index == 0 { 0 } else { overlap });
            let bottom = if index + 1 == bands {
                height
            } else {
                (index + 1) * band + overlap
            };
            let crop = image::imageops::crop_imm(picture, 0, top, width, bottom - top).to_image();
            let (lines, band_stats) = self.read_picture(&crop)?;
            stats.add(&band_stats);
            for mut line in lines {
                line.y += top as f32;
                placed.push(line);
            }
        }
        placed.sort_by(|a, b| a.y.total_cmp(&b.y));
        let mut lines: Vec<PlacedLine> = Vec::new();
        for line in placed {
            // The same line read in two bands: same words at nearly the
            // same place. A repeated line elsewhere on the page (a table
            // row twice) stands far enough away to keep both.
            let duplicate = lines.iter().any(|kept| {
                (kept.y - line.y).abs() < overlap as f32 / 2.0 && alike(&kept.text, &line.text)
            });
            if !duplicate {
                lines.push(line);
            }
        }
        stats.log(width, height, bands);
        Ok(organize(lines))
    }

    /// The lines read from one prepared picture, each with the vertical
    /// centre of its words, for merging band readings in page order.
    fn read_picture(
        &self,
        picture: &image::RgbImage,
    ) -> Result<(Vec<PlacedLine>, ScanStats), OcrError> {
        let source = ImageSource::from_bytes(picture.as_raw(), picture.dimensions())
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let input = self
            .engine
            .prepare_input(source)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let words = self
            .engine
            .detect_words(&input)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let lines = self.engine.find_text_lines(&input, &words);
        let latin = self
            .engine
            .recognize_text(&input, &lines)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let mut read = Vec::new();
        let mut stats = ScanStats::default();
        for (line, latin) in lines.iter().zip(latin) {
            let latin = latin.map_or_else(String::new, |line| line.to_string());
            // A failed PaddleOCR reading never loses the Latin one.
            let english = self
                .read_paddle_line(&self.english, ENGLISH_ALPHABET, false, picture, line)
                .ok()
                .flatten();
            // The Arabic model is skipped only when the line is
            // settled as Latin: the English model read it at 0.95 or
            // better and the ocrs Latin pass holds no Arabic-range
            // character. A mixed Arabic/English line, or a merely
            // confident English reading of one, still runs Arabic —
            // the earlier 0.9 gate could drop its Arabic part.
            let arabic = if english_settles_line(&latin, english.as_ref()) {
                None
            } else {
                self.read_paddle_line(&self.arabic, ARABIC_ALPHABET, true, picture, line)
                    .ok()
                    .flatten()
            };
            stats.note(english.as_ref());
            let (chosen, source) = choose_line(&latin, english.as_ref(), arabic.as_ref());
            stats.won(source);
            if !chosen.trim().is_empty() {
                use rten_imageproc::BoundingRect as _;
                let y =
                    line.iter().map(|word| word.center().y).sum::<f32>() / line.len().max(1) as f32;
                let height = line
                    .iter()
                    .map(|word| {
                        let r = word.bounding_rect();
                        r.bottom() - r.top()
                    })
                    .fold(0.0f32, f32::max);
                let confidence = match source {
                    LineSource::English => english.as_ref().map_or(0.5, |(_, c)| *c),
                    LineSource::Arabic => arabic.as_ref().map_or(0.5, |(_, c)| *c),
                    LineSource::Latin => english.as_ref().map_or(0.5, |(_, c)| *c),
                };
                read.push(PlacedLine {
                    y,
                    height,
                    text: chosen.trim().to_owned(),
                    confidence,
                });
            }
        }
        Ok((read, stats))
    }

    /// One line read by a PaddleOCR model: its text (reversed into
    /// logical order for Arabic, which the model reads visually) and
    /// the mean probability of the characters kept, or nothing when the
    /// model read no characters.
    fn read_paddle_line(
        &self,
        model: &Model,
        alphabet: &str,
        reverse: bool,
        picture: &image::RgbImage,
        line: &[rten_imageproc::RotatedRect],
    ) -> Result<Option<(String, f32)>, OcrError> {
        let Some(tensor) = paddle_input(picture, line) else {
            return Ok(None);
        };
        let output = model
            .run_one(ValueOrView::Value(tensor), None)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let ([_, steps, classes], scores) = output
            .into_shape_vec::<f32, 3>()
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        Ok(decode_ctc(&scores, steps, classes, alphabet, reverse))
    }
}

/// What one scan did, for the log: how many lines each recognizer
/// won and how sure the English model was. A scan that comes out bad
/// with `english_won` near zero points at the model or its download;
/// one where it won most lines points at detection or the picture.
/// Counts only, never the text.
#[derive(Debug, Default)]
struct ScanStats {
    lines: usize,
    english_won: usize,
    latin_kept: usize,
    arabic_won: usize,
    english_seen: usize,
    english_confidence: f32,
}

impl ScanStats {
    fn note(&mut self, english: Option<&(String, f32)>) {
        self.lines += 1;
        if let Some((_, confidence)) = english {
            self.english_seen += 1;
            self.english_confidence += confidence;
        }
    }

    fn won(&mut self, source: LineSource) {
        match source {
            LineSource::Latin => self.latin_kept += 1,
            LineSource::English => self.english_won += 1,
            LineSource::Arabic => self.arabic_won += 1,
        }
    }

    fn add(&mut self, other: &Self) {
        self.lines += other.lines;
        self.english_won += other.english_won;
        self.latin_kept += other.latin_kept;
        self.arabic_won += other.arabic_won;
        self.english_seen += other.english_seen;
        self.english_confidence += other.english_confidence;
    }

    fn log(&self, width: u32, height: u32, bands: u32) {
        let mean = if self.english_seen > 0 {
            self.english_confidence / self.english_seen as f32
        } else {
            0.0
        };
        tracing::info!(
            width,
            height,
            bands,
            lines = self.lines,
            english_won = self.english_won,
            latin_kept = self.latin_kept,
            arabic_won = self.arabic_won,
            english_seen = self.english_seen,
            english_mean_confidence = format!("{mean:.2}"),
            "ocr scan read (PP-OCRv5 english model)"
        );
    }
}

/// The picture at `path` as the models read it best: turned the
/// way its EXIF orientation says (a phone photo read sideways is
/// garbage, and `image::open` does not turn it), and a small
/// picture — WhatsApp shrinks photos, and small text is where
/// English reading fell apart — enlarged and sharpened so the
/// recognition crops carry real strokes.
fn prepared(path: &Path) -> Result<image::RgbImage, OcrError> {
    use image::ImageDecoder as _;

    let mut decoder = image::ImageReader::open(path)
        .map_err(|source| OcrError::io(path, source))?
        .with_guessed_format()
        .map_err(|source| OcrError::io(path, source))?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut picture = image::DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    // One working size, never past it: the old upscale multiplied a
    // 1999px picture by two, so the models were fed a ~4000px copy
    // (and its sharpen/invert/rotate copies) for no better reading.
    // 1920 on the long side is what the detection squeeze and the
    // line crops actually use; 2200 held a quarter more pixels in
    // every copy for no better reading.
    const WORKING: u32 = 1920;
    let longest = picture.width().max(picture.height());
    if longest > WORKING {
        // thumbnail, not resize: it allocates the small output
        // only, where resize holds filter rows of the full picture.
        picture = picture.thumbnail(WORKING, WORKING);
    } else if longest < 1400 {
        let scale = f64::from(WORKING) / f64::from(longest.max(1));
        let width = (f64::from(picture.width()) * scale).round() as u32;
        let height = (f64::from(picture.height()) * scale).round() as u32;
        picture = picture.resize_exact(width, height, image::imageops::FilterType::Triangle);
    }
    // Sharpen small pictures only: unsharpen holds a blurred copy of
    // the whole picture beside it, and a large scan's strokes are
    // already wide enough for the models.
    if picture.width().max(picture.height()) <= 1600 {
        picture = picture.unsharpen(0.8, 2);
    }
    let mut rgb = picture.into_rgb8();
    stretch_contrast(&mut rgb);
    Ok(rgb)
}

/// Organizes placed lines into copyable text: cleaned spacing,
/// merged CamelCase words split, icon/map fragments dropped, and a
/// blank line where the vertical gap says a new paragraph. Real
/// short lines (a number, a code with digits, a confident word)
/// stand; runs of tiny fragments are the noise a map or photo
/// background reads as.
fn organize(mut placed: Vec<PlacedLine>) -> Vec<String> {
    placed.sort_by(|a, b| a.y.total_cmp(&b.y));
    for line in &mut placed {
        line.text = clean_line(&line.text);
    }
    placed.retain(|line| !line.text.is_empty());
    let mut heights: Vec<f32> = placed
        .iter()
        .filter(|line| alnum(&line.text) >= 3 && line.height > 0.0)
        .map(|line| line.height)
        .collect();
    heights.sort_by(f32::total_cmp);
    let median = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
    // Runs of short lines: two or more in a row is background
    // fragments, not text, however confident each alone looks.
    let short: Vec<bool> = placed.iter().map(|line| alnum(&line.text) <= 2).collect();
    let mut in_run = vec![false; placed.len()];
    let mut start = 0;
    while start < placed.len() {
        if !short[start] {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < placed.len() && short[end] {
            end += 1;
        }
        if end - start >= 2 {
            in_run[start..end].fill(true);
        }
        start = end;
    }
    let mut out: Vec<String> = Vec::new();
    let mut last_y: Option<f32> = None;
    for (index, line) in placed.iter().enumerate() {
        if is_noise(line, median, in_run[index]) {
            continue;
        }
        if let Some(previous) = last_y
            && median > 0.0
            && line.y - previous > median * 2.2
            && !out.is_empty()
        {
            out.push(String::new());
        }
        out.push(line.text.clone());
        last_y = Some(line.y);
    }
    out
}

fn alnum(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Whether a line is a fragment to drop. Digits and codes stand
/// ("10", "RD367", "16:50:34"); a lone letter, symbol scraps, and
/// short vowel-less scraps at low confidence or small height go.
fn is_noise(line: &PlacedLine, median: f32, in_run: bool) -> bool {
    let text = &line.text;
    let count = alnum(text);
    if count == 0 {
        return true;
    }
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    if in_run && !has_digit {
        return true;
    }
    if count == 1 && !has_digit {
        // A lone letter is an icon or map pin far more often than
        // text; keep only a big, confident one (a grade, a label).
        let big = median <= 0.0 || line.height >= median * 1.4;
        return !(big && line.confidence >= 0.9);
    }
    let symbols = text
        .chars()
        .filter(|c| !c.is_alphanumeric() && !c.is_whitespace())
        .count();
    if count <= 2 && symbols > count {
        return true;
    }
    // Short scrap with no vowel ("vcvT", "MNNTA" style fragments
    // aside, codes carry digits and stand above).
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if !has_digit
        && (3..=6).contains(&letters.len())
        && letters.len() == count
        && !letters.iter().any(|c| "aeiouAEIOU".contains(*c))
        && (line.confidence < 0.8 || (median > 0.0 && line.height < median * 0.75))
    {
        return true;
    }
    false
}

/// One line cleaned: spaces collapsed, a merged CamelCase pair
/// split ("GoogleNamwala" -> "Google Namwala"), stray edge
/// punctuation trimmed. Codes and numbers are left alone.
fn clean_line(text: &str) -> String {
    let mut split = String::with_capacity(text.len() + 4);
    let mut previous: Option<char> = None;
    for c in text.chars() {
        if c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase()) && !split.ends_with(' ') {
            split.push(' ');
        }
        split.push(c);
        previous = Some(c);
    }
    split
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, '|' | '\\' | '/' | '_' | '~' | '^'))
        .to_owned()
}

/// How much real text a reading holds: letters and digits, so a pass
/// that found more of the picture beats one that found fragments.
fn score(lines: &[String]) -> usize {
    lines
        .iter()
        .flat_map(|line| line.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
}

/// The picture's mean luminance, 0 black to 255 white.
fn mean_luminance(picture: &image::RgbImage) -> u32 {
    let total: u64 = picture
        .pixels()
        .map(|pixel| {
            (u64::from(pixel[0]) * 299 + u64::from(pixel[1]) * 587 + u64::from(pixel[2]) * 114)
                / 1000
        })
        .sum();
    let count = u64::from(picture.width()) * u64::from(picture.height());
    u32::try_from(total / count.max(1)).unwrap_or(255)
}

/// A faded scan's grey-on-grey stretched to black-on-white: the 1st and
/// 99th luminance percentiles become 0 and 255, every channel by the
/// same affine map so colours keep their balance. A picture already
/// using the full range (a normal photo) is left untouched.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn stretch_contrast(picture: &mut image::RgbImage) {
    let mut histogram = [0u64; 256];
    for pixel in picture.pixels() {
        let luminance =
            (u32::from(pixel[0]) * 299 + u32::from(pixel[1]) * 587 + u32::from(pixel[2]) * 114)
                / 1000;
        histogram[luminance as usize] += 1;
    }
    let count = u64::from(picture.width()) * u64::from(picture.height());
    let percentile = |share: u64| -> usize {
        let target = count * share / 100;
        let mut seen = 0u64;
        for (value, hits) in histogram.iter().enumerate() {
            seen += hits;
            if seen > target {
                return value;
            }
        }
        255
    };
    let (low, high) = (percentile(1), percentile(99));
    // Already full-range, or so flat stretching would only amplify
    // noise: leave it.
    if high.saturating_sub(low) >= 200 || high.saturating_sub(low) < 24 {
        return;
    }
    let scale = 255.0 / (high - low) as f32;
    for pixel in picture.pixels_mut() {
        for channel in &mut pixel.0 {
            *channel = ((f32::from(*channel) - low as f32) * scale).clamp(0.0, 255.0) as u8;
        }
    }
}

/// A line cropped straight from the picture as a PaddleOCR model takes
/// it: `[1, 3, 48, width]`, colour kept, pixels scaled to -1 to 1, a
/// small white margin each side so the first and last letters are not
/// cropped tight. Cropping here instead of reusing ocrs' recognition
/// input matters: ocrs fills everything outside the word polygon with
/// black, which the English model reads as stray letters at both ends
/// of every line.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn paddle_input(picture: &image::RgbImage, line: &[rten_imageproc::RotatedRect]) -> Option<Value> {
    use rten_imageproc::BoundingRect as _;

    let mut left = f32::MAX;
    let mut top = f32::MAX;
    let mut right = f32::MIN;
    let mut bottom = f32::MIN;
    for word in line {
        let rect = word.bounding_rect();
        left = left.min(rect.left());
        top = top.min(rect.top());
        right = right.max(rect.right());
        bottom = bottom.max(rect.bottom());
    }
    if !left.is_finite() || right <= left || bottom <= top {
        return None;
    }
    // A little air around the words: detection boxes hug the letters,
    // and both models read better with the line's own background
    // showing above and below.
    let pad_x = (bottom - top) * 0.35;
    let pad_y = (bottom - top) * 0.22;
    let (img_w, img_h) = picture.dimensions();
    let x0 = (left - pad_x).max(0.0);
    let y0 = (top - pad_y).max(0.0);
    let x1 = (right + pad_x).min(img_w as f32);
    let y1 = (bottom + pad_y).min(img_h as f32);
    let (crop_w, crop_h) = (x1 - x0, y1 - y0);
    if crop_w < 4.0 || crop_h < 4.0 {
        return None;
    }
    let margin = 8usize;
    let line_width = ((crop_w * ARABIC_LINE_HEIGHT as f32 / crop_h) as usize).clamp(8, 1600);
    let out_width = line_width + 2 * margin;
    let mut data = vec![1.0; 3 * ARABIC_LINE_HEIGHT * out_width];
    for y in 0..ARABIC_LINE_HEIGHT {
        let source_y = y0 + (y as f32 + 0.5) * crop_h / ARABIC_LINE_HEIGHT as f32 - 0.5;
        for x in 0..line_width {
            let source_x = x0 + (x as f32 + 0.5) * crop_w / line_width as f32 - 0.5;
            let pixel = sample_rgb(picture, source_x, source_y);
            for channel in 0..3 {
                data[(channel * ARABIC_LINE_HEIGHT + y) * out_width + margin + x] =
                    pixel[channel] / 127.5 - 1.0;
            }
        }
    }
    // The shape matches the data by construction.
    Value::from_shape([1, 3, ARABIC_LINE_HEIGHT, out_width], data).ok()
}

/// Bilinear sampling of a colour picture, edges held.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn sample_rgb(picture: &image::RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (width, height) = picture.dimensions();
    let x = x.clamp(0.0, width.saturating_sub(1) as f32);
    let y = y.clamp(0.0, height.saturating_sub(1) as f32);
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let mut out = [0.0; 3];
    for channel in 0..3 {
        let at = |row: u32, col: u32| f32::from(picture.get_pixel(col, row)[channel]);
        let top = at(y0, x0) * (1.0 - fx) + at(y0, x1) * fx;
        let bottom = at(y1, x0) * (1.0 - fx) + at(y1, x1) * fx;
        out[channel] = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// Greedy CTC decoding of a PaddleOCR model's scores: the best class
/// per step, blanks and repeats dropped. The Arabic model reads a line
/// in visual order, so its text is reversed into logical order before
/// it is shown or searched. Nothing when no character was kept or the
/// output shape is not this model's.
#[allow(clippy::cast_precision_loss)]
fn decode_ctc(
    scores: &[f32],
    steps: usize,
    classes: usize,
    alphabet: &str,
    reverse: bool,
) -> Option<(String, f32)> {
    let alphabet: Vec<char> = alphabet.chars().collect();
    if classes != alphabet.len() + 2 || scores.len() < steps * classes {
        return None;
    }
    let mut kept: Vec<char> = Vec::new();
    let mut confidence = 0.0;
    let mut previous = 0;
    for step in 0..steps {
        let row = &scores[step * classes..(step + 1) * classes];
        let (best, score) = row
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(index, score)| (index, *score))?;
        if best != 0 && best != previous {
            kept.push(if best == classes - 1 {
                ' '
            } else {
                alphabet[best - 1]
            });
            confidence += score;
        }
        previous = best;
    }
    if kept.is_empty() {
        return None;
    }
    let mean = confidence / kept.len() as f32;
    let text: String = if reverse {
        kept.into_iter().rev().collect()
    } else {
        kept.into_iter().collect()
    };
    Some((text.trim().to_owned(), mean))
}

/// Whether the Arabic model can be skipped for a line: the English
/// reading is near-certain (0.95, at least three bytes) AND the ocrs
/// Latin pass over the same line holds no Arabic-range character.
/// Both, never either alone: English confidence alone can be high on
/// the Latin part of a mixed line, and a Latin pass with no Arabic
/// in it can still be a misread Arabic line the English model was
/// unsure of. The pure-Latin check runs on the Latin pass, not the
/// English output, whose alphabet holds no Arabic to find.
fn english_settles_line(latin: &str, english: Option<&(String, f32)>) -> bool {
    english.is_some_and(|(text, confidence)| *confidence >= 0.95 && text.len() >= 3)
        && !latin.chars().any(is_arabic)
}

/// Which reading of a line to keep. The Arabic reading wins when it
/// actually holds Arabic letters read with confidence and the Latin
/// reading is not plainly a longer Latin line; it also fills in when
/// the Latin recognizers read nothing. Between the two Latin readings
/// the PaddleOCR English one wins when it is confident and holds about
/// as much text: on document scans it reads digits, codes and table
/// cells the ocrs recognizer garbles, while ocrs keeps lines the
/// English model is unsure of.
/// Which recognizer's reading of a line was kept, for the scan log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineSource {
    Latin,
    English,
    Arabic,
}

fn choose_line(
    latin: &str,
    english: Option<&(String, f32)>,
    arabic: Option<&(String, f32)>,
) -> (String, LineSource) {
    let latin_letters = latin.chars().filter(|c| c.is_alphanumeric()).count();
    if let Some((arabic, confidence)) = arabic {
        let arabic_letters = arabic.chars().filter(|c| is_arabic(*c)).count();
        let arabic_line =
            arabic_letters >= 2 && *confidence >= 0.5 && arabic_letters * 2 >= latin_letters;
        if arabic_line || (latin.trim().is_empty() && *confidence >= 0.5) {
            return (arabic.clone(), LineSource::Arabic);
        }
    }
    if let Some((english, confidence)) = english {
        let english_letters = english.chars().filter(|c| c.is_alphanumeric()).count();
        // 0.5, not higher: on a WhatsApp-shrunk scan the English
        // model is often right at middling confidence while the ocrs
        // reading it replaces is garbage at any confidence, and the
        // length rule only has to stop a truncated reading winning
        // over a full one (ocrs also pads lines with hallucinated
        // letters, so demanding near-equal length rejected correct
        // shorter readings).
        if *confidence >= 0.5 && english_letters * 5 >= latin_letters * 3 {
            return (english.clone(), LineSource::English);
        }
        if latin.trim().is_empty() && *confidence >= 0.4 {
            return (english.clone(), LineSource::English);
        }
    }
    (latin.to_owned(), LineSource::Latin)
}

/// A line's words with case, spacing and punctuation flattened, so the
/// same line read in two bands compares equal despite small reading
/// differences in spacing.
/// Whether two readings are the same line read twice: normalized text
/// identical, or near enough that only a few letters differ (the two
/// bands crop the seam line differently, so its readings rarely match
/// exactly).
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    if a == b {
        return true;
    }
    let (long, short) = if a.len() >= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if short.len() < 8 || short.len() * 5 < long.len() * 4 {
        return false;
    }
    // Dice coefficient over character bigrams.
    let bigrams = |s: &str| -> Vec<(char, char)> { s.chars().zip(s.chars().skip(1)).collect() };
    let (mut pool, other) = (bigrams(long), bigrams(short));
    let mut shared = 0usize;
    for gram in &other {
        if let Some(at) = pool.iter().position(|kept| kept == gram) {
            pool.remove(at);
            shared += 1;
        }
    }
    shared * 10 >= (pool.len() + shared + other.len()) * 4
}

fn normalize(line: &str) -> String {
    line.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a character is in an Arabic script block.
fn is_arabic(c: char) -> bool {
    matches!(c,
        '\u{0600}'..='\u{06FF}'
        | '\u{0750}'..='\u{077F}'
        | '\u{08A0}'..='\u{08FF}'
        | '\u{FB50}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alphabet_matches_the_model_classes() {
        // 161 dictionary characters, the blank, and the trailing space
        // make the model's 163 output classes.
        assert_eq!(ARABIC_ALPHABET.chars().count(), 161);
    }

    #[test]
    fn decoding_reverses_visual_order_and_drops_blanks() {
        // Steps read right to left as the model sees them: the visual
        // order of a two-letter word, with a blank and a repeat.
        let classes = 163;
        let mut scores = vec![0.0; 5 * classes];
        let alphabet: Vec<char> = ARABIC_ALPHABET.chars().collect();
        let class_of = |c: char| alphabet.iter().position(|a| *a == c).unwrap() + 1;
        for (step, class) in [class_of('م'), class_of('م'), 0, class_of('ا'), 162]
            .into_iter()
            .enumerate()
        {
            scores[step * classes + class] = 0.9;
        }
        let (text, confidence) = decode_ctc(&scores, 5, classes, ARABIC_ALPHABET, true).unwrap();
        assert_eq!(text, "ام");
        assert!(confidence > 0.89);
    }

    #[test]
    fn arabic_wins_its_line_and_latin_keeps_its_own() {
        let arabic = ("تشكيل المباراة".to_owned(), 0.95);
        assert_eq!(
            choose_line("tshky1", None, Some(&arabic)).0,
            "تشكيل المباراة"
        );
        let stray = ("اب".to_owned(), 0.9);
        assert_eq!(
            choose_line("Matchday Al Ahly vs Asyut Petroleum", None, Some(&stray)).0,
            "Matchday Al Ahly vs Asyut Petroleum"
        );
        let unsure = ("تشكيل المباراة".to_owned(), 0.3);
        assert_eq!(choose_line("tshky1", None, Some(&unsure)).0, "tshky1");
        assert_eq!(choose_line("", None, Some(&arabic)).0, "تشكيل المباراة");
        assert_eq!(choose_line("Hello", None, None).0, "Hello");
    }

    #[test]
    fn english_model_wins_a_confident_document_line() {
        // The ocrs reading garbles the code; the English model's
        // confident reading of about the same length stands.
        let english = ("Site ZM-LSK-0142 VSWR 1.18".to_owned(), 0.92);
        assert_eq!(
            choose_line("Site ZM-1SK-O142 VSWR 1.18", Some(&english), None),
            ("Site ZM-LSK-0142 VSWR 1.18".to_owned(), LineSource::English)
        );
        // Unsure, or holding far less text: the ocrs reading stands.
        let unsure = ("Site".to_owned(), 0.4);
        assert_eq!(
            choose_line("Site survey report", Some(&unsure), None).0,
            "Site survey report"
        );
        let short = ("Site".to_owned(), 0.95);
        assert_eq!(
            choose_line("Site survey report Lusaka", Some(&short), None).0,
            "Site survey report Lusaka"
        );
        assert_eq!(ENGLISH_ALPHABET.chars().count(), 436);
    }

    #[test]
    fn arabic_skipped_only_for_a_settled_latin_line() {
        let sure = ("Site survey report".to_owned(), 0.97);
        // Pure Latin, near-certain English: Arabic skipped.
        assert!(english_settles_line("Site survey report", Some(&sure)));
        // Mixed line: the Latin pass holds Arabic, so Arabic runs
        // however sure the English reading of its Latin part is.
        assert!(!english_settles_line("Site تقرير survey", Some(&sure)));
        // Presentation-form Arabic in the Latin pass also keeps it.
        assert!(!english_settles_line("Site ﷲ", Some(&sure)));
        // Merely confident (the old 0.9 gate) no longer skips.
        let confident = ("Site survey report".to_owned(), 0.92);
        assert!(!english_settles_line(
            "Site survey report",
            Some(&confident)
        ));
        // No English reading, or a stub of one: Arabic runs.
        assert!(!english_settles_line("Site survey report", None));
        let stub = ("OK".to_owned(), 0.99);
        assert!(!english_settles_line("OK", Some(&stub)));
        // Nothing in the Latin pass and no English reading: Arabic
        // runs, it may be the only recognizer that reads the line.
        assert!(!english_settles_line("", None));
    }

    #[test]
    fn band_duplicates_normalize_equal() {
        assert_eq!(normalize("Site ID: ZM-0142"), normalize("site id zm 0142"));
        assert_ne!(normalize("Total 12"), normalize("Total 13"));
    }

    #[test]
    fn faded_scan_stretches_and_full_range_photo_stands() {
        // Grey text (120) on light grey paper (200): stretched apart.
        let mut faded = image::RgbImage::from_pixel(10, 10, image::Rgb([200, 200, 200]));
        for pixel in faded.pixels_mut().take(50) {
            *pixel = image::Rgb([120, 120, 120]);
        }
        stretch_contrast(&mut faded);
        assert!(faded.get_pixel(0, 0)[0] < 40);
        assert!(faded.get_pixel(9, 9)[0] > 215);
        // Already black on white: untouched.
        let mut full = image::RgbImage::from_pixel(10, 10, image::Rgb([255, 255, 255]));
        for pixel in full.pixels_mut().take(50) {
            *pixel = image::Rgb([0, 0, 0]);
        }
        let before = full.clone();
        stretch_contrast(&mut full);
        assert_eq!(full.as_raw(), before.as_raw());
    }

    #[test]
    fn richer_reading_scores_higher() {
        assert!(score(&["Hello world 123".to_owned()]) > score(&["Hel".to_owned()]));
        assert_eq!(score(&[]), 0);
    }

    #[test]
    fn organize_drops_map_fragments_and_keeps_real_lines() {
        let placed = |y: f32, text: &str| PlacedLine {
            y,
            height: 20.0,
            text: text.to_owned(),
            confidence: 0.6,
        };
        let lines = organize(vec![
            placed(0.0, "vcvT"),
            placed(24.0, "D"),
            placed(48.0, "P("),
            placed(72.0, "Secondary Sch"),
            placed(96.0, "18 Dec 2026 16:50:34"),
            placed(200.0, "Namwala"),
            placed(224.0, "T"),
            placed(248.0, "Filling Stationset"),
            placed(272.0, "G"),
            placed(296.0, "10"),
            placed(320.0, "Index number: 1537"),
            placed(344.0, "GoogleNamwala"),
            placed(368.0, "RD367"),
            placed(392.0, "Altitude:1077.0msnm"),
        ]);
        assert_eq!(
            lines,
            vec![
                "Secondary Sch",
                "18 Dec 2026 16:50:34",
                "",
                "Namwala",
                "Filling Stationset",
                "10",
                "Index number: 1537",
                "Google Namwala",
                "RD367",
                "Altitude:1077.0msnm",
            ]
        );
    }

    #[test]
    fn organize_keeps_a_big_confident_lone_letter() {
        let lines = organize(vec![
            PlacedLine {
                y: 0.0,
                height: 20.0,
                text: "Grade".into(),
                confidence: 0.9,
            },
            PlacedLine {
                y: 24.0,
                height: 34.0,
                text: "A".into(),
                confidence: 0.95,
            },
            PlacedLine {
                y: 48.0,
                height: 20.0,
                text: "Passed".into(),
                confidence: 0.9,
            },
        ]);
        assert_eq!(lines, vec!["Grade", "A", "Passed"]);
    }

    /// Reads a real picture with the real models. Point
    /// `NATIZAP_OCR_MODELS` at a folder holding the four model files
    /// and `NATIZAP_OCR_IMAGE` at a picture, then run with `--ignored`.
    #[test]
    #[ignore = "needs the downloaded models and a picture"]
    fn reads_a_real_picture() {
        let dir = std::env::var("NATIZAP_OCR_MODELS").unwrap();
        let image = std::env::var("NATIZAP_OCR_IMAGE").unwrap();
        let models = TextModels::in_dir(Path::new(&dir));
        assert!(models.is_ready());
        let text = models.load().unwrap().read(Path::new(&image)).unwrap();
        println!("{text}");
        assert_ne!(text, "");
    }
}
