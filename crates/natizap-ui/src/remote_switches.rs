//! Remote switches the YAYAChats owner can flip for every user:
//! call recording, saving statuses, football and prayer times.
//!
//! The app reads `remote-switches.json` from the owner's GitHub
//! repository at startup and every five minutes while it runs,
//! and keeps the last answer in the data folder, so a switch
//! turned off stays off offline. Editing that one file on GitHub
//! (true = allowed, false = disabled for everyone) is the whole
//! control; no new build is needed. The file is edited by hand,
//! so the reading is forgiving about how a switch is spelled:
//! `False`, `TRUE`, `"off"`, `0` and their kin all count, not
//! only JSON's own lowercase `true`/`false` — a capital `False`
//! once left both features allowed, silently, because strict
//! JSON rejects it. A file that cannot be reached or read at
//! all changes nothing: the last known answer stands, and
//! before any answer both features are allowed, as they always
//! were. Every answer and every failure is noted in
//! `yayachats.log` (once per change, not once per ask), so a
//! switch that is not being obeyed says why. This is a signal
//! to honest copies of the app, not a lock: the source is open,
//! so a modified build can ignore it.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the owner flips the switches: the file of this name at
/// the top of the YAYAChats repository, on its working branch.
/// Never rename the file, its keys or this branch without
/// shipping that change first, or copies already out stop
/// hearing the signal.
const SWITCHES_URL: &str =
    "https://raw.githubusercontent.com/engmyra/YAYAChats/batch5-base/remote-switches.json";

/// The kept copy of the last answer, in the data folder.
const CACHE_FILE: &str = "remote-switches.json";

/// How often a running app asks again, so flipping a switch
/// reaches open copies within minutes, without a restart.
const ASK_EVERY: Duration = Duration::from_secs(5 * 60);

/// How soon a failed ask is tried again: a copy that starts
/// before the network is up, or while GitHub hiccups, must not
/// wait the full interval on a stale answer.
const RETRY_EVERY: Duration = Duration::from_secs(60);

/// One ask never hangs the asking thread: without a limit a
/// connection that stalls would end the refreshing for the
/// whole run, and the switches would never move again.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

static RECORDING: AtomicBool = AtomicBool::new(true);
static STATUS_DOWNLOAD: AtomicBool = AtomicBool::new(true);
static FOOTBALL: AtomicBool = AtomicBool::new(true);
static PRAYER: AtomicBool = AtomicBool::new(true);

/// Whether call recording is allowed right now.
#[must_use]
pub fn recording_enabled() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// Whether saving a status to the download folder (by hand or
/// automatically for favourites) is allowed right now. Watching a
/// status is untouched: its media still downloads to be shown.
#[must_use]
pub fn status_download_enabled() -> bool {
    STATUS_DOWNLOAD.load(Ordering::Relaxed)
}

/// Whether the football place is allowed right now; false hides
/// its rail button and stops its ESPN polling.
#[must_use]
pub fn football_enabled() -> bool {
    FOOTBALL.load(Ordering::Relaxed)
}

/// Whether the prayer place is allowed right now; false hides
/// its rail button and stops its reminders.
#[must_use]
pub fn prayer_enabled() -> bool {
    PRAYER.load(Ordering::Relaxed)
}

/// Starts the switches: the kept answer applies at once, then a
/// background thread asks GitHub now and every five minutes.
/// Called once at startup with the data folder, after the log
/// file is named so the first answer can be noted; never blocks
/// opening.
pub fn start_remote_switches(data_dir: &Path) {
    let cache = data_dir.join(CACHE_FILE);
    match std::fs::read_to_string(&cache) {
        Ok(text) if apply(&text) => note(&format!(
            "remote switches: kept answer recording={} status_download={} football={} prayer={}",
            recording_enabled(),
            status_download_enabled(),
            football_enabled(),
            prayer_enabled()
        )),
        Ok(_) => note(
            "remote switches: the kept answer was not understood, both allowed until GitHub answers",
        ),
        Err(_) => note("remote switches: no kept answer yet, both allowed until GitHub answers"),
    }
    std::thread::spawn(move || {
        // The last line noted, so five-minute asks do not fill
        // the log: only a changed answer or a new failure notes.
        let mut noted: Option<String> = None;
        loop {
            let answered = ask(&cache, &mut noted);
            std::thread::sleep(if answered { ASK_EVERY } else { RETRY_EVERY });
        }
    });
}

