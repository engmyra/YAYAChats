//! Entry point of the `natizap` binary: opens the main window and wires the
//! feature crates together. `natizap headless` runs it without one, and
//! `natizap mcp` relays an agent to the natizap running.

// A Windows release opens without a console window behind it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agents;
mod group_notes;
mod headless;
mod history;
mod i18n;
mod instance;
mod keys;
#[cfg(target_os = "macos")]
mod macos;
mod root;
mod shell;
mod startup;
mod stores;

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use gpui::{
    App, AppContext as _, Bounds, Entity, Pixels, Size, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, px, size,
};
use natizap_accounts::{AccountBook, AccountId};
use natizap_backup::Backups;
use natizap_calls::CallDesk;
use natizap_layout::Layout;
use natizap_lock::AppLock;
use natizap_notifications::Focus;
use natizap_spelling::Spelling;
use natizap_themes::ThemeBook;
use natizap_tray::KeepRunning;
use natizap_ui::{
    Assets, Gallery, bind_hotkeys, bind_text_input_keys, load_fonts, titlebar_options,
};
use natizap_update::Updater;
use tracing_subscriber::EnvFilter;

use crate::accounts::{Account, Shared};
use crate::instance::{Asked, Claim, Instance, ask_to_show, reach_mcp};
use crate::keys::{OpenComponents, Restart};
use crate::shell::Shell;

