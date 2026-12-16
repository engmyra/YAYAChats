//! The Storage page of the settings window: what downloaded
//! attachments take in total, per chat and per type, the largest
//! files, duplicates, and cleaning up old media. Scanning, hashing
//! and deleting run off the UI thread; every deletion asks first,
//! and a locked chat's files and what opens only once are counted
//! in the totals but never swept.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, FontWeight, SharedString, Window, div, px, rgb};
use natizap_protocol::ChatId;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Tooltip, fill};

use crate::items::file_size;
use crate::log::MessageLog;
use crate::storage::{DeleteOutcome, DuplicateGroup, FileKind, StorageReport, StoredFile};

mod duplicates;
mod sections;

/// What a deletion confirmation is about.
#[derive(Debug, Clone)]
enum Confirm {
    /// One file from the largest list.
    One(StoredFile),
    /// The ticked duplicate copies, and how many groups they span.
    /// The one copy kept in each group is never among them.
    Duplicates(Vec<StoredFile>, usize),
    /// The cleanup preview's files, and what they are (how old, in
    /// which chat), said in the confirmation.
    Cleanup(Vec<StoredFile>, String),
}

/// Shows what `log`'s downloaded attachments take, and frees them.
pub struct StorageSettings {
    log: Entity<MessageLog>,
    /// What chats are called, by address, as the chat list knows.
    titles: HashMap<ChatId, String>,
    /// Every address the locked chats go by.
    locked: HashSet<ChatId>,
    report: Option<StorageReport>,
    scanning: bool,
    duplicates: Option<(Vec<DuplicateGroup>, bool)>,
    /// The extra copies ticked for deletion, by path; a fresh scan
    /// ticks them all.
    duplicate_selected: HashSet<PathBuf>,
    hashing: bool,
    /// Cleanup takes files older than this many days.
    cleanup_days: i64,
    /// The chat a cleanup is scoped to: its key and name.
    cleanup_chat: Option<(String, String)>,
    confirm: Option<Confirm>,
    /// What the last deletion did, said until the next scan; its
    /// dialog shows until dismissed.
    outcome: Option<DeleteOutcome>,
    result_open: bool,
    /// A confirmed deletion is running: said on the page, and a
    /// second press cannot start another over it.
    deleting: bool,
}

impl std::fmt::Debug for StorageSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageSettings").finish_non_exhaustive()
    }
}

impl StorageSettings {
    /// Shows `log`'s storage; `titles` names its chats and `locked`
    /// is every address the locked chats go by.
    pub fn new(
        log: Entity<MessageLog>,
        titles: HashMap<ChatId, String>,
        locked: HashSet<ChatId>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut page = Self {
            log,
            titles,
            locked,
            report: None,
            scanning: false,
            duplicates: None,
            duplicate_selected: HashSet::new(),
            hashing: false,
            cleanup_days: 90,
            cleanup_chat: None,
            confirm: None,
            outcome: None,
            result_open: false,
            deleting: false,
        };
        page.rescan(cx);
        page
    }

