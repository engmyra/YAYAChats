use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, MouseButton, NavigationDirection, Role,
    SharedString, Window, WindowHandle, div, rgb,
};
use natizap_backup::BackupSettings;
use natizap_calendar::{Calendar, ScheduledCallDue};
use natizap_calls::{CallDesk, CallLog, CallWindow};
use natizap_channels::ChannelBook;
use natizap_chats::{
    AllMediaRequested, ChatHovered, ChatList, ChatListView, ChatOpenedBeside, ChatOpenedInTab,
    ChatOpenedInWindow, ChatPicker, ChatRow, ChatSelected, ChatSwitcher, ChatsPicked,
    ContactAddRequested, EarlierRequested, FilesDroppedOnChat, HideChatsRequested,
    NewChatRequested, PickerDismissed, RecoverEntireRequested, RecoverRequested,
    SyncTodayRequested,
};
use natizap_contacts::{GroupsInCommon, OwnProfile, ProfilePanel};
use natizap_groups::CommunityBook;
use natizap_mcp::AgentActivity;
use natizap_messages::{
    ChatDownloadRule, ConversationView, FileSendRequested, ForwardRequested, MessageLog,
};
use natizap_notifications::{FocusBadge, Notifier};
use natizap_profiles::ProfilePictures;
use natizap_protocol::{ChatId, PersonName, Protocol};
use natizap_session::{PairingView, Session, SessionState};
use natizap_status::{StatusBook, StatusComposer, StatusViewer};
use natizap_stickers::StickerShelf;
use natizap_messages::TopicBook;
use natizap_tasks::TaskBook;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    AlertDialog, ButtonVariant, CommandPalette, SettingsWindow, bare_window_frame, fill,
    title_strip_closing, window_buttons_room,
};

use crate::accounts::Shared;
use crate::history::History;
use arrangement::Arrangement;
use brand::connection_note;
use calls::CallViews;
use layout::under_strip;
use locking::LockViews;
use natizap_layout::Part;
use opening::Opening;
use panes::{Panes, Spaces, Wiring, open_chat};
pub(crate) use places::Place;
use places::PlaceViews;

mod accounts;
mod agents;
mod arrangement;
mod brand;
mod calendar;
mod calls;
mod channels;
mod communities;
mod extras;
mod focus;
mod groups;
mod home;
mod keys;
mod layout;
mod list_menu;
mod locking;
mod notify;
mod opening;
mod panes;
mod places;
mod profiles;
mod rail;
mod search;
mod status;
mod stickers;
mod tasks;
mod topics;
mod whatsapp_link;

/// The features the main window shows, built by `main` once for the whole
/// run: they outlive the window, which comes and goes.
#[derive(Clone)]
pub(crate) struct Features {
    /// What every account's window shows alike.
    pub(crate) shared: Shared,
    pub(crate) session: Entity<Session>,
    pub(crate) chats: Entity<ChatList>,
    pub(crate) messages: Entity<MessageLog>,
    /// This account's group changes, followed with no window open.
    pub(crate) group_notices: Entity<crate::group_notes::GroupNotices>,
    pub(crate) pictures: Entity<ProfilePictures>,
    pub(crate) protocol: Entity<Protocol>,
    pub(crate) notifier: Entity<Notifier>,
    pub(crate) stickers: Entity<StickerShelf>,
    pub(crate) status: Entity<StatusBook>,
    pub(crate) calls: Entity<CallLog>,
    pub(crate) calendar: Entity<Calendar>,
    pub(crate) tasks: Entity<TaskBook>,
    pub(crate) topics: Entity<TopicBook>,
    pub(crate) channels: Entity<ChannelBook>,
    pub(crate) communities: Entity<CommunityBook>,
    pub(crate) groups_in_common: Entity<GroupsInCommon>,
    pub(crate) desk: Entity<CallDesk>,
}

