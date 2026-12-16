//! The Storage page's duplicates section: the groups hashing
//! found, a checkbox per group and per extra copy, and deleting
//! only the copies ticked. The first copy of each group is the one
//! kept and carries no checkbox, so it can never be ticked away.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Context, Div, FontWeight, SharedString, Stateful, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Icon, Tooltip, fill};

use super::{Confirm, StorageSettings, heading, note};
use crate::items::file_size;
use crate::storage::{DuplicateGroup, StoredFile};

/// Every extra copy in `groups`: all but the first of each group.
/// A fresh scan starts with these all ticked, as deleting the
/// copies did before there was a choice.
pub(super) fn all_extras(groups: &[DuplicateGroup]) -> HashSet<PathBuf> {
    groups
        .iter()
        .flat_map(|group| group.files.iter().skip(1))
        .map(|file| file.path.clone())
        .collect()
}

/// The ticked extra copies in `groups`, and how many groups they
/// span. The first copy of a group is never among them, ticked or
/// not, so one copy of each group always stays.
fn selected_copies(
    groups: &[DuplicateGroup],
    selected: &HashSet<PathBuf>,
) -> (usize, Vec<StoredFile>) {
    let mut spanned = 0;
    let mut copies = Vec::new();
    for group in groups {
        let before = copies.len();
        copies.extend(
            group
                .files
                .iter()
                .skip(1)
                .filter(|file| selected.contains(&file.path))
                .cloned(),
        );
        if copies.len() > before {
            spanned += 1;
        }
    }
    (spanned, copies)
}

/// How a checkbox stands: a group's box is part-ticked while only
/// some of its extra copies are.
#[derive(Clone, Copy)]
enum Check {
    Off,
    Part,
    On,
}