/// jemalloc in place of glibc's allocator, whose per-thread arenas kept
/// hundreds of megabytes freed long ago: natizap's many worker threads each
/// grew one, and glibc hands little of an arena back to the system.
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Claims the data folder, waiting for the previous copy to exit
/// when this launch is a restart's new copy. The lock is released
/// by the system when that process dies, however it dies; the wait
/// is bounded so a hung predecessor cannot hide this copy forever
/// — after it, the ordinary already-running path applies.
fn claim_instance(data_dir: &Path, restart_wait: bool) -> std::io::Result<Claim> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut noted = false;
    loop {
        match Instance::claim(data_dir)? {
            Claim::First(instance) => return Ok(Claim::First(instance)),
            Claim::Running if restart_wait && std::time::Instant::now() < deadline => {
                if !noted {
                    noted = true;
                    startup::phase("restart: waiting for the previous copy to exit");
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Claim::Running => return Ok(Claim::Running),
        }
    }
}

fn main() -> anyhow::Result<()> {
    // The transcribe helper first, before logging, the data folder or
    // the single-instance claim: a voice note is heard by this same
    // executable started again, so a native abort inside whisper ends
    // only the child. It must not ask the running copy to show itself.
    let mut arguments = std::env::args_os();
    let _ = arguments.next();
    if arguments
        .next()
        .as_deref()
        .is_some_and(|command| command == natizap_speech::HELPER_ARG)
    {
        std::process::exit(natizap_speech::run_helper(&arguments.collect::<Vec<_>>()));
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        // Standard output is the MCP channel under `natizap mcp`.
        .with_writer(std::io::stderr)
        // A service's log, as `natizap headless` writes, shows colors'
        // escape codes as text.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .init();

    let data_dir = data_dir()?;
    // A restart spawns this copy before the old one exits; it waits
    // for the single-instance lock instead of asking the dying copy
    // to show itself and leaving (the close-without-reopen after a
    // restore). The flag is ours alone: stripped from every later
    // use of argv, so it never reaches mcp/headless or the next
    // restart's arguments.
    let restart_wait = std::env::args_os().any(|arg| arg == "--yayachats-restart-wait");
    // The log file is named first, so the remote switches can
    // note the answer they start from in yayachats.log.
    startup::begin(&data_dir);
    natizap_ui::start_remote_switches(&data_dir);
    natizap_ui::start_remote_azkar(&data_dir);
    let command = std::env::args_os().nth(1);
    if command.as_deref().is_some_and(|command| command == "mcp") {
        return serve_mcp(&data_dir);
    }
    let headless = command
        .as_deref()
        .is_some_and(|command| command == "headless");
    let claimed =
        claim_instance(&data_dir, restart_wait).context("could not claim the data folder")?;
    let instance = match claimed {
        Claim::First(instance) => instance,
        Claim::Running if headless => {
            anyhow::bail!("YAYAChats runs already from {}", data_dir.display())
        }
        Claim::Running => {
            if let Err(error) = ask_to_show(&data_dir) {
                tracing::warn!(%error, "YAYAChats runs already but did not answer");
            }
            return Ok(());
        }
    };
    // Stale temporary previews (drawn PDF pages, pasted/edited
    // pictures) from an earlier run are private content outside
    // the data folder: they go before anything opens.
    natizap_accounts::clean_temp_previews();
    // Before any store opens: a restore chosen last run takes their
    // place. Headless does it here; the windowed start shows a
    // progress window while it places (below), never a silent wait.
    if headless {
        match natizap_backup::finish_restore(&data_dir) {
            Ok(true) => tracing::info!("restored the backup chosen"),
            Ok(false) => {}
            Err(error) => tracing::error!(%error, "could not finish restoring a backup"),
        }
    }
    // Stored paths pointing at the old folder are repointed after a
    // staged restore places (below, or here when none waits).
    if headless || !natizap_backup::restore_pending(&data_dir) {
        point_old_paths(&data_dir);
    }
    let asked = instance.listen();
    // Read now: a rebuild replaces the file, and the path the running
    // process reports for it afterwards no longer opens.
    let executable = std::env::current_exe().context("could not find YAYAChats's executable")?;
    if headless {
        headless::run(data_dir, executable, asked);
        return Ok(());
    }
    let app = gpui_platform::application()
        .with_assets(Assets)
        .with_restart_arguments(
            std::env::args_os()
                .skip(1)
                .filter(|arg| arg != "--yayachats-restart-wait")
                .collect(),
        );
    // macOS asks this of the running natizap when its Dock icon is clicked.
    let (reopen, reopened) = async_channel::unbounded();
    app.on_reopen(move |_| {
        // Heard for as long as natizap runs.
        let _ = reopen.try_send(());
    });
    startup::phase("gpui application starting");
    app.run(move |cx: &mut App| {
        startup::watch_ui(cx);
        gpui_tokio::init(cx);
        // The identifier first, the display name second: the Windows
        // AppUserModelID is "YAYAChats", matching the installer's
        // shortcuts, so the taskbar, Start and notifications group
        // under the brand name and icon. A pin made under the old
        // "natizap" identity keeps the old icon until it is unpinned
        // and pinned again once.
        cx.set_app_identity("YAYAChats", "YAYAChats");
        bind_text_input_keys(cx);
        cx.set_restart_path(executable.clone());
        cx.on_action(|_: &Restart, cx| cx.restart());
        cx.on_action(|_: &OpenComponents, cx| {
            if let Err(error) = open_components_window(cx) {
                tracing::error!(?error, "could not open the components window");
            }
        });
        if let Err(error) = load_fonts(cx) {
            // System fonts still render every screen, just less consistently.
            tracing::error!(?error, "could not load the bundled fonts");
        }
        if natizap_backup::restore_pending(&data_dir) {
            // A staged restore places first, in a visible progress
            // window; the shell (and every store) waits for it.
            let splash = cx.new(|_| RestoreSplash::default());
            let window = cx
                .open_window(
                    window_options(
                        "YAYAChats",
                        size(px(420.0), px(220.0)),
                        size(px(420.0), px(220.0)),
                        cx,
                    ),
                    |_, _| splash.clone(),
                )
                .ok();
            let (send, receive) = async_channel::unbounded::<natizap_backup::RestoreProgress>();
            let placing_dir = data_dir.clone();
            std::thread::spawn(move || {
                match natizap_backup::finish_restore_reporting(&placing_dir, &|progress| {
                    let _ = send.try_send(progress);
                }) {
                    Ok(true) => tracing::info!("restored the backup chosen"),
                    Ok(false) => {}
                    Err(error) => {
                        tracing::error!(%error, "could not finish restoring a backup")
                    }
                }
                let _ = send.try_send(natizap_backup::RestoreProgress {
                    stage: "Updating old folder paths",
                    ..Default::default()
                });
                point_old_paths(&placing_dir);
            });
            let data_dir = data_dir.clone();
            let executable = executable.clone();
            let asked = asked.clone();
            let reopened = reopened.clone();
            cx.spawn(async move |cx| {
                let mut last_stage = "";
                while let Ok(progress) = receive.recv().await {
                    if progress.stage != last_stage && !progress.stage.is_empty() {
                        last_stage = progress.stage;
                        startup::phase(&format!("restore stage: {}", progress.stage));
                    }
                    splash.update(cx, |splash, cx| {
                        splash.progress = progress;
                        cx.notify();
                    });
                }
                splash.update(cx, |splash, cx| {
                    splash.progress.stage = "Opening YAYAChats";
                    cx.notify();
                });
                cx.update(|cx| {
                    start_shell(&data_dir, &executable, asked, reopened, cx);
                });
                if let Some(window) = window {
                    natizap_ui::window_update!(window, cx, |_, window, _| window.remove_window());
                }
            })
            .detach();
            cx.activate(true);
            return;
        }
        start_shell(&data_dir, &executable, asked, reopened, cx);
    });
    Ok(())
}

/// Stored file paths still name the old `natizap` folder after the
/// rename to `YAYAChats`; point them at the new one once, before any
/// store opens. The marker keeps later starts from redoing it, and a
/// failure leaves no marker, so the next start tries again.
fn point_old_paths(data_dir: &Path) {
    if data_dir.file_name().is_some_and(|name| name == "YAYAChats") {
        let marker = data_dir.join(".data-folder-renamed");
        if !marker.exists() {
            if let Some(old) = data_dir.parent().map(|base| base.join("natizap")) {
                match natizap_backup::point_stored_paths(data_dir, &old) {
                    Ok(()) => {
                        let _ = std::fs::write(&marker, "natizap -> YAYAChats\n");
                    }
                    Err(error) => {
                        tracing::error!(%error, "could not point stored paths at YAYAChats")
                    }
                }
            }
        }
    }
}

/// Builds the shell and shows the main window: at once on an ordinary
/// start, after the restore progress window on a restoring one.
fn start_shell(
    data_dir: &Path,
    executable: &Path,
    asked: async_channel::Receiver<Asked>,
    reopened: async_channel::Receiver<()>,
    cx: &mut App,
) {
    startup::phase("building accounts and shell");
    let shell = shell(data_dir, executable, cx);
    startup::phase("accounts and shell built");
    #[cfg(target_os = "macos")]
    macos::add_menu(cx, shell.downgrade());
    shell.update(cx, |shell, cx| {
        shell.show(None, cx);
        shell.start_tray(cx);
        #[cfg(target_os = "linux")]
        match natizap_launcher::Launcher::new(data_dir.join("icons")) {
            Ok(launcher) => shell.start_launcher(launcher, cx),
            Err(error) => tracing::warn!(%error, "the launcher keeps the package's icon"),
        }
    });
    let asking = shell.clone();
    let asked = asked.clone();
    cx.spawn(async move |cx| {
        while let Ok(ask) = asked.recv().await {
            asking.update(cx, |shell, cx| match ask {
                Asked::Show => shell.show(None, cx),
                Asked::Mcp(stream) => shell.serve_agent(stream, cx),
            });
        }
    })
    .detach();
    let reopening = shell.clone();
    let reopened = reopened.clone();
    cx.spawn(async move |cx| {
        while reopened.recv().await.is_ok() {
            reopening.update(cx, |shell, cx| shell.show(None, cx));
        }
    })
    .detach();
    cx.activate(true);
}

/// The window shown while a staged restore is put in place at
/// startup: percent, files and bytes, so a big restore never looks
/// like a hang.
#[derive(Default)]
struct RestoreSplash {
    progress: natizap_backup::RestoreProgress,
}

impl gpui::Render for RestoreSplash {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::prelude::*;
        let progress = self.progress;
        let percent = progress.percent();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(gpui::rgb(0x111b21))
            .text_color(gpui::rgb(0xe9edef))
            .child(gpui::div().text_xl().child("Restoring your backup…"))
            .child(
                gpui::div()
                    .w(px(320.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(gpui::rgb(0x2a3942))
                    .child(
                        gpui::div()
                            .h_full()
                            .w(px(320.0 * percent as f32 / 100.0))
                            .rounded_full()
                            .bg(gpui::rgb(0x00a884)),
                    ),
            )
            .child(format!(
                "{percent}% — {} of {} files",
                progress.files_done, progress.files_total
            ))
            .child(gpui::div().text_sm().text_color(gpui::rgb(0x8696a0)).child(
                if progress.stage.is_empty() {
                    "Keep YAYAChats open; chats open when this finishes."
                } else {
                    progress.stage
                },
            ))
    }
}

/// `natizap mcp`: an MCP server over standard input and output for AI
/// agents, served by the natizap already running from `data_dir`.
fn serve_mcp(data_dir: &Path) -> anyhow::Result<()> {
    let natizap =
        reach_mcp(data_dir).context("YAYAChats is not running; open it, then try again")?;
    natizap_mcp::relay(&natizap).context("lost YAYAChats")
}

/// A natizap window: drawn frame, transparent corners, centered.
fn window_options(title: &str, open: Size<Pixels>, min: Size<Pixels>, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, open, cx))),
        titlebar: Some(titlebar_options(title.to_owned())),
        app_id: Some("natizap".into()),
        window_decorations: Some(WindowDecorations::Client),
        // See-through only where natizap draws its own rounded frame: macOS
        // rounds and shadows the window itself.
        window_background: if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Opaque
        } else {
            WindowBackgroundAppearance::Transparent
        },
        window_min_size: Some(min),
        ..Default::default()
    }
}

