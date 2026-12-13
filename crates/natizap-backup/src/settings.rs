//! The backups page of the settings: the key, where backups go, how
//! often, and restoring one.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, FontWeight, PathPromptOptions, SharedString, Window, div,
    px, rgb,
};
use natizap_ui::theme::{ActiveTheme as _, MONO_FONT, Theme};
use natizap_ui::{
    Alert, AlertTone, Button, ButtonVariant, Icon, Switch, TextInput, Tr as _, fill, separator,
};

mod zip_section;

use crate::keeper::{Activity, Backups};
use crate::key::BackupKey;
use crate::preferences::Schedule;
use crate::settings_zip::Summary;

/// Changes how [`Backups`] are kept, and restores one: the backups page
/// of the settings window.
#[derive(Debug)]
pub struct BackupSettings {
    backups: Entity<Backups>,
    /// A key just made, shown until the user says it is kept.
    fresh_key: Option<SharedString>,
    /// The backup picked to restore, while its key is asked for.
    restoring: Option<PathBuf>,
    key_field: Entity<TextInput>,
    /// Why the key typed was refused.
    key_problem: Option<SharedString>,
    /// A settings zip picked to import, checked and waiting for the
    /// user to say go: what it holds, and its entries.
    importing: Option<(Summary, Vec<(String, Vec<u8>)>)>,
    /// How the last settings export or import went.
    zip_note: Option<SharedString>,
    zip_busy: bool,
}