/// The main window's content: the pairing screen until this device is linked,
/// then the chat list beside the conversation pane.
pub(crate) struct Root {
    /// What every account's window shows alike: the shortcuts, the theme,
    /// the update, the agents, the backups and the accounts.
    shared: Shared,
    /// Whether the shortcuts sheet shows.
    shortcuts_shown: bool,
    /// Going to a chat by name, while open.
    switcher: Option<Entity<ChatSwitcher>>,
    /// Running an action by name, while open.
    palette: Option<Entity<CommandPalette>>,
    /// Takes the keyboard when nothing inside does, so the shortcuts work
    /// before a chat is open.
    focus: FocusHandle,
    session: Entity<Session>,
    chats: Entity<ChatList>,
    pairing: Entity<PairingView>,
    /// The backups page over the pairing screen, while restoring before
    /// linking; built when first asked for.
    backup_settings: Option<Entity<BackupSettings>>,
    backup_shown: bool,
    /// This window showed the pairing screen, so linking finishing
    /// here is a fresh link, not a start already linked.
    saw_pairing: bool,
    /// The media-folder window after a fresh link, while it waits:
    /// the existing folder browsed for, if any. Shown only when
    /// no media choice was made before linking.
    media_ask: Option<Option<std::path::PathBuf>>,
    /// Pre-QR media choice: 0 none, 1 existing, 2 new, 3 default.
    /// The window stands before every linking, QR hidden, until
    /// Continue in this run; an existing choice only preselects.
    pre_qr_kind: u8,
    pre_qr_folder: Option<std::path::PathBuf>,
    pre_qr_done: bool,
    chat_list: Entity<ChatListView>,
    /// The chat area's panes, each a conversation.
    panes: Panes,
    /// The spaces not shown, each with its own panes.
    spaces: Spaces,
    stickers: Entity<StickerShelf>,
    /// Choosing chats to forward a message to, or people for a group.
    picker: Option<Entity<ChatPicker>>,
    /// Naming a new group, once its people are chosen.
    new_group: Option<Entity<natizap_groups::NewGroupForm>>,
    /// The open chat's profile, beside the conversation.
    profile: Option<Entity<ProfilePanel>>,
    /// A profile just closed, dropped a beat later off the click.
    closed_profile: Option<Entity<ProfilePanel>>,
    /// When the open panel was closed, until the redraw without
    /// it logs how long closing took.
    panel_closed_at: Option<std::time::Instant>,
    messages: Entity<MessageLog>,
    /// This account's group changes, kept so a chat's own window
    /// shares the same follower as the main window.
    group_notices: Entity<crate::group_notes::GroupNotices>,
    /// Chats visited, for the mouse's back and forward buttons.
    history: History<ChatId>,
    protocol: Entity<Protocol>,
    pictures: Entity<ProfilePictures>,
    /// The settings window, over the chats.
    settings: Option<Entity<SettingsWindow>>,
    /// Your own profile, kept once opened so it shows again without
    /// asking WhatsApp again.
    own_profile: Option<Entity<OwnProfile>>,
    /// Whether your profile shows in place of the chat list.
    own_shown: bool,
    /// The sizes the user gave the window's parts.
    arrangement: Arrangement,
    status: Entity<StatusBook>,
    /// The places other than the chats, each built when first opened.
    places: PlaceViews,
    /// What the side column shows, under your profile when it is open.
    place: Place,
    calls: Entity<CallLog>,
    calendar: Entity<Calendar>,
    /// A scheduled call due now, its Join prompt showing (fix403).
    scheduled_prompt: Option<ScheduledCallDue>,
    /// What a pasted WhatsApp link has to say (fix441): joining a
    /// group, a request sent, a refusal, or a broken link, as a
    /// title and the words under it.
    link_notice: Option<(SharedString, SharedString)>,
    /// A group invite link is being joined: a second press of the
    /// same link does not ask WhatsApp twice.
    joining_group: bool,
    tasks: Entity<TaskBook>,
    topics: Entity<TopicBook>,
    channels: Entity<ChannelBook>,
    communities: Entity<CommunityBook>,
    groups_in_common: Entity<GroupsInCommon>,
    desk: Entity<CallDesk>,
    /// The call under way and ringing.
    call_views: CallViews,
    /// The call under way in a window of its own, once moved there.
    call_window: Option<WindowHandle<CallWindow>>,
    /// Whether the window was last made to fill the screen for the call.
    full_screen: bool,
    /// A status playing over the window.
    status_viewer: Option<Entity<StatusViewer>>,
    /// Posting a status.
    status_composer: Option<Entity<StatusComposer>>,
    notifier: Entity<Notifier>,
    /// What agents are doing, live, in the title bar.
    agents: Entity<AgentActivity>,
    /// Whether Do Not Disturb holds, in the title bar.
    focus_badge: Entity<FocusBadge>,
    /// The splash, while natizap opens.
    opening: Option<Opening>,
    /// The lock screen, and the password asked for the locked chats.
    locking: LockViews,
    /// The one chat this window holds, when it is a chat's own
    /// window (Open in new window): no rail, no chat list, no other
    /// places, and no other chat opens in it.
    chat_only: Option<ChatId>,
    /// What the close button asks, in the main window: the shell
    /// exits natizap, exactly as the tray's Exit does. A chat's own
    /// window has none, and its close button closes only it.
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    /// How many chats were open when closing was asked, while the warning
    /// waits for an answer.
    close_confirm: Option<usize>,
    /// This close was already answered in the warning: it goes ahead
    /// without asking again.
    close_confirmed: bool,
    /// The warning was asked by quitting (the tray's Exit, Cmd+Q), so
    /// answering Close quits natizap instead of only closing or hiding
    /// this window.
    quit_pending: bool,
    /// Whether the main window is being presented: not minimized
    /// and not fully behind another window, as the platform
    /// reports its visibility.
    main_visible: bool,
    /// Whether the main window is the active one. Minimized or
    /// behind another app, an azkar due shows as the floating
    /// pill over the desktop instead of at the window's top.
    main_active: bool,
    /// The floating azkar pill over the desktop, while an azkar
    /// shows and the main window is away. It exists only for the
    /// azkar's five seconds.
    azkar_float: Option<extras::AzkarFloat>,
    /// The floating azan card over the desktop, while an azan
    /// rings and the main window is away, as the azkar pill is.
    azan_float: Option<extras::AzanFloat>,
    /// The azan (name and time) the window itself minimized
    /// because the main window went away, so bringing the window
    /// back expands it again; one the user minimized by hand
    /// stays a pill.
    azan_auto_minimized: Option<String>,
    /// The azan (name and time) the user expanded from its
    /// floating pill while the main window was away, so it stays
    /// the full floating card until minimized, dismissed or the
    /// window comes back.
    azan_float_expanded: Option<String>,
    /// This window's own handle, so the floating azan card's
    /// Open Prayer can bring it back from minimized or the tray.
    main_window: gpui::AnyWindowHandle,
    /// The last account logged out and its private data is being
    /// deleted: restart or close is the only way on, so relinking
    /// or adding an account cannot mix new data with the old.
    logout_restart: bool,
    /// The user explicitly logged this (last) account out and its
    /// deletion is under way: no relink banner stands over the
    /// chats, and the pairing screen stands as before, until the
    /// restart-or-close dialog answers. A WhatsApp unlink
    /// (device_removed) never sets this.
    logging_out: bool,
}

