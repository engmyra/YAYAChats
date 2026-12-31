//! Writing the open chat out: a dialog asks the format, whether the
//! attachments go too and how far back, then a folder is picked and
//! the export written there.

use std::collections::HashSet;

use chrono::{Duration, Local};
use gpui::prelude::*;
use gpui::{Context, Entity, PathPromptOptions, Window, div, px, rgb};
use natizap_protocol::ContentKind;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{AlertDialog, Button, ButtonVariant, DateTimePicker, Switch, Tr as _};

use super::ConversationView;
use crate::export::{ExportFormat, ExportOptions, Words};

/// How far back an export reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Range {
    All,
    Last30Days,
    Custom,
}

/// The export dialog's choices, while it is open.
#[derive(Debug)]
pub(super) struct Exporting {
    format: ExportFormat,
    include_media: bool,
    range: Range,
    /// Just these messages, when the choosing bar asked; the range
    /// choices then stay away and what opens only once is left out.
    only: Option<HashSet<String>>,
    /// The custom range's ends, picked on calendars.
    from: Entity<DateTimePicker>,
    to: Entity<DateTimePicker>,
}

impl ConversationView {
    /// Opens the export dialog for the open chat.
    pub(super) fn export_chat(&mut self, cx: &mut Context<Self>) {
        self.open_export(None, cx);
    }

    /// Opens the export dialog for just the messages `only` names.
    pub(super) fn export_selected(&mut self, only: HashSet<String>, cx: &mut Context<Self>) {
        self.open_export(Some(only), cx);
    }

    fn open_export(&mut self, only: Option<HashSet<String>>, cx: &mut Context<Self>) {
        if self.log.read(cx).open_chat(self.pane).is_none() {
            return;
        }
        let month_ago = Local::now() - Duration::days(30);
        self.exporting = Some(Exporting {
            format: ExportFormat::Both,
            include_media: true,
            range: Range::All,
            only,
            from: cx.new(|_| DateTimePicker::small_date(month_ago.date_naive())),
            to: cx.new(|_| DateTimePicker::small_date(Local::now().date_naive())),
        });
        cx.notify();
    }

