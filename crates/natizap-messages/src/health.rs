//! Store health, said out loud: when `messages.db` cannot be opened
//! the worker falls back to an in-memory store and every chat looks
//! empty — silently, that reads as "history is gone". The fallback
//! reason is kept here for the banner over the conversation and for
//! Copy diagnostics, and key store/history events are noted to a
//! ring and to `yayachats.log` beside the store, so a report carries
//! the evidence instead of a console the user cannot see (a Windows
//! release has no console at all).

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

/// The log file's size cap: past it, the log rotates to
/// `yayachats.log.1` (replacing the older rotation) and starts
/// again, so years of runs cannot grow it without bound. One
/// rotation is kept: a report may need the run before this one.
const LOG_CAP: u64 = 1024 * 1024;

static FALLBACK: Mutex<Option<String>> = Mutex::new(None);
static NOTES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where notes are appended: beside the message store, in the data
/// folder the user can open from the empty chat's card.
pub(crate) fn set_log_beside(store_path: &std::path::Path) {
    if let Some(dir) = store_path.parent() {
        *lock(&LOG_PATH) = Some(dir.join("yayachats.log"));
    }
}

/// One key event: kept for diagnostics, appended to the log file.
pub(crate) fn note(message: String) {
    let line = format!(
        "{} {message}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    {
        let mut notes = lock(&NOTES);
        notes.push_back(line.clone());
        while notes.len() > 50 {
            notes.pop_front();
        }
    }
    if let Some(path) = lock(&LOG_PATH).clone() {
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() >= LOG_CAP) {
            let rotated = path.with_extension("log.1");
            let _ = std::fs::rename(&path, &rotated);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// The store is in memory this run, for `reason`: the banner shows it.
pub(crate) fn set_fallback(reason: String) {
    note(format!("message store fallback: {reason}"));
    *lock(&FALLBACK) = Some(reason);
}

pub(crate) fn clear_fallback() {
    *lock(&FALLBACK) = None;
}

/// Why chats may look empty, when the store fell back to memory.
pub(crate) fn fallback() -> Option<String> {
    lock(&FALLBACK).clone()
}

/// The last noted events, oldest first, for Copy diagnostics.
pub(crate) fn recent_notes() -> Vec<String> {
    lock(&NOTES).iter().cloned().collect()
}