/// Asks GitHub once; a good answer applies and is kept, anything
/// else leaves the switches as they are. Returns whether an
/// answer was understood.
fn ask(cache: &Path, noted: &mut Option<String>) -> bool {
    // GitHub's raw file service caches for minutes; a fresh
    // address and a no-cache ask keep a just-flipped switch
    // from hiding behind that cache.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let url = format!("{SWITCHES_URL}?t={stamp}");
    let answer = ureq::get(&url)
        .header("User-Agent", "YAYAChats")
        .header("Cache-Control", "no-cache")
        .header("Pragma", "no-cache")
        .config()
        .timeout_global(Some(ASK_TIMEOUT))
        .build()
        .call()
        .and_then(|mut response| {
            response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
        });
    match answer {
        Ok(text) if apply(&text) => {
            keep(cache);
            note_once(
                noted,
                format!(
                    "remote switches: GitHub answered recording={} status_download={} football={} prayer={}",
                    recording_enabled(),
                    status_download_enabled(),
                    football_enabled(),
                    prayer_enabled()
                ),
            );
            true
        }
        Ok(text) => {
            note_once(
                noted,
                format!(
                    "remote switches: the file on GitHub was not understood, switches unchanged \
                     (recording={} status_download={} football={} prayer={}): {}",
                    recording_enabled(),
                    status_download_enabled(),
                    football_enabled(),
                    prayer_enabled(),
                    text.trim().chars().take(200).collect::<String>()
                ),
            );
            false
        }
        Err(error) => {
            note_once(
                noted,
                format!(
                    "remote switches: could not ask GitHub ({error}), switches unchanged \
                     (recording={} status_download={} football={} prayer={})",
                    recording_enabled(),
                    status_download_enabled(),
                    football_enabled(),
                    prayer_enabled()
                ),
            );
            false
        }
    }
}

/// Keeps the answer now in force in the data folder, in plain
/// lowercase JSON whatever spelling GitHub carried, written
/// beside the kept file and renamed over it so a crash or a
/// full disk mid-write cannot leave a half answer behind.
fn keep(cache: &Path) {
    let text = format!(
        "{{\n  \"recording\": {},\n  \"status_download\": {},\n  \"football\": {},\n  \"prayer\": {}\n}}\n",
        recording_enabled(),
        status_download_enabled(),
        football_enabled(),
        prayer_enabled()
    );
    let beside = cache.with_file_name(format!("{CACHE_FILE}.tmp"));
    let kept = std::fs::write(&beside, &text)
        .and_then(|()| std::fs::rename(&beside, cache))
        .or_else(|_| std::fs::write(cache, &text));
    if let Err(error) = kept {
        tracing::warn!(%error, "could not keep the remote switches");
        note(&format!(
            "remote switches: could not keep the answer in {}: {error}",
            cache.display()
        ));
    }
}

/// Notes one line in `yayachats.log` and the tracing log.
fn note(message: &str) {
    tracing::info!("{message}");
    crate::log_note(message);
}

/// Notes `message` only when it differs from the last noted.
fn note_once(noted: &mut Option<String>, message: String) {
    if noted.as_deref() != Some(message.as_str()) {
        note(&message);
        *noted = Some(message);
    }
}

/// Reads one answer: `{"recording": true, "status_download":
/// false}`. A missing switch keeps its current answer, so the
/// file may carry only the one being flipped. Returns whether
/// the text was understood: at least one named switch read, and
/// no named switch carrying a value that means nothing — such
/// an answer is refused whole rather than half-obeyed and kept.
fn apply(text: &str) -> bool {
    let Some((recording, status_download, football, prayer)) = parse(text) else {
        return false;
    };
    if let Some(on) = recording {
        RECORDING.store(on, Ordering::Relaxed);
    }
    if let Some(on) = status_download {
        STATUS_DOWNLOAD.store(on, Ordering::Relaxed);
    }
    if let Some(on) = football {
        FOOTBALL.store(on, Ordering::Relaxed);
    }
    if let Some(on) = prayer {
        PRAYER.store(on, Ordering::Relaxed);
    }
    true
}

/// The two switches an answer names, each `None` when the file
/// does not name it; `None` overall when the text is not an
/// answer at all.
fn parse(text: &str) -> Option<(Option<bool>, Option<bool>, Option<bool>, Option<bool>)> {
    // A byte-order mark from a Windows editor is not JSON, and
    // neither is a capital `False`; both are forgiven here.
    let text = text.trim_start_matches('\u{feff}').trim();
    let value = serde_json::from_str::<serde_json::Value>(text)
        .or_else(|_| serde_json::from_str::<serde_json::Value>(&forgiving(text)))
        .ok()?;
    let object = value.as_object()?;
    let recording = named(object, "recording")?;
    let status_download = named(object, "status_download")?;
    let football = named(object, "football")?;
    let prayer = named(object, "prayer")?;
    if recording.is_none() && status_download.is_none() && football.is_none() && prayer.is_none() {
        return None;
    }
    Some((recording, status_download, football, prayer))
}

