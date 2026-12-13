//! The rail on the window's left edge: the chats, the settings, and your
//! own avatar, which opens your profile in place of the chat list.

use gpui::prelude::*;
use gpui::{Context, Window, px};
use natizap_accounts::AccountSettings;
use natizap_backup::BackupSettings;
use natizap_calls::CallSettings;
use natizap_channels::ChannelSettings;
use natizap_chats::LabelSettings;
use natizap_contacts::{OwnProfile, OwnProfileClosed};
use natizap_lock::LockSettings;
use natizap_mcp::AgentSettings;
use natizap_messages::{ChatSettings, DownloadSettings, StorageSettings};
use natizap_notifications::FocusSettings;
use natizap_notifications::NotificationSettings;
use natizap_themes::ThemeSettings;
use natizap_tray::TraySettings;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    Button, ButtonVariant, Icon, RAIL_AVATAR, Rail, SettingsClosed, SettingsPage, SettingsWindow,
    avatar, rail_avatar,
};

use super::brand::mark;
use super::{Place, Root};

/// The places the rail leads to, in its order, with their buttons' ids
/// and icons.
const PLACES: [(Place, &str, Icon); 6] = [
    (Place::Chats, "rail-chats", Icon::Chats),
    (Place::Status, "rail-status", Icon::Status),
    (Place::Calls, "rail-calls", Icon::Call),
    (Place::Communities, "rail-communities", Icon::Community),
    (Place::Channels, "rail-channels", Icon::Channel),
    (Place::Calendar, "rail-calendar", Icon::Calendar),
];

