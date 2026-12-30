//! The rail on the window's left edge: the chats, the settings, and your
//! own avatar, which opens your profile in place of the chat list.

use gpui::prelude::*;
use gpui::{Context, Window, div, px, rgb};
use natizap_accounts::AccountSettings;
use natizap_backup::BackupSettings;
use natizap_calls::CallSettings;
use natizap_channels::ChannelSettings;
use natizap_chats::LabelSettings;
use natizap_contacts::{OwnProfile, OwnProfileAddAccount, OwnProfileClosed, OwnProfileLogOut};
use natizap_layout::StartupSettings;
use natizap_lock::LockSettings;
use natizap_mcp::AgentSettings;
use natizap_messages::{ChatSettings, DownloadSettings, StorageSettings};
use natizap_notifications::NotificationSettings;
use natizap_notifications::{Focus, FocusSettings};
use natizap_status::StatusSettings;
use natizap_themes::ThemeSettings;
use natizap_tray::TraySettings;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{
    AboutSettings, BadgeTone, Button, ButtonVariant, Icon, RAIL_AVATAR, Rail, SettingsClosed,
    SettingsPage, SettingsWindow, avatar, badge, count_label, rail_avatar,
};
use natizap_update::UpdateSettings;

use super::brand::mark;
use super::{Place, Root};

