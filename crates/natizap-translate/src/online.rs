//! Messages translated by Microsoft's free online service, the one
//! Edge's built-in translation uses: no key and no model download,
//! and Arabic quality far above the local OPUS-MT models. The price
//! is privacy and certainty: the message text is sent to Microsoft,
//! and the endpoint is not a published API, so it may rate-limit or
//! stop answering without notice. Callers ask the user first, cache
//! every result, and fall back to the local models when they are
//! already downloaded. Blocks: run off the UI thread.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Tongue, TranslateError, Translated};

/// Where Edge fetches the short-lived token its translation calls
/// carry. No account or key is involved.
const TOKEN_URL: &str = "https://edge.microsoft.com/translate/auth";

/// The translation endpoint itself.
const TRANSLATE_URL: &str =
    "https://api-edge.cognitive.microsofttranslator.com/translate?api-version=3.0";

/// How long a fetched token is reused. Tokens live about ten
/// minutes; asking again well inside that keeps a stale one from
/// failing a translation, and a 401 refreshes at once anyway.
const TOKEN_KEPT: Duration = Duration::from_mins(5);

/// The most text in one request. The service takes far more, but a
/// message is short and smaller requests fail smaller; longer texts
/// go in pieces, in order.
const PIECE_CHARS: usize = 3_500;

/// The free online translator, holding its token between calls so
/// auto-translating a chat does not fetch one per message.
#[derive(Debug, Default)]
pub struct OnlineTranslator {
    token: Option<(String, Instant)>,
}

impl OnlineTranslator {
    /// A translator with no token yet; the first call fetches one.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `text` translated into `into`, its language told by the
    /// service; `None` when it is in that language already.
    ///
    /// # Errors
    ///
    /// Fails when the service cannot be reached, rate-limits, or
    /// answers something unrecognisable.
    pub fn translate(
        &mut self,
        text: &str,
        into: Tongue,
    ) -> Result<Option<Translated>, TranslateError> {
        let mut detected = None;
        let mut lines = Vec::new();
        for piece in pieces(text) {
            let (from, done) = self.piece(&piece, into)?;
            if detected.is_none() {
                detected = from;
            }
            lines.push(done);
        }
        let translated = lines.join("\n");
        if detected.as_deref() == Some(into.code())
            || translated.trim().eq_ignore_ascii_case(text.trim())
        {
            return Ok(None);
        }
        Ok(Some(Translated {
            from: detected.as_deref().map(language_name),
            text: translated,
        }))
    }

    /// One piece translated, with the language it was told to be in.
    /// A refused token is fetched afresh and the piece tried once
    /// more, since tokens also die early when the clock is off.
    fn piece(
        &mut self,
        text: &str,
        into: Tongue,
    ) -> Result<(Option<String>, String), TranslateError> {
        match self.ask(text, into) {
            Err(TranslateError::OnlineRefused) => {
                self.token = None;
                self.ask(text, into)
            }
            done => done,
        }
    }

    fn ask(
        &mut self,
        text: &str,
        into: Tongue,
    ) -> Result<(Option<String>, String), TranslateError> {
        let token = self.token()?;
        let body = json!([{ "Text": text }]).to_string();
        let url = format!("{TRANSLATE_URL}&to={}", into.code());
        let mut response = ureq::post(&url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .send(body.as_str())
            .map_err(|error| match error {
                ureq::Error::StatusCode(401 | 403) => TranslateError::OnlineRefused,
                ureq::Error::StatusCode(429) => TranslateError::OnlineRateLimited,
                other => TranslateError::Online(other.to_string()),
            })?;
        let answer = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .map_err(|error| TranslateError::Online(error.to_string()))?;
        parse(&answer)
    }

    /// The token to carry, fetched when none is kept or the kept one
    /// is old.
    fn token(&mut self) -> Result<String, TranslateError> {
        if let Some((token, fetched)) = &self.token
            && fetched.elapsed() < TOKEN_KEPT
        {
            return Ok(token.clone());
        }
        let mut response = ureq::get(TOKEN_URL)
            .header("User-Agent", EDGE_AGENT)
            .config()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(429) => TranslateError::OnlineRateLimited,
                other => TranslateError::Online(other.to_string()),
            })?;
        let token = response
            .body_mut()
            .with_config()
            .limit(16 * 1024)
            .read_to_string()
            .map_err(|error| TranslateError::Online(error.to_string()))?;
        let token = token.trim().to_owned();
        // A token is a JWT: three dotted parts. Anything else is a
        // block or sign-in page wearing its place.
        if token.len() < 20 || token.matches('.').count() != 2 {
            return Err(TranslateError::Online(
                "the free translation service gave no token".to_owned(),
            ));
        }
        self.token = Some((token.clone(), Instant::now()));
        Ok(token)
    }
}

/// Edge as it names itself; the token endpoint answers browsers.
const EDGE_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

/// `text` cut into pieces of at most [`PIECE_CHARS`] characters, on
/// line boundaries where it has them, so a long message keeps its
/// shape. A single line longer than that goes whole: cutting it
/// mid-sentence would cost more quality than the size risks.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    for line in text.lines() {
        if !piece.is_empty() && piece.chars().count() + line.chars().count() + 1 > PIECE_CHARS {
            pieces.push(std::mem::take(&mut piece));
        }
        if !piece.is_empty() {
            piece.push('\n');
        }
        piece.push_str(line);
    }
    if !piece.is_empty() || pieces.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// The service's answer read: the language told and the translation.
/// Anything else is an error naming what was missing, never a guess.
fn parse(answer: &str) -> Result<(Option<String>, String), TranslateError> {
    let value: Value = serde_json::from_str(answer)
        .map_err(|error| TranslateError::Online(format!("unreadable answer: {error}")))?;
    let first = value
        .get(0)
        .ok_or_else(|| TranslateError::Online("empty answer".to_owned()))?;
    let detected = first
        .pointer("/detectedLanguage/language")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let text = first
        .pointer("/translations/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| TranslateError::Online("answer holds no translation".to_owned()))?;
    Ok((detected, text.to_owned()))
}

/// A language code named for the "Translated from …" line. The
/// common ones by name; anything else by its code, uppercased,
/// rather than not at all.
fn language_name(code: &str) -> String {
    match code {
        "ar" => "Arabic".to_owned(),
        "en" => "English".to_owned(),
        "pt" => "Portuguese".to_owned(),
        "es" => "Spanish".to_owned(),
        "fr" => "French".to_owned(),
        "de" => "German".to_owned(),
        "ur" => "Urdu".to_owned(),
        "hi" => "Hindi".to_owned(),
        other => other.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_services_answer() {
        let answer = r#"[{"detectedLanguage":{"language":"ar","score":1.0},
            "translations":[{"text":"Hello, how are you?","to":"en"}]}]"#;
        assert_eq!(
            parse(answer).expect("parses"),
            (Some("ar".to_owned()), "Hello, how are you?".to_owned())
        );
        assert!(parse("[]").is_err());
        assert!(parse(r#"{"error":{"code":429}}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn cuts_long_text_on_line_boundaries() {
        let line = "x".repeat(2_000);
        let text = format!("{line}\n{line}\nshort");
        let cut = pieces(&text);
        assert_eq!(cut.len(), 2);
        assert_eq!(cut[1], format!("{line}\nshort"));
        assert_eq!(pieces("one line"), ["one line"]);
        assert_eq!(pieces(""), [""]);
    }

    #[test]
    fn names_the_common_languages() {
        assert_eq!(language_name("ar"), "Arabic");
        assert_eq!(language_name("sw"), "SW");
    }
}
