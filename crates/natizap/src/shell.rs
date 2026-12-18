//! natizap running, with or without its window: the features of every
//! account live here for the whole run, so closing the window to the tray
//! keeps each connection and its notifications going, and the window
//! opens again on the same state. The window shows one account at a time.

mod mini_call;
mod replying;
mod ring_call;

use std::collections::HashSet;
use std::net::TcpStream;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, AppContext as _, Context, Entity, Subscription, Window, WindowHandle, WindowId};
use natizap_accounts::{
    AccountAsked, AccountId, LogOutChoice, add_account, clear_logged_out, forget_account,
    mark_logged_out,
};
use natizap_backup::CloudSignedIn;
use natizap_calls::{CallDesk, CallRang, RingMessageRequested};
use natizap_chats::ChatList;
use natizap_notifications::{NotificationMarkedRead, NotificationOpened, ReplyRequested};
use natizap_protocol::ChatAction;
use natizap_protocol::ChatId;
use natizap_themes::ThemeChosen;
use natizap_tray::{Tray, TrayAction};

use crate::accounts::{Account, Shared};
use crate::main_window_options;
use crate::root::{Features, Root};

/// The running app: every account's features, and its main window while it
/// is open.
pub(crate) struct Shell {
    /// natizap's data folder, where accounts are added.
    data_dir: PathBuf,
    shared: Shared,
    accounts: Vec<Running>,
    /// The account the window shows.
    active: AccountId,
    window: Option<WindowHandle<Root>>,
    /// The tray icon, while the tray choice is on and it shows.
    tray: Option<Entity<Tray>>,
    /// What the shell hears from the tray icon and for its drawing;
    /// dropped with the icon, so nothing keeps it alive unseen.
    tray_heard: Vec<Subscription>,
    /// A tray icon is on its way; a second start would double it.
    tray_starting: bool,
    /// Which tray start is the current one: turning the choice off
    /// and on again leaves an older start's icon to be discarded.
    tray_generation: u64,
    /// The window answering a notification, while it is open.
    reply: Option<replying::Replying>,
    /// Whether the main window is being presented: not minimized, and
    /// open. On Windows the platform reports a minimized window hidden.
    main_visible: bool,
    /// The main window is hidden to the tray, not closed: it keeps
    /// its place and state, and showing it is instant. Distinct from
    /// minimized, which stays on the taskbar and does not pop back
    /// for a ringing call.
    main_hidden: bool,
    /// Hears the main window come and go, while it is open.
    main_visibility_watch: Option<Subscription>,
    /// The call's small floating window, while the main window is away
    /// and a call is under way.
    mini: Option<mini_call::MiniCall>,
    /// The floating call was closed by hand for the call under way.
    mini_dismissed: bool,
    /// The floating ringing box over the clock, while a call rings
    /// and the choice is on.
    ring: Option<ring_call::RingCall>,
    /// The reply box over the floating ringing box, while the user
    /// answers it by message.
    ring_reply: Option<ring_call::RingReplyCall>,
    /// The ringing call whose box was closed by hand; it stays away
    /// until that ringing ends.
    ring_dismissed: Option<String>,
    /// Accounts the user explicitly logged out in this run and that
    /// have not finished unlinking: their logged-out mark (data
    /// deleted at the next start) must not be called off by the
    /// still-linked session, only by linking again afterwards.
    logging_out: HashSet<AccountId>,
    /// Accounts added but not linked yet (this run, or left over
    /// from a cancelled add): no icon or card shows for them
    /// until they connect, and leaving one removes it.
    pending: HashSet<AccountId>,
}

/// An account and what the shell hears from it, which goes with it.
struct Running {
    account: Account,
    _heard: Vec<Subscription>,
}

