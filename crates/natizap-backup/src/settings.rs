//! The backups page of the settings: the key, where backups go, how
//! often, and restoring one.

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Div, Entity, FontWeight, PathPromptOptions, SharedString, Window,
    div, px, rgb,
};
use natizap_ui::theme::{ActiveTheme as _, MONO_FONT, Theme};
use natizap_ui::{
    Alert, AlertTone, Button, ButtonVariant, Icon, TextInput, Tr as _, fill, progress, separator,
};

mod zip_section;

use crate::cloud::{CloudBackup, Provider};
use crate::keeper::{Activity, BackupReminder, Backups, Progress};
use crate::key::Opener;
use crate::preferences::{Destination, Encryption, Kind, Schedule, Weekday};
use crate::settings_zip::Summary;

/// The existing media folder the user settled on before linking:
/// `None` is the default media folder. The pairing screen keeps it
/// as the download folder and goes back to the QR code.
#[derive(Debug)]
pub struct MediaFolderPicked(pub Option<PathBuf>);

/// Restore failed or was skipped before linking: back to media choice.
#[derive(Debug)]
pub struct RestoreSkipped;

/// Changes how [`Backups`] are kept, and restores one: the backups page
/// of the settings window.
pub struct BackupSettings {
    backups: Entity<Backups>,
    /// A key just made, shown until the user says it is kept.
    fresh_key: Option<SharedString>,
    /// The backup picked to restore, while its key or password is
    /// asked for.
    restoring: Option<PathBuf>,
    /// The cloud backup picked to restore, likewise.
    restoring_cloud: Option<(Provider, CloudBackup)>,
    key_field: Entity<TextInput>,
    password_field: Entity<TextInput>,
    /// The reminder's own password field, shown after a backup
    /// button is pressed with no password set yet.
    reminder_password_field: Entity<TextInput>,
    /// Why the key typed was refused.
    key_problem: Option<SharedString>,
    /// A settings zip picked to import, checked and waiting for the
    /// user to say go: what it holds, and its entries.
    importing: Option<(Summary, Vec<(String, Vec<u8>)>)>,
    /// How the last settings export or import went.
    zip_note: Option<SharedString>,
    zip_busy: bool,
    /// From the pairing screen: restore options only, no backup
    /// options and no settings-backup choice.
    restore_only: bool,
    /// The media folder picked for the restore; `None` is the
    /// default media folder. It stays the folder coming media
    /// goes to after the restore.
    restore_media: Option<PathBuf>,
    /// The restart after a pairing restore is already counting.
    restarting: bool,
    /// An existing media folder picked before linking, while the
    /// same/default/another choice waits for OK.
    existing_media: Option<PathBuf>,
    /// In that choice, the default folder is the one picked.
    existing_use_default: bool,
    /// Restore was pressed and the media-folder confirmation
    /// (default path, or another path) waits for Confirm.
    confirming: bool,
    /// What opens the backup, kept from Restore until Confirm.
    pending_opener: Option<Opener>,
}

impl gpui::EventEmitter<MediaFolderPicked> for BackupSettings {}
impl gpui::EventEmitter<RestoreSkipped> for BackupSettings {}

impl std::fmt::Debug for BackupSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupSettings")
            .field("restore_only", &self.restore_only)
            .field("confirming", &self.confirming)
            .finish_non_exhaustive()
    }
}

impl BackupSettings {
    /// Shows and changes `backups`.
    pub fn new(backups: Entity<Backups>, cx: &mut Context<Self>) -> Self {
        Self::showing(backups, false, cx)
    }

    /// The pairing screen's page: restore options only.
    pub fn new_restore_only(backups: Entity<Backups>, cx: &mut Context<Self>) -> Self {
        Self::showing(backups, true, cx)
    }

