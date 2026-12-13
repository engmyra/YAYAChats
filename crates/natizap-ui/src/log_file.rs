//! Appending to `yayachats.log`, the one log file a report can
//! carry (a Windows release has no console). Every append goes
//! through here so the size cap and rotation hold for all writers:
//! the message store's health notes, the startup phases and the
//! call-recording failures once appended on their own and could
//! grow the file without bound.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

/// The log file's size cap: past it, the log rotates to
/// `yayachats.log.1` (replacing the older rotation) and starts
/// again, so years of runs cannot grow it without bound. One
/// rotation is kept: a report may need the run before this one.
pub const LOG_CAP: u64 = 1024 * 1024;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Names the log file [`note`] appends to: `yayachats.log` in the
/// data folder, set once at startup before anything can block.
pub fn set_log_path(path: PathBuf) {
    if let Ok(mut held) = LOG_PATH.lock() {
        *held = Some(path);
    }
}

/// The writer thread's queue, started on the first note.
static NOTES: OnceLock<Option<Sender<(PathBuf, String)>>> = OnceLock::new();

/// Notes one key event (download press/failure, camera refusal,
/// panel timing) to `yayachats.log`, timestamped. Best effort,
/// and never on the caller's thread: notes are taken on clicks
/// (a panel closing, a download pressed), and opening, appending
/// and flushing a file there — under an antivirus, on a busy
/// disk — is a visible hitch in exactly the action being noted.
/// One writer thread appends them in the order they were noted.
pub fn note(message: &str) {
    let path = LOG_PATH.lock().ok().and_then(|held| held.clone());
    let Some(path) = path else {
        return;
    };
    let line = format!(
        "{} {message}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    let queue = NOTES.get_or_init(|| {
        let (sender, notes) = std::sync::mpsc::channel::<(PathBuf, String)>();
        std::thread::Builder::new()
            .name("yayachats-log".into())
            .spawn(move || {
                while let Ok((path, line)) = notes.recv() {
                    append_log_line(&path, &line);
                }
            })
            .ok()
            .map(|_| sender)
    });
    match queue {
        Some(sender) => {
            let _ = sender.send((path, line));
        }
        // No writer thread could start: the note still lands,
        // on this thread as it did before.
        None => append_log_line(&path, &line),
    }
}

/// Appends `line` (a newline is added) to the log at `path`,
/// rotating it to `<name>.log.1` first when it has reached
/// [`LOG_CAP`]. Best effort: a log that cannot be written never
/// stops the work it was noting.
pub fn append_log_line(path: &Path, line: &str) {
    append(path, line, false);
}

/// [`append_log_line`], then flushed and synced to disk: startup
/// phase and UI-hang lines must survive the hang or kill they
/// are evidence of, not sit in a buffer. Key-event notes use the
/// plain append; these are few.
pub fn append_log_line_synced(path: &Path, line: &str) {
    append(path, line, true);
}

fn append(path: &Path, line: &str, synced: bool) {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() >= LOG_CAP) {
        let rotated = path.with_extension("log.1");
        let _ = std::fs::rename(path, &rotated);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
        if synced {
            let _ = file.sync_data();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_past_the_cap_rotates_the_old_log_aside() {
        let dir = std::env::temp_dir().join(format!("yayachats-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let path = dir.join("yayachats.log");

        append_log_line(&path, "first");
        assert_eq!(std::fs::read_to_string(&path).expect("the log"), "first\n");

        // Fill the log to the cap: the next append rotates it
        // whole to `.log.1` and starts a fresh file.
        let filler = "x".repeat(usize::try_from(LOG_CAP).expect("the cap fits"));
        std::fs::write(&path, &filler).expect("fill the log");
        append_log_line(&path, "after rotation");
        assert_eq!(
            std::fs::read_to_string(&path).expect("the fresh log"),
            "after rotation\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("yayachats.log.1")).expect("the rotation"),
            filler
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
