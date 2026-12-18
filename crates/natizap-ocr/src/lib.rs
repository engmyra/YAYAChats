//! Text read from pictures on this computer, so photos are found by the
//! words in them: `ocrs` finds the lines and reads Latin letters, and a
//! `PaddleOCR` Arabic recognition model reads Arabic lines. The models are
//! downloaded once into natizap's models folder when the user turns it on.
//!
//! [`TextModels`] fetches and checks the models; [`TextReader`], loaded
//! from them, reads a picture. Both block: run them off the UI thread.

use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use ocrs::{DecodeMethod, ImageSource, OcrEngine, OcrEngineParams, OcrInput};
use rten::{Model, Value, ValueOrView};
use rten_tensor::prelude::*;
use sha2::{Digest as _, Sha256};

/// About how much the models weigh, to tell the user before downloading.
pub const MODELS_MEGABYTES: u32 = 21;

/// One model file: where it is kept, where it comes from, and its SHA-256.
/// The checksum makes sure a moved or replaced file is not taken for it.
struct ModelFile {
    name: &'static str,
    url: &'static str,
    sum: &'static str,
}

/// The models: the ocrs pair (detection, Latin recognition) and `PaddleOCR`'s
/// `arabic_PP-OCRv3_rec` recognition model (Apache-2.0, converted to ONNX;
/// the copy fetched here is the `monkt/paddleocr-onnx` mirror of it).
/// Whoever already has the ocrs pair downloads only the Arabic model.
const MODELS: [ModelFile; 3] = [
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

/// The height the Arabic model reads a line at; the width follows the
/// line's shape.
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
}

impl TextModels {
    /// The models kept in `dir`, whether there yet or not.
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            dir: dir.to_owned(),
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
                continue;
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
        Ok(TextReader {
            engine,
            arabic: load(MODELS[2].name)?,
        })
    }
}

/// Reads the text in pictures.
pub struct TextReader {
    engine: OcrEngine,
    arabic: Model,
}

impl std::fmt::Debug for TextReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextReader").finish_non_exhaustive()
    }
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
        let picture = prepared(path)?;
        let mut best = self.read_picture(&picture)?;
        // A dark screenshot's white-on-black text is hard for models
        // trained on dark-on-light: even when some lines read, many are
        // missed, so a mostly-dark picture is also read inverted and
        // the richer reading wins.
        if mean_luminance(&picture) < 110 {
            let mut inverted = picture.clone();
            image::imageops::invert(&mut inverted);
            let lines = self.read_picture(&inverted)?;
            if score(&lines) > score(&best) {
                best = lines;
            }
        }
        if best.is_empty() {
            // Nothing found either way: a scan saved sideways with no
            // EXIF orientation reads as garbage upright, so try both
            // quarter turns before giving up. Only on empty, so the
            // extra passes never slow a picture that already read.
            for turned in [
                image::imageops::rotate90(&picture),
                image::imageops::rotate270(&picture),
            ] {
                let lines = self.read_picture(&turned)?;
                if score(&lines) > score(&best) {
                    best = lines;
                }
            }
        }
        Ok(best.join("\n"))
    }

    /// The lines read from one prepared picture.
    fn read_picture(&self, picture: &image::RgbImage) -> Result<Vec<String>, OcrError> {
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
        for (line, latin) in lines.iter().zip(latin) {
            let latin = latin.map_or_else(String::new, |line| line.to_string());
            // A failed Arabic reading never loses the Latin one.
            let arabic = self.read_arabic_line(&input, line).ok().flatten();
            let chosen = choose_line(&latin, arabic.as_ref());
            if !chosen.trim().is_empty() {
                read.push(chosen.trim().to_owned());
            }
        }
        Ok(read)
    }

    /// One line read by the Arabic model: its text in logical order and
    /// the mean probability of the characters kept, or nothing when the
    /// model read no characters.
    fn read_arabic_line(
        &self,
        input: &OcrInput,
        line: &[rten_imageproc::RotatedRect],
    ) -> Result<Option<(String, f32)>, OcrError> {
        let grey = self
            .engine
            .prepare_recognition_input(input, line)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let [height, width] = grey.shape();
        let Some(tensor) = arabic_input(&grey.into_data(), height, width) else {
            return Ok(None);
        };
        let output = self
            .arabic
            .run_one(ValueOrView::Value(tensor), None)
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        let ([_, steps, classes], scores) = output
            .into_shape_vec::<f32, 3>()
            .map_err(|error| OcrError::Reading(error.to_string()))?;
        Ok(decode_arabic(&scores, steps, classes))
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
    let longest = picture.width().max(picture.height());
    if longest < 2000 {
        // Up to about 3000 on the long side: a 1600-wide screenshot's
        // small text needs the same help a shrunk photo does.
        let scale = (3000 / longest.max(1)).clamp(2, 3);
        picture = picture.resize(
            picture.width() * scale,
            picture.height() * scale,
            image::imageops::FilterType::Lanczos3,
        );
    }
    // Sharpen every size, not only enlarged ones: a full-size scan is
    // often soft, and soft strokes are where letters merge.
    picture = picture.unsharpen(0.8, 2);
    let mut rgb = picture.into_rgb8();
    stretch_contrast(&mut rgb);
    Ok(rgb)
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

/// A line image as the Arabic model takes it: `[1, 3, 48, width]`, the
/// grey line resized to its height (width following the line's shape,
/// bounded so a very long line stays cheap) and copied to the three
/// channels. ocrs grey runs -0.5 (black) to 0.5 (white); the model was
/// trained on pixels scaled to -1 to 1, which is twice that.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn arabic_input(grey: &[f32], height: usize, width: usize) -> Option<Value> {
    // A white margin each side: the model drops the space between words
    // when a line is cropped tight to its first and last letters.
    let margin = ARABIC_LINE_HEIGHT / 2;
    let line_width = (width * ARABIC_LINE_HEIGHT / height.max(1)).clamp(8, 1600);
    let out_width = line_width + 2 * margin;
    let mut data = vec![1.0; 3 * ARABIC_LINE_HEIGHT * out_width];
    for y in 0..ARABIC_LINE_HEIGHT {
        let source_y = (y as f32 + 0.5) * height as f32 / ARABIC_LINE_HEIGHT as f32 - 0.5;
        for x in 0..line_width {
            let source_x = (x as f32 + 0.5) * width as f32 / line_width as f32 - 0.5;
            let value = (sample(grey, height, width, source_x, source_y) * 2.0).clamp(-1.0, 1.0);
            for channel in 0..3 {
                data[(channel * ARABIC_LINE_HEIGHT + y) * out_width + margin + x] = value;
            }
        }
    }
    // The shape matches the data by construction.
    Value::from_shape([1, 3, ARABIC_LINE_HEIGHT, out_width], data).ok()
}