impl Root {
    /// What a place's button says, and whether something waits there.
    fn place_tooltip(&self, place: Place, cx: &Context<Self>) -> &'static str {
        match place {
            Place::Chats => "Chats",
            Place::Status if self.status.read(cx).rings().values().any(|unseen| *unseen) => {
                "Status · new updates"
            }
            Place::Status => "Status",
            Place::Calls => "Calls",
            Place::Communities => "Communities",
            Place::Channels => "Channels",
            Place::Calendar if !self.calendar.read(cx).suggestions().is_empty() => {
                "Calendar · plans to add"
            }
            Place::Calendar => "Calendar",
        }
    }

    /// Shows `place` in the side column.
    pub(super) fn show_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.place;
        self.rail_chose(place, was);
        match place {
            Place::Chats => {
                self.close_own_profile(cx);
                self.place = Place::Chats;
                self.chat_list.update(cx, |list, cx| list.show_chats(cx));
                cx.notify();
            }
            Place::Status => self.show_status_place(window, cx),
            Place::Calls => self.show_calls_place(window, cx),
            Place::Communities => self.show_communities_place(cx),
            Place::Channels => self.show_channels_place(window, cx),
            Place::Calendar => self.show_calendar_place(window, cx),
        }
    }

    /// The rail, Chats lit unless your profile shows.
    pub(super) fn rail(&mut self, cx: &mut Context<Self>) -> Rail {
        let theme = *cx.theme();
        let me = self.protocol.read(cx).me();
        let on_profile = self.own_shown;
        let archive_shown = self.chat_list.read(cx).archive_shown();
        let mut rail = Rail::new().top(mark(self.session.read(cx).state(), theme));
        for (place, id, icon) in PLACES {
            let tooltip = self.place_tooltip(place, cx);
            rail = rail.top(
                Button::new(id)
                    .icon(icon)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .selected(
                        self.place == place
                            && !on_profile
                            && !(place == Place::Chats && archive_shown),
                    )
                    .tooltip(tooltip)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.show_place(place, window, cx);
                    })),
            );
        }
        rail = rail.top(
            Button::new("rail-archive")
                .icon(Icon::Archive)
                .variant(ButtonVariant::Ghost)
                .round()
                .selected(self.place == Place::Chats && archive_shown && !on_profile)
                .tooltip("Archived")
                .on_click(cx.listener(|root, _, window, cx| {
                    root.show_place(Place::Chats, window, cx);
                    root.chat_list.update(cx, |list, cx| list.show_archive(cx));
                })),
        );
        rail = self.other_accounts(rail, cx);
        rail = rail.bottom(
            Button::new("rail-settings")
                .icon(Icon::Settings)
                .variant(ButtonVariant::Ghost)
                .round()
                .selected(self.settings.is_some())
                .tooltip("Settings")
                .on_click(cx.listener(|root, _, _, cx| root.open_settings(cx))),
        );
        if let Some(me) = me {
            let picture = self
                .pictures
                .update(cx, |pictures, cx| pictures.picture(&me.phone, cx));
            let name = me.name.clone().unwrap_or_default();
            rail = rail.bottom(
                rail_avatar(
                    "rail-me",
                    avatar(me.phone.as_str(), &name, picture, px(RAIL_AVATAR)),
                    on_profile,
                    theme,
                )
                .tooltip(natizap_ui::Tooltip::text("Profile"))
                .on_click(cx.listener(|root, _, _, cx| root.toggle_own_profile(cx))),
            );
        }
        rail
    }

    /// Shows the settings over the chats: every feature's page, one
    /// category at a time.
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_showing(None, cx);
    }

    /// Shows the settings with the category titled `shown` open, when
    /// given: Privacy, for setting the password locked chats need.
    pub(super) fn open_settings_showing(&mut self, shown: Option<&str>, cx: &mut Context<Self>) {
        let accounts = self.shared.accounts.clone();
        let (lock, focus) = (self.shared.lock.clone(), self.shared.focus.clone());
        let keep_running = self.shared.keep_running.clone();
        let archived_hold = self.shared.archived_hold.clone();
        let chats = self.chats.clone();
        let channels = self.channels.clone();
        let (notifier, messages, themes, desk, mcp, backups) = (
            self.notifier.clone(),
            self.messages.clone(),
            self.shared.themes.clone(),
            self.desk.clone(),
            self.shared.mcp.clone(),
            self.shared.backups.clone(),
        );
        let (titles, locked) = {
            let chats = self.chats.read(cx);
            (
                chats
                    .titles()
                    .into_iter()
                    .map(|(chat, title)| (chat, title.to_string()))
                    .collect(),
                chats.locked_addresses(),
            )
        };
        let pages = vec![
            SettingsPage::new(
                Icon::Palette,
                "Appearance",
                cx.new(|cx| ThemeSettings::new(themes, cx)),
            ),
            SettingsPage::new(
                Icon::Bell,
                "Notifications",
                cx.new(|cx| NotificationSettings::new(notifier, cx)),
            ),
            SettingsPage::new(
                Icon::Chats,
                "Chats",
                cx.new(|cx| ChatSettings::new(messages.clone(), archived_hold, cx)),
            ),
            SettingsPage::new(
                Icon::Star,
                "Labels",
                cx.new(|cx| LabelSettings::new(chats, cx)),
            ),
            SettingsPage::new(
                Icon::Download,
                "Downloads",
                cx.new(|cx| DownloadSettings::new(messages.clone(), cx)),
            ),
            SettingsPage::new(
                Icon::Archive,
                "Storage",
                cx.new(|cx| StorageSettings::new(messages, titles, locked, cx)),
            ),
            SettingsPage::new(
                Icon::Channel,
                "Channels",
                cx.new(|cx| ChannelSettings::new(channels, cx)),
            ),
            SettingsPage::new(
                Icon::Call,
                "Calls",
                cx.new(|cx| CallSettings::new(desk, cx)),
            ),
            SettingsPage::new(
                Icon::Contact,
                "Accounts",
                cx.new(|cx| AccountSettings::new(accounts, cx)),
            ),
            SettingsPage::new(
                Icon::Agent,
                "Agents",
                cx.new(|cx| AgentSettings::new(mcp, cx)),
            ),
            SettingsPage::new(
                Icon::Backup,
                "Backups",
                cx.new(|cx| BackupSettings::new(backups, cx)),
            ),
            SettingsPage::new(
                Icon::Moon,
                "Do not disturb",
                cx.new(|cx| FocusSettings::new(focus, cx)),
            ),
            SettingsPage::new(
                Icon::Lock,
                "Privacy",
                cx.new(|cx| LockSettings::new(lock, cx)),
            ),
            SettingsPage::new(
                Icon::Tray,
                "Tray",
                cx.new(|cx| TraySettings::new(keep_running, cx)),
            ),
        ];
        let settings = cx.new(|_| match shown {
            Some(shown) => SettingsWindow::new_showing(pages, shown),
            None => SettingsWindow::new(pages),
        });
        cx.subscribe(&settings, |root, _, _: &SettingsClosed, cx| {
            root.settings = None;
            cx.notify();
        })
        .detach();
        self.settings = Some(settings);
        cx.notify();
    }

    /// Opens your profile in place of the chat list, or goes back to the
    /// chats if it shows.
    fn toggle_own_profile(&mut self, cx: &mut Context<Self>) {
        if self.own_shown {
            self.close_own_profile(cx);
            return;
        }
        if let Some(profile) = &self.own_profile {
            profile.update(cx, OwnProfile::reload_missing);
            self.own_shown = true;
            cx.notify();
            return;
        }
        let Some(me) = self.protocol.read(cx).me() else {
            return;
        };
        let (protocol, pictures) = (self.protocol.clone(), self.pictures.clone());
        let profile = cx.new(|cx| OwnProfile::new(&protocol, &pictures, me, cx));
        cx.subscribe(&profile, |root, _, _: &OwnProfileClosed, cx| {
            root.close_own_profile(cx);
        })
        .detach();
        self.own_profile = Some(profile);
        self.own_shown = true;
        cx.notify();
    }

    /// Goes back from your profile to the chats. Returns whether it showed.
    pub(super) fn close_own_profile(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = std::mem::take(&mut self.own_shown);
        if shown {
            self.panel_closed_at = Some(std::time::Instant::now());
            cx.notify();
        }
        shown
    }
}