/// The places the rail leads to, in its order, with their buttons' ids
/// and icons.
const PLACES: [(Place, &str, Icon); 10] = [
    (Place::Chats, "rail-chats", Icon::Chats),
    (Place::Status, "rail-status", Icon::Status),
    (Place::Calls, "rail-calls", Icon::Call),
    (Place::Communities, "rail-communities", Icon::Community),
    (Place::Channels, "rail-channels", Icon::Channel),
    (Place::Calendar, "rail-calendar", Icon::Calendar),
    (Place::Tasks, "rail-tasks", Icon::Tasks),
    (Place::Topics, "rail-topics", Icon::Summary),
    (Place::Football, "rail-football", Icon::Football),
    (Place::Prayer, "rail-prayer", Icon::Prayer),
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
            Place::Tasks if self.tasks.read(cx).overdue_count(natizap_tasks::unix_now()) > 0 => {
                "Tasks · overdue"
            }
            Place::Tasks => "Tasks",
            Place::Topics => "Wallet",
            Place::Football
                if self
                    .places
                    .football
                    .as_ref()
                    .is_some_and(|pane| pane.read(cx).live_count() > 0) =>
            {
                "Football · live now"
            }
            Place::Football => "Football",
            Place::Prayer => "Prayer times",
        }
    }

    /// Shows `place` in the side column.
    pub(super) fn show_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.place;
        self.rail_chose(place, was);
        // A chat counts as on screen only while the chats place
        // shows: in Football, Channels or any other place its
        // arrivals stay unread and carry their badge.
        if place == Place::Chats {
            self.messages
                .update(cx, |messages, cx| messages.set_reading(true, cx));
            self.light_focused(cx);
        } else {
            self.chats.read(cx).open(None);
            self.messages
                .update(cx, |messages, cx| messages.set_reading(false, cx));
        }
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
            Place::Tasks => self.show_tasks_place(window, cx),
            Place::Topics => self.show_topics_place(window, cx),
            Place::Football => self.show_extras_place(Place::Football, cx),
            Place::Prayer => self.show_extras_place(Place::Prayer, cx),
        }
    }

    /// Opens the all-chats media, links and docs window on the
    /// account shown, as the rail's media and star buttons and the
    /// camera icon at the left of the label pills ask, the star on
    /// its Starred tab. Locked chats stay out: nothing of theirs
    /// shows.
    pub(super) fn browse_all_media(&mut self, starred: bool, cx: &mut Context<Self>) {
        let excluded: Vec<_> = self.chats.read(cx).locked_addresses().into_iter().collect();
        let recordings = self.desk.read(cx).recording_folder_path();
        self.focused_view().update(cx, |conversation, cx| {
            conversation.browse_all_media(excluded, starred, Some(recordings), cx);
        });
    }

    /// The rail, Chats lit unless your profile shows.
    pub(super) fn rail(&mut self, cx: &mut Context<Self>) -> Rail {
        let theme = *cx.theme();
        let live = self
            .places
            .football
            .as_ref()
            .map_or(0, |pane| pane.read(cx).live_count());
        let me = self.protocol.read(cx).me();
        let on_profile = self.own_shown;
        let archive_shown = self.chat_list.read(cx).archive_shown();
        let mut rail = Rail::new().top(mark(self.session.read(cx).state(), theme));
        // Unread chats sign on the rail itself, so another place
        // (Football, Channels, Tasks) never hides that messages
        // wait; archived unread signs on Archived. Muted and
        // snoozed chats sign too: their row badge is grey, but
        // a chat holding unread messages must never look read
        // from the rail. Locked chats sign in the folder they belong
        // to, as their row badge does there: leaving them out made the
        // counter vanish from a chat the moment it was locked. A locked
        // chat that is snoozed is counted with the snoozed ones, so it
        // is left out of the locked count here.
        let (unread_chats, unread_archived) = {
            let chats = self.chats.read(cx);
            let count = |rows: &[natizap_chats::ChatRow]| {
                rows.iter()
                    .filter(|row| row.unread > 0 || row.marked_unread)
                    .count()
            };
            let locked = |archived: bool| {
                chats
                    .locked()
                    .iter()
                    .filter(|row| row.archived == archived)
                    .filter(|row| row.snoozed_until.is_none())
                    .filter(|row| row.unread > 0 || row.marked_unread)
                    .count()
            };
            (
                count(chats.rows()) + count(chats.snoozed()) + locked(false),
                count(chats.archived()) + locked(true),
            )
        };
        for (place, id, icon) in PLACES {
            // Remote switches hide football/prayer whole, like recording.
            if (place == Place::Football && !natizap_ui::football_enabled())
                || (place == Place::Prayer && !natizap_ui::prayer_enabled())
            {
                continue;
            }
            let tooltip = if place == Place::Chats && unread_chats > 0 {
                format!("Chats · {} unread", count_label(unread_chats as u32))
            } else {
                self.place_tooltip(place, cx).to_owned()
            };
            let button = Button::new(id)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .round()
                .selected(
                    self.place == place && !on_profile && !(place == Place::Chats && archive_shown),
                )
                .tooltip(tooltip)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.show_place(place, window, cx);
                }));
            // The football live dot and the chats unread badge
            // share the button's slot; they never meet, each on
            // its own place.
            rail = rail.top(
                div()
                    .relative()
                    .child(button)
                    .when(place == Place::Football && live > 0, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .size(px(8.0))
                                .rounded_full()
                                .bg(rgb(theme.accent)),
                        )
                    })
                    .when(place == Place::Chats && unread_chats > 0, |slot| {
                        slot.child(div().absolute().top(px(-4.0)).right(px(-6.0)).child(badge(
                            count_label(unread_chats as u32),
                            BadgeTone::Accent,
                            theme,
                        )))
                    }),
            );
            // Archived sits directly under Chats, the list it filters.
            if place == Place::Chats {
                rail = rail.top(
                    div()
                        .relative()
                        .child(
                            Button::new("rail-archive")
                                .icon(Icon::Archive)
                                .variant(ButtonVariant::Ghost)
                                .round()
                                .selected(
                                    self.place == Place::Chats && archive_shown && !on_profile,
                                )
                                .tooltip(if unread_archived > 0 {
                                    format!(
                                        "Archived · {} unread",
                                        count_label(unread_archived as u32)
                                    )
                                } else {
                                    "Archived".to_owned()
                                })
                                .on_click(cx.listener(|root, _, window, cx| {
                                    root.show_place(Place::Chats, window, cx);
                                    root.chat_list.update(cx, |list, cx| list.show_archive(cx));
                                })),
                        )
                        .when(unread_archived > 0, |slot| {
                            slot.child(div().absolute().top(px(-4.0)).right(px(-6.0)).child(badge(
                                count_label(unread_archived as u32),
                                BadgeTone::Accent,
                                theme,
                            )))
                        }),
                );
            }
        }
        rail = rail.top(
            Button::new("rail-starred")
                .icon(Icon::Star)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip("Starred messages")
                .on_click(cx.listener(|root, _, _, cx| root.browse_all_media(true, cx))),
        );
        rail = rail.top(
            Button::new("rail-media")
                .icon(Icon::Camera)
                .variant(ButtonVariant::Ghost)
                .round()
                .tooltip("Media, links and docs")
                .on_click(cx.listener(|root, _, _, cx| root.browse_all_media(false, cx))),
        );
        rail = self.other_accounts(rail, cx);
        let focus = self.shared.focus.read(cx);
        let dnd_tooltip = if focus.is_on() {
            match focus.ends() {
                Some(ends) => format!(
                    "Do not disturb on · until {} · click to turn off, right-click for schedule",
                    ends.format("%H:%M")
                ),
                None => {
                    "Do not disturb on · click to turn off, right-click for schedule".to_owned()
                }
            }
        } else {
            "Do not disturb off · click to turn on, right-click for schedule".to_owned()
        };
        rail = rail.bottom(
            Button::new("rail-dnd")
                .icon(Icon::Moon)
                .variant(ButtonVariant::Ghost)
                .round()
                // On is unmistakable: an accent circle, not the
                // faint selected lens the other rail buttons wear.
                .highlighted(focus.is_on())
                .tooltip(dnd_tooltip)
                .on_click(cx.listener(|root, _, _, cx| {
                    root.shared.focus.update(cx, Focus::toggle);
                }))
                .on_right_click(cx.listener(|root, _, _, cx| {
                    root.open_settings_showing(Some("Do not disturb"), cx);
                })),
        );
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
            // The shown account's own badge and tooltip, as the other
            // accounts on the rail carry theirs.
            let (place, unread) = self
                .shared
                .accounts
                .read(cx)
                .cards()
                .iter()
                .enumerate()
                .find(|(_, card)| card.id == self.shared.accounts.read(cx).active())
                .map_or((1, 0), |(place, card)| (place + 1, card.unread));
            let mut tooltip = if name.is_empty() {
                format!("Profile · {}", me.phone.as_str())
            } else {
                format!("Profile · {name} · {}", me.phone.as_str())
            };
            if unread > 0 {
                tooltip.push_str(&format!(" · {} unread", count_label(unread)));
            }
            if place <= 9 && self.shared.accounts.read(cx).cards().len() > 1 {
                tooltip.push_str(&format!(" · Ctrl+{place}"));
            }
            rail = rail.bottom(
                div()
                    .relative()
                    .child(
                        rail_avatar(
                            "rail-me",
                            avatar(me.phone.as_str(), &name, picture, px(RAIL_AVATAR)),
                            on_profile,
                            theme,
                        )
                        .tooltip(natizap_ui::Tooltip::text(tooltip))
                        .on_click(cx.listener(|root, _, _, cx| root.toggle_own_profile(cx))),
                    )
                    .when(unread > 0, |slot| {
                        slot.child(div().absolute().top(px(-4.0)).right(px(-6.0)).child(badge(
                            count_label(unread),
                            BadgeTone::Accent,
                            theme,
                        )))
                    }),
            );
        }
        rail
    }

    /// Shows the settings over the chats: every feature's page, one
    /// category at a time.
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_showing(None, cx);
    }

    /// Shows the Backups page: a full backup before log out runs
    /// there, its progress in plain sight.
    pub(crate) fn open_backup_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_showing(Some("Backups"), cx);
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
        let status = self.status.clone();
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
        let diagnostics = messages.read(cx).diagnostics_lines();
        let mut pages = vec![
            SettingsPage::new(
                Icon::Palette,
                "Appearance",
                cx.new(|cx| ThemeSettings::new(themes, cx)),
            )
            .searchable(&[
                ("Theme", "colour scheme"),
                ("Language", ""),
                ("Customize", "make your own theme"),
                ("Glass thickness", "transparency"),
                ("Reduce transparency", ""),
                ("Reduce motion", "animation"),
            ]),
            SettingsPage::new(
                Icon::Bell,
                "Notifications",
                cx.new(|cx| NotificationSettings::new(notifier, cx)),
            )
            .searchable(&[
                (
                    "Notifications show as",
                    "floating cards system notifications off movable bottom-right",
                ),
                ("Play a sound", "ring chime"),
                ("Alert words", "notify even in muted chats"),
                ("Notifications", "message alerts"),
                (
                    "Show image preview",
                    "message text contacts groups hide preview",
                ),
            ]),
            SettingsPage::new(
                Icon::Chats,
                "Chats",
                cx.new(|cx| ChatSettings::new(messages.clone(), archived_hold, cx)),
            )
            .searchable(&[
                (
                    "Typing",
                    "show typing recording indicator names while typing hide",
                ),
                ("Check spelling", ""),
                ("Undo send", ""),
                (
                    "Automatic download",
                    "download rules photos videos documents",
                ),
                ("Download folder", "where downloads go"),
                ("Find photos by their text", "reading photos search"),
                ("No automatic downloads in archived chats", ""),
                ("Scheduled and reminders", "scheduled messages reminders"),
            ]),
            SettingsPage::new(
                Icon::Chats,
                "Startup",
                cx.new(|cx| StartupSettings::new(self.shared.layout.clone(), cx)),
            )
            .searchable(&[(
                "Open last chat on start",
                "startup restore tabs no chat open",
            )]),
            SettingsPage::new(
                Icon::Star,
                "Labels",
                cx.new(|cx| LabelSettings::new(chats, cx)),
            )
            .searchable(&[
                ("Sync labels with phone", "coloured labels lists"),
                ("Send labels to phone now", ""),
            ]),
            SettingsPage::new(
                Icon::Download,
                "Downloads",
                cx.new(|cx| DownloadSettings::new(messages.clone(), cx)),
            )
            .searchable(&[("Downloads", "download queue pause resume retry failed")]),
            SettingsPage::new(
                Icon::Archive,
                "Storage",
                cx.new(|cx| StorageSettings::new(messages, titles, locked, cx)),
            )
            .searchable(&[
                ("Storage", "space by chat and type"),
                ("Largest files", ""),
                ("Clean up", "delete old media duplicates"),
            ]),
            SettingsPage::new(
                Icon::Channel,
                "Channels",
                cx.new(|cx| ChannelSettings::new(channels, cx)),
            )
            .searchable(&[(
                "Download channel media automatically",
                "channel download rule",
            )]),
            SettingsPage::new(
                Icon::Status,
                "Status",
                cx.new(|cx| StatusSettings::new(status, cx)),
            )
            .searchable(&[(
                "Favourite contacts",
                "status saver auto-save favourite add remove",
            )]),
            SettingsPage::new(
                Icon::Call,
                "Calls",
                cx.new(|cx| CallSettings::new(desk, cx)),
            )
            .searchable(&[
                ("Ringtone", "what a call rings with"),
                ("Calls", "microphone speaker camera devices volume"),
            ]),
            SettingsPage::new(
                Icon::Contact,
                "Accounts",
                cx.new(|cx| AccountSettings::new(accounts, cx)),
            )
            .searchable(&[
                ("Add account", ""),
                ("Accounts", "unlink remove account shown now"),
            ]),
            SettingsPage::new(
                Icon::Agent,
                "Agents",
                cx.new(|cx| AgentSettings::new(mcp, cx)),
            )
            .searchable(&[
                ("Agents", "AI agents MCP"),
                (
                    "Use agent tools",
                    "list chats contacts read search send messages copy save json txt output share AI",
                ),
                ("Add YAYAChats to an agent", ""),
            ]),
            SettingsPage::new(
                Icon::Backup,
                "Backups",
                cx.new(|cx| BackupSettings::new(backups, cx)),
            )
            .searchable(&[
                ("Backup key", ""),
                ("Where and when", "backup folder schedule daily weekly"),
                ("Back up now", ""),
                ("Restore", "restore from a backup"),
                (
                    "Export settings",
                    "settings zip notes labels snooze scheduled themes",
                ),
                ("Import settings", "restore settings zip"),
            ]),
            SettingsPage::new(
                Icon::Moon,
                "Do not disturb",
                cx.new(|cx| FocusSettings::new(focus, cx)),
            )
            .searchable(&[
                ("Do not disturb", "silence notifications"),
                ("Schedule", "on a schedule"),
                ("Chats that get through", ""),
            ]),
            SettingsPage::new(
                Icon::Lock,
                "Privacy",
                cx.new(|cx| LockSettings::new(lock, cx)),
            )
            .searchable(&[
                ("App lock", "password lock YAYAChats"),
                ("Change password", ""),
                ("Lock when YAYAChats is in the background", ""),
                ("Privacy blur", "blur chats until you hover them"),
                ("Locked chats", ""),
            ]),
            SettingsPage::new(
                Icon::Tray,
                "Tray",
                cx.new(|cx| TraySettings::new(keep_running, cx)),
            )
            .searchable(&[("Show in the tray (near the clock)", "tray icon exit close")]),
            SettingsPage::new(
                Icon::Download,
                "Updates",
                cx.new(|cx| UpdateSettings::new(self.shared.updater.clone(), cx)),
            )
            .searchable(&[(
                "Auto update",
                "automatic update download install restart update done version",
            )]),
            SettingsPage::new(
                Icon::Summary,
                "About",
                cx.new(|_| AboutSettings::new(diagnostics)),
            )
            .searchable(&[
                (
                    "About",
                    "version build by author based natizap github license agpl copyright fork",
                ),
                ("Copy diagnostics", "diagnostics log report bug crash copy"),
            ]),
        ];
        // The Status page is the status saver whole; while the
        // owner's remote switch disables saving statuses, the
        // page is not listed at all.
        if !natizap_ui::status_download_enabled() {
            pages.retain(|page| page.title() != "Status");
        }
        let settings = cx.new(|cx| match shown {
            Some(shown) => SettingsWindow::new_showing(pages, shown, cx),
            None => SettingsWindow::new(pages, cx),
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
        cx.subscribe(&profile, |root, _, _: &OwnProfileAddAccount, cx| {
            root.close_own_profile(cx);
            let accounts = root.shared.accounts.clone();
            accounts.update(cx, |book, cx| book.add(cx));
        })
        .detach();
        cx.subscribe(&profile, |root, _, event: &OwnProfileLogOut, cx| {
            root.close_own_profile(cx);
            let accounts = root.shared.accounts.clone();
            let active = accounts.read(cx).active();
            let (delete_downloads, make_backup) = (event.delete_downloads, event.make_backup);
            accounts.update(cx, |book, cx| {
                book.log_out(active, delete_downloads, make_backup, cx)
            });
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