impl Shell {
    /// Keeps `accounts`, the first one shown, for the whole run.
    pub(crate) fn new(
        data_dir: PathBuf,
        shared: Shared,
        accounts: Vec<Account>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(
            &shared.accounts,
            |shell, _, asked: &AccountAsked, cx| match *asked {
                AccountAsked::Chosen(id) => shell.switch_to(id, cx),
                AccountAsked::Added => shell.add(cx),
                AccountAsked::Removed(id) => shell.remove(id, cx),
                AccountAsked::LoggedOut {
                    id,
                    delete_downloads,
                } => shell.log_out(id, delete_downloads, cx),
            },
        )
        .detach();
        // A cloud sign-in ends in the browser: bring the window
        // back to the front (opening it if it was closed).
        cx.subscribe(&shared.backups, |shell, _, _: &CloudSignedIn, cx| {
            shell.show(None, cx);
        })
        .detach();
        let shell = cx.weak_entity();
        cx.on_window_closed(move |cx, closed| {
            let _ = shell.update(cx, |shell, cx| shell.window_closed(closed, cx));
        })
        .detach();
        let pending: HashSet<AccountId> = accounts
            .iter()
            .filter(|account| account.dir.id != AccountId::FIRST && account.known_empty())
            .map(|account| account.dir.id)
            .collect();
        let accounts = accounts
            .into_iter()
            .map(|account| Self::hear(account, cx))
            .collect();
        let mut shell = Self {
            data_dir,
            shared,
            accounts,
            active: AccountId::FIRST,
            window: None,
            tray: None,
            tray_heard: Vec::new(),
            tray_starting: false,
            tray_generation: 0,
            reply: None,
            main_visible: false,
            main_hidden: false,
            main_visibility_watch: None,
            mini: None,
            mini_dismissed: false,
            ring: None,
            ring_reply: None,
            ring_dismissed: None,
            logging_out: HashSet::new(),
            pending,
        };
        shell.refresh_cards(cx);
        // A placeholder left by a cancelled add in an earlier run
        // may already know it is still pairing: remove it now
        // rather than showing it until the next session change.
        shell.drop_cancelled(cx);
        shell
    }

    /// Opens the chat of a notification clicked, even while the window is
    /// closed, reads the chat its Mark as read was pressed for, and opens
    /// the window on a call ringing; follows what the account card shows.
    fn hear(account: Account, cx: &mut Context<Self>) -> Running {
        let id = account.dir.id;
        let features = &account.features;
        let reading = features.chats.clone();
        tell_download_home(&features.messages, &features.protocol, &features.desk, cx);
        let heard = vec![
            cx.subscribe(
                &features.notifier,
                move |shell, _, NotificationOpened { chat }, cx| {
                    shell.switch_to(id, cx);
                    shell.show(chat.as_ref(), cx);
                },
            ),
            cx.subscribe(
                &features.notifier,
                move |_, _, NotificationMarkedRead { chat }, cx| {
                    Self::mark_read(&reading, chat, cx);
                },
            ),
            cx.subscribe(
                &features.notifier,
                move |shell, _, asked: &ReplyRequested, cx| {
                    shell.open_reply(id, asked, cx);
                },
            ),
            // A call rings in natizap's window, showing the account called:
            // one closed to the tray opens.
            cx.subscribe(&features.desk, move |shell, _, _: &CallRang, cx| {
                shell.switch_to(id, cx);
                if shell.window.is_none() || shell.main_hidden {
                    shell.show(None, cx);
                }
            }),
            // Message on a ringing call, floating box or ring card:
            // the small reply box over it.
            cx.subscribe(
                &features.desk,
                move |shell, _, asked: &RingMessageRequested, cx| {
                    shell.open_ring_reply(id, asked, cx);
                },
            ),
            // The floating call follows the call: answered while the
            // window is away it floats, ended it goes.
            cx.observe(&features.desk, |shell, _, cx| {
                shell.reconcile_mini(cx);
                shell.reconcile_ring(cx);
            }),
            // Recordings land beside the downloads: the desk is told the
            // download folder and the account's number whenever either
            // changes.
            cx.observe(&features.messages, {
                let (messages, protocol, desk) = (
                    features.messages.clone(),
                    features.protocol.clone(),
                    features.desk.clone(),
                );
                move |_, _, cx| tell_download_home(&messages, &protocol, &desk, cx)
            }),
            cx.observe(&features.protocol, {
                let (messages, protocol, desk) = (
                    features.messages.clone(),
                    features.protocol.clone(),
                    features.desk.clone(),
                );
                move |_, _, cx| tell_download_home(&messages, &protocol, &desk, cx)
            }),
            cx.observe(&features.chats, |shell, _, cx| shell.refresh_cards(cx)),
            cx.observe(&features.protocol, |shell, _, cx| shell.refresh_cards(cx)),
            cx.observe(&features.session, {
                let (dir, session) = (account.dir.clone(), features.session.clone());
                move |shell, _, cx| {
                    // Linking again after an explicit log out calls
                    // its next-start deletion off, so a relink never
                    // loses the history. While the log out is still
                    // unlinking the session is linked, and the mark
                    // must stand. A phone unlink alone leaves no
                    // mark to call off.
                    if session.read(cx).is_linked() {
                        if !shell.logging_out.contains(&id) {
                            clear_logged_out(&dir);
                        }
                    } else {
                        shell.logging_out.remove(&id);
                    }
                    shell.refresh_cards(cx);
                    shell.drop_cancelled(cx);
                }
            }),
            cx.observe(&features.pictures, |shell, _, cx| shell.refresh_cards(cx)),
        ];
        Running {
            account,
            _heard: heard,
        }
    }

