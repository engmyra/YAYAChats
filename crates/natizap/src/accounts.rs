//! The accounts natizap runs at once: each one's features, built from its
//! own folder, and what all of them share.

use std::path::Path;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use natizap_accounts::{AccountBook, AccountCard, AccountDir, Known};
use natizap_backup::Backups;
use natizap_calls::{CallDesk, RecordingAnnounced};
use natizap_calendar::ScheduledCallDue;
use natizap_channels::ChannelBook;
use natizap_chats::{ChatList, FollowUpDue};
use natizap_contacts::GroupsInCommon;
use natizap_groups::CommunityBook;
use natizap_layout::Layout;
use natizap_lock::AppLock;
use natizap_mcp::McpServer;
use natizap_messages::{ArchivedHold, ReminderDue, TaskRequested, TopicBook};
use natizap_notifications::{Focus, JoinedNoticeAction, Notifier};
use natizap_profiles::ProfilePictures;
use natizap_session::SessionState;
use natizap_spelling::Spelling;
use natizap_tasks::{NewTask, TaskBook, TaskDue};
use natizap_themes::ThemeBook;
use natizap_tray::KeepRunning;
use natizap_ui::HotkeyGroup;
use natizap_update::Updater;

use crate::root::Features;
use crate::stores::Stores;

/// What every account's window shows alike: natizap's own settings and
/// services, kept in its data folder rather than in an account's.
#[derive(Clone)]
pub(crate) struct Shared {
    /// Every keyboard shortcut, as bound and as the shortcuts sheet lists
    /// them.
    pub(crate) hotkeys: Rc<[HotkeyGroup]>,
    pub(crate) updater: Entity<Updater>,
    pub(crate) themes: Entity<ThemeBook>,
    /// Serves AI agents the first account.
    pub(crate) mcp: Entity<McpServer>,
    pub(crate) backups: Entity<Backups>,
    pub(crate) accounts: Entity<AccountBook>,
    /// The dictionaries every account's composer is checked with.
    pub(crate) spelling: Entity<Spelling>,
    /// The password natizap and the locked chats are kept behind.
    pub(crate) lock: Entity<AppLock>,
    /// Do Not Disturb, for every account alike.
    pub(crate) focus: Entity<Focus>,
    /// The sizes the user gave the window's parts.
    pub(crate) layout: Entity<Layout>,
    /// Whether natizap's icon shows in the tray while it runs.
    pub(crate) keep_running: Entity<KeepRunning>,
    /// The hold on automatic downloads in archived chats, every
    /// account alike.
    pub(crate) archived_hold: Entity<ArchivedHold>,
}

/// One account natizap runs: its folder and its features.
#[derive(Clone)]
pub(crate) struct Account {
    pub(crate) dir: AccountDir,
    pub(crate) features: Features,
    /// What it was last known as, as kept in its folder.
    known: Known,
}