    fn showing(backups: Entity<Backups>, restore_only: bool, cx: &mut Context<Self>) -> Self {
        cx.observe(&backups, |this, backups, cx| {
            // A restore before linking ends in a restart to the QR
            // code; say so on the page, then restart by itself.
            if this.restore_only
                && !this.restarting
                && *backups.read(cx).activity() == Activity::Restored
            {
                this.restarting = true;
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(2500))
                        .await;
                    cx.update(|cx| cx.restart());
                })
                .detach();
            }
            cx.notify();
        })
        .detach();
        let key_field =
            cx.new(|cx| TextInput::new("AGE-SECRET-KEY-PQ-1… or password", cx).masked());
        let password_field = cx.new(|cx| TextInput::new("Backup password", cx).masked());
        let reminder_password_field = cx.new(|cx| TextInput::new("Backup password", cx).masked());
        Self {
            backups,
            fresh_key: None,
            restoring: None,
            restoring_cloud: None,
            key_field,
            password_field,
            reminder_password_field,
            key_problem: None,
            importing: None,
            zip_note: None,
            zip_busy: false,
            restore_only,
            restore_media: None,
            restarting: false,
            existing_media: None,
            existing_use_default: false,
            confirming: false,
            pending_opener: None,
        }
    }

    fn new_key(&mut self, cx: &mut Context<Self>) {
        let key = self.backups.update(cx, Backups::new_key);
        self.fresh_key = Some(key.into());
        cx.notify();
    }

    fn save_key(&self, cx: &mut Context<Self>) {
        let Some(key) = self.fresh_key.clone() else {
            return;
        };
        let Some(dir) = std::env::home_dir() else {
            return;
        };
        let picking = cx.prompt_for_new_path(&dir, Some("yayachats-backup-key.txt"));
        cx.background_spawn(async move {
            match picking.await {
                Ok(Ok(Some(path))) => {
                    if let Err(error) = std::fs::write(&path, format!("{key}\n")) {
                        tracing::error!(%error, "could not save the backup key");
                    }
                }
                Ok(Err(error)) => tracing::warn!(%error, "could not ask where to save the key"),
                Ok(Ok(None)) | Err(_) => {}
            }
        })
        .detach();
    }

    /// Asks for a folder, with `then` given the one picked.
    fn pick(
        files: bool,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: Some(cx.tr("Choose").into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask for a path");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| then(this, path, cx));
        })
        .detach();
    }

    /// Restore pressed: check the key/password reads, then ask
    /// where the restored media goes before anything is restored.
    fn restore(&mut self, cx: &mut Context<Self>) {
        if self.restoring.is_none() && self.restoring_cloud.is_none() {
            return;
        }
        match Opener::parse(self.key_field.read(cx).text()) {
            Ok(opener) => {
                self.key_problem = None;
                self.pending_opener = Some(opener);
                self.confirming = true;
            }
            Err(error) => {
                self.key_problem = Some(cx.tr_text(&error.to_string()).to_owned().into());
            }
        }
        cx.notify();
    }

    /// The media folder confirmed: restore for real, into it.
    fn confirm_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opener) = self.pending_opener.take() else {
            return;
        };
        self.confirming = false;
        self.key_field
            .update(cx, |field, cx| field.clear(window, cx));
        let media = self.restore_media.clone();
        if let Some((provider, backup)) = self.restoring_cloud.clone() {
            self.backups.update(cx, |backups, cx| {
                backups.restore_cloud(provider, backup, opener, media, cx);
            });
        } else if let Some(file) = self.restoring.clone() {
            self.backups
                .update(cx, |backups, cx| backups.restore(file, opener, media, cx));
        }
        cx.notify();
    }
}

