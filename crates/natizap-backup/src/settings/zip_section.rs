//! The settings-only zip on the backups page: export, and import with
//! a summary to confirm first. See [`crate::settings_zip`].

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{Context, Div, div, px, rgb};
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _, fill};

use super::{BackupSettings, row, section, when};
use crate::keeper::Backups;
use crate::settings_zip;

impl BackupSettings {
    /// Asks where the settings zip goes, then writes it there.
    fn export_settings(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = std::env::home_dir() else {
            return;
        };
        let data_dir = self.backups.read(cx).data_dir().to_owned();
        let name = chrono::Local::now().format("yayachats-settings-%Y-%m-%d.zip");
        let picking = cx.prompt_for_new_path(&dir, Some(&name.to_string()));
        self.zip_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let path = match picking.await {
                Ok(Ok(Some(path))) => path,
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.zip_busy = false;
                        cx.notify();
                    });
                    return;
                }
            };
            let writing = cx.background_spawn(async move {
                settings_zip::export(&data_dir, &path).map(|summary| (path, summary))
            });
            let written = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.zip_busy = false;
                this.zip_note = Some(match written {
                    Ok((path, summary)) => fill(
                        cx.tr("Settings exported to {path} ({files} files)."),
                        &[
                            ("path", &path.display().to_string()),
                            ("files", &summary.files.to_string()),
                        ],
                    )
                    .into(),
                    Err(error) => fill(
                        cx.tr("The settings could not be exported: {error}"),
                        &[("error", &cx.tr_text(&error.to_string()).to_owned())],
                    )
                    .into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Checks the settings zip at `file` and holds it for confirming.
    fn inspect_settings(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        self.zip_busy = true;
        self.zip_note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let checking = cx.background_spawn(async move { settings_zip::inspect(&file) });
            let checked = checking.await;
            let _ = this.update(cx, |this, cx| {
                this.zip_busy = false;
                match checked {
                    Ok((summary, entries)) => {
                        this.importing = Some((summary, entries));
                    }
                    Err(error) => {
                        this.zip_note = Some(
                            fill(
                                cx.tr("That file cannot be imported: {error}"),
                                &[("error", &cx.tr_text(&error.to_string()).to_owned())],
                            )
                            .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Stages the confirmed settings import for the next start.
    fn import_settings(&mut self, cx: &mut Context<Self>) {
        let Some((_, entries)) = self.importing.take() else {
            return;
        };
        let data_dir = self.backups.read(cx).data_dir().to_owned();
        self.zip_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let staging =
                cx.background_spawn(async move { settings_zip::stage(&data_dir, &entries) });
            let staged = staging.await;
            let _ = this.update(cx, |this, cx| {
                this.zip_busy = false;
                match staged {
                    Ok(()) => {
                        this.zip_note = Some(
                            cx.tr("Settings imported. They take their place when \
                                 YAYAChats starts again.")
                                .to_owned()
                                .into(),
                        );
                        this.backups.update(cx, Backups::settings_staged);
                    }
                    Err(error) => {
                        this.zip_note = Some(
                            fill(
                                cx.tr("The settings could not be imported: {error}"),
                                &[("error", &cx.tr_text(&error.to_string()).to_owned())],
                            )
                            .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The settings alone as one zip: out, and back in again.
    pub(super) fn settings_zip_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let section = section(theme, cx.tr("Settings only (.zip)"));
        let section = section.child(row(
            cx.tr("Export settings"),
            cx.tr(
                "One zip with your settings, notes, tags and follow-ups, labels, \
                     snoozes, scheduled messages and reminders, download rules, \
                     privacy choices and themes. It never holds your login or \
                     session keys, your app-lock password, or agent permissions.",
            ),
            theme,
        ));
        let section = section.child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("settings-export")
                        .icon(Icon::Download)
                        .label(cx.tr("Export settings…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.zip_busy {
                                this.export_settings(cx);
                            }
                        })),
                )
                .child(
                    Button::new("settings-import-pick")
                        .label(cx.tr("Import settings…"))
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.zip_busy {
                                Self::pick(true, cx, |this, file, cx| {
                                    this.inspect_settings(file, cx);
                                });
                            }
                        })),
                )
                .when(self.zip_busy, |buttons| {
                    buttons.child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(cx.tr("Working…")),
                    )
                }),
        );
        let section = section.children(self.zip_note.clone().map(|note| {
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(note)
        }));
        let Some((summary, _)) = &self.importing else {
            return section;
        };
        let detail = fill(
            cx.tr(
                "Made {when}: {files} files, {themes} themes, {chats} chats with \
                     local marks, {scheduled} scheduled messages, {reminders} reminders. \
                     Importing replaces the settings here; chats, messages and your \
                     login stay. YAYAChats must start again to put them in place.",
            ),
            &[
                ("when", &when(summary.created_at)),
                ("files", &summary.files.to_string()),
                ("themes", &summary.themes.to_string()),
                ("chats", &summary.chats.to_string()),
                ("scheduled", &summary.scheduled.to_string()),
                ("reminders", &summary.reminders.to_string()),
            ],
        );
        section
            .child(row(cx.tr("Import these settings?"), detail, theme))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("settings-import-cancel")
                            .label(cx.tr("Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.importing = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-import")
                            .label(cx.tr("Import"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.import_settings(cx);
                            })),
                    ),
            )
    }
}