    /// Scans again, off the UI thread.
    fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        self.duplicates = None;
        self.duplicate_selected.clear();
        let scan = self
            .log
            .read(cx)
            .storage_scan(self.titles.clone(), self.locked.clone(), cx);
        cx.spawn(async move |this, cx| {
            let report = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.report = Some(report);
                this.scanning = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Hashes same-size files to group duplicates, off the UI thread.
    fn find_duplicates(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.report else {
            return;
        };
        if self.hashing {
            return;
        }
        self.hashing = true;
        let hashing = self
            .log
            .read(cx)
            .storage_duplicates(report.files.clone(), cx);
        cx.spawn(async move |this, cx| {
            let found = hashing.await;
            let _ = this.update(cx, |this, cx| {
                this.duplicate_selected = duplicates::all_extras(&found.0);
                this.duplicates = Some(found);
                this.hashing = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Deletes `files` once confirmed, then scans again and
    /// shows what it did. Every step is logged, so a cleanup
    /// that seems to do nothing says where it stopped.
    fn delete(&mut self, files: Vec<StoredFile>, cx: &mut Context<Self>) {
        self.confirm = None;
        if files.is_empty() || self.deleting {
            tracing::warn!(
                count = files.len(),
                deleting = self.deleting,
                "storage deletion confirmed but not started"
            );
            cx.notify();
            return;
        }
        self.deleting = true;
        tracing::info!(
            count = files.len(),
            size = files.iter().map(|file| file.size).sum::<u64>(),
            "storage deletion confirmed, deleting"
        );
        let deleting = self.log.update(cx, |log, cx| log.delete_stored(files, cx));
        cx.spawn(async move |this, cx| {
            let outcome = deleting.await;
            tracing::info!(
                deleted = outcome.deleted,
                freed = outcome.freed,
                missing = outcome.missing,
                failures = outcome.failures.len(),
                "storage deletion finished"
            );
            let _ = this.update(cx, |this, cx| {
                this.deleting = false;
                this.outcome = Some(outcome);
                this.result_open = true;
                this.rescan(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn now() -> i64 {
        Local::now().timestamp()
    }

    /// The total, what the scan is doing, and the way to scan again.
    fn summary(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut line = div().flex().items_center().gap_2().px_5().pt_3();
        line = match &self.report {
            Some(report) => line.child(div().flex_1().min_w_0().text_size(px(14.0)).child(fill(
                cx.tr("{size} in {count} files"),
                &[
                    ("size", &file_size(report.total())),
                    ("count", &report.files.len().to_string()),
                ],
            ))),
            None => line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Scanning…")),
            ),
        };
        if self.scanning && self.report.is_some() {
            line = line.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Scanning…")),
            );
        }
        line.child(
            Button::new("storage-rescan")
                .label(cx.tr("Scan again"))
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(|this, _, _, cx| this.rescan(cx))),
        )
    }

    /// Size per type, as rows.
    fn by_type(&self, report: &StorageReport, theme: Theme, cx: &Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("By type"), theme));
        for kind in FileKind::ALL {
            let (size, count) = report.of_kind(kind);
            section = section.child(row(
                cx.tr(kind.label()).to_owned(),
                fill(
                    cx.tr("{size} · {count} files"),
                    &[("size", &file_size(size)), ("count", &count.to_string())],
                ),
                theme,
            ));
        }
        section
    }

    /// Size per chat, largest first; a chat's button scopes the
    /// cleanup to it. Locked chats share one unnamed row with no
    /// button: their files are never swept.
    fn by_chat(&self, report: &StorageReport, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("By chat"), theme));
        for (index, chat) in report.by_chat().into_iter().enumerate() {
            let title = if chat.locked {
                cx.tr("Locked chats").to_owned()
            } else if chat.title == "Other files" {
                cx.tr("Other files").to_owned()
            } else {
                chat.title.clone()
            };
            let scoped = self
                .cleanup_chat
                .as_ref()
                .is_some_and(|(key, _)| *key == chat.key);
            let mut line = row(
                title.clone(),
                fill(
                    cx.tr("{size} · {count} files"),
                    &[
                        ("size", &file_size(chat.size)),
                        ("count", &chat.count.to_string()),
                    ],
                ),
                theme,
            );
            if !chat.locked {
                let (key, name) = (chat.key.clone(), title);
                // Pressing Clean up opens the preview at once: the
                // cleanup section sits far below this list, so only
                // scoping to the chat there looked like nothing
                // happened and no confirmation ever showed.
                let files = report.cleanup(self.cleanup_days, Some(&chat.key), Self::now());
                let what = format!(
                    "{} · {}",
                    fill(
                        cx.tr("Older than {days} days"),
                        &[("days", &self.cleanup_days.to_string())],
                    ),
                    name
                );
                line = line.child(
                    Button::new(SharedString::from(format!("storage-clean-{index}")))
                        .label(cx.tr("Clean up…"))
                        .variant(ButtonVariant::Ghost)
                        .selected(scoped)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cleanup_chat = Some((key.clone(), name.clone()));
                            this.confirm = Some(Confirm::Cleanup(files.clone(), what.clone()));
                            cx.notify();
                        })),
                );
            }
            section = section.child(line);
        }
        section
    }

    /// The largest files, each to open, show in its folder, or
    /// delete after asking.
    fn largest(&self, report: &StorageReport, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(heading(cx.tr("Largest files"), theme));
        let files = report.largest(20);
        if files.is_empty() {
            return section.child(note(cx.tr("No downloaded files yet."), theme));
        }
        for (index, file) in files.into_iter().enumerate() {
            let at = Local
                .timestamp_opt(file.at, 0)
                .single()
                .map(|at| at.format("%d/%m/%Y").to_string())
                .unwrap_or_default();
            let detail = format!(
                "{} · {} · {}",
                file_size(file.size),
                chat_name(&file, cx),
                at
            );
            let (open, shown, deleted) = (file.path.clone(), file.path.clone(), file.clone());
            section = section.child(
                // Hovering the name shows the whole path it truncates.
                row_hover(
                    SharedString::from(format!("storage-file-{index}")),
                    file.name(),
                    detail,
                    file.path.display().to_string(),
                    theme,
                )
                .child(
                    Button::new(SharedString::from(format!("storage-open-{index}")))
                        .icon(Icon::PopOut)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Open file"))
                        .on_click(move |_, _, cx| cx.open_with_system(&open)),
                )
                .child(
                    Button::new(SharedString::from(format!("storage-show-{index}")))
                        .icon(Icon::Archive)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Show in folder"))
                        .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                )
                .child(
                    Button::new(SharedString::from(format!("storage-delete-{index}")))
                        .icon(Icon::Trash)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Delete"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some(Confirm::One(deleted.clone()));
                            cx.notify();
                        })),
                ),
            );
        }
        section
    }
}