    /// Reads the chat going by `chat` in `chats`.
    fn mark_read(chats: &Entity<ChatList>, chat: &ChatId, cx: &mut App) {
        let list = chats.read(cx);
        let row = list
            .rows()
            .iter()
            .chain(list.archived().iter())
            .find(|row| row.id == *chat || row.addresses.contains(chat))
            .cloned();
        if let Some(row) = row {
            list.act(&row, ChatAction::MarkRead(true), cx);
        }
    }

    /// Every account's call desk, for the call keys to reach the one with a
    /// call.
    pub(crate) fn desks(&self) -> Vec<Entity<CallDesk>> {
        self.accounts
            .iter()
            .map(|running| running.account.features.desk.clone())
            .collect()
    }

    fn features(&self, id: AccountId) -> Option<&Features> {
        self.accounts
            .iter()
            .find(|running| running.account.dir.id == id)
            .map(|running| &running.account.features)
    }

    fn refresh_cards(&mut self, cx: &mut App) {
        let all: Vec<_> = self
            .accounts
            .iter_mut()
            .map(|running| running.account.card(cx))
            .collect();
        // An added account shows only once it has connected: a
        // pending one still waiting to link (no name, no number)
        // gets no icon and no card. It stays pending through the
        // session's Starting and Failed states too: at startup a
        // leftover placeholder has not reached AwaitingPairing
        // yet, and dropping it from pending there was what let
        // its icon and card show. Only a known name or number,
        // learned by linking, ends pending.
        self.pending.retain(|id| {
            all.iter()
                .any(|card| card.id == *id && card.name.is_none() && card.phone.is_none())
        });
        let cards: Vec<_> = all
            .into_iter()
            .filter(|card| !self.pending.contains(&card.id))
            .collect();
        // With more than one account, each one's notifications say
        // which account they are for.
        let many = cards.len() > 1;
        for running in &self.accounts {
            let label = cards
                .iter()
                .find(|card| card.id == running.account.dir.id)
                .filter(|_| many)
                .map(|card| card.title("Account"));
            running
                .account
                .features
                .notifier
                .update(cx, |notifier, _| notifier.set_account(label));
        }
        self.shared
            .accounts
            .update(cx, |book, cx| book.set_cards(cards, cx));
    }

    /// Shows account `id` in the window.
    fn switch_to(&mut self, id: AccountId, cx: &mut Context<Self>) {
        if id == self.active {
            return;
        }
        let Some(features) = self.features(id).cloned() else {
            return;
        };
        if let Some(left) = self.features(self.active) {
            // Nothing of the account left is on screen any more.
            left.notifier.update(cx, |notifier, _| {
                notifier.set_focused(false);
                notifier.set_open(HashSet::new());
            });
        }
        self.active = id;
        self.shared
            .accounts
            .update(cx, |book, cx| book.set_active(id, cx));
        // Leaving an account that was added but never linked is
        // cancelling it: it goes, icon and folder alike.
        self.drop_cancelled(cx);
        if let Some(window) = self.window {
            let on_close = self.close_handler(cx);
            let _ = window.update(cx, |_, window, cx| {
                window
                    .replace_root(cx, |window, cx| Root::new(features, None, window, cx))
                    .update(cx, |root, cx| {
                        root.set_on_close(on_close);
                        root.skip_opening(cx);
                    });
            });
        }
    }

