//! `natizap headless`: natizap without a window, for a server. It stays
//! linked to the phone, keeps the local stores filling, serves agents over
//! MCP and installs updates itself, quitting for the service that runs it
//! to start the new version. Until the phone links it, it prints the
//! pairing QR code on standard output. Every account added in the window
//! stays connected; agents reach the first.

use std::io::Write as _;
use std::path::PathBuf;

use gpui::{App, AppContext as _, Entity};
use natizap_accounts::accounts;
use natizap_session::{Session, SessionState};
use natizap_update::Updater;

use crate::instance::Asked;
use crate::stores::{Stores, agents_server, serve_agents};

/// Runs natizap from `data_dir` without a window until it quits, hearing
/// later launches on `asked`.
pub(crate) fn run(data_dir: PathBuf, executable: PathBuf, asked: async_channel::Receiver<Asked>) {
    gpui_platform::headless().run(move |cx: &mut App| {
        gpui_tokio::init(cx);
        // No window ever opens, so none closing may end the run.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let models = data_dir.join("models");
        let archived_hold =
            cx.new(|_| natizap_messages::ArchivedHold::new(data_dir.join("autodownload.conf")));
        let stores: Vec<Stores> = accounts(&data_dir)
            .iter()
            .map(|account| {
                Stores::new(
                    &account.path,
                    &models,
                    archived_hold.clone(),
                    account.known().name,
                    account.known().phone,
                    cx,
                )
            })
            .collect();
        for account in &stores {
            follow_pairing(&account.session, cx);
        }
        let mcp = agents_server(&data_dir, &executable, cx);
        if let Some(first) = stores.first() {
            serve_agents(&first.chats, &first.messages, &mcp, cx);
        }
        let updater = cx.new(|cx| Updater::unattended(&executable, data_dir.join("updates"), cx));
        cx.spawn(async move |cx| {
            // Held for the whole run: dropping them would stop them.
            let _kept = (stores, updater);
            while let Ok(ask) = asked.recv().await {
                match ask {
                    Asked::Show => {
                        tracing::info!("asked to show, but YAYAChats runs without a window");
                    }
                    Asked::Mcp(stream) => mcp.update(cx, |server, cx| server.serve(stream, cx)),
                }
            }
        })
        .detach();
        tracing::info!(data = %data_dir.display(), "YAYAChats runs without a window");
    });
}

/// Prints each pairing code as it comes, and asks for fresh ones when
/// they run out or the phone unlinks this device: nobody is at a screen
/// to press a button for it.
fn follow_pairing(session: &Entity<Session>, cx: &mut App) {
    cx.observe(session, |session, cx| {
        let restart = match session.read(cx).state() {
            SessionState::AwaitingPairing(qr) => {
                print(&format!(
                    "\nLink YAYAChats: on your phone open WhatsApp, Settings, Linked devices, \
                     Link a device, and scan this code.\n\n{}",
                    qr.text()
                ));
                false
            }
            SessionState::Connected => {
                print("YAYAChats is linked and connected.\n");
                false
            }
            SessionState::PairingExpired | SessionState::LoggedOut => true,
            SessionState::Starting
            | SessionState::Paired
            | SessionState::Reconnecting
            | SessionState::Failed(_) => false,
        };
        if restart {
            cx.defer(move |cx| session.update(cx, Session::restart));
        }
    })
    .detach();
}

/// Writes `text` to standard output, the terminal or the service's log
/// where the user reads the pairing code.
fn print(text: &str) {
    let mut out = std::io::stdout().lock();
    if let Err(error) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        tracing::error!(%error, "could not write to standard output");
    }
}