fn check_box(check: Check, theme: Theme) -> Div {
    div()
        .size(px(20.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_1()
        .map(|box_| match check {
            Check::On => box_
                .bg(rgb(theme.accent))
                .border_color(rgb(theme.accent))
                .text_color(rgb(theme.accent_ink))
                .child(svg().path(Icon::Check.path()).size(px(13.0))),
            Check::Part => box_
                .bg(theme.scrim)
                .border_color(rgb(theme.accent))
                .child(div().size(px(10.0)).rounded(px(2.0)).bg(rgb(theme.accent))),
            Check::Off => box_.bg(theme.scrim).border_color(rgb(theme.line)),
        })
}

/// A tickable row: its checkbox and a label that truncates. The
/// caller places it and says what a click does.
fn check_row(id: SharedString, check: Check, label: String, theme: Theme) -> Stateful<Div> {
    let label_id = SharedString::from(format!("{id}-label"));
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .hover(move |row| row.bg(theme.hover))
        .child(check_box(check, theme))
        .child(
            div()
                .id(label_id)
                .flex_1()
                .min_w_0()
                .truncate()
                // A long path truncates; hovering shows it whole.
                .tooltip(Tooltip::text(label.clone()))
                .child(label),
        )
}

impl StorageSettings {
    /// Ticks or unticks one extra copy.
    fn toggle_duplicate(&mut self, path: &Path) {
        if !self.duplicate_selected.remove(path) {
            self.duplicate_selected.insert(path.to_path_buf());
        }
    }

    /// Ticks every extra copy in a group, or unticks them all
    /// while every one is ticked.
    fn toggle_duplicate_group(&mut self, extras: &[PathBuf]) {
        if extras
            .iter()
            .all(|path| self.duplicate_selected.contains(path))
        {
            for path in extras {
                self.duplicate_selected.remove(path);
            }
        } else {
            self.duplicate_selected.extend(extras.iter().cloned());
        }
    }

    /// Duplicate groups, once hashed: tick groups or single extra
    /// copies, then delete only what is ticked.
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
                let waste: u64 = groups.iter().map(DuplicateGroup::waste).sum();
                let extras: usize = groups
                    .iter()
                    .map(|group| group.files.len().saturating_sub(1))
                    .sum();
                let (selected_groups, selected_files) =
                    selected_copies(groups, &self.duplicate_selected);
                let selected_size: u64 = selected_files.iter().map(|file| file.size).sum();
                if !groups.is_empty() {
                    section = section.child(note(
                        fill(
                            cx.tr("{groups} duplicate groups · {count} extra copies · \
                                 {size} can be freed. The first path in each group is kept; \
                                 tick the extra copies to delete."),
                            &[
                                ("groups", &groups.len().to_string()),
                                ("count", &extras.to_string()),
                                ("size", &file_size(waste)),
                            ],
                        ),
                        theme,
                    ));
                    section = section.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_5()
                            .py_2()
                            .child(
                                Button::new("storage-duplicates-select-all")
                                    .label(cx.tr("Select all"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some((groups, _)) = &this.duplicates {
                                            this.duplicate_selected = all_extras(groups);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("storage-duplicates-select-none")
                                    .label(cx.tr("Select none"))
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.duplicate_selected.clear();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(fill(
                                        cx.tr("{count} copies selected · {size}"),
                                        &[
                                            ("count", &selected_files.len().to_string()),
                                            ("size", &file_size(selected_size)),
                                        ],
                                    )),
                            ),
                    );
                }
                // Cap the list: hundreds of groups would bury the
                // rest of the page. Select all and Select none and
                // the counts above still cover every group, shown
                // or not; unticking all and ticking what shows is
                // how a shown-only deletion is picked.
                for (group_index, group) in groups.iter().take(50).enumerate() {
                    let extra_paths: Vec<PathBuf> = group
                        .files
                        .iter()
                        .skip(1)
                        .map(|file| file.path.clone())
                        .collect();
                    let ticked = extra_paths
                        .iter()
                        .filter(|path| self.duplicate_selected.contains(*path))
                        .count();
                    let check = if ticked == 0 {
                        Check::Off
                    } else if ticked == extra_paths.len() {
                        Check::On
                    } else {
                        Check::Part
                    };
                    let toggle_paths = extra_paths.clone();
                    section = section.child(
                        check_row(
                            SharedString::from(format!("storage-duplicate-group-{group_index}")),
                            check,
                            format!("{} × {}", group.files.len(), file_size(group.size)),
                            theme,
                        )
                        .px_5()
                        .py_1p5()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(theme.muted))
                                .child(format!("{ticked}/{}", extra_paths.len())),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_duplicate_group(&toggle_paths);
                            cx.notify();
                        })),
                    );
                    for (file_index, file) in group.files.iter().enumerate() {
                        let path = file.path.display().to_string();
                        if file_index == 0 {
                            section = section.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "storage-duplicate-keep-{group_index}"
                                    )))
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pl(px(48.0))
                                    .pr_5()
                                    .py_1()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.muted))
                                    .child(div().size(px(20.0)).flex_none())
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "storage-duplicate-keep-label-{group_index}"
                                            )))
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .tooltip(Tooltip::text(path.clone()))
                                            .child(fill(cx.tr("Keep: {path}"), &[("path", &path)])),
                                    ),
                            );
                        } else {
                            let ticked = self.duplicate_selected.contains(&file.path);
                            let toggle_path = file.path.clone();
                            section = section.child(
                                check_row(
                                    SharedString::from(format!(
                                        "storage-duplicate-{group_index}-{file_index}"
                                    )),
                                    if ticked { Check::On } else { Check::Off },
                                    path,
                                    theme,
                                )
                                .pl(px(48.0))
                                .pr_5()
                                .py_1()
                                .text_size(px(12.5))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.toggle_duplicate(&toggle_path);
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                    }
                }
                if groups.len() > 50 {
                    section = section.child(note(
                        fill(
                            cx.tr("and {count} more"),
                            &[("count", &(groups.len() - 50).to_string())],
                        ),
                        theme,
                    ));
                }
                if *capped {
                    section = section.child(note(cx.tr("Largest files checked first"), theme));
                }
                section = section.child(
                    div()
                        .flex()
                        .gap_2()
                        .px_5()
                        .py_2()
                        .when(!selected_files.is_empty(), |line| {
                            line.child(
                                Button::new("storage-delete-duplicates")
                                    .label(fill(
                                        cx.tr("Delete selected copies ({size})"),
                                        &[("size", &file_size(selected_size))],
                                    ))
                                    .variant(ButtonVariant::Secondary)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm = Some(Confirm::Duplicates(
                                            selected_files.clone(),
                                            selected_groups,
                                        ));
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("storage-find-duplicates-again")
                                .label(cx.tr(if self.hashing {
                                    "Looking for duplicates…"
                                } else {
                                    "Find duplicates"
                                }))
                                .variant(ButtonVariant::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.find_duplicates(cx);
                                })),
                        ),
                );
            }
        }
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::FileKind;

    fn stored(path: &str) -> StoredFile {
        StoredFile {
            path: PathBuf::from(path),
            size: 10,
            kind: FileKind::Photos,
            chat: None,
            chat_title: "Family".into(),
            message_id: None,
            poster: None,
            at: 0,
            locked: false,
            view_once: false,
        }
    }

    fn group(paths: &[&str]) -> DuplicateGroup {
        DuplicateGroup {
            size: 10,
            files: paths.iter().map(|path| stored(path)).collect(),
        }
    }

    #[test]
    fn only_ticked_extras_go_and_the_kept_copy_never_does() {
        let groups = vec![
            group(&["/kept-a.jpg", "/extra-a.jpg", "/extra-a2.jpg"]),
            group(&["/kept-b.jpg", "/extra-b.jpg"]),
            group(&["/kept-c.jpg", "/extra-c.jpg"]),
        ];
        // Even a kept copy somehow ticked stays: one per group is
        // kept whatever the selection holds.
        let selected: HashSet<PathBuf> = ["/kept-a.jpg", "/extra-a2.jpg", "/extra-c.jpg"]
            .into_iter()
            .map(PathBuf::from)
            .collect();

        let (spanned, copies) = selected_copies(&groups, &selected);

        assert_eq!(spanned, 2);
        let paths: Vec<_> = copies.iter().map(|file| file.path.clone()).collect();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/extra-a2.jpg"),
                PathBuf::from("/extra-c.jpg")
            ]
        );
        assert_eq!(all_extras(&groups).len(), 4);
        assert!(!all_extras(&groups).contains(&PathBuf::from("/kept-a.jpg")));
    }
}
