//! The azkar list the YAYAChats owner keeps for every user.
//!
//! The app reads `azkar.txt` from the owner's GitHub repository
//! at startup and every thirty minutes while it runs: one azkar
//! per line, blank lines and lines starting with `#` ignored.
//! Editing that one file on GitHub is the whole control; no new
//! build is needed and every copy picks the new list up. The
//! last good list is kept in the data folder, so it stands
//! offline; before any good list, and whenever GitHub cannot be
//! reached or the file holds nothing usable, the caller falls
//! back to the twelve azkar built into the app. Only counts are
//! noted in `yayachats.log`, never the texts.

use std::path::Path;
use std::sync::RwLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the owner keeps the list: the file of this name at the
/// top of the YAYAChats repository, on its working branch.
/// Never rename the file or this branch without shipping that
/// change first, or copies already out stop hearing the list.
const AZKAR_URL: &str =
    "https://raw.githubusercontent.com/engmyra/YAYAChats/batch5-base/azkar.txt";

/// The kept copy of the last good list, in the data folder.
const CACHE_FILE: &str = "azkar.txt";

/// How often a running app asks again, so a list edited on
/// GitHub reaches open copies without a restart.
const ASK_EVERY: Duration = Duration::from_secs(30 * 60);

/// How soon a failed ask is tried again: a copy that starts
/// before the network is up must not wait the full interval.
const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);

/// One ask never hangs the asking thread.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

/// Limits, so a file gone wrong cannot bloat the pill or the
/// kept copy: at most this many azkar, each at most this many
/// characters, and the download itself capped well above both.
const MOST_AZKAR: usize = 500;
const MOST_CHARS: usize = 300;
const MOST_BYTES: u64 = 256 * 1024;

/// The last good list; empty until one is kept or fetched, and
/// the caller then shows its built-in azkar instead.
static AZKAR: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// The azkar now in force from GitHub or the kept copy; empty
/// when neither has answered yet.
#[must_use]
pub fn remote_azkar() -> Vec<String> {
    AZKAR.read().map(|list| list.clone()).unwrap_or_default()
}

/// Starts the list: the kept copy applies at once, then a
/// background thread asks GitHub now and every thirty minutes.
/// Called once at startup with the data folder, after the log
/// file is named; never blocks opening.
pub fn start_remote_azkar(data_dir: &Path) {
    let cache = data_dir.join(CACHE_FILE);
    match std::fs::read_to_string(&cache) {
        Ok(text) => {
            let list = parse(&text);
            if list.is_empty() {
                note(
                    "remote azkar: the kept list was empty, built-in azkar until GitHub answers",
                );
            } else {
                note(&format!("remote azkar: kept list count={}", list.len()));
                store(list);
            }
        }
        Err(_) => note("remote azkar: no kept list yet, built-in azkar until GitHub answers"),
    }
    std::thread::spawn(move || {
        // The last line noted, so asks do not fill the log:
        // only a changed count or a new failure notes.
        let mut noted: Option<String> = None;
        loop {
            let answered = ask(&cache, &mut noted);
            std::thread::sleep(if answered { ASK_EVERY } else { RETRY_EVERY });
        }
    });
}

/// Asks GitHub once; a good list applies and is kept, anything
/// else leaves the list as it is. Returns whether a usable
/// list was read.
fn ask(cache: &Path, noted: &mut Option<String>) -> bool {
    // GitHub's raw file service caches for minutes; a fresh
    // address and a no-cache ask keep a just-edited list from
    // hiding behind that cache.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let url = format!("{AZKAR_URL}?t={stamp}");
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
                .limit(MOST_BYTES)
                .read_to_string()
        });
    match answer {
        Ok(text) => {
            let list = parse(&text);
            if list.is_empty() {
                note_once(
                    noted,
                    format!(
                        "remote azkar: the file on GitHub held no usable azkar, list unchanged count={}",
                        remote_azkar().len()
                    ),
                );
                return false;
            }
            keep(cache, &list);
            note_once(
                noted,
                format!("remote azkar: GitHub answered count={}", list.len()),
            );
            store(list);
            true
        }
        Err(error) => {
            note_once(
                noted,
                format!(
                    "remote azkar: could not ask GitHub ({error}), list unchanged count={}",
                    remote_azkar().len()
                ),
            );
            false
        }
    }
}

/// One azkar per line: blank lines and `#` comment lines are
/// ignored, a byte-order mark from a Windows editor forgiven,
/// each line trimmed and capped, and the list capped whole.
/// An empty result means nothing usable was read.
fn parse(text: &str) -> Vec<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .take(MOST_AZKAR)
        .map(|line| line.chars().take(MOST_CHARS).collect())
        .collect()
}

fn store(list: Vec<String>) {
    if let Ok(mut held) = AZKAR.write() {
        *held = list;
    }
}

/// Keeps the list now in force in the data folder, one azkar
/// per line, written beside the kept file and renamed over it
/// so a crash or a full disk mid-write cannot leave half a
/// list behind.
fn keep(cache: &Path, list: &[String]) {
    let mut text = list.join("\n");
    text.push('\n');
    let beside = cache.with_file_name(format!("{CACHE_FILE}.tmp"));
    let kept = std::fs::write(&beside, &text)
        .and_then(|()| std::fs::rename(&beside, cache))
        .or_else(|_| std::fs::write(cache, &text));
    if let Err(error) = kept {
        tracing::warn!(%error, "could not keep the remote azkar list");
        note(&format!(
            "remote azkar: could not keep the list in {}: {error}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_per_line_comments_and_blanks_ignored() {
        let list = parse("\u{feff}# heading\n\n  first  \n# note\nsecond\n");
        assert_eq!(list, ["first", "second"]);
        assert!(parse("# only comments\n\n").is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn list_and_lines_are_capped() {
        let many = (0..MOST_AZKAR + 10)
            .map(|n| format!("azkar {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(parse(&many).len(), MOST_AZKAR);
        let long = "x".repeat(MOST_CHARS + 50);
        assert_eq!(parse(&long)[0].chars().count(), MOST_CHARS);
    }
}