impl Account {
    /// Opens the account kept in `dir`, links it to its phone and builds
    /// its features; the speech model is read from `models`.
    pub(crate) fn open(dir: AccountDir, models: &Path, shared: &Shared, cx: &mut App) -> Self {
        let path = &dir.path;
        let Stores {
            protocol,
            session,
            chats,
            messages,
            stickers,
            status,
            calls,
            calendar,
        } = Stores::new(
            path,
            models,
            shared.archived_hold.clone(),
            dir.known().name,
            dir.known().phone,
            cx,
        );
        let pictures =
            cx.new(|cx| ProfilePictures::new(protocol.clone(), path.join("avatars"), cx));
        let notifier = cx.new(|cx| Notifier::new(&protocol, path.join("notifications.conf"), cx));
        notifier.update(cx, |notifier, cx| {
            notifier.set_pictures(pictures.clone(), cx)
        });
        // Built here, not in Stores: headless runs Stores alone, and a
        // task clock there would mark reminders rung with nobody to ring.
        let tasks = cx.new(|cx| TaskBook::new(path.join("tasks.db"), cx));
        let topics = cx.new(|_| TopicBook::new(path.join("messages.db")));
        // A reminder rings with the window closed too.
        let reminding = notifier.clone();
        cx.subscribe(&messages, move |_, due: &ReminderDue, cx| {
            reminding.update(cx, |notifier, cx| {
                notifier.remind(&due.chat, &due.summary, cx);
            });
        })
        .detach();
        // A follow-up rings with the window closed too, through the
        // same desktop notification a reminder uses.
        let following_up = notifier.clone();
        cx.subscribe(&chats, move |_, due: &FollowUpDue, cx| {
            following_up.update(cx, |notifier, cx| {
                notifier.remind(&due.chat, &due.summary, cx);
            });
        })
        .detach();
        // A task rings at its due time with the window closed too.
        let tasking = notifier.clone();
        cx.subscribe(&tasks, move |_, due: &TaskDue, cx| {
            tasking.update(cx, |notifier, cx| {
                notifier.remind_task(due.chat.as_ref(), &due.summary, cx);
            });
        })
        .detach();
        // A scheduled call on the calendar rings at its start
        // (fix403), window closed or in the tray too; the Join
        // prompt itself shows in the window.
        let scheduled = notifier.clone();
        cx.subscribe(&calendar, move |_, due: &ScheduledCallDue, cx| {
            let summary = format!("Scheduled call: {}", due.title);
            scheduled.update(cx, |notifier, cx| match &due.chat {
                Some(chat) => notifier.remind_scheduled(chat, &summary, cx),
                None => notifier.remind_task(None, &summary, cx),
            });
        })
        .detach();
        // A message made into a task lands in this account's tasks,
        // linked back to its chat.
        let tasking_book = tasks.clone();
        cx.subscribe(&messages, move |_, asked: &TaskRequested, cx| {
            tasking_book.update(cx, |book, cx| {
                book.add(
                    NewTask {
                        title: asked.title.clone(),
                        chat: Some(asked.chat.clone()),
                        message_id: Some(asked.message_id.clone()),
                        ..NewTask::default()
                    },
                    cx,
                );
            });
        })
        .detach();
        guard_locked_chats(&shared.lock, &chats, &notifier, cx);
        let channels = cx.new(|cx| {
            ChannelBook::new(
                protocol.clone(),
                path,
                dir.known().name,
                dir.known().phone,
                cx,
            )
        });
        let communities =
            cx.new(|cx| CommunityBook::new(protocol.clone(), &path.join("communities.db"), cx));
        let groups_in_common = cx.new(|cx| GroupsInCommon::new(&protocol, cx));
        let desk = cx.new(|cx| {
            CallDesk::new(
                protocol.clone(),
                calls.clone(),
                path.join("calls.conf"),
                models,
                cx,
            )
        });
        hush_while_focused(&shared.focus, &chats, &notifier, &desk, cx);
        // fix435: Join now / Snooze / Cancel pressed on the
        // system notification that somebody joined an
        // approval-off meeting reaches this account's desk;
        // other accounts' desks hold no such notice and
        // ignore it.
        let joined_desk = desk.clone();
        cx.subscribe(&notifier, move |_, pressed: &JoinedNoticeAction, cx| {
            let (user, action) = (pressed.user.clone(), pressed.action.clone());
            joined_desk.update(cx, |desk, cx| {
                desk.joined_notice_action(&user, action.as_deref(), cx);
            });
        })
        .detach();
        // A recording that starts tells the other end in their chat,
        // when that choice is on: the desk announces, the messages
        // send it as an ordinary message from here. Subscribed once
        // per account, here, so a second window never sends it twice
        // and it goes even with no window open.
        let announcing = messages.clone();
        cx.subscribe(&desk, move |_, announced: &RecordingAnnounced, cx| {
            let (chat, text) = (announced.chat.clone(), announced.text.clone());
            let sending = announcing.update(cx, |log, cx| log.send_to(chat, text, cx));
            cx.spawn(async move |_| {
                if let Err(error) = sending.await {
                    tracing::warn!(%error, "the recording announcement could not be sent");
                }
            })
            .detach();
        })
        .detach();
        // Every group change this account hears about, from here on,
        // whether a window is open or not.
        let group_notices =
            cx.new(|cx| crate::group_notes::GroupNotices::new(&protocol, &chats, &messages, cx));
        let features = Features {
            shared: shared.clone(),
            session,
            chats,
            messages,
            group_notices,
            pictures,
            protocol,
            notifier,
            stickers,
            status,
            calls,
            calendar,
            tasks,
            topics,
            channels,
            communities,
            groups_in_common,
            desk,
        };
        let known = dir.known();
        Self {
            dir,
            features,
            known,
        }
    }