    /// The export dialog, while open.
    pub(super) fn export_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let exporting = self.exporting.as_ref()?;
        let chat = self.log.read(cx).open_chat(self.pane)?;
        let theme = *cx.theme();
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |this, cx| {
                    this.exporting = None;
                    cx.notify();
                });
            }
        };
        let title = cx.tr(if exporting.only.is_some() {
            "Export selected"
        } else {
            "Export chat"
        });
        if chat.locked {
            return Some(
                AlertDialog::new(title, close.clone())
                    .description(cx.tr(
                        "This chat is locked on this computer, so it cannot be exported. \
                         Unlock it first.",
                    ))
                    .action(cx.tr("OK"), ButtonVariant::Primary, close),
            );
        }
        let choice = |label: &'static str, chosen: bool, pick: fn(&mut Exporting)| {
            let view = view.clone();
            Button::new(label)
                .label(cx.tr(label))
                .variant(ButtonVariant::Ghost)
                .selected(chosen)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if let Some(exporting) = &mut this.exporting {
                            pick(exporting);
                        }
                        cx.notify();
                    });
                })
        };
        let formats = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(choice(
                "Text",
                exporting.format == ExportFormat::Text,
                |e| {
                    e.format = ExportFormat::Text;
                },
            ))
            .child(choice(
                "Page",
                exporting.format == ExportFormat::Page,
                |e| {
                    e.format = ExportFormat::Page;
                },
            ))
            .child(choice(
                "Both",
                exporting.format == ExportFormat::Both,
                |e| {
                    e.format = ExportFormat::Both;
                },
            ))
            .child(choice(
                "JSON",
                exporting.format == ExportFormat::Json,
                |e| {
                    e.format = ExportFormat::Json;
                },
            ))
            .child(choice(
                "Fuel Excel",
                exporting.format == ExportFormat::Fuel,
                |e| e.format = ExportFormat::Fuel,
            ))
            .child(choice(
                "⛽ Fuel HTML",
                exporting.format == ExportFormat::FuelHtml,
                |e| e.format = ExportFormat::FuelHtml,
            ))
            .child(choice(
                "ZIP with attachments",
                exporting.format == ExportFormat::Zip,
                |e| e.format = ExportFormat::Zip,
            ));
        let ranges = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(choice("All messages", exporting.range == Range::All, |e| {
                e.range = Range::All;
            }))
            .child(choice(
                "Last 30 days",
                exporting.range == Range::Last30Days,
                |e| e.range = Range::Last30Days,
            ))
            .child(choice(
                "Custom range",
                exporting.range == Range::Custom,
                |e| e.range = Range::Custom,
            ));
        let media = {
            let view = view.clone();
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().child(cx.tr("Include attachments")))
                .child(
                    Switch::new("export-media", exporting.include_media).on_toggle(
                        move |on, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if let Some(exporting) = &mut this.exporting {
                                    exporting.include_media = on;
                                }
                                cx.notify();
                            });
                        },
                    ),
                )
        };
        let label = |text: &'static str| {
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr(text))
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(label("Format"))
            .child(formats)
            .child(media)
            .when(exporting.only.is_none(), |body| {
                body.child(label("Messages")).child(ranges)
            });
        if exporting.only.is_none() && exporting.range == Range::Custom {
            // Two small calendars side by side, whole days:
            // the From day from its midnight, the To day to
            // its last second, both days included.
            let side = |text: &'static str, picker: Entity<DateTimePicker>| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(label(text))
                    .child(picker)
            };
            body = body.child(
                div()
                    .flex()
                    .justify_center()
                    .gap_3()
                    .child(side("From", exporting.from.clone()))
                    .child(side("To", exporting.to.clone())),
            );
        }
        Some(
            AlertDialog::new(title, close.clone())
                .body(body)
                .description(cx.tr(if exporting.only.is_some() {
                    "The selected messages only. Attachments not downloaded yet and \
                     messages that open only once are left out."
                } else {
                    "Only what YAYAChats has here is exported: history that never synced \
                     to this computer and attachments not downloaded yet are left out."
                }))
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                .action(cx.tr("Export…"), ButtonVariant::Primary, move |_, cx| {
                    let _ = view.update(cx, |this, cx| this.run_export(cx));
                }),
        )
    }

    /// Asks for a folder, writes the open chat there as the dialog
    /// chose, then shows what was written in the file manager.
    /// Fuel HTML asks nothing (fix526c): fix525 auto-saves it under
    /// Downloads/YAYAChats/<group>/ and opens the page, so the
    /// folder picker must not stand in front of it.
    fn run_export(&mut self, cx: &mut Context<Self>) {
        let Some(exporting) = self.exporting.take() else {
            return;
        };
        let Some(chat) = self.log.read(cx).open_chat(self.pane).cloned() else {
            return;
        };
        if chat.locked {
            cx.notify();
            return;
        }
        let now = Local::now().timestamp();
        let (from, to) = match exporting.range {
            Range::All => (None, None),
            Range::Last30Days => (Some(now - 30 * 24 * 3600), None),
            Range::Custom => {
                // Whole days, both included. Picked backwards,
                // the ends swap rather than export nothing.
                let (first, last) =
                    if exporting.from.read(cx).picked_day() <= exporting.to.read(cx).picked_day() {
                        (&exporting.from, &exporting.to)
                    } else {
                        (&exporting.to, &exporting.from)
                    };
                (
                    first.read(cx).day_start_timestamp(),
                    last.read(cx).day_end_timestamp(),
                )
            }
        };
        let only = exporting.only.clone();
        // Fix540: Fuel HTML opens its saved page at once, while
        // the fresh one is still being read and built (roster
        // and pairing asks stood in front of opening); the open
        // page reloads itself onto the fresh file, and writing
        // must not open a second tab.
        let fuel_opened = exporting.format == ExportFormat::FuelHtml && {
            let page = crate::fuel::fuel_page_path(&chat.title);
            let saved = page.is_file();
            if saved {
                crate::fuel::open_fuel_page(&page);
            }
            saved
        };
        let options = ExportOptions {
            format: exporting.format,
            include_media: exporting.include_media,
            from: if only.is_some() { None } else { from },
            to: if only.is_some() { None } else { to },
            fuel_opened,
        };
        let words = Words {
            you: cx.tr("You"),
            deleted: cx.tr("This message was deleted"),
            kinds: ContentKind::ALL
                .into_iter()
                .map(|kind| (kind, cx.tr(kind.label())))
                .collect(),
            attached: cx.tr("file attached"),
        };
        let theme = *cx.theme();
        cx.notify();
        // Fix526c: no download-location picker for Fuel HTML --
        // its page auto-saves on hard disk and opens itself.
        let fuel_html = options.format == ExportFormat::FuelHtml;
        let picking = if fuel_html {
            None
        } else {
            Some(cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(cx.tr("Export here").into()),
            }))
        };
        cx.spawn(async move |this, cx| {
            let into = match picking {
                // Unused for Fuel HTML: the page path is fixed.
                None => std::path::PathBuf::new(),
                Some(picking) => match picking.await {
                    Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                    Ok(Ok(_)) | Err(_) => return,
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "could not ask where to export a chat");
                        return;
                    }
                },
            };
            let Ok(writing) = this.update(cx, |this, cx| {
                // The roster's pairings, as the conversation names
                // senders by them: an export written without them
                // left a history sender a raw `@lid`.
                let phones = this
                    .log
                    .read(cx)
                    .group(this.pane)
                    .map(|group| group.phones.clone())
                    .unwrap_or_default();
                this.log
                    .read(cx)
                    .export(&chat, only, into, words, theme, options, phones, cx)
            }) else {
                return;
            };
            match writing.await {
                Ok(page) => {
                    // Fuel HTML already opened its page; no Explorer over it.
                    if !fuel_html {
                        cx.update(|cx| cx.reveal_path(&page));
                    }
                }
                Err(error) => tracing::error!(%error, "could not export a chat"),
            }
        })
        .detach();
    }
}