/// Bilinear sampling of a grey line image, edges held.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn sample(grey: &[f32], height: usize, width: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, width.saturating_sub(1) as f32);
    let y = y.clamp(0.0, height.saturating_sub(1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |row: usize, col: usize| grey.get(row * width + col).copied().unwrap_or(0.5);
    let top = at(y0, x0) * (1.0 - fx) + at(y0, x1) * fx;
    let bottom = at(y1, x0) * (1.0 - fx) + at(y1, x1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// Greedy CTC decoding of the Arabic model's scores: the best class per
/// step, blanks and repeats dropped. The model reads a line in visual
/// order, so the text is reversed into logical order before it is shown
/// or searched. Nothing when no character was kept or the output shape
/// is not this model's.
#[allow(clippy::cast_precision_loss)]
fn decode_arabic(scores: &[f32], steps: usize, classes: usize) -> Option<(String, f32)> {
    let alphabet: Vec<char> = ARABIC_ALPHABET.chars().collect();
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
    let text: String = kept.into_iter().rev().collect();
    Some((text.trim().to_owned(), mean))
}

/// Which reading of a line to keep. The Arabic reading wins when it
/// actually holds Arabic letters read with confidence and the Latin
/// reading is not plainly a longer Latin line; it also fills in when
/// the Latin recognizer read nothing. Otherwise the Latin reading,
/// which knows accents no better but Latin words far better, stands.
fn choose_line(latin: &str, arabic: Option<&(String, f32)>) -> String {
    let Some((arabic, confidence)) = arabic else {
        return latin.to_owned();
    };
    let arabic_letters = arabic.chars().filter(|c| is_arabic(*c)).count();
    let latin_letters = latin.chars().filter(|c| c.is_alphanumeric()).count();
    let arabic_line =
        arabic_letters >= 2 && *confidence >= 0.5 && arabic_letters * 2 >= latin_letters;
    if arabic_line || (latin.trim().is_empty() && *confidence >= 0.5) {
        arabic.clone()
    } else {
        latin.to_owned()
    }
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
        let (text, confidence) = decode_arabic(&scores, 5, classes).unwrap();
        assert_eq!(text, "ام");
        assert!(confidence > 0.89);
    }

    #[test]
    fn arabic_wins_its_line_and_latin_keeps_its_own() {
        let arabic = ("تشكيل المباراة".to_owned(), 0.95);
        assert_eq!(choose_line("tshky1", Some(&arabic)), "تشكيل المباراة");
        let stray = ("اب".to_owned(), 0.9);
        assert_eq!(
            choose_line("Matchday Al Ahly vs Asyut Petroleum", Some(&stray)),
            "Matchday Al Ahly vs Asyut Petroleum"
        );
        let unsure = ("تشكيل المباراة".to_owned(), 0.3);
        assert_eq!(choose_line("tshky1", Some(&unsure)), "tshky1");
        assert_eq!(choose_line("", Some(&arabic)), "تشكيل المباراة");
        assert_eq!(choose_line("Hello", None), "Hello");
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

    /// Reads a real picture with the real models. Point
    /// `NATIZAP_OCR_MODELS` at a folder holding the three model files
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