    /// Adds an account and shows it, to be linked to its phone.
    fn add(&mut self, cx: &mut Context<Self>) {
        let dirs: Vec<_> = self
            .accounts
            .iter()
            .map(|running| running.account.dir.clone())
            .collect();
        let dir = match add_account(&self.data_dir, &dirs) {
            Ok(dir) => dir,
            Err(error) => {
                tracing::error!(%error, "could not add an account");
                return;
            }
        };
        let id = dir.id;
        self.pending.insert(id);
        let account = Account::open(dir, &self.data_dir.join("models"), &self.shared, cx);
        let running = Self::hear(account, cx);
        self.accounts.push(running);
        self.refresh_cards(cx);
        self.switch_to(id, cx);
        self.show(None, cx);
    }

    /// Removes every pending account the window no longer shows
    /// and that still has not linked: a cancelled add leaves no
    /// placeholder icon behind, and its folder is marked to go at
    /// the next start. The one on screen (its pairing code
    /// showing) stays until the user leaves it or it links.
    fn drop_cancelled(&mut self, cx: &mut Context<Self>) {
        let cancelled: Vec<AccountId> = self
            .accounts
            .iter()
            .filter(|running| {
                let id = running.account.dir.id;
                id != self.active
                    && self.pending.contains(&id)
                    && running.account.known_empty()
                    && matches!(
                        running.account.features.session.read(cx).state(),
                        natizap_session::SessionState::AwaitingPairing(_)
                            | natizap_session::SessionState::PairingExpired
                            | natizap_session::SessionState::LoggedOut
                    )
            })
            .map(|running| running.account.dir.id)
            .collect();
        if cancelled.is_empty() {
            return;
        }
        for id in &cancelled {
            self.pending.remove(id);
            if let Some(at) = self
                .accounts
                .iter()
                .position(|running| running.account.dir.id == *id)
            {
                let Running { account, .. } = self.accounts.remove(at);
                tracing::info!(account = id.number(), "cancelled added account removed");
                if let Err(error) = forget_account(&account.dir) {
                    tracing::error!(%error, "could not mark the cancelled account removed");
                }
            }
        }
        self.refresh_cards(cx);
        self.reconcile_mini(cx);
        self.reconcile_ring(cx);
    }

    /// Unlinks account `id` from its phone and deletes its data here.
    fn remove(&mut self, id: AccountId, cx: &mut Context<Self>) {
        if id == AccountId::FIRST {
            return;
        }
        let Some(at) = self
            .accounts
            .iter()
            .position(|running| running.account.dir.id == id)
        else {
            return;
        };
        if self.active == id {
            self.switch_to(AccountId::FIRST, cx);
        }
        let Running { account, .. } = self.accounts.remove(at);
        self.refresh_cards(cx);
        self.reconcile_mini(cx);
        let unlinking = account.features.protocol.read(cx).log_out(cx);
        cx.background_spawn(async move {
            if let Err(error) = unlinking.await {
                tracing::warn!(%error, "the phone keeps listing the account removed");
            }
            if let Err(error) = forget_account(&account.dir) {
                tracing::error!(%error, "could not mark the account removed");
            }
        })
        .detach();
    }

    /// Logs account `id` out at the user's explicit choice: the phone
    /// stops listing this device, the pairing screen comes back, and
    /// the account's data here is marked for deletion at the next
    /// start, as the log-out wording says, its downloaded files
    /// going too only when `delete_downloads` holds. The download
    /// roots and the account's folders in them are kept in the mark
    /// as they are now, so the next start deletes only those
    /// folders there and never has to guess. Linking again in this
    /// run calls the deletion off. A phone unlink on its own never
    /// marks anything, so relinking the same account keeps its
    /// history.
    fn log_out(&mut self, id: AccountId, delete_downloads: bool, cx: &mut Context<Self>) {
        let Some(account) = self
            .accounts
            .iter()
            .find(|running| running.account.dir.id == id)
        else {
            return;
        };
        self.logging_out.insert(id);
        let features = &account.account.features;
        let messages = features.messages.read(cx);
        let mut account_folders = messages.account_download_folders();
        if account_folders.is_empty() {
            // Nothing learned from the connection yet: the number
            // it was last known by still names its folder.
            let phone = features
                .protocol
                .read(cx)
                .me()
                .map(|me| me.phone.as_str().to_owned())
                .or_else(|| account.account.dir.known().phone);
            if let Some(phone) = phone {
                let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
                if !digits.is_empty() {
                    account_folders.push(format!("+{digits}"));
                }
            }
        }
        let choice = LogOutChoice {
            delete_downloads,
            download_folders: messages.download_roots(),
            account_folders,
        };
        if let Err(error) = mark_logged_out(&account.account.dir, &choice) {
            tracing::error!(%error, "could not mark the account logged out");
        }
        // The last account out takes the cloud sign-ins with it:
        // Google and OneDrive must not stay linked for the next
        // account, and restore must not show the old one connected.
        if self
            .accounts
            .iter()
            .all(|running| self.logging_out.contains(&running.account.dir.id))
        {
            let backups = self.shared.backups.clone();
            backups.update(cx, |backups, cx| backups.disconnect_all(cx));
        }
        let unlinking = account.account.features.protocol.read(cx).log_out(cx);
        cx.background_spawn(async move {
            if let Err(error) = unlinking.await {
                tracing::warn!(%error, "the phone keeps listing this device");
            }
        })
        .detach();
        self.refresh_cards(cx);
    }

