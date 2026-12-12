//! The Storage page's lower sections: duplicates, cleaning up old
//! media, and asking before a deletion.

use gpui::prelude::*;
use gpui::{Context, Div, SharedString, Window, div, px};
use natizap_ui::Tr as _;
use natizap_ui::theme::Theme;
use natizap_ui::{AlertDialog, Button, ButtonVariant, fill};

use super::{Confirm, StorageSettings, chat_name, heading, note, row};
use crate::items::file_size;
use crate::storage::{DuplicateGroup, StorageReport, StoredFile};

impl StorageSettings {
    /// Duplicate groups, once hashed: what deleting the copies
    /// frees, and the button that asks.
    pub(super) fn duplicates(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("Duplicates"), theme));
        match &self.duplicates {
            None => {
                section = section.child(
                    div().px_5().py_2().child(
                        Button::new("storage-find-duplicates")
                            .label(cx.tr(if self.hashing {
                                "Looking for duplicates…"
                            } else {
                                "Find duplicates"
                            }))
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| this.find_duplicates(cx))),
                    ),
                );
            }
            Some((groups, capped)) => {
                if groups.is_empty() {
                    section = section.child(note(cx.tr("No duplicates found."), theme));
                }
                for group in groups {
                    let names: Vec<String> = group
                        .files
                        .iter()
                        .map(|file| format!("{} ({})", file.name(), chat_name(file, cx)))
                        .collect();
                    section = section.child(row(
                        format!("{} × {}", group.files.len(), file_size(group.size)),
                        names.join(", "),
                        theme,
                    ));
                }
                if *capped {
                    section = section.child(note(
                        cx.tr("Too many same-size files to check them all; the largest were checked first."),
                        theme,
                    ));
                }
                let waste: u64 = groups.iter().map(DuplicateGroup::waste).sum();
                if waste > 0 {
                    section = section.child(
                        div().px_5().py_2().child(
                            Button::new("storage-delete-duplicates")
                                .label(fill(
                                    cx.tr("Delete copies, keep one ({size})"),
                                    &[("size", &file_size(waste))],
                                ))
                                .variant(ButtonVariant::Secondary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm = Some(Confirm::Duplicates);
                                    cx.notify();
                                })),
                        ),
                    );
                }
            }
        }
        section
    }

    /// Cleaning up old media, at the foot of the page.
    pub(super) fn cleanup(
        &self,
        report: &StorageReport,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("Clean up old media"), theme))
            .child(self.cleanup_controls(report, theme, cx, "section"))
    }

    /// The cleanup dialog a chat's Clean up… opens, scoped to that
    /// chat: the same options as the section, where the press
    /// happened, instead of a change far down the page. Deleting
    /// from here still asks first, and reports what went.
    pub(super) fn cleanup_dialog(
        &self,
        report: &StorageReport,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AlertDialog> {
        if !self.cleanup_open {
            return None;
        }
        let view = cx.weak_entity();
        let close = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |this, cx| {
                this.cleanup_open = false;
                cx.notify();
            });
        };
        Some(
            AlertDialog::new(cx.tr("Clean up old media"), close.clone())
                .body(self.cleanup_controls(report, theme, cx, "dialog"))
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close),
        )
    }

    /// How old, in which chat, and what that would take before
    /// anything goes: shared by the section and the dialog, so both
    /// offer the same choices and the same preview.
    fn cleanup_controls(
        &self,
        report: &StorageReport,
        theme: Theme,
        cx: &mut Context<Self>,
        place: &'static str,
    ) -> Div {
        let key = self.cleanup_chat.as_ref().map(|(key, _)| key.as_str());
        let files = report.cleanup(self.cleanup_days, key, Self::now());
        let size: u64 = files.iter().map(|file| file.size).sum();
        let mut ages = div().flex().flex_wrap().gap_1().px_5().py_2();
        for days in [30_i64, 90, 365] {
            ages = ages.child(
                Button::new(SharedString::from(format!("storage-{place}-age-{days}")))
                    .label(fill(
                        cx.tr("Older than {days} days"),
                        &[("days", &days.to_string())],
                    ))
                    .variant(ButtonVariant::Ghost)
                    .selected(self.cleanup_days == days)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cleanup_days = days;
                        cx.notify();
                    })),
            );
        }
        let scope = match &self.cleanup_chat {
            Some((_, name)) => name.clone(),
            None => cx.tr("All chats").to_owned(),
        };
        let mut section = div().flex().flex_col().child(ages)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_5()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .child(scope.clone()),
                    )
                    .when(self.cleanup_chat.is_some(), |line| {
                        line.child(
                            Button::new(SharedString::from(format!("storage-{place}-cleanup-all")))
                                .label(cx.tr("All chats"))
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cleanup_chat = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(note(
                fill(
                    cx.tr("{count} files, {size}, would be deleted. Their messages stay and can be downloaded again."),
                    &[
                        ("count", &files.len().to_string()),
                        ("size", &file_size(size)),
                    ],
                ),
                theme,
            ));
        if !files.is_empty() {
            let what = format!(
                "{} · {}",
                fill(
                    cx.tr("Older than {days} days"),
                    &[("days", &self.cleanup_days.to_string())],
                ),
                scope
            );
            section = section.child(
                div().px_5().py_2().child(
                    Button::new(SharedString::from(format!(
                        "storage-{place}-cleanup-delete"
                    )))
                    .label(cx.tr("Delete these files…"))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cleanup_open = false;
                        this.confirm = Some(Confirm::Cleanup(files.clone(), what.clone()));
                        cx.notify();
                    })),
                ),
            );
        }
        section
    }

    /// Asking before any deletion: how many files, how much they
    /// take, what they are, and the first of them by name. Nothing
    /// is deleted until Delete here is pressed.
    pub(super) fn confirm_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let confirm = self.confirm.as_ref()?;
        let view = cx.weak_entity();
        let close = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |this, cx| {
                    this.confirm = None;
                    cx.notify();
                });
            }
        };
        let (title, what, files): (String, String, Vec<StoredFile>) = match confirm {
            Confirm::One(file) => (
                fill(
                    cx.tr("Delete {name} ({size})?"),
                    &[("name", &file.name()), ("size", &file_size(file.size))],
                ),
                chat_name(file, cx),
                vec![file.clone()],
            ),
            Confirm::Duplicates => {
                let copies: Vec<_> = self
                    .duplicates
                    .as_ref()
                    .map(|(groups, _)| {
                        groups
                            .iter()
                            .flat_map(|group| group.files.iter().skip(1).cloned())
                            .collect()
                    })
                    .unwrap_or_default();
                (
                    fill(
                        cx.tr("Delete {count} duplicate copies ({size})?"),
                        &[
                            ("count", &copies.len().to_string()),
                            (
                                "size",
                                &file_size(copies.iter().map(|file| file.size).sum()),
                            ),
                        ],
                    ),
                    cx.tr("One copy of each duplicated file is kept.")
                        .to_owned(),
                    copies,
                )
            }
            Confirm::Cleanup(files, what) => (
                fill(
                    cx.tr("Delete {count} files ({size})?"),
                    &[
                        ("count", &files.len().to_string()),
                        ("size", &file_size(files.iter().map(|file| file.size).sum())),
                    ],
                ),
                what.clone(),
                files.clone(),
            ),
        };
        let mut lines: Vec<String> = files
            .iter()
            .take(8)
            .map(|file| format!("{} ({})", file.name(), file_size(file.size)))
            .collect();
        if files.len() > lines.len() {
            lines.push(fill(
                cx.tr("and {count} more"),
                &[("count", &(files.len() - lines.len()).to_string())],
            ));
        }
        Some(
            AlertDialog::new(title, close.clone())
                .description(format!(
                    "{what}\n{}",
                    cx.tr(
                        "The files are deleted from this computer. Their messages stay \
                         and the attachments can be downloaded again, but they do not \
                         download again on their own.",
                    )
                ))
                .body(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_size(px(12.5))
                        .children(lines.into_iter().map(|line| div().truncate().child(line))),
                )
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
                .action(cx.tr("Delete"), ButtonVariant::Danger, move |_, cx| {
                    let _ = view.update(cx, |this, cx| this.delete(files.clone(), cx));
                }),
        )
    }

    /// What the last deletion did, until dismissed: how many files
    /// went, what that freed, and every file that could not be
    /// deleted, with why.
    pub(super) fn result_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        if !self.result_open {
            return None;
        }
        let outcome = self.outcome.as_ref()?;
        let view = cx.weak_entity();
        let close = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |this, cx| {
                this.result_open = false;
                cx.notify();
            });
        };
        let mut lines: Vec<String> = outcome
            .failures
            .iter()
            .take(8)
            .map(|(path, error)| {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                format!("{name} — {error}")
            })
            .collect();
        if outcome.failures.len() > lines.len() {
            lines.push(fill(
                cx.tr("and {count} more"),
                &[("count", &(outcome.failures.len() - lines.len()).to_string())],
            ));
        }
        let description = if outcome.failures.is_empty() {
            cx.tr("The files are gone from this computer.").to_owned()
        } else {
            fill(
                cx.tr("{count} files could not be deleted and are still on this computer:"),
                &[("count", &outcome.failures.len().to_string())],
            )
        };
        Some(
            AlertDialog::new(
                fill(
                    cx.tr("{count} files deleted, {size} freed."),
                    &[
                        ("count", &outcome.deleted.to_string()),
                        ("size", &file_size(outcome.freed)),
                    ],
                ),
                close.clone(),
            )
            .description(description)
            .body(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(12.5))
                    .children(lines.into_iter().map(|line| div().truncate().child(line))),
            )
            .action(cx.tr("OK"), ButtonVariant::Primary, close),
        )
    }
}