fn open_components_window(cx: &mut App) -> anyhow::Result<()> {
    let options = window_options(
        "YAYAChats components",
        size(px(760.0), px(820.0)),
        size(px(480.0), px(360.0)),
        cx,
    );
    cx.open_window(options, |_, cx| cx.new(|_| Gallery::default()))?;
    Ok(())
}

/// A chat's own window: just the conversation, narrower than the
/// main window, titled for the chat.
pub(crate) fn chat_window_options(title: &str, cx: &App) -> WindowOptions {
    window_options(
        title,
        size(px(760.0), px(720.0)),
        size(px(420.0), px(480.0)),
        cx,
    )
}

/// The main window: it comes and goes, the features stay.
pub(crate) fn main_window_options(cx: &App) -> WindowOptions {
    window_options(
        "YAYAChats",
        size(px(1280.0), px(800.0)),
        size(px(720.0), px(480.0)),
        cx,
    )
}

/// Every account, connected, and what they share: built once for the whole
/// run.
fn shell(data_dir: &Path, executable: &Path, cx: &mut App) -> Entity<Shell> {
    let shared = shared(data_dir, executable, cx);
    bind_hotkeys(&shared.hotkeys, cx);
    let models = data_dir.join("models");
    let accounts: Vec<Account> = natizap_accounts::accounts(data_dir)
        .into_iter()
        .map(|dir| Account::open(dir, &models, &shared, cx))
        .collect();
    if let Some(first) = accounts.first() {
        let features = &first.features;
        stores::serve_agents(&features.chats, &features.messages, &shared.mcp, cx);
    }
    let shell = cx.new(|cx| Shell::new(data_dir.to_owned(), shared, accounts, cx));
    let desks = shell.downgrade();
    CallDesk::answer_keys(
        move |cx| {
            desks
                .upgrade()
                .map_or_else(Vec::new, |shell| shell.read(cx).desks())
        },
        cx,
    );
    shell
}

