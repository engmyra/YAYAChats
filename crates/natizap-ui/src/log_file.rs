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

/// The log file named at startup, in the data folder: beside it
/// live the small local-only files other crates keep there.
pub fn log_path() -> Option<PathBuf> {
    LOG_PATH.lock().ok().and_then(|held| held.clone())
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

/// [`note`], but appended and synced on the caller's thread
/// before it returns: a breadcrumb before work that might take
/// the whole process down with it (a native speech or media
/// library aborting), so the log's last line names the stage
/// reached. Few and off the UI thread only; key events use
/// [`note`].
pub fn note_synced(message: &str) {
    let path = LOG_PATH.lock().ok().and_then(|held| held.clone());
    let Some(path) = path else {
        return;
    };
    append_log_line_synced(
        &path,
        &format!(
            "{} {message}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
    );
}

/// Sends every panic to `yayachats.log`, synced, before the
/// previous hook runs: a Windows release has no console, so a
/// panic that ends the process otherwise leaves no evidence at
/// all — the window simply vanishes. The line names the thread,
/// the place and the panic's words; no message contents are in
/// any of those. Installed once, at startup, after
/// [`set_log_path`].
pub fn install_panic_log() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            let words = info
                .payload()
                .downcast_ref::<&str>()
                .map(|words| (*words).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "no words".to_owned());
            let place = info.location().map_or_else(
                || "unknown place".to_owned(),
                |place| format!("{}:{}:{}", place.file(), place.line(), place.column()),
            );
            note_synced(&format!(
                "panic: thread {} at {place}: {words}",
                thread.name().unwrap_or("unnamed")
            ));
            previous(info);
        }));
    });
}

/// One discarded window update that failed (fix453, diagnostic
/// only): the caller and the window it named, so an invalid-window
/// refusal stops being silent and the next log names its place.
/// No behaviour changes: the update still does not happen.
pub fn window_update_failed(caller: &str, window_id: &str, error: &str) {
    note(&format!(
        "window update failed: caller={caller} window={window_id}: {error}"
    ));
}

/// `window.update(cx, f)` with its failure noted by
/// [`window_update_failed`] instead of discarded (fix453).
#[macro_export]
macro_rules! window_update {
    ($window:expr, $cx:expr, $f:expr) => {{
        let window = $window;
        if let Err(error) = window.update($cx, $f) {
            $crate::window_update_failed(
                concat!(file!(), ":", line!()),
                &format!("{:?}", window.window_id()),
                &error.to_string(),
            );
        }
    }};
}

/// The app version, as the workspace declares it: what About
/// shows and diagnostics carry.
#[must_use]
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A report the user can paste into a bug report: version, build,
/// system, `extra` lines (the store banners and recent store
/// notes the caller knows), and the log's recent tail. No message
/// contents are ever in the log, and identifiers that can slip
/// into it — chat addresses, phone numbers, the home folder —
/// are scrubbed out. Reads the log file, so call it off the UI
/// thread.
#[must_use]
pub fn diagnostics_text(extra: &[String]) -> String {
    let mut text = format!(
        "YAYAChats {} (build {})\nSystem: {} {}\n",
        app_version(),
        option_env!("YAYACHATS_BUILD").unwrap_or("unknown"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    if !extra.is_empty() {
        text.push_str("\nStore:\n");
        for line in extra {
            text.push_str(&scrub(line));
            text.push('\n');
        }
    }
    text.push_str("\nRecent log (yayachats.log):\n");
    let path = LOG_PATH.lock().ok().and_then(|held| held.clone());
    match path.and_then(|path| std::fs::read_to_string(path).ok()) {
        Some(log) => {
            for line in tail_lines(&log, 80) {
                text.push_str(&scrub(line));
                text.push('\n');
            }
        }
        None => text.push_str("(no log file yet)\n"),
    }
    text
}

/// The last `count` lines of `text`, oldest first.
fn tail_lines(text: &str, count: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].to_vec()
}

/// `line` with obvious identifiers removed: the home folder,
/// chat addresses (`…@s.whatsapp.net`, `…@lid`, `…@g.us`, …),
/// other `name@host` addresses, and long runs of digits (phone
/// numbers). Dates, times and sizes stay.
fn scrub(line: &str) -> String {
    let mut text = line.to_owned();
    for var in ["HOME", "USERPROFILE"] {
        if let Ok(home) = std::env::var(var)
            && home.len() > 1
        {
            text = text.replace(&home, "~");
            text = text.replace(&home.replace('\\', "/"), "~");
        }
    }
    scrub_digit_runs(&scrub_addresses(&text))
}

/// Long digit runs (nine or more, a phone number's shape) become
/// `<number>`; shorter runs — dates, counts, sizes — stay.
fn scrub_digit_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut digits = String::new();
    for ch in text.chars().chain(std::iter::once('\0')) {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        if digits.len() >= 9 {
            out.push_str("<number>");
        } else {
            out.push_str(&digits);
        }
        digits.clear();
        if ch != '\0' {
            out.push(ch);
        }
    }
    out
}

/// `local@host` shapes become `<chat>` for WhatsApp's hosts and
/// `<address>` for the rest.
fn scrub_addresses(text: &str) -> String {
    const CHAT_HOSTS: [&str; 6] = [
        "s.whatsapp.net",
        "lid",
        "g.us",
        "newsletter",
        "broadcast",
        "c.us",
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let host_end = rest[at + 1..]
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '-'))
            .map_or(rest.len(), |end| at + 1 + end);
        let host = &rest[at + 1..host_end];
        if host.is_empty() || !host.contains('.') && !CHAT_HOSTS.contains(&host) {
            out.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
            continue;
        }
        // The local part: the word right before the `@`.
        let before = &rest[..at];
        let local_start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '+')))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        out.push_str(&before[..local_start]);
        out.push_str(if CHAT_HOSTS.contains(&host) {
            "<chat>"
        } else {
            "<address>"
        });
        rest = &rest[host_end..];
    }
    out.push_str(rest);
    out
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
    fn scrubbing_takes_addresses_and_numbers_but_keeps_the_rest() {
        assert_eq!(
            scrub("2026-12-14 17:20 store fallback for 260971234567@s.whatsapp.net"),
            "2026-12-14 17:20 store fallback for <chat>"
        );
        assert_eq!(
            scrub("chat 123456789012345@lid failed"),
            "chat <chat> failed"
        );
        assert_eq!(
            scrub("group 120207123456789012@g.us, mail ana@example.com"),
            "group <chat>, mail <address>"
        );
        assert_eq!(
            scrub("call +260971234567 dropped after 90s, 3 files"),
            "call +<number> dropped after 90s, 3 files"
        );
        assert_eq!(
            scrub("startup +1234ms: window shown"),
            "startup +1234ms: window shown"
        );
    }

    #[test]
    fn diagnostics_carry_version_system_and_scrubbed_extra_lines() {
        let text = diagnostics_text(&["banner for 260971234567@s.whatsapp.net".into()]);
        assert!(text.contains(&format!("YAYAChats {}", app_version())));
        assert!(text.contains(std::env::consts::OS));
        assert!(text.contains("banner for <chat>"));
        assert!(!text.contains("260971234567"));
        assert_eq!(tail_lines("a\nb\nc", 2), ["b", "c"]);
    }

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
