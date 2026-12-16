//! Remote switches the YAYAChats owner can flip for every user:
//! call recording and saving statuses to the download folder.
//!
//! The app reads `remote-switches.json` from the owner's GitHub
//! repository at startup and every half hour while it runs, and
//! keeps the last answer in the data folder, so a switch turned
//! off stays off offline. Editing that one file on GitHub (true =
//! allowed, false = disabled for everyone) is the whole control;
//! no new build is needed. A file that cannot be reached or read
//! changes nothing: the last known answer stands, and before any
//! answer both features are allowed, as they always were. This is
//! a signal to honest copies of the app, not a lock: the source is
//! open, so a modified build can ignore it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Where the owner flips the switches: the file of this name at
/// the top of the YAYAChats repository, on its main branch.
const SWITCHES_URL: &str =
    "https://raw.githubusercontent.com/engmyra/YAYAChats/batch5-base/remote-switches.json";

/// The kept copy of the last answer, in the data folder.
const CACHE_FILE: &str = "remote-switches.json";

/// How often a running app asks again, so re-enabling reaches
/// open copies without a restart.
const ASK_EVERY: Duration = Duration::from_secs(30 * 60);

static RECORDING: AtomicBool = AtomicBool::new(true);
static STATUS_DOWNLOAD: AtomicBool = AtomicBool::new(true);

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

/// Starts the switches: the kept answer applies at once, then a
/// background thread asks GitHub now and every half hour. Called
/// once at startup with the data folder; never blocks opening.
pub fn start_remote_switches(data_dir: &Path) {
    let cache = data_dir.join(CACHE_FILE);
    if let Ok(text) = std::fs::read_to_string(&cache) {
        apply(&text);
    }
    std::thread::spawn(move || {
        loop {
            ask(&cache);
            std::thread::sleep(ASK_EVERY);
        }
    });
}

/// Asks GitHub once; a good answer applies and is kept, anything
/// else leaves the switches as they are.
fn ask(cache: &PathBuf) {
    let answer = ureq::get(SWITCHES_URL)
        .header("User-Agent", "YAYAChats")
        .call()
        .and_then(|mut response| response.body_mut().read_to_string());
    match answer {
        Ok(text) if apply(&text) => {
            if let Err(error) = std::fs::write(cache, &text) {
                tracing::warn!(%error, "could not keep the remote switches");
            }
        }
        Ok(_) => tracing::warn!("the remote switches file was not understood"),
        Err(error) => tracing::debug!(%error, "could not ask for the remote switches"),
    }
}

/// Reads one answer: `{"recording": true, "status_download":
/// false}`. A missing switch keeps its current answer, so the
/// file may carry only the one being flipped. Returns whether
/// the text was understood at all.
fn apply(text: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return false;
    };
    let Some(object) = value.as_object() else {
        return false;
    };
    if let Some(on) = object.get("recording").and_then(serde_json::Value::as_bool) {
        RECORDING.store(on, Ordering::Relaxed);
    }
    if let Some(on) = object
        .get("status_download")
        .and_then(serde_json::Value::as_bool)
    {
        STATUS_DOWNLOAD.store(on, Ordering::Relaxed);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_flips_only_the_switches_it_names() {
        assert!(apply(r#"{"recording": false}"#));
        assert!(!recording_enabled());
        assert!(status_download_enabled());
        assert!(apply(r#"{"recording": true, "status_download": false}"#));
        assert!(recording_enabled());
        assert!(!status_download_enabled());
        assert!(apply(r#"{"status_download": true}"#));
        assert!(status_download_enabled());
    }

    #[test]
    fn rubbish_changes_nothing() {
        assert!(!apply("not json"));
        assert!(!apply("[1, 2]"));
        assert!(recording_enabled());
        assert!(status_download_enabled());
    }
}