impl BackupSettings {
    fn key_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let backups = self.backups.read(cx);
        let encryption = backups.preferences().encryption;
        let has_key = backups.preferences().lock.is_some();
        let password_set = backups.password_set();
        let entity = self.backups.clone();
        let mut page = section(theme, cx.tr("Encryption"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(Encryption::ALL.map(|choice| {
                        let backups = entity.clone();
                        Button::new(SharedString::from(format!(
                            "backup-encryption-{}",
                            choice.name()
                        )))
                        .label(cx.tr(choice.name()))
                        .variant(if choice == encryption {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(move |_, _, cx| {
                            backups.update(cx, |backups, cx| {
                                backups.set_encryption(choice, cx);
                            });
                        })
                    })),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "A backup is sealed with the key or the password, not both. \
                         Restoring asks for whichever sealed it.",
                    )),
            );
        if encryption == Encryption::Password {
            page = page
                .child(row(
                    if password_set {
                        cx.tr("Backups are sealed with your password")
                    } else {
                        cx.tr("Set a backup password")
                    },
                    cx.tr(
                        "Kept only on this computer so backups can run by themselves; \
                         never in a backup. Type it again to restore anywhere.",
                    ),
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .h(px(36.0))
                                .flex()
                                .items_center()
                                .rounded(px(8.0))
                                .bg(rgb(theme.raised))
                                .text_size(px(13.0))
                                .child(self.password_field.clone()),
                        )
                        .child(
                            Button::new("backup-password-set")
                                .icon(Icon::Lock)
                                .label(cx.tr(if password_set {
                                    "Change password"
                                } else {
                                    "Set password"
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let password = this.password_field.read(cx).text().to_owned();
                                    if password.len() < 8 || password.contains('\n') {
                                        this.key_problem = Some(
                                            cx.tr("Use a password of at least 8 characters")
                                                .to_owned()
                                                .into(),
                                        );
                                        cx.notify();
                                        return;
                                    }
                                    this.key_problem = None;
                                    this.password_field
                                        .update(cx, |field, cx| field.clear(window, cx));
                                    this.backups.update(cx, |backups, cx| {
                                        backups.set_password(Some(password), cx);
                                    });
                                })),
                        )
                        .when(password_set, |buttons| {
                            buttons.child(
                                Button::new("backup-password-forget")
                                    .label(cx.tr("Forget"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backups.update(cx, |backups, cx| {
                                            backups.set_password(None, cx);
                                        });
                                    })),
                            )
                        }),
                )
                .children(self.key_problem.clone().map(|problem| {
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.alert))
                        .child(problem)
                }));
            return page;
        }
        if let Some(key) = self.fresh_key.clone() {
            let copied = key.clone();
            return page
                .child(
                    Alert::new(AlertTone::Warning, cx.tr("Keep this key somewhere safe"))
                        .description(cx.tr("Keep this key safe")),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.deep))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .child(key),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("backup-key-copy")
                                .icon(Icon::Copy)
                                .label(cx.tr("Copy"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copied.to_string(),
                                    ));
                                }),
                        )
                        .child(
                            Button::new("backup-key-save")
                                .icon(Icon::Download)
                                .label(cx.tr("Save as file…"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|this, _, _, cx| this.save_key(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("backup-key-done")
                                .label(cx.tr("I saved it"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fresh_key = None;
                                    cx.notify();
                                })),
                        ),
                );
        }
        if has_key {
            return page.child(
                row(
                    cx.tr("Backups are sealed with your key"),
                    cx.tr("New key; old backups need the old key"),
                    theme,
                )
                .child(
                    Button::new("backup-key-new")
                        .label(cx.tr("New key"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| this.new_key(cx))),
                ),
            );
        }
        page.child(
            row(
                cx.tr("Turn on backups"),
                cx.tr("Sealed with your key"),
                theme,
            )
            .child(
                Button::new("backup-key-make")
                    .icon(Icon::Lock)
                    .label(cx.tr("Make a key"))
                    .on_click(cx.listener(|this, _, _, cx| this.new_key(cx))),
            ),
        )
    }

    fn where_and_when(&self, cx: &mut Context<Self>) -> Div {
        let theme = *cx.theme();
        let backups = self.backups.read(cx);
        let preferences = backups.preferences().clone();
        let folder = preferences.folder.as_ref().map_or_else(
            || cx.tr("No folder chosen").to_owned(),
            |folder| folder.display().to_string(),
        );
        let destination_entity = self.backups.clone();
        let schedule_entity = self.backups.clone();
        let provider = Provider::of(preferences.destination);
        let connected = provider.is_some_and(|provider| backups.connected(provider));
        let configured = provider.is_some_and(|provider| backups.configured(provider));
        let busy = backups.activity().busy();
        let mut page = section(theme, cx.tr("Where and when")).child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(Destination::ALL.map(|choice| {
                    let backups = destination_entity.clone();
                    Button::new(SharedString::from(format!(
                        "backup-destination-{}",
                        choice.key()
                    )))
                    .label(cx.tr(choice.name()))
                    .variant(if choice == preferences.destination {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .on_click(move |_, _, cx| {
                        backups.update(cx, |backups, cx| {
                            backups.set_destination(choice, cx);
                        });
                    })
                })),
        );
        if let Some(provider) = provider {
            let connect_entity = self.backups.clone();
            let disconnect_entity = self.backups.clone();
            page = page.child(
                row(
                    if connected {
                        fill(
                            cx.tr("Signed in to {provider}"),
                            &[("provider", provider.name())],
                        )
                    } else if configured {
                        fill(
                            cx.tr("Not signed in to {provider}"),
                            &[("provider", provider.name())],
                        )
                    } else {
                        fill(
                            cx.tr("{provider} is not set up in this build yet"),
                            &[("provider", provider.name())],
                        )
                    },
                    fill(
                        cx.tr(
                            "After you connect, backups upload to your {provider} account, \
                             sealed before they leave this computer. The newest kept of each kind stay (below).",
                        ),
                        &[("provider", provider.name())],
                    ),
                    theme,
                )
                .when(connected && !busy, |row| {
                    row.child(
                        Button::new("backup-cloud-disconnect")
                            .label(cx.tr("Disconnect"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| {
                                disconnect_entity.update(cx, |backups, cx| {
                                    backups.disconnect(provider, cx);
                                });
                            }),
                    )
                })
                .when(!connected && configured && !busy, |row| {
                    row.child(
                        Button::new("backup-cloud-connect")
                            .label(fill(
                                cx.tr("Connect {provider}"),
                                &[("provider", provider.name())],
                            ))
                            .on_click(move |_, _, cx| {
                                connect_entity.update(cx, |backups, cx| {
                                    backups.connect(provider, cx);
                                });
                            }),
                    )
                }),
            );
        } else {
            page = page.child(
                row(cx.tr("Folder"), folder, theme).child(
                    Button::new("backup-folder")
                        .label(cx.tr("Choose…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| {
                            Self::pick(false, cx, |this, folder, cx| {
                                this.backups
                                    .update(cx, |backups, cx| backups.set_folder(folder, cx));
                            });
                        })),
                ),
            );
        }
        // fix573: how many backups of each kind to keep, 1 to 4,
        // default 2. Applies to the folder and to cloud alike;
        // older ones make room after the next backup.
        let keep_entity = self.backups.clone();
        page = page
            .child(row(
                cx.tr("Backups to keep"),
                cx.tr("Of each kind: DB backup (DB only and DB & Media together) and settings. Older ones are deleted after a new backup. Maximum 4."),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children([1usize, 2, 3, 4].map(|keep| {
                        let backups = keep_entity.clone();
                        Button::new(SharedString::from(format!("backup-keep-{keep}")))
                            .label(keep.to_string())
                            .variant(if keep == preferences.kept() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(move |_, _, cx| {
                                backups.update(cx, |backups, cx| {
                                    backups.set_keep(keep, cx);
                                });
                            })
                    })),
            );
        for kind in Kind::ALL {
            let chosen = match kind {
                Kind::Full => preferences.schedule,
                Kind::Light => preferences.light_schedule,
            };
            let detail = match kind {
                Kind::Full if preferences.media => cx.tr(
                    "DB & Media: all accounts, messages, settings and the \
                     media folder. Only the login keys stay out, so restoring \
                     links again with a QR code.",
                ),
                Kind::Full => cx.tr(
                    "DB only (not a full backup): database and settings, no \
                     media. Keep the media folder saved; after restoring, \
                     choose it again and it relinks automatically.",
                ),
                Kind::Light => cx.tr(
                    "Settings only: preferences, themes, notes, labels, scheduled \
                     messages. No messages or media, so it stays small.",
                ),
            };
            page = page.child(row(cx.tr(kind.label(preferences.media)), detail, theme)).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(Schedule::ALL.map(|schedule| {
                        let backups = schedule_entity.clone();
                        Button::new(SharedString::from(format!(
                            "backup-every-{}-{}",
                            kind.key(),
                            schedule.name()
                        )))
                        .label(cx.tr(schedule.name()))
                        .variant(if schedule == chosen {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(move |_, _, cx| {
                            backups.update(cx, |backups, cx| {
                                backups.set_schedule(kind, schedule, cx);
                            });
                        })
                    })),
            );
            if chosen != Schedule::Off {
                page = page.child(self.schedule_time_row(kind, &preferences, theme, cx));
            }
        }
        page
    }

    /// When a daily or weekly backup runs: the weekday for a
    /// weekly one, the time of day (local time) stepped by
    /// buttons, and when it next runs — or that a missed time
    /// runs at the next start.
    fn schedule_time_row(
        &self,
        kind: Kind,
        preferences: &crate::preferences::Preferences,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (schedule, time, day) = match kind {
            Kind::Full => (
                preferences.schedule,
                preferences.schedule_time,
                preferences.schedule_day,
            ),
            Kind::Light => (
                preferences.light_schedule,
                preferences.light_schedule_time,
                preferences.light_schedule_day,
            ),
        };
        let step = |id: String,
                    icon: Icon,
                    stepped: crate::preferences::DayTime,
                    entity: Entity<Backups>| {
            Button::new(SharedString::from(id))
                .icon(icon)
                .variant(ButtonVariant::Secondary)
                .on_click(move |_, _, cx| {
                    entity.update(cx, |backups, cx| {
                        backups.set_schedule_time(kind, stepped, cx);
                    });
                })
        };
        let entity = self.backups.clone();
        let mut row = div().flex().flex_wrap().items_center().gap_2();
        if schedule == Schedule::Weekly {
            row = row.children(Weekday::ALL.map(|choice| {
                let backups = entity.clone();
                Button::new(SharedString::from(format!(
                    "backup-day-{}-{}",
                    kind.key(),
                    choice.name()
                )))
                .label(cx.tr(choice.short()))
                .variant(if choice == day {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .on_click(move |_, _, cx| {
                    backups.update(cx, |backups, cx| {
                        backups.set_schedule_day(kind, choice, cx);
                    });
                })
            }));
        }
        row = row
            .child(cx.tr("at"))
            .child(step(
                format!("backup-hour-down-{}", kind.key()),
                Icon::Minus,
                time.stepped_hour(-1),
                entity.clone(),
            ))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(14.0))
                    .text_color(rgb(theme.text))
                    .child(format!("{:02}", time.hour)),
            )
            .child(step(
                format!("backup-hour-up-{}", kind.key()),
                Icon::Plus,
                time.stepped_hour(1),
                entity.clone(),
            ))
            .child(div().text_color(rgb(theme.text)).child(":"))
            .child(step(
                format!("backup-minute-down-{}", kind.key()),
                Icon::Minus,
                time.stepped_minute(-1),
                entity.clone(),
            ))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(14.0))
                    .text_color(rgb(theme.text))
                    .child(format!("{:02}", time.minute)),
            )
            .child(step(
                format!("backup-minute-up-{}", kind.key()),
                Icon::Plus,
                time.stepped_minute(1),
                entity,
            ));
        let next = match preferences.next_kind(kind, crate::keeper::now()) {
            Some(next) => fill(cx.tr("Next backup: {when}"), &[("when", &when(next))]),
            None => cx
                .tr("Due now — runs at the next start, or within a minute while YAYAChats runs")
                .to_owned(),
        };
        div().flex().flex_col().gap_2().child(row).child(
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(next),
        )
    }

    /// The reminder a backup button press leaves showing: do not
    /// forget the password (or key) sealing the backup, set one
    /// first when none is set — setting it here starts the backup
    /// that was asked for — and the backup path it goes to.
    fn reminder_panel(
        &self,
        reminder: &BackupReminder,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let backups = self.backups.read(cx);
        let encryption = backups.preferences().encryption;
        let password_set = backups.password_set();
        let has_key = backups.preferences().lock.is_some();
        let provider = Provider::of(backups.preferences().destination);
        let path = match (&reminder.path, provider) {
            (Some(path), _) => path.display().to_string(),
            (None, Some(provider)) => provider.name().to_owned(),
            (None, None) => cx.tr("No folder chosen").to_owned(),
        };
        let (title, detail) = match encryption {
            Encryption::Password if password_set => (
                cx.tr("Do not forget your backup password"),
                cx.tr(
                    "Restoring asks for this password. Without it, the backup cannot be opened.",
                ),
            ),
            Encryption::Password => (
                cx.tr("Set a backup password first"),
                cx.tr(
                    "No backup password is set yet. Set one here and the backup starts;                      do not forget it, restoring asks for it.",
                ),
            ),
            Encryption::Key if has_key => (
                cx.tr("Do not forget your backup key"),
                cx.tr(
                    "Restoring asks for this key. Without it, the backup cannot be opened.",
                ),
            ),
            Encryption::Key => (
                cx.tr("Make a backup key first"),
                cx.tr(
                    "No backup key is made yet. Make one and keep it safe;                      restoring asks for it.",
                ),
            ),
        };
        let kind = reminder.kind;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Alert::new(AlertTone::Warning, title).description(detail))
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .font_family(MONO_FONT)
                    .child(fill(cx.tr("Backup path: {path}"), &[("path", &path)])),
            );
        if encryption == Encryption::Password && !password_set {
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .rounded(px(8.0))
                            .bg(rgb(theme.raised))
                            .text_size(px(13.0))
                            .child(self.reminder_password_field.clone()),
                    )
                    .child(
                        Button::new("backup-reminder-password-set")
                            .icon(Icon::Lock)
                            .label(cx.tr("Set password"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let password =
                                    this.reminder_password_field.read(cx).text().to_owned();
                                if password.len() < 8 || password.contains('\n') {
                                    this.key_problem = Some(
                                        cx.tr("Use a password of at least 8 characters")
                                            .to_owned()
                                            .into(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                this.key_problem = None;
                                this.reminder_password_field
                                    .update(cx, |field, cx| field.clear(window, cx));
                                this.backups.update(cx, |backups, cx| {
                                    backups.set_password(Some(password), cx);
                                    // The backup the button asked
                                    // for starts now that it can be
                                    // sealed.
                                    backups.back_up(kind, cx);
                                });
                            })),
                    ),
            );
        }
        if encryption == Encryption::Key && !has_key {
            panel = panel.child(
                div().flex().child(
                    Button::new("backup-reminder-key-make")
                        .icon(Icon::Lock)
                        .label(cx.tr("Make a key"))
                        .on_click(cx.listener(|this, _, _, cx| this.new_key(cx))),
                ),
            );
        }
        panel.child(
            div().flex().justify_end().child(
                Button::new("backup-reminder-dismiss")
                    .label(cx.tr("Dismiss"))
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.backups
                            .update(cx, |backups, cx| backups.dismiss_reminder(cx));
                    })),
            ),
        )
    }

    fn now_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let backups = self.backups.read(cx);
        let preferences = backups.preferences().clone();
        let busy = backups.activity().busy();
        let pending = backups.pending_upload();
        let activity = backups.activity().clone();
        let (status, progress): (Option<SharedString>, Option<Progress>) = match &activity {
            Activity::Working(progress) => (Some(progress_text(*progress, cx)), Some(*progress)),
            Activity::Failed(error)
                if self.restoring.is_none() && self.restoring_cloud.is_none() =>
            {
                (
                    Some(
                        fill(
                            cx.tr("The last backup failed: {error}"),
                            &[("error", error)],
                        )
                        .into(),
                    ),
                    None,
                )
            }
            _ => (None, None),
        };
        let mut page = section(theme, cx.tr("Back up now"));
        if let Some(reminder) = backups.reminder().cloned() {
            page = page.child(self.reminder_panel(&reminder, theme, cx));
        }
        if let Some(status) = status {
            page = page.child(row(status, SharedString::default(), theme));
        }
        page = page.children(progress.map(|progress| progress_bar(progress, theme)));
        // fix590: DB & Media (default for new users), or DB only;
        // DB only is not a full backup. fix574: database/settings
        // only. Off warns plainly: media is not in the backup and
        // the folder must be kept saved; after restore it is
        // chosen again and the index relinks it automatically.
        let media_entity = self.backups.clone();
        page = page
            .child(row(
                cx.tr("Backup includes"),
                if preferences.media {
                    cx.tr("Database, settings and the media/download folder.")
                } else {
                    cx.tr("Warning: database and settings only. Media will NOT be restored from this backup - keep your media/download folder saved. After restoring, choose that folder again and it relinks automatically.")
                },
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children([(true, "DB & Media"), (false, "DB only")].map(
                        |(media, label)| {
                            let backups = media_entity.clone();
                            Button::new(SharedString::from(format!(
                                "backup-media-{media}"
                            )))
                            .label(cx.tr(label))
                            .variant(if media == preferences.media {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(move |_, _, cx| {
                                backups.update(cx, |backups, cx| {
                                    backups.set_media(media, cx);
                                });
                            })
                        },
                    )),
            );
        for kind in Kind::ALL {
            let last = match preferences.last_of(kind) {
                Some(last) => fill(cx.tr("Last backup: {when}"), &[("when", &when(last))]),
                None => cx.tr("No backup yet").to_owned(),
            };
            page = page.child(
                row(
                    fill(
                        cx.tr("{kind} — {last}"),
                        &[("kind", cx.tr(kind.label(preferences.media))), ("last", &last)],
                    ),
                    SharedString::default(),
                    theme,
                )
                // Pressable even when not ready (no password or
                // key set, no folder): pressing shows the
                // reminder that says what to set first.
                .when(!busy && pending.is_none(), |row| {
                    row.child(
                        Button::new(SharedString::from(format!("backup-now-{}", kind.key())))
                            .label(fill(
                                cx.tr("Back up {kind} now"),
                                &[("kind", cx.tr(kind.label(preferences.media)))],
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.backups
                                    .update(cx, |backups, cx| backups.back_up(kind, cx));
                            })),
                    )
                }),
            );
        }
        page.when(pending.is_some() && !busy, |page| {
            page.child(
                row(
                    cx.tr("An upload was interrupted; resuming sends only what is missing."),
                    SharedString::default(),
                    theme,
                )
                .child(
                    Button::new("backup-resume-upload")
                        .label(cx.tr("Resume upload"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.backups.update(cx, Backups::resume_upload);
                        })),
                ),
            )
        })
    }

    fn cloud_section(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let backups = self.backups.read(cx);
        let provider = Provider::of(backups.preferences().destination)?;
        if !backups.connected(provider) {
            return None;
        }
        let busy = backups.activity().busy();
        let list = backups.cloud_list().to_vec();
        let refresh_entity = self.backups.clone();
        let mut page = section(
            theme,
            &fill(
                cx.tr("Backups in {provider}"),
                &[("provider", provider.name())],
            ),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("backup-cloud-refresh")
                        .label(cx.tr("Refresh list"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(move |_, _, cx| {
                            refresh_entity.update(cx, |backups, cx| {
                                backups.refresh_list(provider, cx);
                            });
                        }),
                )
                .children(Kind::ALL.into_iter().filter_map(|kind| {
                    let latest = list.iter().find(|backup| backup.kind() == kind)?.clone();
                    (!busy).then(|| {
                        Button::new(SharedString::from(format!(
                            "backup-cloud-latest-{}",
                            kind.key()
                        )))
                        .label(fill(
                            cx.tr("Restore latest {kind}…"),
                            &[("kind", cx.tr(kind.name()))],
                        ))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.restoring = None;
                            this.restoring_cloud = Some((provider, latest.clone()));
                            this.key_problem = None;
                            cx.notify();
                        }))
                    })
                })),
        );
        if list.is_empty() {
            page = page.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No cloud backups listed yet. Refresh the list.")),
            );
        }
        for backup in list {
            let chosen = backup.clone();
            page = page.child(
                row(
                    backup.name.clone(),
                    format!(
                        "{} · {} · {}",
                        cx.tr(Kind::name_of(&backup.name)),
                        size_text(backup.size),
                        backup.modified
                    ),
                    theme,
                )
                .when(!busy, |row| {
                    row.child(
                        Button::new(SharedString::from(format!(
                            "backup-cloud-restore-{}",
                            backup.id
                        )))
                        .label(cx.tr("Restore…"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.restoring = None;
                            this.restoring_cloud = Some((provider, chosen.clone()));
                            this.key_problem = None;
                            cx.notify();
                        })),
                    )
                }),
            );
        }
        Some(page)
    }

    fn default_media_path() -> String {
        crate::default_media_folder().map_or_else(
            || "Downloads\\YAYAChats".to_owned(),
            |folder| folder.display().to_string(),
        )
    }

    /// After Restore is pressed: where the restored media lands,
    /// the default media folder (path shown) or another path
    /// browsed for, which then stays the folder coming media
    /// goes to. Confirm starts the restore; Cancel goes back.
    fn restore_media_confirmation(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let chosen = self.restore_media.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row(
                cx.tr("Restore media folder"),
                cx.tr(
                    "Restored media goes here, and media downloaded after the restore goes here too.",
                ),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("backup-restore-media-default")
                            .label(cx.tr("Use default folder"))
                            .variant(if chosen.is_none() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restore_media = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .font_family(MONO_FONT)
                            .child(Self::default_media_path()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("backup-restore-media-another")
                            .label(cx.tr("Use existing Media folder"))
                            .variant(if chosen.is_some() {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|_, _, _, cx| {
                                Self::pick(false, cx, |this, folder, cx| {
                                    this.restore_media = Some(folder);
                                    cx.notify();
                                });
                            })),
                    )
                    .child(
                        Button::new("backup-restore-media-new")
                            .label(cx.tr("Use new Media folder"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|_, _, _, cx| {
                                Self::pick(false, cx, |this, folder, cx| {
                                    let _ = std::fs::create_dir_all(&folder);
                                    this.restore_media = Some(folder);
                                    cx.notify();
                                });
                            })),
                    )
                    .children(chosen.map(|folder| {
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .font_family(MONO_FONT)
                            .child(folder.display().to_string())
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("backup-restore-confirm-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirming = false;
                                this.pending_opener = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("backup-restore-confirm")
                            .label(cx.tr("Confirm"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_restore(window, cx);
                            })),
                    ),
            )
    }

    /// An existing media folder was picked before linking: use
    /// that same folder, the default, or browse for another.
    /// OK hands the choice to the pairing screen.
    fn existing_media_choice(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let existing = self.existing_media.clone().unwrap_or_default();
        let use_default = self.existing_use_default;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row(
                cx.tr("Media folder"),
                cx.tr("Coming media goes to the folder you keep here."),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("backup-existing-media-same")
                            .label(cx.tr("Use same existing media folder"))
                            .variant(if use_default {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Primary
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.existing_use_default = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .font_family(MONO_FONT)
                            .child(existing.display().to_string()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("backup-existing-media-default")
                            .label(cx.tr("Use default media folder"))
                            .variant(if use_default {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.existing_use_default = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .font_family(MONO_FONT)
                            .child(Self::default_media_path()),
                    ),
            )
            .child(
                div().flex().child(
                    Button::new("backup-existing-media-another")
                        .label(cx.tr("Choose another path"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| {
                            Self::pick(false, cx, |this, folder, cx| {
                                this.existing_media = Some(folder);
                                this.existing_use_default = false;
                                cx.notify();
                            });
                        })),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("backup-existing-media-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.existing_media = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("backup-existing-media-ok")
                            .label(cx.tr("OK"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let picked = if this.existing_use_default {
                                    None
                                } else {
                                    this.existing_media.clone()
                                };
                                this.existing_media = None;
                                cx.emit(MediaFolderPicked(picked));
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Restoring from Google Drive before linking: connect when
    /// not signed in, then the full backups there, newest first.
    fn google_restore(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let provider = Provider::GoogleDrive;
        let backups = self.backups.read(cx);
        let busy = backups.activity().busy();
        let mut page = div().flex().flex_col().gap_2().child(row(
            cx.tr("Restore from Google Drive"),
            cx.tr("Restore from your Google Drive account"),
            theme,
        ));
        if !backups.configured(provider) {
            return page.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Google Drive is not set up in this build yet")),
            );
        }
        if !backups.connected(provider) {
            return page.child(
                div().flex().child(
                    Button::new("backup-google-connect")
                        .label(cx.tr("Connect Google Drive"))
                        .when(busy, |button| button.variant(ButtonVariant::Secondary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.backups.update(cx, |backups, cx| {
                                backups.connect(Provider::GoogleDrive, cx);
                            });
                        })),
                ),
            );
        }
        let list: Vec<CloudBackup> = backups
            .cloud_list()
            .iter()
            .filter(|backup| backup.kind() == Kind::Full)
            .cloned()
            .collect();
        page = page.child(
            div().flex().child(
                Button::new("backup-google-refresh")
                    .label(cx.tr("Refresh list"))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.backups.update(cx, |backups, cx| {
                            backups.refresh_list(Provider::GoogleDrive, cx);
                        });
                    })),
            ),
        );
        if list.is_empty() {
            page = page.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("No cloud backups listed yet. Refresh the list.")),
            );
        }
        for backup in list {
            let chosen = backup.clone();
            page = page.child(
                row(
                    backup.name.clone(),
                    format!("{} · {}", size_text(backup.size), backup.modified),
                    theme,
                )
                .when(!busy, |row| {
                    row.child(
                        Button::new(SharedString::from(format!(
                            "backup-google-restore-{}",
                            backup.id
                        )))
                        .label(cx.tr("Restore…"))
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.restoring = None;
                            this.restoring_cloud = Some((Provider::GoogleDrive, chosen.clone()));
                            this.key_problem = None;
                            cx.notify();
                        })),
                    )
                }),
            );
        }
        page
    }

    fn restore_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let activity = self.backups.read(cx).activity().clone();
        let section = section(theme, cx.tr("Restore"));
        if activity == Activity::Restored {
            let media_note = match self.backups.read(cx).restored_media() {
                Some((0, _)) => " This backup contains no media files, so no media will be restored (a backup made before media was packed, or a settings backup).".to_owned(),
                Some((files, bytes)) => format!(
                    " Backup media: {files} files, {:.1} MB, landing in the chosen media folder.",
                    bytes as f64 / 1_000_000.0
                ),
                None => String::new(),
            };
            if self.restore_only {
                return section.child(Alert::new(
                    AlertTone::Info,
                    cx.tr("Restore done. YAYAChats will restart now."),
                )
                .description(format!(
                    "{}{media_note}",
                    cx.tr(
                        "After the restart, link again with the QR code: the link is never in a backup.",
                    )
                )));
            }
            return section.child(
                row(
                    cx.tr("The backup is ready"),
                    format!(
                        "{}{media_note}",
                        cx.tr(
                            "YAYAChats puts it in place when it starts again, then asks to link again with a QR code: the link is never in a backup.",
                        )
                    ),
                    theme,
                )
                .child(
                    Button::new("backup-restart")
                        .label(cx.tr("Restart now"))
                        .on_click(|_, _, cx| cx.restart()),
                ),
            );
        }
        if self.existing_media.is_some() {
            return section.child(self.existing_media_choice(theme, cx));
        }
        if self.restoring.is_none() && self.restoring_cloud.is_none() {
            let mut page = section
                .child(row(
                    cx.tr("Restore from a backup"),
                    if self.restore_only {
                        cx.tr(
                            "Chats, messages, media and settings come back; after the restart, link again with the QR code.",
                        )
                    } else {
                        cx.tr(
                            "A DB & Media backup replaces everything here but the login; \
                             a DB only backup replaces the database and settings, and \
                             the media folder is chosen again after. A settings backup \
                             replaces only the settings. Restoring before linking works \
                             too; after the restart, link again with the QR code.",
                        )
                    },
                    theme,
                ));
            // Before linking there is no settings-only choice to
            // make: a full backup is the restore on offer.
            let kinds: &[Kind] = if self.restore_only {
                &[Kind::Full]
            } else {
                &Kind::ALL
            };
            for kind in kinds.iter().copied() {
                page = page.child(
                    row(
                        fill(cx.tr("Restore a {kind}"), &[("kind", cx.tr(kind.name()))]),
                        match kind {
                            Kind::Full => cx.tr("A DB & Media or DB only backup file"),
                            Kind::Light => cx.tr("Settings, notes and labels only"),
                        },
                        theme,
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "backup-restore-pick-{}",
                            kind.key()
                        )))
                        .label(cx.tr("Choose a backup…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| {
                            Self::pick(true, cx, |this, file, cx| {
                                this.restoring = Some(file);
                                this.restoring_cloud = None;
                                this.key_problem = None;
                                cx.notify();
                            });
                        })),
                    ),
                );
            }
            if self.restore_only {
                page = page.child(self.google_restore(theme, cx)).child(
                    row(
                        cx.tr("Choose existing media folder"),
                        cx.tr("Old downloads stay linked to their messages"),
                        theme,
                    )
                    .child(
                        Button::new("backup-existing-media-browse")
                            .label(cx.tr("Browse"))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|_, _, _, cx| {
                                Self::pick(false, cx, |this, folder, cx| {
                                    this.existing_media = Some(folder);
                                    this.existing_use_default = false;
                                    cx.notify();
                                });
                            })),
                    ),
                );
            }
            return page;
        }
        if self.confirming {
            return section.child(self.restore_media_confirmation(theme, cx));
        }
        let problem = self.key_problem.clone().or(match &activity {
            Activity::Failed(error) => Some(error.clone()),
            _ => None,
        });
        let name = match (&self.restoring, &self.restoring_cloud) {
            (_, Some((provider, backup))) => {
                format!("{} · {}", provider.name(), backup.name)
            }
            (Some(file), None) => file
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            (None, None) => String::new(),
        };
        let progress = match &activity {
            Activity::Working(progress) => Some(*progress),
            _ => None,
        };
        section
            .child(row(cx.tr("Type the backup's key or password"), name, theme))
            .child(
                div()
                    .px_3()
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .rounded(px(8.0))
                    .bg(rgb(theme.raised))
                    .text_size(px(13.0))
                    .child(div().flex_1().min_w_0().child(self.key_field.clone())),
            )
            .children(problem.clone().map(|problem| {
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.alert))
                    .child(cx.tr_text(&problem).to_owned())
            }))
            .when(self.restore_only && problem.is_some(), |section| {
                section.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("backup-restore-retry")
                                .label(cx.tr("Retry"))
                                .on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
                        )
                        .child(
                            Button::new("backup-restore-another")
                                .label(cx.tr("Choose another backup"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.restoring = None;
                                    this.restoring_cloud = None;
                                    this.key_problem = None;
                                    this.confirming = false;
                                    this.pending_opener = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("backup-restore-skip")
                                .label(cx.tr("Continue without restore"))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(RestoreSkipped))),
                        ),
                )
            })
            .children(progress.map(|progress| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(progress_text(progress, cx))
                    .child(progress_bar(progress, theme))
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("backup-restore-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restoring = None;
                                this.restoring_cloud = None;
                                this.key_problem = None;
                                this.confirming = false;
                                this.pending_opener = None;
                                cx.notify();
                            })),
                    )
                    .when(!activity.busy(), |buttons| {
                        buttons.child(
                            Button::new("backup-restore")
                                .label(cx.tr("Restore"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let _ = window;
                                    this.restore(cx);
                                })),
                        )
                    }),
            )
    }
}