/// What every account shares.
fn shared(data_dir: &Path, executable: &Path, cx: &mut App) -> Shared {
    // First, so everything draws in the chosen theme from the start.
    let themes = cx.new(|cx| ThemeBook::new(data_dir, cx));
    i18n::follow(&themes, cx);
    let accounts = cx.new(|_| AccountBook::new(Vec::new(), AccountId::FIRST));
    Shared {
        hotkeys: keys::hotkeys(),
        updater: cx.new(|cx| Updater::new(executable, data_dir.join("updates"), cx)),
        themes,
        mcp: stores::agents_server(data_dir, executable, cx),
        backups: cx.new(|cx| Backups::new(data_dir, cx)),
        accounts,
        spelling: cx.new(|_| Spelling::new(data_dir)),
        lock: cx.new(|cx| AppLock::new(data_dir.join("lock.conf"), cx)),
        focus: cx.new(|cx| Focus::new(data_dir.join("focus.conf"), cx)),
        layout: cx.new(|_| Layout::new(Layout::path_in(data_dir))),
        keep_running: cx.new(|_| KeepRunning::new(data_dir.join("tray.conf"))),
        archived_hold: cx
            .new(|_| natizap_messages::ArchivedHold::new(data_dir.join("autodownload.conf"))),
    }
}

/// Where YAYAChats keeps its local data: the platform's per-user data
/// directory (e.g. `%APPDATA%\\YAYAChats` on Windows,
/// `~/.local/share/YAYAChats` on Linux). It was `natizap` until
/// fix60; an existing `natizap` folder is renamed whole on the first
/// start, so the login, messages and settings carry over untouched.
/// The rename is one step on the same disk: it either happened or it
/// did not, never half. When it cannot happen — an older copy still
/// running from the old folder, a file held open, no permission —
/// this start keeps using the old folder and the next start tries
/// again, so nothing is ever lost to the rename.
fn data_dir() -> anyhow::Result<PathBuf> {
    let base = dirs::data_dir().context("no per-user data directory on this platform")?;
    resolve_data_dir(&base)
}

