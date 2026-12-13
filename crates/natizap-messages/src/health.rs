//! Store health, said out loud: when `messages.db` cannot be opened
//! the worker falls back to an in-memory store and every chat looks
//! empty — silently, that reads as "history is gone". The fallback
//! reason is kept here for the banner over the shell and the
//! conversation and for Copy diagnostics, and key store/history
//! events are noted to a ring and to `yayachats.log` beside the
//! store, so a report carries the evidence instead of a console the
//! user cannot see (a Windows release has no console at all).
//!
//! Health is kept per store — one entry per account's
//! `messages.db` path — never process-global: with several accounts
//! running at once, one account's fallback, notice, notes and log
//! file must not leak into another account's banner, diagnostics
//! or folder.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One account's store health, as its banner and diagnostics read it.
#[derive(Default)]
struct Health {
    /// Why this run keeps messages in memory, when the store on
    /// disk would not open.
    fallback: Option<String>,
    /// A one-off store event worth a banner this run.
    notice: Option<String>,
    /// The last noted events, oldest first.
    notes: VecDeque<String>,
    /// A different account paired but its history could not be
    /// backed up and cleared, so the previous account's rows are
    /// kept untouched and must not be shown or filed into as the
    /// new account's. Readers of this store check
    /// [`exposure_blocked`] before showing rows.
    exposure_blocked: bool,
}

static HEALTH: Mutex<Option<HashMap<PathBuf, Health>>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `edit` on `store_path`'s health entry, making it if needed.
fn with<R>(store_path: &Path, edit: impl FnOnce(&mut Health) -> R) -> R {
    let mut all = lock(&HEALTH);
    let all = all.get_or_insert_with(HashMap::new);
    edit(all.entry(store_path.to_path_buf()).or_default())
}

/// One key event for the store at `store_path`: kept for its
/// diagnostics, appended to `yayachats.log` beside that store
/// (through the shared cap-and-rotation append, like every other
/// writer of that file).
pub(crate) fn note(store_path: &Path, message: String) {
    let line = format!(
        "{} {message}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    with(store_path, |health| {
        health.notes.push_back(line.clone());
        while health.notes.len() > 50 {
            health.notes.pop_front();
        }
    });
    if let Some(dir) = store_path.parent() {
        natizap_ui::append_log_line(&dir.join("yayachats.log"), &line);
    }
}

/// The store at `store_path` is in memory this run, for `reason`:
/// the banner shows it.
pub(crate) fn set_fallback(store_path: &Path, reason: String) {
    note(store_path, format!("message store fallback: {reason}"));
    with(store_path, |health| health.fallback = Some(reason));
}

/// A one-off store event worth a banner this run (a different
/// account's history backed up and cleared, or kept because the
/// backup failed): noted to the log and shown over the shell and
/// the conversation, without claiming the store fell back to
/// memory.
pub(crate) fn set_notice(store_path: &Path, reason: String) {
    note(store_path, format!("store notice: {reason}"));
    with(store_path, |health| health.notice = Some(reason));
}

pub(crate) fn notice(store_path: &Path) -> Option<String> {
    with(store_path, |health| health.notice.clone())
}

pub(crate) fn clear_fallback(store_path: &Path) {
    with(store_path, |health| health.fallback = None);
}

/// Why chats may look empty, when the store at `store_path` fell
/// back to memory.
pub(crate) fn fallback(store_path: &Path) -> Option<String> {
    with(store_path, |health| health.fallback.clone())
}

/// Everything the banner over the shell and the conversation shows
/// for the store at `store_path`: the fallback first, then the
/// notice.
pub(crate) fn banners(store_path: &Path) -> Vec<String> {
    with(store_path, |health| {
        health
            .fallback
            .iter()
            .chain(health.notice.iter())
            .cloned()
            .collect()
    })
}

/// The last noted events for the store at `store_path`, oldest
/// first, for Copy diagnostics.
pub(crate) fn recent_notes(store_path: &Path) -> Vec<String> {
    with(store_path, |health| health.notes.iter().cloned().collect())
}

/// Marks the store at `store_path` as holding a previous account's
/// rows that could not be backed up and cleared for the account
/// now paired: nothing may show or file into them as the new
/// account's until a later claim succeeds.
pub(crate) fn set_exposure_blocked(store_path: &Path, blocked: bool) {
    with(store_path, |health| health.exposure_blocked = blocked);
}

/// Whether the store at `store_path`'s rows are a previous
/// account's, kept untouched after a failed backup or clear, and
/// so must not be shown as the paired account's.
pub(crate) fn exposure_blocked(store_path: &Path) -> bool {
    with(store_path, |health| health.exposure_blocked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_is_kept_per_store_not_process_wide() {
        // Two accounts' stores, side by side: one falling back and
        // noting must leave the other's banner, notes and blocked
        // state exactly as they were.
        let first = Path::new("/tmp/yayachats-health-first/messages.db");
        let second = Path::new("/tmp/yayachats-health-second/messages.db");
        set_fallback(first, "first store would not open".into());
        set_notice(first, "first store notice".into());
        set_exposure_blocked(first, true);

        assert_eq!(banners(first).len(), 2);
        assert!(exposure_blocked(first));
        assert!(banners(second).is_empty());
        assert!(recent_notes(second).is_empty());
        assert!(!exposure_blocked(second));

        clear_fallback(first);
        set_exposure_blocked(first, false);
        assert_eq!(banners(first).len(), 1, "the notice stays");
        assert!(!exposure_blocked(first));
    }
}