impl Root {
    /// Opens the chat picked in the list, as a visit the mouse's back
    /// button returns from.
    fn open_from_list(chat_list: &Entity<ChatListView>, cx: &mut Context<Self>) {
        cx.subscribe(chat_list, |root, _, ChatSelected(row), cx| {
            root.history.visit(row.id.clone());
            root.open_chat(row, cx);
        })
        .detach();
    }

    pub(crate) fn new(
        features: Features,
        chat_only: Option<ChatId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Features {
            shared,
            session,
            chats,
            messages,
            // Kept by the account, which follows the changes with or
            // without a window; the window only shows what it writes,
            // and hands the same follower to a chat's own window.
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
        } = features;
        let (messages, pictures) = (&messages, &pictures);
        // A chat's name may change while its tab waits, a group
        // renamed on the phone above all: the tab follows the list.
        cx.observe(&chats, |root, chats, cx| {
            root.refresh_tab_titles(cx);
            for (chat, addresses, latest) in chats.read(cx).take_read_receipts() {
                root.messages.update(cx, |log, _| {
                    log.acknowledge_chat(chat, addresses, latest);
                });
            }
            cx.notify();
        })
        .detach();
        let pairing = cx.new(|cx| PairingView::new(session.clone(), cx));
        cx.observe(pictures, |_, _, cx| cx.notify()).detach();
        let chat_list = cx.new(|cx| ChatListView::new(chats.clone(), pictures.clone(), cx));
        Self::follow_syncing(&session, &chat_list, cx);
        let wiring = Wiring {
            chat_list: chat_list.clone(),
            chats: chats.clone(),
            messages: messages.clone(),
            pictures: pictures.clone(),
            stickers: stickers.clone(),
            topics: topics.clone(),
        };
        // A chat's own window starts with one fresh pane: the kept
        // spaces are the main window's, and must neither show here
        // nor be overwritten from here.
        let (panes, spaces) = Self::kept_spaces(
            &shared.layout,
            &wiring,
            &shared.spelling,
            chat_only.is_some(),
            window,
            cx,
        );
        cx.subscribe_in(
            &chat_list,
            window,
            |root, _, ChatOpenedBeside(row), window, cx| root.open_beside(row, window, cx),
        )
        .detach();
        cx.subscribe(&chat_list, |root, _, ChatOpenedInTab(row), cx| {
            root.open_in_tab(row, cx);
        })
        .detach();
        cx.subscribe(&chat_list, |root, _, ChatOpenedInWindow(row), cx| {
            root.open_chat_window(row, cx);
        })
        .detach();
        // The camera icon at the left of the label pills opens the
        // same all-chats media window as the rail's media button.
        cx.subscribe(&chat_list, |root, _, _: &AllMediaRequested, cx| {
            root.browse_all_media(false, cx);
        })
        .detach();
        cx.subscribe(&chat_list, |root, _, _: &HideChatsRequested, cx| {
            root.set_chat_list_hidden(true, cx);
        })
        .detach();
        // The new-chat button beside the search field opens the same
        // picker as Ctrl+N, without its press-again-to-close.
        cx.subscribe_in(
            &chat_list,
            window,
            |root, _, _: &NewChatRequested, window, cx| {
                if root.switcher.is_none() {
                    root.open_switcher(false, window, cx);
                }
            },
        )
        .detach();
        Self::open_from_list(&chat_list, cx);
        // The pointer resting on a row reads that chat's newest
        // rows ahead into the light cache, so the click paints at
        // once. Locked chats are never read ahead.
        cx.subscribe(&chat_list, |root, _, ChatHovered(row), cx| {
            if !row.locked {
                let chat = open_chat(row);
                root.messages.update(cx, |log, _| log.prefetch(chat));
            }
        })
        .detach();
        // Files dropped on a chat's row: open that chat and stage them
        // in its composer preview; nothing sends until the user sends.
        cx.subscribe_in(
            &chat_list,
            window,
            |root, _, dropped: &FilesDroppedOnChat, window, cx| {
                root.history.visit(dropped.row.id.clone());
                root.open_chat(&dropped.row, cx);
                let chat = dropped.row.id.as_str().to_owned();
                let paths = dropped.paths.clone();
                root.focused_view().update(cx, |conversation, cx| {
                    conversation.stage_dropped(&chat, paths, window, cx);
                });
            },
        )
        .detach();
        cx.subscribe_in(
            &chat_list,
            window,
            |root, _, ContactAddRequested(row), window, cx| {
                let seen_as = row
                    .addresses
                    .iter()
                    .find(|address| *address != &row.id)
                    .cloned()
                    .unwrap_or_else(|| row.id.clone());
                root.show_profile(
                    &row.id,
                    &seen_as,
                    row.title.clone(),
                    false,
                    false,
                    window,
                    cx,
                );
                if let Some(panel) = root.profile.clone() {
                    panel.update(cx, |panel, cx| panel.open_add_contact(window, cx));
                }
            },
        )
        .detach();
        cx.subscribe(&chat_list, |root, _, EarlierRequested(row), cx| {
            root.history.visit(row.id.clone());
            root.open_chat(row, cx);
            let chat = row.id.clone();
            root.messages
                .update(cx, |log, cx| log.load_earlier(&chat, cx));
        })
        .detach();
        cx.subscribe(&chat_list, |root, _, RecoverRequested(row), cx| {
            root.history.visit(row.id.clone());
            root.open_chat(row, cx);
            let chat = row.id.clone();
            root.messages
                .update(cx, |log, cx| log.recover_missing(&chat, cx));
        })
        .detach();
        cx.subscribe(&chat_list, |root, _, RecoverEntireRequested(row), cx| {
            root.history.visit(row.id.clone());
            root.open_chat(row, cx);
            let chat = row.id.clone();
            root.messages
                .update(cx, |log, cx| log.recover_entire(&chat, cx));
        })
        .detach();
        cx.subscribe(&chat_list, |root, _, SyncTodayRequested(row), cx| {
            root.history.visit(row.id.clone());
            root.open_chat(row, cx);
            let chat = row.id.clone();
            root.messages
                .update(cx, |log, cx| log.sync_today(&chat, cx));
        })
        .detach();
        Self::forward_through_picker(messages, &chats, pictures, window, cx);
        Self::share_names(&chats, messages, cx);
        Self::share_download_rules(&chats, messages, cx);
        Self::follow_list_menu(&chat_list, &chats, messages, cx);
        Self::feed_notifier(&notifier, &chats, messages, window, cx);
        // An inactive window reads nothing: arrivals in the open
        // chat stay unread until the window is active again.
        cx.observe_window_activation(window, |root, window, cx| {
            root.main_active = window.is_window_active();
            root.reconcile_azkar_float(cx);
            root.reconcile_azan_float(cx);
            if window.is_window_active() {
                if root.place == Place::Chats {
                    root.messages
                        .update(cx, |messages, cx| messages.set_reading(true, cx));
                    root.light_focused(cx);
                }
            } else {
                root.chats.read(cx).open(None);
                root.messages
                    .update(cx, |messages, cx| messages.set_reading(false, cx));
            }
        })
        .detach();
        // Minimizing and restoring arrive as visibility: hidden
        // while minimized or fully behind another window, visible
        // again once presented. An azkar showing then moves
        // between the window's top and the floating pill.
        cx.observe_window_visibility(window, |root, visibility, _, cx| {
            root.main_visible = visibility.is_visible();
            root.reconcile_azkar_float(cx);
            root.reconcile_azan_float(cx);
        })
        .detach();
        // Do Not Disturb or the app lock turning on takes the
        // floating pill down; turning off never shows one by
        // itself, the next azkar due decides.
        cx.observe(&shared.focus, |root, _, cx| {
            root.reconcile_azkar_float(cx);
            root.reconcile_azan_float(cx);
        })
        .detach();
        cx.observe(&shared.lock, |root, _, cx| {
            root.reconcile_azkar_float(cx);
            root.reconcile_azan_float(cx);
        })
        .detach();
        // Backup progress/finish banner on the main window.
        cx.observe(&shared.backups, |_, _, cx| cx.notify()).detach();
        Self::follow_preview_hidden(&notifier, &chats, &chat_list, cx);
        Self::follow_bubble_chats(&notifier, &chats, &chat_list, cx);
        Self::follow_chat_sound(&notifier, &chats, &chat_list, cx);
        Self::follow_calendar(&calendar, &chats, cx);
        Self::follow_tasks(&tasks, &chats, cx);
        Self::follow_communities(&communities, &chats, cx);
        Self::search_messages(&chat_list, &chats, messages, cx);
        Self::follow_whatsapp_links(&chat_list, window, cx);
        Self::follow_status(&status, &chats, &chat_list, window, cx);
        Self::follow_calls(&calls, &chats, cx);
        let call_views = Self::follow_desk(&desk, pictures, cx);
        let agents = Self::follow_agents(&shared.mcp, &chat_list, cx);
        let focus_badge = Self::follow_focus(&shared.focus, &chats, &chat_list, cx);
        let locking = Self::follow_lock(&shared.lock, &chat_list, window, cx);
        let folded = shared.layout.read(cx).span(Part::Side).is_folded();
        chat_list.update(cx, |list, cx| list.set_folded(folded, cx));

        Self {
            shared,
            shortcuts_shown: false,
            switcher: None,
            palette: None,
            focus: cx.focus_handle(),
            session,
            chats,
            pairing,
            backup_settings: None,
            backup_shown: false,
            saw_pairing: false,
            media_ask: None,
            pre_qr_kind: 0,
            pre_qr_folder: None,
            pre_qr_done: false,
            chat_list,
            panes,
            spaces,
            stickers,
            picker: None,
            new_group: None,
            profile: None,
            closed_profile: None,
            panel_closed_at: None,
            messages: messages.clone(),
            group_notices,
            history: History::default(),
            protocol,
            pictures: pictures.clone(),
            settings: None,
            own_profile: None,
            own_shown: false,
            arrangement: Arrangement::new(cx),
            status,
            place: Place::Chats,
            calls,
            calendar,
            scheduled_prompt: None,
            link_notice: None,
            joining_group: false,
            tasks,
            topics,
            channels,
            communities,
            groups_in_common,
            places: {
                // The prayer pane from the start, not on first opening
                // its place: the azan reminder and the azkar pill at
                // the window's top work over the chats too. A chat's
                // own window keeps none, and the remote switch off
                // keeps the whole place away as before.
                let mut places = PlaceViews::default();
                if chat_only.is_none() && natizap_ui::prayer_enabled() {
                    let notifier = notifier.clone();
                    let pane = cx.new(|cx| {
                        natizap_extras::ExtrasPane::new(
                            natizap_extras::ExtrasMode::Prayer,
                            notifier,
                            cx,
                        )
                    });
                    cx.observe(&pane, |root, _, cx| {
                        root.reconcile_azkar_float(cx);
                        root.reconcile_azan_float(cx);
                        cx.notify();
                    })
                    .detach();
                    places.prayer = Some(pane);
                }
                places
            },
            desk,
            call_views,
            call_window: None,
            full_screen: false,
            status_viewer: None,
            status_composer: None,
            notifier,
            agents,
            focus_badge,
            // No splash in a chat's own window: the app is open
            // already, and the chat is what was asked for.
            opening: chat_only.is_none().then(|| Opening::start(cx)),
            locking,
            chat_only,
            on_close: None,
            close_confirm: None,
            close_confirmed: false,
            quit_pending: false,
            main_visible: window.visibility().is_visible(),
            main_active: window.is_window_active(),
            azkar_float: None,
            azan_float: None,
            azan_auto_minimized: None,
            azan_float_expanded: None,
            main_window: window.window_handle(),
            logout_restart: false,
            logging_out: false,
        }
    }