/// [`data_dir`] with the per-user folder named, so the rename can be
/// tested on folders of its own.
fn resolve_data_dir(base: &Path) -> anyhow::Result<PathBuf> {
    // A data folder chosen at pairing (fix184) wins over the
    // default: the pointer inside the default folder names where
    // this install's data — and a backup restore — actually goes.
    // Choosing a MEDIA folder never writes this pointer (fix197
    // removed the data-folder button; the pointer is only honoured
    // here, never created). Two guards keep it from surprising:
    // a pointer naming a folder with no data in it, while the
    // default holds data, is ignored instead of stranding that
    // data; and an explicit return marker (Settings → About,
    // "Use default data folder") copies the live data back to
    // the default before any store opens, keeping both the old
    // default and the chosen folder untouched.
    let new = base.join("YAYAChats");
    if let Ok(chosen) = std::fs::read_to_string(new.join("data-folder.txt")) {
        let chosen = PathBuf::from(chosen.trim());
        if chosen.is_absolute() && chosen != new {
            if new.join("return-to-default-data.txt").is_file() && holds_data(&chosen) {
                match return_data_to_default(base, &chosen) {
                    Ok(()) => return Ok(new),
                    Err(error) => {
                        // Once only: a failing return must not retry
                        // (and re-copy) at every start.
                        let _ = std::fs::remove_file(new.join("return-to-default-data.txt"));
                        tracing::warn!(
                            "could not return data from {} to {}; keeping it there: {error}",
                            chosen.display(),
                            new.display()
                        );
                    }
                }
            }
            if !holds_data(&chosen) && holds_data(&new) {
                tracing::warn!(
                    "data folder pointer {} holds no data while {} does; ignoring the pointer",
                    chosen.display(),
                    new.display()
                );
            } else if std::fs::create_dir_all(&chosen).is_ok() {
                tracing::info!(
                    "data folder in use: {} (chosen, not the default)",
                    chosen.display()
                );
                return Ok(chosen);
            } else {
                tracing::warn!(
                    "chosen data folder {} cannot be used; keeping the default",
                    chosen.display()
                );
            }
        }
    }
    let old = base.join("natizap");
    if holds_data(&new) {
        if holds_data(&old) {
            tracing::warn!(
                "both {} and {} hold data; using YAYAChats, merging newer settings from natizap",
                new.display(),
                old.display()
            );
            merge_settings(&old, &new);
            merge_channels(&old, &new);
        }
        return Ok(new);
    }
    if !holds_data(&old) {
        // A fresh install, or an old folder with nothing in it worth
        // keeping: start in YAYAChats.
        std::fs::create_dir_all(&new)
            .with_context(|| format!("could not create {}", new.display()))?;
        return Ok(new);
    }
    // The old folder holds the login and history; move it whole.
    // An older copy running from it holds its lock: leave the folder
    // to it, so this launch finds it running and asks it to show.
    if running_from(&old) {
        tracing::info!(
            "an older copy runs from {}; leaving the rename to a later start",
            old.display()
        );
        return Ok(old);
    }
    if new.exists() {
        // Something created YAYAChats without data in it (an empty
        // folder, a log from a stray start). Set it aside whole —
        // nothing is deleted — so the real data can take the name.
        let aside = base.join("YAYAChats.before-migration");
        let aside = if aside.exists() {
            base.join(format!(
                "YAYAChats.before-migration-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|since| since.as_secs())
                    .unwrap_or_default()
            ))
        } else {
            aside
        };
        if let Err(error) = std::fs::rename(&new, &aside) {
            tracing::warn!(%error, "could not set {} aside; keeping {}", new.display(), old.display());
            return Ok(old);
        }
        tracing::info!(
            "set the empty {} aside as {}",
            new.display(),
            aside.display()
        );
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => {
            tracing::info!(
                "renamed the data folder {} to {}",
                old.display(),
                new.display()
            );
            Ok(new)
        }
        Err(error) => {
            tracing::warn!(%error, "could not rename {} to {}; keeping the old folder this start", old.display(), new.display());
            Ok(old)
        }
    }
}

