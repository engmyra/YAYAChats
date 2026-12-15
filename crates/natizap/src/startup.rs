//! Startup timing and a UI hang watchdog, noted to `yayachats.log`
//! in the data folder: a Windows release has no console, so when
//! the window freezes after first paint the log is the evidence —
//! which phase was last reached, and how long the UI thread then
//! stopped answering.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static START: Mutex<Option<Instant>> = Mutex::new(None);
static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Milliseconds since `begin` when the UI last answered.
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Starts the startup clock; notes go to `yayachats.log` in
/// `data_dir`, the same file the message store notes to. The
/// first line of every launch names the version, the build and
/// the executable, so a log written by an old copy (a stale tray
/// process, shortcut or install) is never mistaken for this
/// build's — a hanging launch whose log lacks this line and the
/// `startup +` phases after it is not running this build, or
/// died before even this. Called before anything that can block:
/// tracing setup, the data folder's recovery copy, every store.
pub(crate) fn begin(data_dir: &Path) {
    *lock(&START) = Some(Instant::now());
    let _ = std::fs::create_dir_all(data_dir);
    *lock(&LOG_PATH) = Some(data_dir.join("yayachats.log"));
    natizap_ui::set_log_path(data_dir.join("yayachats.log"));
    // From here a panic anywhere leaves a synced line in the
    // log instead of the window simply vanishing.
    natizap_ui::install_panic_log();
    let exe = std::env::current_exe()
        .map_or_else(|_| "unknown".to_owned(), |exe| exe.display().to_string());
    note(&format!(
        "launch: YAYAChats {} build {} exe {} data {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("YAYACHATS_BUILD").unwrap_or("unknown"),
        exe,
        data_dir.display()
    ));
    phase("process started");
}

/// One startup phase reached, with the time since the process
/// started. Cheap: one appended line, no sync.
pub(crate) fn phase(name: &str) {
    let elapsed = lock(&START).map_or(0, |start| start.elapsed().as_millis());
    note(&format!("startup +{elapsed}ms: {name}"));
}

fn note(message: &str) {
    let Some(path) = lock(&LOG_PATH).clone() else {
        return;
    };
    // Through the shared cap-and-rotation append, synced, so a
    // phase or hang line survives the hang or kill it evidences.
    natizap_ui::append_log_line_synced(
        &path,
        &format!(
            "{} {message}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
    );
}

/// Watches the UI thread from a thread of its own: a heartbeat task
/// on the UI executor stamps `LAST_BEAT` twice a second, and if the
/// stamp goes stale the watchdog notes the hang (and the recovery)
/// to the log, once per episode. The window itself cannot say it
/// is frozen; this can.
pub(crate) fn watch_ui(cx: &mut gpui::App) {
    phase("ui watchdog started");
    beat();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            beat();
        }
    })
    .detach();
    let _ = std::thread::Builder::new()
        .name("yayachats-ui-watchdog".into())
        .spawn(|| {
            let mut hung_since: Option<u64> = None;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = elapsed_ms();
                let stale = now.saturating_sub(LAST_BEAT.load(Ordering::Relaxed));
                match (stale > 5_000, hung_since) {
                    (true, None) => {
                        hung_since = Some(now);
                        note(&format!(
                            "ui hang: no heartbeat for {}ms at startup +{now}ms",
                            stale
                        ));
                    }
                    (false, Some(since)) => {
                        hung_since = None;
                        note(&format!(
                            "ui recovered: heartbeat back after about {}ms",
                            now.saturating_sub(since)
                        ));
                    }
                    _ => {}
                }
            }
        });
}

fn beat() {
    LAST_BEAT.store(elapsed_ms(), Ordering::Relaxed);
}

fn elapsed_ms() -> u64 {
    lock(&START).map_or(0, |start| {
        u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
    })
}
