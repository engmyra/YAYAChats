//! natizap running: the features of every account live here for the
//! whole run, and the window shows one account at a time. Closing the
//! main window exits natizap, exactly as the tray's Exit does; the tray
//! icon, while its choice is on, only offers opening or exiting while
//! natizap runs.

mod bubble_card;
mod mini_call;
mod replying;
mod ring_call;

use std::collections::HashSet;
use std::net::TcpStream;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, PathPromptOptions, Subscription, Window, WindowHandle,
    WindowId,
};
use natizap_accounts::{
    AccountAsked, AccountId, LogOutChoice, add_account, clean_temp_previews, delete_downloads_now,
    delete_logged_out_now, forget_account, mark_logged_out,
};
use natizap_backup::{CloudSignedIn, FullBackupDone};
use natizap_calls::{CallDesk, CallRang, RingMessageRequested};
use natizap_chats::ChatList;
use natizap_notifications::{
    BubbleCardRequested, BubbleCardSent, NotificationMarkedRead, NotificationOpened, ReplyRequested,
};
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
    /// deleted at the log out, the rest at the next start) must not
    /// be called off by the still-linked session, only by linking
    /// again afterwards.
    logging_out: HashSet<AccountId>,
    /// A log out waiting for its full backup to finish: the
    /// account and its downloads choice. Nothing is marked or
    /// unlinked until the backup is written and checked.
    pending_logout: Option<(AccountId, bool)>,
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
                    make_backup,
                } => shell.log_out(id, delete_downloads, make_backup, cx),
            },
        )
        .detach();
        // A cloud sign-in ends in the browser: bring the window
        // back to the front (opening it if it was closed).
        cx.subscribe(&shared.backups, |shell, _, _: &CloudSignedIn, cx| {
            shell.show(None, cx);
        })
        .detach();
        // A full backup before log out finished: success lets the
        // log out go ahead, failure cancels it — nothing deleted.
        cx.subscribe(&shared.backups, |shell, _, done: &FullBackupDone, cx| {
            if let Some((id, delete_downloads)) = shell.pending_logout.take() {
                if done.0 {
                    shell.log_out_now(id, delete_downloads, cx);
                } else {
                    tracing::warn!("full backup failed; log out cancelled, nothing deleted");
                }
            }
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
            main_visibility_watch: None,
            mini: None,
            mini_dismissed: false,
            ring: None,
            ring_reply: None,
            ring_dismissed: None,
            logging_out: HashSet::new(),
            pending_logout: None,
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
            // A bubble circle pressed: its mini chat card opens
            // beside the circles and wants its transcript; words
            // from its composer send like a quick reply.
            cx.subscribe(
                &features.notifier,
                move |shell, _, asked: &BubbleCardRequested, cx| {
                    shell.fill_bubble_card(id, asked, cx);
                },
            ),
            cx.subscribe(
                &features.notifier,
                move |shell, _, sent: &BubbleCardSent, cx| {
                    shell.send_bubble_card(id, sent, cx);
                },
            ),
            // A call rings in natizap's window, showing the account called.
            cx.subscribe(&features.desk, move |shell, _, _: &CallRang, cx| {
                shell.switch_to(id, cx);
                if shell.window.is_none() {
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
                let session = features.session.clone();
                move |shell, _, cx| {
                    // Linking again after an explicit log out does
                    // not call its deletion off: the user chose it,
                    // was asked about a full backup first, and the
                    // stores clear on pairing with no `.bak` copy.
                    // The marker is consumed once both stores are
                    // cleared, so the new account survives the
                    // next start. A phone unlink alone leaves no
                    // marker, so its history stays.
                    if !session.read(cx).is_linked() {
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
            natizap_ui::window_update!(window, cx, |_, window, cx| {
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
    /// the account's data here is deleted at the log out itself —
    /// whatever a still-open store keeps locked goes at the restart
    /// that follows when no linked account remains, before any store
    /// opens — its downloaded files going too only when
    /// `delete_downloads` holds. The download
    /// roots and the account's folders in them are kept in the mark
    /// as they are now, so the next start deletes only those
    /// folders there and never has to guess. Linking again in this
    /// run does not call the deletion off: the stores clear on
    /// pairing with no `.bak` copy, and the marker is consumed
    /// once both are cleared. A phone unlink on its own never
    /// marks anything, so relinking the same account keeps its
    /// history. With `make_backup`, a full backup into a folder
    /// the user picks runs first and the log out waits for it;
    /// without it, no backup is made at all.
    fn log_out(
        &mut self,
        id: AccountId,
        delete_downloads: bool,
        make_backup: bool,
        cx: &mut Context<Self>,
    ) {
        if !make_backup {
            // No backup asked for: none is made, and no `.bak`
            // copy is left behind either.
            self.log_out_now(id, delete_downloads, cx);
            return;
        }
        if self.pending_logout.is_some() {
            tracing::warn!("a log out already waits for its backup");
            return;
        }
        // Full backup first: the user picks the folder, progress
        // shows on the Backups page, and the log out waits for
        // `FullBackupDone`. Cancelling the folder, or a backup
        // that cannot start (busy, no key/password), cancels the
        // log out: nothing is marked, unlinked or deleted.
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Full backup folder".into()),
        });
        cx.spawn(async move |shell, cx| {
            let folder = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => {
                    tracing::info!("backup folder not picked; log out cancelled");
                    return;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for a backup folder; log out cancelled");
                    return;
                }
            };
            let _ = shell.update(cx, |shell, cx| {
                let backups = shell.shared.backups.clone();
                let started = backups.update(cx, |backups, cx| backups.back_up_full_to(folder, cx));
                if started {
                    shell.pending_logout = Some((id, delete_downloads));
                    shell.show_backup_progress(cx);
                } else {
                    tracing::warn!(
                        "full backup could not start; log out cancelled, nothing deleted"
                    );
                    shell.show_backup_progress(cx);
                }
            });
        })
        .detach();
    }

    /// Opens the main window on the Backups page, where a running
    /// backup's progress shows.
    fn show_backup_progress(&mut self, cx: &mut Context<Self>) {
        self.show(None, cx);
        if let Some(window) = self.window {
            natizap_ui::window_update!(window, cx, |root, _, cx| root.open_backup_settings(cx));
        }
    }

    fn log_out_now(&mut self, id: AccountId, delete_downloads: bool, cx: &mut Context<Self>) {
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
            downloads_deleted: false,
        };
        if let Err(error) = mark_logged_out(&account.account.dir, &choice) {
            tracing::error!(%error, "could not mark the account logged out");
        }
        // The last account out takes the cloud sign-ins with it:
        // Google and OneDrive must not stay linked for the next
        // account, and restore must not show the old one connected.
        let last = self
            .accounts
            .iter()
            .all(|running| self.logging_out.contains(&running.account.dir.id));
        if last {
            let backups = self.shared.backups.clone();
            backups.update(cx, |backups, cx| backups.disconnect_all(cx));
        }
        let unlinking = account.account.features.protocol.read(cx).log_out(cx);
        let dir = account.account.dir.clone();
        let first = id == AccountId::FIRST;
        if last {
            // From this moment the window must not offer relinking
            // over the chats while the deletion runs; the dialog
            // below is the only way on, as before.
            if let Some(window) = self.window {
                natizap_ui::window_update!(window, cx, |root, _, cx| root.mark_logging_out(cx));
            }
            // No linked account remains: unlink, delete the
            // downloaded files if asked and every privacy file
            // that is not locked, then ask restart-or-close —
            // no Later, so a relink or a new account cannot mix
            // with what the still-open stores kept locked.
            // Restart's start deletes the rest before any store
            // opens and the pairing screen comes back clean;
            // Close exits and that deletion happens next open.
            // The marker is the fallback either way.
            cx.spawn(async move |shell, cx| {
                if let Err(error) = unlinking.await {
                    tracing::warn!(%error, "the phone keeps listing this device");
                }
                cx.background_spawn(async move {
                    delete_downloads_now(&dir, &choice);
                    delete_logged_out_now(&dir, first);
                    clean_temp_previews();
                })
                .await;
                let _ = shell.update(cx, |shell, cx| {
                    shell.show(None, cx);
                    if let Some(window) = shell.window {
                        natizap_ui::window_update!(window, cx, |root, _, cx| {
                            root.ask_logout_restart(cx);
                        });
                    }
                });
            })
            .detach();
        } else {
            // Other accounts stay linked and running: the window
            // leaves this account, its running features are
            // dropped so its stores can close, and the deletion
            // is tried at once and once more a beat later, when
            // the dropped stores have let go. Whatever is still
            // locked keeps its marker for the next start; the
            // other accounts are never restarted for this.
            if self.active == id
                && let Some(other) = self
                    .accounts
                    .iter()
                    .map(|running| running.account.dir.id)
                    .find(|other| *other != id)
            {
                self.switch_to(other, cx);
            }
            if let Some(at) = self
                .accounts
                .iter()
                .position(|running| running.account.dir.id == id)
            {
                self.accounts.remove(at);
            }
            self.logging_out.remove(&id);
            self.pending.remove(&id);
            self.reconcile_mini(cx);
            self.reconcile_ring(cx);
            cx.background_spawn(async move {
                if let Err(error) = unlinking.await {
                    tracing::warn!(%error, "the phone keeps listing this device");
                }
                delete_downloads_now(&dir, &choice);
                clean_temp_previews();
                if !delete_logged_out_now(&dir, first) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    delete_logged_out_now(&dir, first);
                }
            })
            .detach();
        }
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
            natizap_ui::window_update!(window, cx, |root, _, cx| root.open_notified(chat, cx));
        }
        // Shown now, whatever the visibility observer has yet to
        // report: the mini call window must not stay up over a
        // window the tray just brought back.
        self.main_visible = true;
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
            // window, not the close button: the same answer as the
            // close button — hiding to the tray while its icon shows,
            // exiting otherwise. The window itself never closes here:
            // hiding or quitting takes it, and the warning, when more
            // than one chat is open and quitting, answers first instead.
            window.on_window_should_close(cx, move |_, cx| {
                let _ = closing.update(cx, |shell, cx| shell.close_asked(cx));
                false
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
    /// while it runs and closing the window hides it there; off, no
    /// icon shows and closing exits. Turning it off takes the icon
    /// out at once, turning it on puts it back.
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
            // is discarded when it lands.
            self.tray_generation += 1;
            self.tray_heard.clear();
            if let Some(tray) = self.tray.take() {
                tray.update(cx, |tray, cx| tray.remove(cx));
            }
            // A window hidden in the tray has no icon to come back
            // from once the tray is off: it shows again instead of
            // running unseen.
            if self.window.is_some() && !self.main_visible {
                self.show(None, cx);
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
                        tracing::warn!(%error, "no tray icon");
                        // Closed already, waiting on a tray that never
                        // came: nothing shows natizap, so it quits
                        // rather than running unseen.
                        if wanted && shell.window.is_none() {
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

    /// What the main window's close button asks: hiding to the tray
    /// while its icon shows, exiting otherwise, warning first when
    /// more than one chat is open and exiting.
    fn close_handler(&self, cx: &mut Context<Self>) -> Rc<dyn Fn(&mut Window, &mut App)> {
        let shell = cx.weak_entity();
        Rc::new(move |_, cx| {
            let _ = shell.update(cx, |shell, cx| shell.close_asked(cx));
        })
    }

    /// Closing the main window was asked (its close button, Alt+F4,
    /// the taskbar's Close): with the tray on and its icon showing,
    /// the window hides there and natizap keeps running — messages,
    /// notifications and downloads carry on, and the tray icon, a
    /// notification or launching again brings the window back as it
    /// was. No warning: nothing closes. With the tray off, or its
    /// icon not showing (still starting, or it failed), closing
    /// exits exactly as before, so the window never hides with no
    /// icon to restore it from. The tray's own Exit always quits.
    pub(crate) fn close_asked(&mut self, cx: &mut Context<Self>) {
        // Deferred, as quitting is: the ask arrives inside the main
        // window's own update, where asking that window nested fails.
        let shell = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.close_asked_now(cx));
        });
    }

    fn close_asked_now(&mut self, cx: &mut Context<Self>) {
        if self.shared.keep_running.read(cx).keep() && self.tray.is_some() {
            if let Some(window) = self.window {
                natizap_ui::window_update!(window, cx, |_, window, _| window.hide_window());
                self.main_visible = false;
                self.reconcile_mini(cx);
                return;
            }
        }
        self.quit_asked_now(cx);
    }

    /// Quitting was asked from outside the window (the tray's Exit,
    /// Cmd+Q): with more than one chat open in the main window, it
    /// shows and the warning answers first; otherwise natizap quits
    /// at once, as before.
    pub(crate) fn quit_asked(&mut self, cx: &mut Context<Self>) {
        // Deferred to the end of the effect cycle, always: the close
        // button's click and the should-close answer both arrive
        // inside the main window's own update, where gpui has taken
        // that window out of its map, so asking its root nested
        // fails "window not found" — and that failure used to read
        // as "no warning", quitting direct however many chats were
        // open. Deferred, the window is back and the root answers.
        let shell = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.quit_asked_now(cx));
        });
    }

    fn quit_asked_now(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.window else {
            cx.quit();
            return;
        };
        // Chats open in their own windows close with the app too:
        // count them, so main plus one chat window still asks.
        let extra: usize = cx
            .windows()
            .into_iter()
            .filter(|window| window.window_id() != main.window_id())
            .filter_map(|window| window.downcast::<Root>())
            .filter_map(|window| {
                window
                    .update(cx, |root, _, cx| root.open_chat_count(cx))
                    .ok()
            })
            .sum();
        // A failed ask is never a "no warning": the window is gone
        // or still leased, and quitting on that guess is what closed
        // direct over open chats. A gone window quits through
        // `window_closed`; a leased one asks again next close.
        let asked = match main.update(cx, |root, _, cx| root.quit_asked_extra(extra, cx)) {
            Ok(asked) => asked,
            Err(error) => {
                tracing::warn!(%error, "close asked: main window did not answer, not quitting");
                return;
            }
        };
        if asked {
            self.show(None, cx);
        } else if !self
            .shared
            .updater
            .update(cx, |updater, cx| updater.install_on_close(cx))
        {
            // No warning owed and no update installing: quit as usual.
            // install_on_close quitting itself, or staying open with
            // the Download offer after a failed install, is its answer.
            cx.quit();
        }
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
        self.main_visibility_watch = None;
        // The main window went without quitting first (the close
        // button and Alt+F4 hide or quit before it can): closing it
        // exits natizap, never leaves it running in the tray unseen.
        cx.quit();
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