/// The explicit return to the default data folder: copy the live
/// data from `chosen` into a staging folder beside the default,
/// verify the databases arrived whole, set the old default aside
/// whole (never deleted), and put the copy in its place. The
/// chosen folder is left exactly as it was, so a failure anywhere
/// leaves the install running from it. Runs before any store
/// opens; refuses while another copy holds either folder's lock.
fn return_data_to_default(base: &Path, chosen: &Path) -> anyhow::Result<()> {
    let new = base.join("YAYAChats");
    anyhow::ensure!(
        !running_from(chosen) && !running_from(&new),
        "another copy is running"
    );
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let staging = base.join(format!("YAYAChats.returning-{stamp}"));
    copy_data_tree(chosen, &staging)?;
    for name in ["session.db", "messages.db", "chats.db"] {
        let (from, to) = (chosen.join(name), staging.join(name));
        if from.is_file() {
            let whole = std::fs::metadata(&to).map(|m| m.len()).unwrap_or_default()
                == std::fs::metadata(&from).map(|m| m.len()).unwrap_or(1);
            anyhow::ensure!(whole, "{name} did not copy whole");
        }
    }
    anyhow::ensure!(holds_data(&staging), "the copy holds no data");
    let aside = base.join(format!("YAYAChats.before-return-{stamp}"));
    if new.exists() {
        std::fs::rename(&new, &aside)
            .with_context(|| format!("could not set {} aside", new.display()))?;
    }
    if let Err(error) = std::fs::rename(&staging, &new) {
        let _ = std::fs::rename(&aside, &new);
        return Err(error).context("could not put the returned data in place");
    }
    // The pointer and the return marker do not come back with the
    // copy (copy_data_tree skips them); stored paths naming the
    // chosen folder now name the default. Media paths are not
    // data paths: the media folder choice is untouched.
    if let Err(error) = natizap_backup::point_stored_paths(&new, chosen) {
        tracing::warn!(%error, "could not point stored paths at the default data folder");
    }
    tracing::info!(
        "returned data folder {} to {}; old default kept as {}, chosen folder untouched",
        chosen.display(),
        new.display(),
        aside.display()
    );
    Ok(())
}

/// Copies a data folder whole, except the instance lock and the
/// pointer/marker files that steer where data lives.
fn copy_data_tree(from: &Path, to: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("could not create {}", to.display()))?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some("natizap.lock" | "data-folder.txt" | "return-to-default-data.txt")
        ) {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type()?.is_dir() {
            copy_data_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("could not copy {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Copies settings files (`*.conf`: app and account settings, CRM
/// notes and tags) from `old` into `new`, once. Both folders holding
/// data happens when a stray start or a restore created YAYAChats
/// before the rename could run; using it alone silently reset every
/// setting and dropped the tags, which live only in those files.
/// The old folder's copy wins: the new folder's files are defaults a
/// stray start rewrote, and their newer timestamps made a
/// newer-wins merge copy nothing at all. `crm.conf` is unioned line
/// by line instead, so notes or tags added since the reset stay.
/// A marker keeps the merge one-time, so settings changed after it
/// are never reverted. Databases, the login and media are never
/// touched: the new folder's own stay.
fn merge_settings(old: &Path, new: &Path) {
    let marker = new.join(".settings-merged");
    if marker.exists() {
        return;
    }
    if merge_settings_dir(old, new) {
        let _ = std::fs::write(&marker, b"merged from natizap\n");
    }
}

/// Brings the channels stores (`channels.db`, the first account's
/// in the data folder itself and each other account's in
/// `accounts/<n>`) from `old` into `new` where the old store
/// holds more channels than the new one. Its own marker, not the
/// settings merge's: a start that merged settings before this
/// existed, or where the old store was not the bigger file (an
/// emptied store keeps its size, so file size says nothing),
/// must not settle the channels for good. Row counts decide, and
/// the marker is written only once every store is settled, so a
/// failed copy is tried again at the next start.
fn merge_channels(old: &Path, new: &Path) {
    let marker = new.join(".channels-merged");
    if marker.exists() {
        return;
    }
    let mut settled = merge_channel_store(&old.join("channels.db"), &new.join("channels.db"));
    if let Ok(entries) = std::fs::read_dir(old.join("accounts")) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                settled &= merge_channel_store(
                    &entry.path().join("channels.db"),
                    &new.join("accounts")
                        .join(entry.file_name())
                        .join("channels.db"),
                );
            }
        }
    }
    if settled {
        let _ = std::fs::write(&marker, b"merged from natizap\n");
    }
}