/// One named switch: `Some(None)` when the file does not name
/// it, `Some(Some(on))` when it does, and `None` when it names
/// it with a value that means nothing.
fn named(object: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<Option<bool>> {
    match object.get(key) {
        None => Some(None),
        Some(value) => as_switch(value).map(Some),
    }
}

/// What a switch value means, however it was spelled: JSON's
/// `true`/`false`, a word in quotes (`"False"`, `"off"`,
/// `"yes"`), or a number (`1`/`0`).
fn as_switch(value: &serde_json::Value) -> Option<bool> {
    match value {
        serde_json::Value::Bool(on) => Some(*on),
        serde_json::Value::String(word) => word_switch(word),
        serde_json::Value::Number(number) => number.as_i64().map(|n| n != 0),
        _ => None,
    }
}

/// The words a hand-edited switch may carry, any case.
fn word_switch(word: &str) -> Option<bool> {
    match word.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" | "enabled" | "allow" | "allowed" => Some(true),
        "false" | "no" | "off" | "0" | "disabled" | "deny" | "denied" => Some(false),
        _ => None,
    }
}

/// The same text with hand-editing forgiven, for a second try
/// when strict JSON refused it: bare words a person writes for
/// a switch (`False`, `TRUE`, `yes`, `off`) become JSON's
/// `true`/`false`, a bare key (`recording:`) gains its quotes,
/// single quotes become double, and a comma left before a
/// closing brace or bracket is dropped. Quoted text is left
/// exactly as written.
fn forgiving(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // The quote a string opened with, while inside one.
    let mut quoted: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(quote) = quoted {
            if ch == quote {
                quoted = None;
                out.push('"');
            } else {
                out.push(ch);
                if ch == '\\' {
                    if let Some(escaped) = chars.next() {
                        out.push(escaped);
                    }
                }
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quoted = Some(ch);
                out.push('"');
            }
            ',' => {
                // A trailing comma: drop it when only space and
                // then a closing brace or bracket follow.
                let mut look = chars.clone();
                let next = loop {
                    match look.next() {
                        Some(space) if space.is_whitespace() => {}
                        other => break other,
                    }
                };
                if !matches!(next, Some('}' | ']')) {
                    out.push(ch);
                }
            }
            _ if ch.is_ascii_alphabetic() => {
                let mut word = String::from(ch);
                while chars.peek().is_some_and(char::is_ascii_alphabetic) {
                    word.push(chars.next().unwrap_or_default());
                }
                match word_switch(&word) {
                    Some(true) => out.push_str("true"),
                    Some(false) => out.push_str("false"),
                    // A bare key: quote it, as JSON asks.
                    None if chars.peek() == Some(&':') => {
                        out.push('"');
                        out.push_str(&word);
                        out.push('"');
                    }
                    None => out.push_str(&word),
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test, in order: the switches are process-wide, so
    // parallel tests would flip them under each other.
    #[test]
    fn answers_are_obeyed_however_the_switches_are_spelled() {
        // Plain JSON, one switch at a time: the other keeps its
        // current answer.
        assert!(apply(r#"{"recording": false}"#));
        assert!(!recording_enabled());
        assert!(status_download_enabled());
        assert!(apply(r#"{"recording": true, "status_download": false}"#));
        assert!(recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"status_download": true}"#));
        assert!(status_download_enabled());

        // The capital spelling that strict JSON refuses.
        assert!(apply(
            "{\n  \"recording\": False,\n  \"status_download\": False\n}\n"
        ));
        assert!(!recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"recording": TRUE, "status_download": True}"#));
        assert!(recording_enabled());
        assert!(status_download_enabled());

        // Words in quotes, numbers, and yes/no/on/off bare.
        assert!(apply(r#"{"recording": "false", "status_download": "OFF"}"#));
        assert!(!recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"recording": 1, "status_download": 0}"#));
        assert!(recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"recording": no, "status_download": yes}"#));
        assert!(!recording_enabled());
        assert!(status_download_enabled());

        // Bare keys and single quotes, as a person might type.
        assert!(apply("{recording: False, 'status_download': 'off'}"));
        assert!(!recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(
            r#"{"recording": true, "status_download": true, "football": false, "prayer": False}"#
        ));
        assert!(!football_enabled() && !prayer_enabled());
        assert!(apply(r#"{"football": true, "prayer": true}"#));

        // A byte-order mark and a trailing comma.
        assert!(apply(
            "\u{feff}{\"recording\": true, \"status_download\": false,}"
        ));
        assert!(recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"status_download": true}"#));

        // Rubbish, an empty answer, and a named switch with a
        // meaningless value change nothing.
        assert!(!apply("not json"));
        assert!(!apply("[1, 2]"));
        assert!(!apply("{}"));
        assert!(!apply(r#"{"recording": "maybe"}"#));
        assert!(recording_enabled());
        assert!(status_download_enabled());
    }
}