    /// Gives the main window's close button to the shell, which
    /// exits natizap with it, as the tray's Exit does.
    pub(crate) fn set_on_close(&mut self, on_close: Rc<dyn Fn(&mut Window, &mut App)>) {
        self.on_close = Some(on_close);
    }

    /// How many chats this window holds open: shown panes, their
    /// tabs, parked spaces and restored tabs still waiting. Counted
    /// by tabs held as well as by distinct chats, so two panes or
    /// two tabs of one chat, and tabs not yet reopened, still ask.
    pub(crate) fn open_chat_count(&self, cx: &App) -> usize {
        let mut chats: BTreeSet<ChatId> = BTreeSet::new();
        self.panes.open_chats(&self.messages, cx, &mut chats);
        self.spaces.tab_chats(&mut chats);
        let held = self.panes.held_count() + self.spaces.held_count();
        chats.len().max(held)
    }

    /// Holds a close back to ask first, when more than one chat is open:
    /// whether it held it back, so the close waits for the answer.
    pub(crate) fn close_asked(&mut self, cx: &mut Context<Self>) -> bool {
        self.close_asked_extra(0, cx)
    }

    /// As `close_asked`, with `extra` chats open in other windows
    /// (a chat's own window) counted too: quitting closes those as
    /// well, so they ask as well.
    pub(crate) fn close_asked_extra(&mut self, extra: usize, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed {
            return false;
        }
        let open = self.open_chat_count(cx) + extra;
        tracing::info!(open, "close asked: chats open");
        if open <= 1 {
            return false;
        }
        self.close_confirm = Some(open);
        cx.notify();
        true
    }