/// One store of [`merge_channels`]; false when the old store
/// holds more channels but could not be copied over, so the
/// next start tries again instead of marking it done.
fn merge_channel_store(from: &Path, to: &Path) -> bool {
    let Some(kept) = channel_rows(from) else {
        return true;
    };
    if kept == 0 || channel_rows(to).is_some_and(|rows| rows >= kept) {
        return true;
    }
    if let Some(parent) = to.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let mut done = true;
    for suffix in ["", "-wal"] {
        let from_part = from.with_file_name(format!("channels.db{suffix}"));
        let to_part = to.with_file_name(format!("channels.db{suffix}"));
        if from_part.is_file()
            && let Err(error) = std::fs::copy(&from_part, &to_part)
        {
            tracing::warn!(%error, "could not merge {}", from_part.display());
            done = false;
        }
    }
    let _ = std::fs::remove_file(to.with_file_name("channels.db-shm"));
    if done {
        tracing::info!(channels = kept, "merged channels store {}", to.display());
    }
    done
}

/// How many channels the store at `path` holds; `None` when
/// there is no readable store there.
fn channel_rows(path: &Path) -> Option<i64> {
    if !path.is_file() {
        return None;
    }
    let connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    connection
        .query_row("SELECT COUNT(*) FROM channels", [], |row| row.get(0))
        .ok()
}

/// One folder of [`merge_settings`]; false when a copy failed, so
/// the next start tries again instead of marking it done.
fn merge_settings_dir(old: &Path, new: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(old) else {
        return false;
    };
    let mut done = true;
    for entry in entries.flatten() {
        let from = entry.path();
        let to = new.join(entry.file_name());
        if from.is_dir() {
            if to.is_dir() || std::fs::create_dir_all(&to).is_ok() {
                done &= merge_settings_dir(&from, &to);
            } else {
                done = false;
            }
            continue;
        }
        if entry.file_name() == "channels.db" {
            // Kept by `merge_channels`, on its own marker: this
            // merge's marker must not be what decides whether
            // the channels store ever comes over.
            continue;
        }
        if from.extension().is_none_or(|ext| ext != "conf") {
            continue;
        }
        let merged = if entry.file_name() == "crm.conf" && to.is_file() {
            merge_crm(&from, &to)
        } else {
            std::fs::copy(&from, &to).map(|_| ())
        };
        match merged {
            Ok(()) => tracing::info!("merged settings {}", to.display()),
            Err(error) => {
                tracing::warn!(%error, "could not merge settings {}", from.display());
                done = false;
            }
        }
    }
    done
}

/// Unions two `crm.conf` files into `to`: every record either file
/// holds, the new folder's copy of a record winning over the old.
fn merge_crm(from: &Path, to: &Path) -> std::io::Result<()> {
    let old = std::fs::read_to_string(from)?;
    let new = std::fs::read_to_string(to).unwrap_or_default();
    let key = |line: &str| {
        let mut parts = line.split('\t');
        match (parts.next(), parts.next()) {
            (Some(kind @ ("crm" | "seen")), Some(chat)) => Some(format!("{kind}\t{chat}")),
            _ => None,
        }
    };
    let kept: std::collections::HashSet<String> = new.lines().filter_map(key).collect();
    let mut text = String::from("v1\n");
    for line in new.lines().filter(|line| key(line).is_some()) {
        text.push_str(line);
        text.push('\n');
    }
    for line in old.lines() {
        if key(line).is_some_and(|key| !kept.contains(&key)) {
            text.push_str(line);
            text.push('\n');
        }
    }
    std::fs::write(to, text)
}

/// Whether `dir` holds an account's data, as against an empty folder
/// or the leavings of a start that never linked.
fn holds_data(dir: &Path) -> bool {
    ["session.db", "messages.db", "chats.db"]
        .iter()
        .any(|name| dir.join(name).is_file())
        || std::fs::read_dir(dir.join("accounts")).is_ok_and(|mut entries| entries.next().is_some())
}

/// Whether another copy holds `dir`'s instance lock.
fn running_from(dir: &Path) -> bool {
    use std::fs::TryLockError;
    let Ok(lock) = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("natizap.lock"))
    else {
        return false;
    };
    matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
}

#[cfg(test)]
mod data_dir_tests {
    use super::*;

    fn base(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yayachats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder to test in");
        dir
    }

    fn with_data(dir: &Path) {
        std::fs::create_dir_all(dir).expect("the data folder");
        std::fs::write(dir.join("session.db"), b"login").expect("the login");
        std::fs::write(dir.join("messages.db"), b"history").expect("the history");
    }

