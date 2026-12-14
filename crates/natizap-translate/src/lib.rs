//! Messages translated two ways: online by Microsoft's free service
//! ([`OnlineTranslator`], no key and no download, the text leaving
//! the computer), or on this computer by OPUS-MT's Marian models,
//! run on the CPU by `candle` and downloaded once into natizap's
//! models folder when the user first asks for a local translation.
//!
//! One model turns any language (Arabic among them) into English; a
//! second turns English into Portuguese, and a third into Arabic, so
//! Arabic and English translate both ways and other languages reach
//! Arabic through English. The language a message is in is told by
//! `whatlang`. [`TranslationModels`] fetches and checks the models;
//! [`Translator`], loaded from them, translates. Both block: run them off
//! the UI thread.

mod marian;
mod online;
mod pieces;

pub use online::OnlineTranslator;

use std::fs::{self, File};
use std::io::{BufWriter, Read as _, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use whatlang::Lang;

use crate::marian::Marian;

/// What can go wrong translating.
#[derive(Debug, thiserror::Error)]
pub enum TranslateError {
    /// Reading or writing a file.
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Downloading a model.
    #[error("could not download a model: {0}")]
    Download(#[from] ureq::Error),
    /// A file downloaded is not the one expected.
    #[error("{0} is not the file expected")]
    Checksum(&'static str),
    /// A model does not load or run.
    #[error("the translation model failed: {0}")]
    Model(String),
    /// The free online service could not translate.
    #[error("online translation failed: {0}")]
    Online(String),
    /// The free online service is rate-limiting (HTTP 429):
    /// waiting and trying again is the remedy, unlike other
    /// online failures, so callers can say so.
    #[error("the free translation service is rate-limiting; try again later")]
    OnlineRateLimited,
    /// The online service refused the token carried; a fresh one
    /// may work, so this is retried inside [`OnlineTranslator`]
    /// before it is ever reported.
    #[error("online translation was refused")]
    OnlineRefused,
}

/// A language messages are translated into: the interface's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tongue {
    Portuguese,
    English,
    Arabic,
}

impl Tongue {
    /// Its code, as kept translations and the online service name it.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Portuguese => "pt",
            Self::English => "en",
            Self::Arabic => "ar",
        }
    }

    fn lang(self) -> Lang {
        match self {
            Self::Portuguese => Lang::Por,
            Self::English => Lang::Eng,
            Self::Arabic => Lang::Ara,
        }
    }

    /// The models translating into it, in the order they run.
    fn models(self) -> &'static [&'static Model] {
        match self {
            Self::Portuguese => &[&TO_ENGLISH, &FROM_ENGLISH],
            Self::English => &[&TO_ENGLISH],
            Self::Arabic => &[&TO_ENGLISH, &TO_ARABIC],
        }
    }
}

/// A model's files on Hugging Face, at one commit, each with its SHA-256.
/// The commit is Hugging Face's own conversion of the weights to
/// safetensors, which `candle` reads; the originals are in an older
/// format it does not.
struct Model {
    /// Its folder under the models folder.
    folder: &'static str,
    repository: &'static str,
    commit: &'static str,
    files: [(&'static str, &'static str); 4],
    megabytes: u32,
}

/// Any language into English.
const TO_ENGLISH: Model = Model {
    folder: "opus-mt-mul-en",
    repository: "Helsinki-NLP/opus-mt-mul-en",
    commit: "b48cbfd05e530fad8288cabb52e8da4eba645c00",
    files: [
        (
            "config.json",
            "7253aeecb4f20d42ed1c6cd1fc7cfd270e3e0f5a88919a4992e8001bd50f4695",
        ),
        (
            "vocab.json",
            "6f223b108c7ea7622561eb943a09ffd2329f493387bf12ab0e3aa341d355f837",
        ),
        (
            "source.spm",
            "c4a99ea3602b29fbf901ade8b93a45efa3d7c64eab8fc5fa812383efa327a87d",
        ),
        (
            "model.safetensors",
            "8b8ff7a54cd65dd0015c620755dd62f956796035d2cafd43446e960e13c79c28",
        ),
    ],
    megabytes: 312,
};