    /// Holds quitting back to ask first, when more than one chat is
    /// open: whether it held it back, so quitting waits for the answer
    /// and Close then quits instead of only closing this window.
    pub(crate) fn quit_asked(&mut self, cx: &mut Context<Self>) -> bool {
        self.quit_asked_extra(0, cx)
    }

    pub(crate) fn quit_asked_extra(&mut self, extra: usize, cx: &mut Context<Self>) -> bool {
        if !self.close_asked_extra(extra, cx) {
            return false;
        }
        self.quit_pending = true;
        true
    }

    /// Backs out of closing the window: the warning closes and nothing
    /// else happens. Whether a warning was open to back out of.
    pub(crate) fn cancel_close(&mut self, cx: &mut Context<Self>) -> bool {
        let asked = self.close_confirm.take().is_some();
        self.close_confirmed = false;
        self.quit_pending = false;
        if asked {
            cx.notify();
        }
        asked
    }

    /// Closes the window now that the warning was answered: the same close
    /// the close button does, without asking again.
    pub(crate) fn close_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Answered once: a second Close while the first is still on
        // its way does nothing, instead of closing twice.
        if self.close_confirm.take().is_none() {
            return;
        }
        cx.notify();
        if std::mem::take(&mut self.quit_pending) {
            // The warning was answered: a downloaded update installs
            // on this close, unless put off with Later. Drafts are
            // auto-saved per chat, as on any close.
            if !self
                .shared
                .updater
                .update(cx, |updater, cx| updater.install_on_close(cx))
            {
                cx.quit();
            }
            return;
        }
        self.close_confirmed = true;
        let Some(on_close) = self.on_close.clone() else {
            self.close_confirmed = false;
            return;
        };
        // Deferred, as the shell defers closing its call windows:
        // on_close asks this root again through the shell, and from
        // inside this root's own update that would update it again
        // and panic on gpui's lease. At the end of the effect cycle
        // the root is back, close_confirmed answers for it, and the
        // close goes through once.
        let view = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            on_close(window, cx);
            // Answered once: a window left alive asks again on its
            // next close instead of taking this answer. A window that
            // closed is gone, and the update failing is that answer
            // already spent.
            let _ = view.update(cx, |root, _| root.close_confirmed = false);
        });
    }

    /// The warning closing shows while more than one chat is open.
    fn close_warning(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.close_confirm?;
        let view = cx.weak_entity();
        let dismissing = view.clone();
        let title = fill(
            cx.tr("Close YAYAChats? {count} chats are open."),
            &[("count", &open.to_string())],
        );
        let cancel = view.clone();
        Some(
            AlertDialog::new(title, move |_, cx| {
                let _ = dismissing.update(cx, |root, cx| root.cancel_close(cx));
            })
            .over()
            .action(cx.tr("Cancel"), ButtonVariant::Ghost, move |_, cx| {
                let _ = cancel.update(cx, |root, cx| root.cancel_close(cx));
            })
            .action(cx.tr("Close"), ButtonVariant::Danger, move |window, cx| {
                let _ = view.update(cx, |root, cx| root.close_now(window, cx));
            })
            .into_any_element(),
        )
    }

    /// The explicit log out of the last account has begun: the
    /// relink banner must not offer linking again while its data
    /// is being deleted.
    pub(crate) fn mark_logging_out(&mut self, cx: &mut Context<Self>) {
        self.logging_out = true;
        cx.notify();
    }

    /// Asks restart-or-close after the last account logged out.
    /// There is no Later: staying would let a relink or a new
    /// account mix with private data the still-open stores kept
    /// locked, so the dialog cannot be dismissed.
    pub(crate) fn ask_logout_restart(&mut self, cx: &mut Context<Self>) {
        self.logout_restart = true;
        cx.notify();
    }

    fn logout_restart_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.logout_restart {
            return None;
        }
        Some(
            AlertDialog::new(cx.tr("Logged out. Restart YAYAChats now?"), |_, _| {})
                .over()
                .description(cx.tr("Restart deletes this account's private data here, then shows the QR code. Close exits YAYAChats; the data is deleted next time it opens. Relinking stays blocked until then, so old and new data never mix."))
                .action(cx.tr("Close app"), ButtonVariant::Ghost, |_, cx| {
                    cx.quit();
                })
                .action(cx.tr("Restart now"), ButtonVariant::Primary, |_, cx| {
                    cx.restart();
                })
                .into_any_element(),
        )
    }

    /// Opens `row`'s chat in a window of its own: just that
    /// conversation on the same account — no rail, no chat list,
    /// none of the main window around it. The features are shared,
    /// so messages and calls stay one; the window keeps its own
    /// single pane.
    fn open_chat_window(&mut self, row: &ChatRow, cx: &mut Context<Self>) {
        let features = Features {
            shared: self.shared.clone(),
            session: self.session.clone(),
            chats: self.chats.clone(),
            messages: self.messages.clone(),
            group_notices: self.group_notices.clone(),
            pictures: self.pictures.clone(),
            protocol: self.protocol.clone(),
            notifier: self.notifier.clone(),
            stickers: self.stickers.clone(),
            status: self.status.clone(),
            calls: self.calls.clone(),
            calendar: self.calendar.clone(),
            tasks: self.tasks.clone(),
            topics: self.topics.clone(),
            channels: self.channels.clone(),
            communities: self.communities.clone(),
            groups_in_common: self.groups_in_common.clone(),
            desk: self.desk.clone(),
        };
        let row = row.clone();
        let options = crate::chat_window_options(&row.title, cx);
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut root = Root::new(features, Some(row.id.clone()), window, cx);
                root.history.visit(row.id.clone());
                root.open_chat(&row, cx);
                root
            })
        }) {
            Ok(window) => {
                natizap_ui::window_update!(window, cx, |_, window, _| window.activate_window());
            }
            Err(error) => {
                tracing::error!(%error, "could not open the chat in a new window");
            }
        }
    }

    /// Whether to show the chats. While connecting, cached chats mean this
    /// device was linked before, so they show right away instead of waiting
    /// for the connection. The same holds after WhatsApp unlinks this
    /// device (401 device_removed): the app stays open on the chats and
    /// history already here, under a relink banner, and the other
    /// accounts stay reachable on the rail -- only an account with no
    /// cached chats at all, or the user's own explicit log out, falls
    /// back to the pairing screen replacing the window.
    fn shows_chats(&self, cx: &Context<Self>) -> bool {
        let session = self.session.read(cx);
        if session.is_linked() {
            return true;
        }
        let cached = {
            let chats = self.chats.read(cx);
            !chats.rows().is_empty() || !chats.archived().is_empty()
        };
        cached
            && (matches!(session.state(), SessionState::Starting)
                || matches!(session.state(), SessionState::LoggedOut) && !self.logging_out)
    }

    /// Answers the conversation's forward requests with the chat picker,
    /// handing the chosen chats back to the message log.
    fn forward_through_picker(
        messages: &Entity<MessageLog>,
        chats: &Entity<ChatList>,
        pictures: &Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (forward_chats, forward_pictures) = (chats.clone(), pictures.clone());
        let forward_messages = messages.clone();
        cx.subscribe_in(
            messages,
            window,
            move |root, _, request: &ForwardRequested, window, cx| {
                let caption = request.caption();
                let picker = cx.new(|cx| {
                    ChatPicker::with_caption(
                        cx.tr("Forward to"),
                        forward_chats.clone(),
                        forward_pictures.clone(),
                        caption,
                        window,
                        cx,
                    )
                });
                let (messages, request) = (forward_messages.clone(), request.clone());
                cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                    let request = request
                        .clone()
                        .with_caption(picked.caption.clone())
                        .with_note(picked.note.clone());
                    messages.update(cx, |log, cx| {
                        log.forward(&request, picked.chats.clone(), cx);
                    });
                    root.picker = None;
                    cx.notify();
                })
                .detach();
                cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
                    root.picker = None;
                    cx.notify();
                })
                .detach();
                root.picker = Some(picker);
                cx.notify();
            },
        )
        .detach();
        // An edited photo sends or forwards through the same picker,
        // uploaded as a new photo to the chats picked.
        let (file_chats, file_pictures) = (chats.clone(), pictures.clone());
        let file_messages = messages.clone();
        cx.subscribe_in(
            messages,
            window,
            move |root, _, request: &FileSendRequested, window, cx| {
                let picker = cx.new(|cx| {
                    ChatPicker::with_caption(
                        cx.tr(if request.forward {
                            "Forward to"
                        } else {
                            "Send to"
                        }),
                        file_chats.clone(),
                        file_pictures.clone(),
                        Some(request.caption.clone().unwrap_or_default()),
                        window,
                        cx,
                    )
                });
                let (messages, file) = (file_messages.clone(), request.file.clone());
                cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                    messages.update(cx, |log, cx| {
                        log.send_file_to_chats(
                            file.clone(),
                            picked.caption.clone(),
                            picked.note.clone(),
                            picked.chats.clone(),
                            cx,
                        );
                    });
                    root.picker = None;
                    cx.notify();
                })
                .detach();
                cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
                    root.picker = None;
                    cx.notify();
                })
                .detach();
                root.picker = Some(picker);
                cx.notify();
            },
        )
        .detach();
    }

    /// Tells the chat list while the first sync after linking fills it.
    fn follow_syncing(
        session: &Entity<Session>,
        chat_list: &Entity<ChatListView>,
        cx: &mut Context<Self>,
    ) {
        let chat_list = chat_list.clone();
        cx.observe(session, move |_, session, cx| {
            let syncing = matches!(session.read(cx).state(), SessionState::Paired);
            chat_list.update(cx, |list, cx| list.set_syncing(syncing, cx));
            cx.notify();
        })
        .detach();
    }

    /// Hands the names the chat list knows to the conversation, to name
    /// group members by, and what every chat is called, so a group's
    /// download folder carries its name even while it is not open,
    /// whenever they change.
    fn share_names(
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        cx: &mut Context<Self>,
    ) {
        let messages = messages.clone();
        let mut shared: Option<Arc<HashMap<ChatId, PersonName>>> = None;
        let mut shared_titles: Option<Arc<HashMap<ChatId, gpui::SharedString>>> = None;
        cx.observe(chats, move |_, chats, cx| {
            // The list is read and let go of before the conversation is
            // updated: holding it borrows `cx` while `messages.update`
            // needs it mutably.
            let (names, titles) = {
                let list = chats.read(cx);
                (Arc::clone(list.names()), Arc::new(list.titles()))
            };
            if !shared
                .as_ref()
                .is_some_and(|shared| Arc::ptr_eq(shared, &names))
            {
                shared = Some(Arc::clone(&names));
                messages.update(cx, |log, cx| log.set_names(names, cx));
            }
            if shared_titles.as_deref() != Some(titles.as_ref()) {
                shared_titles = Some(Arc::clone(&titles));
                messages.update(cx, |log, cx| log.set_titles(titles, cx));
            }
        })
        .detach();
    }

    /// Hands every chat's automatic download rule to the conversation,
    /// whenever the list changes: the chat's own switch and whether it
    /// is archived, by every address it is known by.
    fn share_download_rules(
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        cx: &mut Context<Self>,
    ) {
        let messages = messages.clone();
        let mut shared: Option<Arc<HashMap<ChatId, ChatDownloadRule>>> = None;
        cx.observe(chats, move |_, chats, cx| {
            let list = chats.read(cx);
            let mut rules: HashMap<ChatId, ChatDownloadRule> = HashMap::new();
            for (rows, archived) in [
                (list.rows(), false),
                (list.archived(), true),
                (list.locked(), false),
            ] {
                for row in rows.iter() {
                    let rule = ChatDownloadRule {
                        auto: row.auto_download,
                        archived,
                    };
                    for address in row.addresses.iter().chain([&row.id]) {
                        rules.insert(address.clone(), rule);
                    }
                }
            }
            if shared.as_ref().is_some_and(|shared| **shared == rules) {
                return;
            }
            let rules = Arc::new(rules);
            shared = Some(Arc::clone(&rules));
            // The chats at the top of the list are the ones opened
            // first: read their newest rows ahead into the light
            // cache now, not only on hover, so the first click
            // after startup paints at once. Prefetch itself skips
            // locked, open and already-kept chats.
            let top: Vec<_> = list
                .rows()
                .iter()
                .take(8)
                .filter(|row| !row.locked)
                .map(open_chat)
                .collect();
            messages.update(cx, |log, cx| {
                log.set_chat_rules(rules, cx);
                for chat in top {
                    log.prefetch(chat);
                }
            });
        })
        .detach();
    }

    /// Shows `row`'s chat in the list and the conversation. A
    /// chat's own window holds its one chat: another chat asked for
    /// there (a mention, the switcher) does not replace it.
    fn open_chat(&mut self, row: &ChatRow, cx: &mut Context<Self>) {
        if self.chat_only.as_ref().is_some_and(|only| *only != row.id) {
            return;
        }
        // The profile beside the conversation was of the chat left behind.
        self.drop_profile(cx);
        self.arrangement.drawer = false;
        // Opening a chat shows the chats place: from Tasks, Channels
        // or another place the pane area is not drawn, so the chat
        // would open invisibly behind that place.
        self.place = Place::Chats;
        self.show_chat(open_chat(row), cx);
        // The panes and their tab bars are drawn by this view, so it
        // must redraw itself; the conversation and list notifying
        // their own views does not redraw the tiles around them.
        cx.notify();
    }

    /// Like the phone's back button: closes what is on top first (the
    /// chat picker, the open photo or video, a menu or the reply being
    /// composed), then goes back to the chat before.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.shortcuts_shown)
            || self.switcher.take().is_some()
            || self.palette.take().is_some()
            || self.picker.take().is_some()
            || self.new_group.take().is_some()
            || self.settings.take().is_some()
            || self.status_viewer.take().is_some()
            || self.status_composer.take().is_some()
            || self.close_own_profile(cx)
            || std::mem::replace(&mut self.place, Place::Chats) != Place::Chats
            || self.close_profile(cx)
        {
            cx.notify();
            return;
        }
        if self.focused_view().update(cx, ConversationView::step_back) {
            return;
        }
        let Some(chat) = self.history.back().cloned() else {
            return;
        };
        self.show_visited(&chat, cx);
    }

    /// Returns to the chat last gone back from.
    fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.history.forward().cloned() else {
            return;
        };
        self.show_visited(&chat, cx);
    }

    /// Opens a chat from the history; one gone from the list is forgotten.
    fn show_visited(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let row = self
            .chats
            .read(cx)
            .rows()
            .iter()
            .find(|row| row.id == *chat)
            .cloned();
        match row {
            Some(row) => self.open_chat(&row, cx),
            None => self.history.forget(chat),
        }
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The kept zoom, in force from the first frame: the rem size
        // carries the spacing and the messages' own text with it.
        let zoom = self.shared.layout.read(cx).view_zoom();
        natizap_ui::set_view_zoom(zoom);
        window.set_rem_size(gpui::px(16.0 * zoom as f32 / 100.0));
        let theme = *cx.theme();
        let locked = self.locked_content();
        if locked.is_none()
            && let Some(call) = self.full_screen_call(window, cx)
        {
            return call;
        }
        // The call bar floats over the chats column (see `places`), not
        // in the title strip.
        let title = div().w_full().flex().items_center().child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .children(connection_note(self.session.read(cx).state(), theme, cx))
                .when(self.chat_only.is_none(), |title| {
                    title.children(self.space_row(theme, cx))
                })
                .when(locked.is_none() && self.chat_only.is_none(), |title| {
                    title
                        .child(self.shared.updater.clone())
                        .child(self.agents.clone())
                        .child(self.focus_badge.clone())
                }),
        );
        let strip = title_strip_closing(window, cx, title, theme, self.on_close.clone());
        let opening = self.opening_layer(cx);
        // The splash leaves the window's buttons over it, so a window that
        // cannot connect can still be moved and closed.
        let (strip, over_splash) = if opening.is_some() {
            (None, Some(strip))
        } else {
            (Some(strip), None)
        };
        self.tell_blur(cx);
        self.tell_header_notes(cx);
        self.tell_profile_favourite(cx);
        self.tell_profile_bubble(cx);
        self.arrangement.note_focus(window);
        self.keep_keyboard_on_pane(window, cx);
        self.remember_panes(cx);
        let browsers: Vec<_> = if locked.is_none() {
            self.numbered_pane_views()
                .iter()
                .filter_map(|(_, view)| view.read(cx).media_browser())
                .collect()
        } else {
            Vec::new()
        };
        let shortcuts = self.shortcuts_layer(window, cx);
        let palette = self.palette_layer(window, cx);
        let content = div()
            .size_full()
            .relative()
            .child(match locked {
                Some(locked) => under_strip(strip, locked).into_any_element(),
                None => self.content(window.viewport_size().width, strip, cx),
            })
            .children(opening.map(|splash| {
                div()
                    .absolute()
                    .inset_0()
                    .child(splash)
                    .children(over_splash.map(|strip| {
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .pl(window_buttons_room())
                            .child(strip)
                    }))
            }))
            .into_any_element();
        // The first redraw after a panel closed: how long the
        // close took to reach the screen, for the log. The note
        // itself is written off this thread.
        if let Some(closed_at) = self.panel_closed_at.take() {
            natizap_ui::log_note(&format!(
                "panel: closed, redrawn in {} ms",
                closed_at.elapsed().as_millis()
            ));
        }
        // Shortcuts are heard along the focused element's ancestors: with
        // nothing focused, as at startup or once a chat closes, none would.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        // The window's own focus target, taken at startup and whenever
        // no chat holds the keyboard: without an id and a role it has
        // no accessibility node, so a screen reader announces the whole
        // window instead of the element that owns the shortcuts.
        Self::answer_keys(div(), cx)
            .id("root")
            .role(Role::Application)
            .track_focus(&self.focus)
            .size_full()
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|root, _, _, cx| root.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|root, _, _, cx| root.go_forward(cx)),
            )
            .font(base_font())
            .text_color(rgb(theme.text))
            .child(bare_window_frame(window, content, theme))
            .children(shortcuts)
            .children(palette)
            .children(self.switcher.clone())
            .children(browsers)
            .children(self.locked_chats_layer())
            .children(self.scheduled_prompt_dialog(cx))
            .children(self.whatsapp_link_dialog(cx))
            .children(self.close_warning(cx))
            .children(self.logout_restart_dialog(cx))
            .into_any_element()
    }
}