    /// Serves the agent `natizap mcp` connected through `stream`.
    pub(crate) fn serve_agent(&self, stream: TcpStream, cx: &mut Context<Self>) {
        self.shared
            .mcp
            .update(cx, |server, cx| server.serve(stream, cx));
    }

    /// Shows the main window, opening it if it is closed, then the chat
    /// `with`, if given.
    pub(crate) fn show(&mut self, with: Option<&ChatId>, cx: &mut Context<Self>) {
        if self.main_hidden {
            self.main_hidden = false;
            natizap_ui::log_note("window: shown from tray");
        }
        let shown = self.window.and_then(|window| {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok()
                .map(|()| window)
        });
        let window = match shown {
            Some(window) => window,
            None => match self.open(cx) {
                Ok(window) => window,
                Err(error) => {
                    tracing::error!(?error, "could not open the main window");
                    return;
                }
            },
        };
        if let Some(chat) = with {
            let _ = window.update(cx, |root, _, cx| root.open_notified(chat, cx));
        }
        self.reconcile_mini(cx);
    }

    fn open(&mut self, cx: &mut Context<Self>) -> anyhow::Result<WindowHandle<Root>> {
        let features = self
            .features(self.active)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("the account shown is gone"))?;
        let options = main_window_options(cx);
        let window = cx.open_window(options, |window, cx| {
            cx.new(|cx| Root::new(features, None, window, cx))
        })?;
        self.window = Some(window);
        // Minimizing and restoring both arrive as visibility: hidden
        // while minimized, visible again once restored.
        let shell = cx.weak_entity();
        let closing = cx.weak_entity();
        let on_close = self.close_handler(cx);
        let watched = window.update(cx, |root, window, cx| {
            root.set_on_close(on_close);
            // Alt+F4, the taskbar's Close and the system menu ask the
            // window, not the close button: the same answer, hide to
            // the tray while that choice is on, close when it is off.
            window.on_window_should_close(cx, move |window, cx| {
                let hidden = closing
                    .update(cx, |shell, cx| shell.hide_to_tray(window, cx))
                    .unwrap_or(false);
                if hidden {
                    return false;
                }
                // The warning, when more than one chat is open, answers
                // instead of the close going through.
                !closing
                    .update(cx, |shell, cx| shell.ask_close(cx))
                    .unwrap_or(false)
            });
            let visible = window.visibility().is_visible();
            let watch = window.observe_window_visibility(move |visibility, _, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.main_visible = visibility.is_visible();
                    shell.reconcile_mini(cx);
                });
            });
            (visible, watch)
        });
        if let Ok((visible, watch)) = watched {
            self.main_visible = visible;
            self.main_visibility_watch = Some(watch);
        }
        Ok(window)
    }

    /// Follows the tray choice: on, natizap's icon shows in the tray
    /// and closing the window leaves it running there; off, no icon
    /// shows and closing quits. Turning it off takes the icon out at
    /// once, turning it on puts it back.
    pub(crate) fn start_tray(&mut self, cx: &mut Context<Self>) {
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        cx.observe(&self.shared.keep_running, |shell, _, cx| {
            shell.reconcile_tray(cx);
        })
        .detach();
        self.reconcile_tray(cx);
    }

    /// Shows or removes the tray icon, as the tray choice says.
    fn reconcile_tray(&mut self, cx: &mut Context<Self>) {
        if !self.shared.keep_running.read(cx).keep() {
            // Off: the icon goes now, and a start still on its way
            // is discarded when it lands. Hidden to a tray that is
            // going, natizap quits rather than running unseen.
            if self.main_hidden {
                cx.quit();
            }
            self.tray_generation += 1;
            self.tray_heard.clear();
            if let Some(tray) = self.tray.take() {
                tray.update(cx, |tray, cx| tray.remove(cx));
            }
            return;
        }
        if self.tray.is_some() || self.tray_starting {
            return;
        }
        self.tray_starting = true;
        let generation = self.tray_generation;
        let themes = self.shared.themes.clone();
        let starting = Tray::start(themes.read(cx).theme(), cx);
        cx.spawn(async move |shell, cx| {
            let started = starting.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.tray_starting = false;
                let wanted = generation == shell.tray_generation
                    && shell.shared.keep_running.read(cx).keep();
                let tray = match started {
                    Ok(tray) => tray,
                    Err(error) => {
                        tracing::warn!(%error, "no tray icon; closing the window quits");
                        // Closed already, waiting on a tray that never
                        // came: nothing shows natizap, so it quits
                        // rather than running unseen.
                        if wanted && (shell.window.is_none() || shell.main_hidden) {
                            cx.quit();
                        }
                        if !wanted && shell.shared.keep_running.read(cx).keep() {
                            shell.reconcile_tray(cx);
                        }
                        return;
                    }
                };
                if !wanted || shell.tray.is_some() {
                    tray.update(cx, |tray, cx| tray.remove(cx));
                    // Turned off and on again while this start was on
                    // its way: the choice is on with no icon, so the
                    // current generation starts afresh.
                    if shell.shared.keep_running.read(cx).keep() {
                        shell.reconcile_tray(cx);
                    }
                    return;
                }
                let heard = cx.subscribe(&tray, |shell, _, action: &TrayAction, cx| match action {
                    TrayAction::Open => shell.show(None, cx),
                    TrayAction::Quit => shell.quit_asked(cx),
                });
                let drawn = tray.clone();
                let drawing = cx.subscribe(&themes, move |_, _, ThemeChosen(theme), cx| {
                    drawn.update(cx, |tray, cx| tray.set_theme(*theme, cx));
                });
                shell.tray_heard = vec![heard, drawing];
                shell.tray = Some(tray);
            });
        })
        .detach();
    }

    /// Keeps natizap's icon in the desktop's launcher, and so in the dock,
    /// drawn in the theme in use.
    #[cfg(target_os = "linux")]
    pub(crate) fn start_launcher(
        &self,
        launcher: natizap_launcher::Launcher,
        cx: &mut Context<Self>,
    ) {
        let themes = self.shared.themes.clone();
        launcher.show(themes.read(cx).theme(), cx);
        cx.subscribe(&themes, move |_, _, ThemeChosen(theme), cx| {
            launcher.show(*theme, cx);
        })
        .detach();
    }

    /// What the main window's close button asks: hide to the tray
    /// while that choice is on, close for real when it is off.
    fn close_handler(&self, cx: &mut Context<Self>) -> Rc<dyn Fn(&mut Window, &mut App)> {
        let shell = cx.weak_entity();
        Rc::new(move |window, cx| {
            let hidden = shell
                .update(cx, |shell, cx| shell.hide_to_tray(window, cx))
                .unwrap_or(false);
            if hidden {
                return;
            }
            // More than one chat open: the warning answers in its place, and
            // the window stays until it does.
            if shell
                .update(cx, |shell, cx| shell.ask_close(cx))
                .unwrap_or(false)
            {
                return;
            }
            window.remove_window();
        })
    }

    /// Asks the main window whether to close, when more than one chat is
    /// open there: whether it asked, so the close waits for an answer.
    fn ask_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(main) = self.window else {
            return false;
        };
        main.update(cx, |root, _, cx| root.close_asked(cx))
            .unwrap_or(false)
    }

    /// Quitting was asked from outside the window (the tray's Exit,
    /// Cmd+Q): with more than one chat open in the main window, it
    /// shows and the warning answers first; otherwise natizap quits
    /// at once, as before.
    pub(crate) fn quit_asked(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.window else {
            cx.quit();
            return;
        };
        let asked = main
            .update(cx, |root, _, cx| root.quit_asked(cx))
            .unwrap_or(false);
        if asked {
            self.show(None, cx);
        } else {
            cx.quit();
        }
    }

    /// Hides the main window to the tray instead of destroying it,
    /// so closing is instant and reopening keeps its place and
    /// state; whether it hid. It does not hide where the platform
    /// cannot (only Windows can), with the tray choice off, or with
    /// no tray icon to come back from: then the window closes as
    /// before, and closing quits or leaves natizap in the tray by
    /// the same rules as ever. Hidden counts as away, exactly as
    /// closed to the tray did: the lock's timer runs, notifications
    /// speak again, and arrivals in the open chat stay unread until
    /// the window is back.
    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !cfg!(target_os = "windows")
            || !self.shared.keep_running.read(cx).keep()
            || (self.tray.is_none() && !self.tray_starting)
        {
            return false;
        }
        self.main_hidden = true;
        self.main_visible = false;
        window.hide_window();
        natizap_ui::log_note("window: hidden to tray");
        self.shared
            .lock
            .update(cx, |lock, cx| lock.set_window_active(false, cx));
        if let Some(features) = self.features(self.active) {
            features.notifier.update(cx, |notifier, _| {
                notifier.set_focused(false);
                notifier.set_open(HashSet::new());
            });
            features.chats.read(cx).open(None);
            features
                .messages
                .update(cx, |messages, cx| messages.set_reading(false, cx));
        }
        // Hidden to the tray during a call: the call floats.
        self.reconcile_mini(cx);
        true
    }

    /// The window went: with it, whatever the user was looking at, so
    /// every message notifies again.
    fn window_closed(&mut self, closed: WindowId, cx: &mut Context<Self>) {
        if self
            .ring_reply
            .as_ref()
            .is_some_and(|reply| reply.window.window_id() == closed)
        {
            // Closed by hand, not by the shell: the call rings on,
            // and Message opens a fresh box.
            self.ring_reply = None;
            return;
        }
        if self
            .ring
            .as_ref()
            .is_some_and(|ring| ring.window.window_id() == closed)
        {
            // Closed by hand, not by the shell: the box stays away
            // for this ringing. One the shell closed was already
            // taken, so it never lands here.
            if let Some(ring) = self.ring.take() {
                self.ring_dismissed = Some(ring.ring);
            }
            return;
        }
        if self
            .mini
            .as_ref()
            .is_some_and(|mini| mini.window.window_id() == closed)
        {
            // Closed by hand, not by the shell: the floating call
            // stays away for this call. One the shell closed was
            // already taken, so it never lands here.
            self.mini = None;
            self.mini_dismissed = true;
            return;
        }
        if self.window.map(|window| window.window_id()) != Some(closed) {
            return;
        }
        self.window = None;
        self.main_visible = false;
        self.main_hidden = false;
        self.main_visibility_watch = None;
        // Off, closing quits; on, it leaves natizap in the tray —
        // unless no tray came, when closing quits too, so natizap
        // never runs where nothing shows it. A tray still starting
        // counts: its failure quits then, above.
        if !self.shared.keep_running.read(cx).keep() || (self.tray.is_none() && !self.tray_starting)
        {
            cx.quit();
            return;
        }
        // Closed to the tray is away, for the lock as for a window in the
        // background.
        self.shared
            .lock
            .update(cx, |lock, cx| lock.set_window_active(false, cx));
        if let Some(features) = self.features(self.active) {
            features.notifier.update(cx, |notifier, _| {
                notifier.set_focused(false);
                notifier.set_open(HashSet::new());
            });
        }
        // Closed to the tray during a call: the call floats.
        self.reconcile_mini(cx);
    }
}

/// Tells `desk` where `messages` downloads go and the account's number, as
/// its folder there is named, or nothing while either is not known.
fn tell_download_home(
    messages: &Entity<natizap_messages::MessageLog>,
    protocol: &Entity<natizap_protocol::Protocol>,
    desk: &Entity<CallDesk>,
    cx: &mut App,
) {
    let folder = messages.read(cx).download_folder().map(PathBuf::from);
    let number = protocol.read(cx).me().and_then(|me| {
        let digits: String = me
            .phone
            .as_str()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        (!digits.is_empty()).then(|| format!("+{digits}"))
    });
    let home = folder.zip(number);
    desk.update(cx, |desk, cx| desk.set_download_home(home, cx));
}