/// English into the Romance languages, Portuguese among them.
const FROM_ENGLISH: Model = Model {
    folder: "opus-mt-en-ROMANCE",
    repository: "Helsinki-NLP/opus-mt-en-ROMANCE",
    commit: "1c8f419da78f508779d38dfd512f314a15c825f6",
    files: [
        (
            "config.json",
            "bcae8ed74fed77fb51c58462b62397fee6b1a1a34aece79183a0dd02ad329e71",
        ),
        (
            "vocab.json",
            "f2ce5a92734a7859cb4e91dc9ccd823e4a71585efbe4bbfe25e96e3d4bf48f34",
        ),
        (
            "source.spm",
            "b1f89e7b05828846baf19109a61029a36838f1c4f3defc218e6aee0ee2787864",
        ),
        (
            "model.safetensors",
            "9a61fc0c5a58f0da557a11c1d7ecb8c06c6d2dc3b3883fe5b0693bfa3ad43914",
        ),
    ],
    megabytes: 314,
};

/// English into Arabic. Unlike the other two this repository has no
/// safetensors conversion, so its weights stay the PyTorch file candle
/// also reads (see `marian`).
const TO_ARABIC: Model = Model {
    folder: "opus-mt-en-ar",
    repository: "Helsinki-NLP/opus-mt-en-ar",
    commit: "03087980e8ce753d64b3248ed0a912444545b840",
    files: [
        (
            "config.json",
            "5ad2d279ce62ceccb34e99e9f2bb455160c5cafa9a438e2f5785f0e9b61f48f0",
        ),
        (
            "vocab.json",
            "4d37dc73c39de711bd63330835a54ac9751b2702e737ee0943f01a2e66256115",
        ),
        (
            "source.spm",
            "81ac8f4d4ee271f4109eac67560a31f9c2d555463ba5eb95c32c6deee8ae819d",
        ),
        (
            "pytorch_model.bin",
            "d6d0270434540ec1e54c387206b27ea916831a8ccaff3ab04c7b63a03313b3cc",
        ),
    ],
    megabytes: 308,
};

/// The token asking the Romance model for Brazilian Portuguese.
const BRAZILIAN: &str = ">>pt_br<<";

/// The translation models, in a folder.
#[derive(Debug, Clone)]
pub struct TranslationModels {
    dir: PathBuf,
}

impl TranslationModels {
    /// The models kept in `dir`, whether there yet or not.
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            dir: dir.to_owned(),
        }
    }

    /// About how much downloading the models translating into `into`
    /// takes, the ones missing.
    #[must_use]
    pub fn megabytes(&self, into: Tongue) -> u32 {
        into.models()
            .iter()
            .filter(|model| !self.has(model))
            .map(|model| model.megabytes)
            .sum()
    }

    /// Whether the models translating into `into` are downloaded.
    #[must_use]
    pub fn is_ready(&self, into: Tongue) -> bool {
        into.models().iter().all(|model| self.has(model))
    }

    fn has(&self, model: &Model) -> bool {
        let dir = self.dir.join(model.folder);
        model.files.iter().all(|(name, _)| dir.join(name).is_file())
    }

    /// Downloads the models translating into `into` that are missing,
    /// checking each file.
    ///
    /// # Errors
    ///
    /// Fails on the network, on the disk, or when a file is not the one
    /// expected; nothing is kept of it then.
    pub fn download(&self, into: Tongue) -> Result<(), TranslateError> {
        for model in into.models() {
            let dir = self.dir.join(model.folder);
            fs::create_dir_all(&dir).map_err(|source| TranslateError::Io {
                path: dir.clone(),
                source,
            })?;
            for (name, sum) in model.files {
                let path = dir.join(name);
                if !path.is_file() {
                    let url = format!(
                        "https://huggingface.co/{}/resolve/{}/{name}",
                        model.repository, model.commit
                    );
                    fetch(&url, &path, name, sum)?;
                }
            }
        }
        Ok(())
    }

    /// The translator into `into`, its models loaded.
    ///
    /// # Errors
    ///
    /// Fails when a model is missing or does not load.
    pub fn load(&self, into: Tongue) -> Result<Translator, TranslateError> {
        let to_english = Marian::load(&self.dir.join(TO_ENGLISH.folder))?;
        let from_english = match into {
            Tongue::Portuguese => Some(Marian::load(&self.dir.join(FROM_ENGLISH.folder))?),
            Tongue::English => None,
            Tongue::Arabic => Some(Marian::load(&self.dir.join(TO_ARABIC.folder))?),
        };
        Ok(Translator {
            into,
            to_english,
            from_english,
        })
    }
}

