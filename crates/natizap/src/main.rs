//! Entry point of the `natizap` binary: opens the main window and wires the
//! feature crates together. `natizap headless` runs it without one, and
//! `natizap mcp` relays an agent to the natizap running.

// A Windows release opens without a console window behind it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agents;
mod headless;
mod history;
mod i18n;
mod instance;
mod keys;
#[cfg(target_os = "macos")]
mod macos;
mod root;
mod shell;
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

fn main() -> anyhow::Result<()> {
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
    let command = std::env::args_os().nth(1);
    if command.as_deref().is_some_and(|command| command == "mcp") {
        return serve_mcp(&data_dir);
    }
    let headless = command
        .as_deref()
        .is_some_and(|command| command == "headless");
    let instance = match Instance::claim(&data_dir).context("could not claim the data folder")? {
        Claim::First(instance) => instance,
        Claim::Running if headless => {
            anyhow::bail!("natizap runs already from {}", data_dir.display())
        }
        Claim::Running => {
            if let Err(error) = ask_to_show(&data_dir) {
                tracing::warn!(%error, "natizap runs already but did not answer");
            }
            return Ok(());
        }
    };
    // Before any store opens: a restore chosen last run takes their place.
    match natizap_backup::finish_restore(&data_dir) {
        Ok(true) => tracing::info!("restored the backup chosen"),
        Ok(false) => {}
        Err(error) => tracing::error!(%error, "could not finish restoring a backup"),
    }
    let asked = instance.listen();
    // Read now: a rebuild replaces the file, and the path the running
    // process reports for it afterwards no longer opens.
    let executable = std::env::current_exe().context("could not find natizap's executable")?;
    if headless {
        headless::run(data_dir, executable, asked);
        return Ok(());
    }
    let app = gpui_platform::application()
        .with_assets(Assets)
        .with_restart_arguments(std::env::args_os().skip(1).collect());
    // macOS asks this of the running natizap when its Dock icon is clicked.
    let (reopen, reopened) = async_channel::unbounded();
    app.on_reopen(move |_| {
        // Heard for as long as natizap runs.
        let _ = reopen.try_send(());
    });
    app.run(move |cx: &mut App| {
        gpui_tokio::init(cx);
        // The identifier first, the display name second: the Windows
        // AppUserModelID is "YAYAChats", matching the installer's
        // shortcuts, so the taskbar groups and pins this process under
        // the new icon instead of the old natizap pin (which the user
        // unpins and re-pins once). Single-instance and the tray do not
        // key off the AUMID: the instance lock is a file in the data
        // folder and the tray icon has its own fixed GUID.
        cx.set_app_identity("YAYAChats", "YAYAChats");
        bind_text_input_keys(cx);
        cx.set_restart_path(executable.clone());
        cx.on_action(|_: &Restart, cx| cx.restart());
        cx.on_action(|_: &OpenComponents, cx| {
            if let Err(error) = open_components_window(cx) {
                tracing::error!(?error, "could not open the components window");
            }
        });
        #[cfg(target_os = "macos")]
        macos::add_menu(cx);
        if let Err(error) = load_fonts(cx) {
            // System fonts still render every screen, just less consistently.
            tracing::error!(?error, "could not load the bundled fonts");
        }
        let shell = shell(&data_dir, &executable, cx);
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
    });
    Ok(())
}

/// `natizap mcp`: an MCP server over standard input and output for AI
/// agents, served by the natizap already running from `data_dir`.
fn serve_mcp(data_dir: &Path) -> anyhow::Result<()> {
    let natizap = reach_mcp(data_dir).context("natizap is not running; open it, then try again")?;
    natizap_mcp::relay(&natizap).context("lost natizap")
}

/// A natizap window: drawn frame, transparent corners, centered.
fn window_options(title: &str, open: Size<Pixels>, min: Size<Pixels>, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, open, cx))),
        titlebar: Some(titlebar_options(title.to_owned())),
        // The Linux Wayland app_id, matching natizap.desktop; Windows
        // ignores it and uses the AppUserModelID set at startup.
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

/// The main window: it comes and goes, the features stay.
fn main_window_options(cx: &App) -> WindowOptions {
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
        media_accounts: Default::default(),
        pending_media: Default::default(),
    }
}

/// Where natizap keeps its local data: the platform's per-user data
/// directory (e.g. `~/.local/share/natizap` on Linux).
fn data_dir() -> anyhow::Result<PathBuf> {
    let base = dirs::data_dir().context("no per-user data directory on this platform")?;
    let dir = base.join("natizap");
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    recover_sibling(&base, &dir);
    Ok(dir)
}

/// The data folder kept the name `natizap` through the YAYAChats
/// rebrand, so logins and history survive it. If a build or installer
/// ever pointed at a `YAYAChats` folder instead and this folder has no
/// link yet, copy what that folder holds in, rather than start empty
/// beside the real history. Nothing is overwritten or deleted.
fn recover_sibling(base: &Path, dir: &Path) {
    if dir.join("session.db").exists() || dir.join("messages.db").exists() {
        return;
    }
    for name in ["YAYAChats", "yayachats", "Yayachats"] {
        let sibling = base.join(name);
        if !sibling.join("session.db").exists() && !sibling.join("messages.db").exists() {
            continue;
        }
        tracing::warn!(
            from = %sibling.display(),
            to = %dir.display(),
            "recovering data from a YAYAChats folder beside the natizap one"
        );
        copy_missing(&sibling, dir);
        return;
    }
}

fn copy_missing(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let dest = to.join(entry.file_name());
        if dest.exists() {
            continue;
        }
        let copied = if entry.path().is_dir() {
            std::fs::create_dir_all(&dest).and_then(|()| {
                copy_missing(&entry.path(), &dest);
                Ok(())
            })
        } else {
            std::fs::copy(entry.path(), &dest).map(drop)
        };
        if let Err(error) = copied {
            tracing::warn!(%error, path = %entry.path().display(), "could not recover a data file");
        }
    }
}