    /// Whether nothing was ever known of it: added but never
    /// linked, so it has no name or number to show.
    pub(crate) fn known_empty(&self) -> bool {
        self.known.name.is_none() && self.known.phone.is_none()
    }

    /// The account as the rail and the settings show it.
    pub(crate) fn card(&mut self, cx: &mut App) -> AccountCard {
        let features = &self.features;
        let me = features.protocol.read(cx).me();
        let picture = me.as_ref().and_then(|me| {
            features
                .pictures
                .update(cx, |pictures, cx| pictures.picture(&me.phone, cx))
        });
        let chats = features.chats.read(cx);
        let unread = chats
            .rows()
            .iter()
            .filter(|row| !row.muted && (row.unread > 0 || row.marked_unread))
            .count();
        let known = match &me {
            Some(me) => {
                let known = Known {
                    name: me.name.clone(),
                    phone: Some(
                        me.phone
                            .phone_number()
                            .unwrap_or_else(|| me.phone.as_str().to_owned()),
                    ),
                };
                if known != self.known {
                    if let Err(error) = self.dir.remember(&known) {
                        tracing::warn!(%error, "could not remember what the account is called");
                    }
                    self.known = known.clone();
                }
                known
            }
            // Offline: named as when last connected.
            None => self.known.clone(),
        };
        AccountCard {
            id: self.dir.id,
            name: known.name.map(Into::into),
            phone: known.phone.map(Into::into),
            picture,
            unread: u32::try_from(unread).unwrap_or(u32::MAX),
            unlinked: matches!(
                features.session.read(cx).state(),
                SessionState::AwaitingPairing(_)
                    | SessionState::PairingExpired
                    | SessionState::LoggedOut
            ),
        }
    }
}

/// Keeps `notifier` from saying who wrote or what in locked chats, and in
/// any while natizap is locked, window or not; and unlocks the chats once
/// no password guards them.
fn guard_locked_chats(
    lock: &Entity<AppLock>,
    chats: &Entity<ChatList>,
    notifier: &Entity<Notifier>,
    cx: &mut App,
) {
    let guard = {
        let (lock, chats, notifier) = (lock.clone(), chats.clone(), notifier.clone());
        move |cx: &mut App| {
            let (set, locked) = (lock.read(cx).is_set(), lock.read(cx).is_locked());
            let list = chats.read(cx);
            if !set && !list.locked().is_empty() {
                list.unlock_all();
            }
            let hidden = list.locked_addresses();
            notifier.update(cx, |notifier, cx| {
                notifier.set_hidden(hidden, cx);
                notifier.set_private(locked, cx);
            });
        }
    };
    let on_lock = guard.clone();
    cx.observe(lock, move |_, cx| on_lock(cx)).detach();
    cx.observe(chats, move |_, cx| guard(cx)).detach();
}

/// Keeps `notifier` and `desk` quiet while Do Not Disturb holds, but for
/// the chats let through, by every address they go by; window or not.
fn hush_while_focused(
    focus: &Entity<Focus>,
    chats: &Entity<ChatList>,
    notifier: &Entity<Notifier>,
    desk: &Entity<CallDesk>,
    cx: &mut App,
) {
    let hush = {
        let (focus, chats, notifier, desk) =
            (focus.clone(), chats.clone(), notifier.clone(), desk.clone());
        move |cx: &mut App| {
            let allowed = focus
                .read(cx)
                .hush()
                .map(|allowed| chats.read(cx).addresses_of(&allowed));
            notifier.update(cx, |notifier, _| notifier.set_hushed(allowed.clone()));
            desk.update(cx, |desk, cx| desk.set_hushed(allowed, cx));
        }
    };
    hush(cx);
    let on_focus = hush.clone();
    cx.observe(focus, move |_, cx| on_focus(cx)).detach();
    cx.observe(chats, move |_, cx| hush(cx)).detach();
}