/// Downloads `url` to `path`, checking it is the file `name` whose SHA-256
/// is `sum`.
fn fetch(url: &str, path: &Path, name: &'static str, sum: &str) -> Result<(), TranslateError> {
    let io = |source| TranslateError::Io {
        path: path.to_owned(),
        source,
    };
    let partial = path.with_extension("part");
    let mut response = ureq::get(url).call()?;
    let mut reader = response.body_mut().as_reader();
    let mut file = BufWriter::new(File::create(&partial).map_err(io)?);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(io)?;
    }
    file.flush().map_err(io)?;
    drop(file);
    if format!("{:x}", hasher.finalize()) != sum {
        fs::remove_file(&partial).map_err(io)?;
        return Err(TranslateError::Checksum(name));
    }
    // Renamed only once whole, so a half download is never loaded.
    fs::rename(&partial, path).map_err(io)
}

/// A message translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translated {
    /// The language it was in, named in that language ("Español"), when
    /// it could be told.
    pub from: Option<String>,
    pub text: String,
}

/// Translates messages into one language.
pub struct Translator {
    into: Tongue,
    to_english: Marian,
    from_english: Option<Marian>,
}

impl std::fmt::Debug for Translator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Translator")
            .field("into", &self.into)
            .finish_non_exhaustive()
    }
}

impl Translator {
    /// The language it translates into.
    #[must_use]
    pub fn into(&self) -> Tongue {
        self.into
    }

    /// `text` translated, line by line; `None` when it is in the language
    /// translated into already.
    ///
    /// # Errors
    ///
    /// Fails when a model fails to run.
    pub fn translate(&mut self, text: &str) -> Result<Option<Translated>, TranslateError> {
        let told = whatlang::detect(text);
        let lang = told.as_ref().map(whatlang::Info::lang);
        if lang == Some(self.into.lang())
            && told
                .as_ref()
                .is_some_and(|told| told.is_reliable() || told.confidence() > SURE)
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        for line in text.lines() {
            let mut sentences = Vec::new();
            // The models drop what follows the first sentence of a line
            // now and then: each sentence goes on its own.
            for sentence in sentences_of(line) {
                let english = if lang == Some(Lang::Eng) {
                    sentence.to_owned()
                } else {
                    self.to_english.translate(sentence, None)?
                };
                sentences.push(match &mut self.from_english {
                    // Only the Romance model is told which of its
                    // languages to write; the Arabic one writes Arabic.
                    Some(model) => model.translate(
                        &english,
                        (self.into == Tongue::Portuguese).then_some(BRAZILIAN),
                    )?,
                    None => english,
                });
            }
            lines.push(sentences.join(" "));
        }
        let translated = lines.join("\n");
        // What comes back the same was in that language already, however
        // unsure telling it was.
        if translated.trim().to_lowercase() == text.trim().to_lowercase() {
            return Ok(None);
        }
        Ok(Some(Translated {
            // Short texts are often told wrong: only a sure guess is named.
            from: told
                .filter(whatlang::Info::is_reliable)
                .map(|told| told.lang().name().to_owned()),
            text: translated,
        }))
    }
}

/// How sure telling a short text's language must be to take it as in the
/// language translated into, when `whatlang` does not call it reliable.
const SURE: f64 = 0.5;

/// Whether `text` reads as Arabic: more of its letters are in the
/// Arabic script than not. The script tells it surer than `whatlang`
/// tells a short message, and it is what picks the direction of an
/// Arabic-English translation.
#[must_use]
pub fn looks_arabic(text: &str) -> bool {
    let (mut arabic, mut other) = (0, 0);
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        if matches!(c, '\u{0600}'..='\u{06ff}' | '\u{0750}'..='\u{077f}' | '\u{08a0}'..='\u{08ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
        {
            arabic += 1;
        } else {
            other += 1;
        }
    }
    arabic > other
}

/// The sentences of `line`: cut after `.`, `!`, `?` or `…` and a space.
fn sentences_of(line: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let ends = matches!(c, '.' | '!' | '?' | '…')
            && chars.peek().is_some_and(|(_, next)| next.is_whitespace());
        if ends {
            sentences.push(&line[start..at + c.len_utf8()]);
            start = at + c.len_utf8();
        }
    }
    sentences.push(&line[start..]);
    sentences
        .into_iter()
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_a_line_into_its_sentences() {
        assert_eq!(
            sentences_of("Hello, how are you? I'll be there at 8.30. Bring it!"),
            ["Hello, how are you?", "I'll be there at 8.30.", "Bring it!"]
        );
        assert_eq!(sentences_of("   "), [] as [&str; 0]);
    }
}