impl Render for BackupSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        if self.restore_only {
            return div()
                .flex()
                .flex_col()
                .child(self.restore_section(theme, cx));
        }
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_5()
                    .pt_3()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Back up your history")),
            )
            // fix590 arrange: back up now (with the DB & Media /
            // DB only choice) first, then where/when, encryption,
            // cloud list, settings zip, restore last.
            .child(self.now_section(theme, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.where_and_when(cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.key_section(theme, cx))
            .children(self.cloud_section(theme, cx).map(|cloud| {
                div()
                    .flex()
                    .flex_col()
                    .child(div().px_5().py_1().child(separator(theme)))
                    .child(cloud)
            }))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.settings_zip_section(theme, cx))
            .child(div().px_5().py_1().child(separator(theme)))
            .child(self.restore_section(theme, cx))
    }
}

/// A part of the page under its heading.
fn section(theme: Theme, heading: &str) -> Div {
    div().flex().flex_col().gap_3().px_5().py_3().child(
        div()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.muted))
            .child(heading.to_owned()),
    )
}

/// A setting's name and what it means, with room for its control after.
fn row(label: impl Into<SharedString>, detail: impl Into<SharedString>, theme: Theme) -> Div {
    let detail = detail.into();
    div().flex().items_center().gap_3().child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(label.into())
            .when(!detail.is_empty(), |text| {
                text.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(detail),
                )
            }),
    )
}

/// When a backup was taken, as the settings say it.
fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(String::new, |at| {
        at.with_timezone(&chrono::Local)
            .format("%d/%m/%Y %H:%M")
            .to_string()
    })
}

/// "Uploading… 45% (12 MB of 27 MB)", or the stage alone while it has
/// no measure.
fn progress_text(progress: Progress, cx: &App) -> SharedString {
    let stage = cx.tr(progress.stage.name()).to_owned();
    match progress.percent() {
        Some(percent) if progress.files > 0 => format!(
            "{stage} {percent}% ({} of {}, {} media files)",
            size_text(progress.done),
            size_text(progress.total),
            progress.files
        )
        .into(),
        Some(percent) => format!(
            "{stage} {percent}% ({} of {})",
            size_text(progress.done),
            size_text(progress.total)
        )
        .into(),
        None => stage.into(),
    }
}

/// The progress bar under a running job.
fn progress_bar(done: Progress, theme: Theme) -> Div {
    progress(done.percent().unwrap_or(0) as f32 / 100.0, theme)
}

/// A byte count as the settings say it.
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}
