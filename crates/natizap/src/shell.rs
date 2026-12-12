//! natizap running, with or without its window: the features of every
//! account live here for the whole run, so closing the window to the tray
//! keeps each connection and its notifications going, and the window
//! opens again on the same state. The window shows one account at a time.

mod mini_call;
mod replying;

use std::collections::{HashMap, HashSet};
use std::net::TcpStream;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, AppContext as _, Context, Entity, Subscription, WindowHandle, WindowId};
use natizap_accounts::{AccountAsked, AccountId, add_account, forget_account};
use natizap_calls::{CallDesk, CallRang, RecordingAnnounced};
use natizap_channels::StoredAction;
use natizap_chats::ChatList;
use natizap_messages::{
    GlobalChannelAction, GlobalMediaAccount, GlobalMediaChannel, GlobalMediaChat,
};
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
    /// The tray icon, once it shows.
    tray: Option<Entity<Tray>>,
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
    /// Each account's channels' kept posts as the all-chats media
    /// browser shows them, read again when that account's channels
    /// change rather than on every chat change.
    media_channels: HashMap<AccountId, Vec<GlobalMediaChannel>>,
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
                AccountAsked::LoggedOut(id) => shell.log_out(id, cx),
            },
        )
        .detach();
        let shell = cx.weak_entity();
        cx.on_window_closed(move |cx, closed| {
            let _ = shell.update(cx, |shell, cx| shell.window_closed(closed, cx));
        })
        .detach();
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
            reply: None,
            main_visible: false,
            main_visibility_watch: None,
            mini: None,
            mini_dismissed: false,
            media_channels: HashMap::new(),
        };
        shell.refresh_cards(cx);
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
                if shell.window.is_none() {
                    shell.show(None, cx);
                }
            }),
            // The floating call follows the call: answered while the
            // window is away it floats, ended it goes.
            cx.observe(&features.desk, |shell, _, cx| shell.reconcile_mini(cx)),
            // A recording tells the other end through the messages,
            // so it shows in their chat like anything sent here.
            cx.subscribe(&features.desk, {
                let messages = features.messages.clone();
                move |_, _, announced: &RecordingAnnounced, cx| {
                    messages.update(cx, |log, cx| {
                        log.send_to(announced.chat.clone(), announced.text.clone(), cx)
                            .detach();
                    });
                }
            }),
            // Recordings land beside the downloads: the desk is
            // told the download folder and the account's number
            // whenever either changes.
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
            cx.observe(&features.channels, move |shell, _, cx| {
                shell.media_channels.remove(&id);
                shell.refresh_media(cx);
            }),
            cx.observe(&features.protocol, |shell, _, cx| shell.refresh_cards(cx)),
            cx.observe(&features.session, |shell, _, cx| shell.refresh_cards(cx)),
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
        let cards: Vec<_> = self
            .accounts
            .iter_mut()
            .map(|running| running.account.card(cx))
            .collect();
        // With more than one account, each one's notifications say
        // which account they are for.
        let many = cards.len() > 1;
        for (running, card) in self.accounts.iter().zip(&cards) {
            let label = many.then(|| card.title("Account"));
            running
                .account
                .features
                .notifier
                .update(cx, |notifier, _| notifier.set_account(label));
        }
        self.shared
            .accounts
            .update(cx, |book, cx| book.set_cards(cards, cx));
        self.refresh_media(cx);
    }

    /// Keeps every account as the all-chats media browser reads it:
    /// its name and number, its chats (archived ones marked, locked
    /// ones left out altogether) and its channels' kept posts.
    fn refresh_media(&mut self, cx: &mut App) {
        let cards: HashMap<AccountId, (gpui::SharedString, gpui::SharedString)> = self
            .shared
            .accounts
            .read(cx)
            .cards()
            .iter()
            .map(|card| {
                (
                    card.id,
                    (
                        card.title("Account"),
                        card.phone.clone().unwrap_or_default(),
                    ),
                )
            })
            .collect();
        let mut accounts = Vec::new();
        for running in &self.accounts {
            let id = running.account.dir.id;
            let features = &running.account.features;
            let channels = self
                .media_channels
                .entry(id)
                .or_insert_with(|| channel_items(&features.channels, cx))
                .clone();
            let chats = features.chats.read(cx);
            let mut rows: Vec<GlobalMediaChat> = Vec::new();
            for (list, archived) in [
                (chats.rows(), false),
                (chats.archived(), true),
                (chats.snoozed(), false),
            ] {
                for row in list.iter() {
                    // Only chats already in the chat list, never the
                    // whole address book; locked chats stay out.
                    if row.locked || !row.id.is_conversation() {
                        continue;
                    }
                    if rows
                        .iter()
                        .any(|known| known.id == row.id || known.addresses.contains(&row.id))
                    {
                        continue;
                    }
                    rows.push(GlobalMediaChat {
                        group: row.id.is_group(),
                        active_at: row.sent_at.unwrap_or(0),
                        id: row.id.clone(),
                        addresses: row.addresses.to_vec(),
                        title: row.title.clone(),
                        archived,
                        blurred: row.blurred,
                    });
                }
            }
            let (name, number) = cards.get(&id).cloned().unwrap_or_default();
            accounts.push(GlobalMediaAccount {
                id: id.number(),
                name,
                number,
                log: features.messages.clone(),
                chats: rows,
                excluded: chats.locked_addresses().into_iter().collect(),
                channels,
            });
        }
        *self.shared.media_accounts.borrow_mut() = accounts;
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
        if let Some(window) = self.window {
            let _ = window.update(cx, |_, window, cx| {
                let root = window.replace_root(cx, |window, cx| Root::new(features, window, cx));
                root.update(cx, |root, cx| root.skip_opening(cx));
                let _ = root.update(cx, |root, cx| {
                    root.apply_pending_media(window, cx);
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
        let account = Account::open(dir, &self.data_dir.join("models"), &self.shared, cx);
        let running = Self::hear(account, cx);
        self.accounts.push(running);
        self.refresh_cards(cx);
        self.switch_to(id, cx);
        self.show(None, cx);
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
        self.media_channels.remove(&id);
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

    /// Logs account `id` out: the phone stops listing this device, the
    /// pairing screen comes back, and the data here stays for the next
    /// link.
    fn log_out(&mut self, id: AccountId, cx: &mut Context<Self>) {
        let Some(account) = self
            .accounts
            .iter()
            .find(|running| running.account.dir.id == id)
        else {
            return;
        };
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
            cx.new(|cx| Root::new(features, window, cx))
        })?;
        self.window = Some(window);
        // Minimizing and restoring both arrive as visibility: hidden
        // while minimized, visible again once restored.
        let shell = cx.weak_entity();
        let watched = window.update(cx, |_, window, _| {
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

    /// Puts natizap in the tray: from then on, closing the window leaves
    /// natizap running there. Without a tray, closing still quits, so
    /// natizap never runs where nothing shows it.
    pub(crate) fn start_tray(&self, cx: &mut Context<Self>) {
        let themes = self.shared.themes.clone();
        let starting = Tray::start(themes.read(cx).theme(), cx);
        cx.spawn(async move |shell, cx| {
            let tray = match starting.await {
                Ok(tray) => tray,
                Err(error) => {
                    tracing::warn!(%error, "no tray icon; closing the window quits");
                    return;
                }
            };
            let _ = shell.update(cx, |shell, cx| {
                cx.subscribe(&tray, |shell, _, action: &TrayAction, cx| match action {
                    TrayAction::Open => shell.show(None, cx),
                    TrayAction::Quit => cx.quit(),
                })
                .detach();
                let drawn = tray.clone();
                cx.subscribe(&themes, move |_, _, ThemeChosen(theme), cx| {
                    drawn.update(cx, |tray, cx| tray.set_theme(*theme, cx));
                })
                .detach();
                cx.set_quit_mode(gpui::QuitMode::Explicit);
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

    /// The window went: with it, whatever the user was looking at, so
    /// every message notifies again.
    fn window_closed(&mut self, closed: WindowId, cx: &mut Context<Self>) {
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
        if !self.shared.keep_running.read(cx).keep() {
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

/// Tells `desk` where `messages` downloads go and the account's
/// number, as its folder there is named, or nothing while either is
/// not known.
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

/// An account's channels' kept posts as the all-chats media browser
/// shows them, each acting through its channel book.
fn channel_items(
    book: &Entity<natizap_channels::ChannelBook>,
    cx: &App,
) -> Vec<GlobalMediaChannel> {
    book.read(cx)
        .stored_posts()
        .into_iter()
        .map(|post| {
            let (book, channel, server_id) = (book.clone(), post.channel.clone(), post.server_id);
            GlobalMediaChannel {
                channel: post.channel,
                name: post.channel_name.into(),
                server_id: post.server_id,
                sent_at: post.sent_at,
                kind: post.kind,
                text: post.text,
                media: post.media,
                file: post.file,
                act: Rc::new(move |action, cx| {
                    let action = match action {
                        GlobalChannelAction::Download => StoredAction::Download,
                        GlobalChannelAction::Open => StoredAction::Open,
                        GlobalChannelAction::ShowInFolder => StoredAction::ShowInFolder,
                        GlobalChannelAction::SaveAs(dest) => StoredAction::SaveAs(dest),
                        GlobalChannelAction::CopyImage => StoredAction::CopyImage,
                    };
                    book.update(cx, |book, cx| {
                        book.act_on_stored(&channel, server_id, action, cx);
                    });
                }),
            }
        })
        .collect()
}
