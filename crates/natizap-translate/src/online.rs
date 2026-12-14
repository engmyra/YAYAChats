//! Messages translated by Google's free online service: no key and
//! no model download, and Arabic quality far above the local
//! OPUS-MT models. Microsoft's free Edge token endpoint, used
//! before, stopped issuing tokens (HTTP 404), so it is gone rather
//! than retried. The price is privacy and certainty: the message
//! text is sent to Google, and the endpoint is not a published API,
//! so it may rate-limit or stop answering without notice. Callers
//! ask the user first, cache every result, and fall back to the
//! local models when they are already downloaded. Blocks: run off
//! the UI thread.

use std::fmt::Write as _;
use std::time::Duration;

use serde_json::Value;

use crate::{Tongue, TranslateError, Translated};

/// Google Translate's free endpoint. The text goes in the POST
/// body, never the URL, so a long message is not cut by a URL
/// limit and does not land in a request line.
const TRANSLATE_URL: &str = "https://translate.googleapis.com/translate_a/single";

/// The most text in one request. The service takes about 5,000
/// characters; longer texts go in pieces, in order.
const PIECE_CHARS: usize = 3_500;

/// The free online translator. It keeps no token or session: each
/// call stands alone, and the caller's lock queues them.
#[derive(Debug, Default)]
pub struct OnlineTranslator;

impl OnlineTranslator {
    /// A translator ready to call; there is nothing to fetch first.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// `text` translated into `into`, its language told by the
    /// service; `None` when it is in that language already.
    ///
    /// # Errors
    ///
    /// Fails when the service cannot be reached, rate-limits,
    /// refuses, or answers something unrecognisable.
    pub fn translate(
        &mut self,
        text: &str,
        into: Tongue,
    ) -> Result<Option<Translated>, TranslateError> {
        let mut detected = None;
        let mut lines = Vec::new();
        for piece in pieces(text) {
            let (from, done) = self.ask(&piece, into)?;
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

    fn ask(
        &mut self,
        text: &str,
        into: Tongue,
    ) -> Result<(Option<String>, String), TranslateError> {
        let body = form_body(text, into);
        let mut response = ureq::post(TRANSLATE_URL)
            .header("User-Agent", BROWSER_AGENT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .config()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .send(body.as_str())
            .map_err(|error| match error {
                ureq::Error::StatusCode(code) => status_error(code),
                other => TranslateError::Online(format!(
                    "Google's free translation service could not be reached: {other}"
                )),
            })?;
        let answer = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .map_err(|error| {
                TranslateError::Online(format!(
                    "Google's free translation answer could not be read: {error}"
                ))
            })?;
        parse(&answer)
    }
}

/// What an HTTP status from the free service means, in terms the
/// user can act on. A 404 is the endpoint itself gone, as
/// Microsoft's token endpoint went: naming it stops the user
/// retrying a language or a message that was never the problem.
fn status_error(code: u16) -> TranslateError {
    match code {
        429 => TranslateError::OnlineRateLimited,
        401 | 403 => TranslateError::OnlineRefused,
        404 => TranslateError::Online(
            "Google's free translation endpoint answered 404 (unavailable) — try again later, or turn online translation off in Settings to use the local models".to_owned(),
        ),
        other => TranslateError::Online(format!(
            "Google's free translation service answered HTTP {other}"
        )),
    }
}

/// The request body: the service auto-detects the source language
/// (`sl=auto`) and writes `into` (`tl`): `ar`, `en` or `pt`, the
/// codes [`Tongue::code`] already carries.
fn form_body(text: &str, into: Tongue) -> String {
    format!(
        "client=gtx&sl=auto&tl={}&dt=t&ie=UTF-8&oe=UTF-8&q={}",
        into.code(),
        form_encode(text)
    )
}

/// `text` percent-encoded for a form body, UTF-8 byte by byte, so
/// Arabic, `&`, `+` and newlines all arrive as written.
fn form_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => {
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

/// A browser as it names itself; the free endpoint answers
/// browsers and rate-limits bare library agents sooner.
const BROWSER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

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

/// The service's answer read: the language told and the translation,
/// its segments joined. Anything else is an error naming what was
/// missing, never a guess.
fn parse(answer: &str) -> Result<(Option<String>, String), TranslateError> {
    let value: Value = serde_json::from_str(answer).map_err(|error| {
        TranslateError::Online(format!("unreadable answer from Google: {error}"))
    })?;
    let segments = value
        .get(0)
        .and_then(Value::as_array)
        .filter(|segments| !segments.is_empty())
        .ok_or_else(|| TranslateError::Online("Google's answer holds no translation".to_owned()))?;
    let mut text = String::new();
    for segment in segments {
        let part = segment.get(0).and_then(Value::as_str).ok_or_else(|| {
            TranslateError::Online("Google's answer holds no translation".to_owned())
        })?;
        text.push_str(part);
    }
    let detected = value.get(2).and_then(Value::as_str).map(str::to_owned);
    Ok((detected, text))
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
        // The shape the endpoint answers: segments first, the
        // detected language third.
        let answer = r#"[[["Hello, ","مرحبا، ",null,null,10],
            ["how are you?","كيف حالك؟",null,null,10]],null,"ar"]"#;
        assert_eq!(
            parse(answer).expect("parses"),
            (Some("ar".to_owned()), "Hello, how are you?".to_owned())
        );
        assert!(parse("[]").is_err());
        assert!(parse(r#"{"error":{"code":429}}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn the_body_names_the_language_and_encodes_the_text() {
        assert_eq!(
            form_body("a & b+c\nd", Tongue::Arabic),
            "client=gtx&sl=auto&tl=ar&dt=t&ie=UTF-8&oe=UTF-8&q=a%20%26%20b%2Bc%0Ad"
        );
        // Arabic goes as its UTF-8 bytes, percent-encoded.
        assert!(form_body("مرحبا", Tongue::English).ends_with("q=%D9%85%D8%B1%D8%AD%D8%A8%D8%A7"));
        assert!(form_body("olá", Tongue::Portuguese).contains("&tl=pt&"));
    }

    #[test]
    fn a_404_names_the_endpoint_not_the_message() {
        match status_error(404) {
            TranslateError::Online(detail) => {
                assert!(detail.contains("404"), "{detail}");
                assert!(detail.contains("endpoint"), "{detail}");
            }
            other => panic!("404 is an online failure, not {other:?}"),
        }
        assert!(matches!(
            status_error(429),
            TranslateError::OnlineRateLimited
        ));
        assert!(matches!(status_error(403), TranslateError::OnlineRefused));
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