    #[test]
    fn a_fresh_install_starts_in_yayachats() {
        let base = base("fresh");
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(dir, base.join("YAYAChats"));
        assert!(dir.is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_old_folder_is_renamed_whole() {
        let base = base("rename");
        with_data(&base.join("natizap"));
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(dir, base.join("YAYAChats"));
        assert_eq!(
            std::fs::read(dir.join("session.db")).expect("the login carried over"),
            b"login"
        );
        assert!(!base.join("natizap").exists());
        // The next start stays there.
        assert_eq!(resolve_data_dir(&base).expect("resolved again"), dir);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_empty_yayachats_is_set_aside_not_deleted() {
        let base = base("aside");
        with_data(&base.join("natizap"));
        std::fs::create_dir_all(base.join("YAYAChats")).expect("the empty folder");
        std::fs::write(base.join("YAYAChats/yayachats.log"), b"stray").expect("a stray log");
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(dir, base.join("YAYAChats"));
        assert!(dir.join("session.db").is_file());
        assert!(
            base.join("YAYAChats.before-migration/yayachats.log")
                .is_file()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn both_holding_data_keeps_yayachats_and_leaves_natizap() {
        let base = base("both");
        with_data(&base.join("natizap"));
        with_data(&base.join("YAYAChats"));
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(dir, base.join("YAYAChats"));
        assert!(base.join("natizap/session.db").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_pointer_to_an_empty_folder_does_not_strand_default_data() {
        let base = base("pointer-empty");
        with_data(&base.join("YAYAChats"));
        let chosen = base.join("WA-Data/YAYAChats");
        std::fs::write(
            base.join("YAYAChats/data-folder.txt"),
            chosen.display().to_string(),
        )
        .expect("the pointer");
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(dir, base.join("YAYAChats"));
        assert!(!chosen.exists(), "the empty chosen folder is not created");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn returning_to_default_copies_live_data_and_keeps_both_folders() {
        let base = base("return");
        with_data(&base.join("YAYAChats"));
        std::fs::write(base.join("YAYAChats/messages.db"), b"old").expect("old history");
        let chosen = base.join("WA-Data/YAYAChats");
        with_data(&chosen);
        std::fs::write(chosen.join("messages.db"), b"live history").expect("live history");
        std::fs::write(
            base.join("YAYAChats/data-folder.txt"),
            chosen.display().to_string(),
        )
        .expect("the pointer");
        // No return marker: the live chosen folder keeps being used.
        assert_eq!(resolve_data_dir(&base).expect("chosen"), chosen);
        std::fs::write(
            base.join("YAYAChats/return-to-default-data.txt"),
            b"return\n",
        )
        .expect("the marker");
        let dir = resolve_data_dir(&base).expect("returned");
        assert_eq!(dir, base.join("YAYAChats"));
        assert_eq!(
            std::fs::read(dir.join("messages.db")).expect("live history returned"),
            b"live history"
        );
        assert!(!dir.join("data-folder.txt").exists(), "pointer gone");
        // Source untouched, old default kept aside whole.
        assert_eq!(
            std::fs::read(chosen.join("messages.db")).expect("source kept"),
            b"live history"
        );
        let aside = std::fs::read_dir(&base)
            .expect("base")
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("YAYAChats.before-return-")
            })
            .expect("old default aside");
        assert_eq!(
            std::fs::read(aside.path().join("messages.db")).expect("old kept"),
            b"old"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn both_holding_data_merges_settings_and_tags_once() {
        let base = base("merge");
        with_data(&base.join("natizap"));
        with_data(&base.join("YAYAChats"));
        std::fs::write(base.join("YAYAChats/tray.conf"), b"default").expect("a default");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(base.join("natizap/tray.conf"), b"chosen").expect("the setting");
        std::fs::write(base.join("natizap/crm.conf"), b"tags").expect("the tags");
        let dir = resolve_data_dir(&base).expect("resolved");
        assert_eq!(
            std::fs::read(dir.join("tray.conf")).expect("merged"),
            b"chosen"
        );
        assert_eq!(
            std::fs::read(dir.join("crm.conf")).expect("merged"),
            b"tags"
        );
        assert_eq!(
            std::fs::read(dir.join("session.db")).expect("login untouched"),
            b"login"
        );
        // Once only: a setting changed after the merge stays.
        std::fs::write(dir.join("tray.conf"), b"changed later").expect("a change");
        let dir = resolve_data_dir(&base).expect("resolved again");
        assert_eq!(
            std::fs::read(dir.join("tray.conf")).expect("kept"),
            b"changed later"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