impl BackupSettings {
    /// Shows and changes `backups`.
    pub fn new(backups: Entity<Backups>, cx: &mut Context<Self>) -> Self {
        cx.observe(&backups, |_, _, cx| cx.notify()).detach();
        let key_field = cx.new(|cx| TextInput::new("AGE-SECRET-KEY-PQ-1…", cx));
        Self {
            backups,
            fresh_key: None,
            restoring: None,
            key_field,
            key_problem: None,
            importing: None,
            zip_note: None,
            zip_busy: false,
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
        let picking = cx.prompt_for_new_path(&dir, Some("natizap-backup-key.txt"));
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

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.restoring.clone() else {
            return;
        };
        match BackupKey::parse(self.key_field.read(cx).text()) {
            Ok(key) => {
                self.key_problem = None;
                self.key_field
                    .update(cx, |field, cx| field.clear(window, cx));
                self.backups
                    .update(cx, |backups, cx| backups.restore(file, key, cx));
            }
            Err(error) => {
                self.key_problem = Some(cx.tr_text(&error.to_string()).to_owned().into());
            }
        }
        cx.notify();
    }
}

impl BackupSettings {
    fn key_section(&self, has_key: bool, theme: Theme, cx: &mut Context<Self>) -> Div {
        if let Some(key) = self.fresh_key.clone() {
            let copied = key.clone();
            return section(theme, cx.tr("Your backup key"))
                .child(
                    Alert::new(AlertTone::Warning, cx.tr("Keep this key somewhere safe"))
                        .description(cx.tr(
                            "YAYAChats does not keep it. Without it, no one can open your \
                             backups, not even you.",
                        )),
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
            return section(theme, cx.tr("Backup key")).child(
                row(
                    cx.tr("Backups are sealed with your key"),
                    cx.tr("Lost it? Make a new one; older backups still need the old key."),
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
        section(theme, cx.tr("Backup key")).child(
            row(
                cx.tr("Turn on backups"),
                cx.tr(
                    "YAYAChats makes a key only you keep; backups are sealed with it, so a \
                     copy of the folder reveals nothing.",
                ),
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
        let backups_entity = self.backups.clone();
        let media_entity = self.backups.clone();
        section(theme, cx.tr("Where and when"))
            .child(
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
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(Schedule::ALL.map(|schedule| {
                        let backups = backups_entity.clone();
                        Button::new(SharedString::from(format!(
                            "backup-every-{}",
                            schedule.name()
                        )))
                        .label(cx.tr(schedule.name()))
                        .variant(if schedule == preferences.schedule {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(move |_, _, cx| {
                            backups.update(cx, |backups, cx| backups.set_schedule(schedule, cx));
                        })
                    })),
            )
            .child(
                row(
                    cx.tr("Include photos, videos and documents"),
                    cx.tr("Larger backups, but nothing to download again."),
                    theme,
                )
                .child(Switch::new("backup-media", preferences.media).on_toggle(
                    move |media, _, cx| {
                        media_entity.update(cx, |backups, cx| backups.set_media(media, cx));
                    },
                )),
            )
    }

    fn now_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let backups = self.backups.read(cx);
        let preferences = backups.preferences();
        let ready = preferences.folder.is_some() && preferences.lock.is_some();
        let status: SharedString = match backups.activity() {
            Activity::BackingUp => cx.tr("Backing up…").to_owned().into(),
            Activity::Failed(error) if self.restoring.is_none() => fill(
                cx.tr("The last backup failed: {error}"),
                &[("error", error)],
            )
            .into(),
            _ => match preferences.last {
                Some(last) => fill(cx.tr("Last backup: {when}"), &[("when", &when(last))]).into(),
                None => cx.tr("No backup yet").to_owned().into(),
            },
        };
        let busy = backups.activity() == &Activity::BackingUp;
        section(theme, cx.tr("Back up now")).child(
            row(status, SharedString::default(), theme).when(ready && !busy, |row| {
                row.child(
                    Button::new("backup-now")
                        .label(cx.tr("Back up now"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.backups.update(cx, Backups::back_up);
                        })),
                )
            }),
        )
    }

    fn restore_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let activity = self.backups.read(cx).activity().clone();
        let section = section(theme, cx.tr("Restore"));
        if activity == Activity::Restored {
            return section.child(
                row(
                    cx.tr("The backup is ready"),
                    cx.tr("YAYAChats puts it in place when it starts again."),
                    theme,
                )
                .child(
                    Button::new("backup-restart")
                        .label(cx.tr("Restart now"))
                        .on_click(|_, _, cx| cx.restart()),
                ),
            );
        }
        let Some(file) = self.restoring.clone() else {
            return section.child(
                row(
                    cx.tr("Restore from a backup"),
                    cx.tr(
                        "Replaces the chats and messages here with the backup's. The link to \
                         your phone stays.",
                    ),
                    theme,
                )
                .child(
                    Button::new("backup-restore-pick")
                        .label(cx.tr("Choose a backup…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| {
                            Self::pick(true, cx, |this, file, cx| {
                                this.restoring = Some(file);
                                this.key_problem = None;
                                cx.notify();
                            });
                        })),
                ),
            );
        };
        let problem = self.key_problem.clone().or(match &activity {
            Activity::Failed(error) => Some(error.clone()),
            _ => None,
        });
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        section
            .child(row(cx.tr("Type the backup's key"), name, theme))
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
            .children(problem.map(|problem| {
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.alert))
                    .child(cx.tr_text(&problem).to_owned())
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
                                this.key_problem = None;
                                cx.notify();
                            })),
                    )
                    .when(activity != Activity::Restoring, |buttons| {
                        buttons.child(
                            Button::new("backup-restore")
                                .label(cx.tr("Restore"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.restore(window, cx);
                                })),
                        )
                    }),
            )
    }
}

impl Render for BackupSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let has_key = self.backups.read(cx).preferences().lock.is_some();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_5()
                    .pt_3()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(
                        "WhatsApp sends a linked device its history only once. Back it up, \
                         and it is never lost.",
                    )),
            )
            .child(self.key_section(has_key, theme, cx))
            .when(has_key && self.fresh_key.is_none(), |page| {
                page.child(div().px_5().py_1().child(separator(theme)))
                    .child(self.where_and_when(cx))
                    .child(self.now_section(theme, cx))
            })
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