impl Render for StorageSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let mut page = div()
            .flex()
            .flex_col()
            .child(self.summary(theme, cx))
            .children(self.outcome.as_ref().map(|outcome| {
                note(
                    fill(
                        cx.tr("{count} files deleted, {size} freed."),
                        &[
                            ("count", &outcome.deleted.to_string()),
                            ("size", &file_size(outcome.freed)),
                        ],
                    ),
                    theme,
                )
            }))
            .children(self.deleting.then(|| note(cx.tr("Deleting…"), theme)))
            .child(note(
                cx.tr("Locked/view-once counted, never cleaned"),
                theme,
            ));
        if let Some(report) = self.report.clone() {
            page = page
                .child(self.by_type(&report, theme, cx))
                .child(self.by_chat(&report, theme, cx))
                .child(self.largest(&report, theme, cx))
                .child(self.duplicates(theme, cx))
                .child(self.cleanup(&report, theme, cx));
        }
        page.children(self.confirm_dialog(cx))
            .children(self.result_dialog(cx))
    }
}

/// A file's chat as lists name it.
pub(super) fn chat_name(file: &StoredFile, cx: &Context<StorageSettings>) -> String {
    if file.chat_title == "Other files" {
        cx.tr("Other files").to_owned()
    } else {
        file.chat_title.clone()
    }
}

pub(super) fn heading(title: &'static str, theme: Theme) -> Div {
    div()
        .px_5()
        .pt_3()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.muted))
        .child(title)
}

pub(super) fn note(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .px_5()
        .py_2()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(text.into())
}

/// One list row: a name that truncates and its detail under it;
/// buttons go after it.
pub(super) fn row(title: String, detail: String, theme: Theme) -> Div {
    row_inner(None, title, detail, None, theme)
}

/// The same row, hovering its name showing `hover` whole: a long
/// file name truncates with an ellipsis instead of pushing the
/// row's Open / Show in folder / Delete icons off the page, and
/// the full path is still there to read.
fn row_hover(id: SharedString, title: String, detail: String, hover: String, theme: Theme) -> Div {
    row_inner(Some(id), title, detail, Some(hover), theme)
}

fn row_inner(
    id: Option<SharedString>,
    title: String,
    detail: String,
    hover: Option<String>,
    theme: Theme,
) -> Div {
    // The full width, and allowed to shrink: without both, a long
    // unbroken name or path widens the row past the page and its
    // buttons go off the edge with it.
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .px_5()
        .py_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(name_line(id, title, hover))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(detail),
                ),
        )
}

/// A row's name line, truncating; with an id and hover text,
/// hovering shows that text whole.
fn name_line(id: Option<SharedString>, title: String, hover: Option<String>) -> AnyElement {
    match (id, hover) {
        (Some(id), Some(hover)) => div()
            .id(id)
            .min_w_0()
            .truncate()
            .text_size(px(13.5))
            .tooltip(Tooltip::text(hover))
            .child(title)
            .into_any_element(),
        _ => div()
            .min_w_0()
            .truncate()
            .text_size(px(13.5))
            .child(title)
            .into_any_element(),
    }
}
