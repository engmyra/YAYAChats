//! Removing a downloaded file from this computer, from the window:
//! a right click's Remove file, or Remove selected while choosing.
//! The message stays in its chat untouched and the file can be
//! downloaded again from it; only the local copy (with a video's
//! still and the tile's small copy) goes, and its tile with it.
//! Links have no local file, so they are never removed here.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, Window};
use natizap_ui::Tr as _;
use natizap_ui::{AlertDialog, ButtonVariant, fill};

use super::{MediaBrowser, Pick};
use crate::library::Shelved;

/// Files the user asked to remove, waiting for their answer, and
/// how many chosen links stay behind (they have no file to remove).
#[derive(Debug, Clone)]
pub(super) struct Removing {
    picks: Vec<Pick>,
    links: usize,
}

impl MediaBrowser {
    /// The shelved thing `pick` names, when it is a file.
    fn shelved(&self, pick: Pick) -> Option<&Shelved> {
        let library = self.library.as_ref()?;
        match pick {
            Pick::Media(index) => library.media.get(index),
            Pick::Doc(index) => library.docs.get(index),
            Pick::Link(_) => None,
        }
    }

    /// Asks before removing the files `picks` name; `links` chosen
    /// links are only mentioned, never removed. Picks with no
    /// downloaded file here are left out of the question.
    pub(super) fn ask_remove(&mut self, picks: Vec<Pick>, links: usize, cx: &mut Context<Self>) {
        let picks: Vec<Pick> = picks
            .into_iter()
            .filter(|pick| {
                self.shelved(*pick)
                    .is_some_and(|item| item.downloaded && item.media.file.is_some())
            })
            .collect();
        if picks.is_empty() {
            return;
        }
        self.menu = None;
        self.removing = Some(Removing { picks, links });
        cx.notify();
    }

    /// Asks before removing every chosen file at once.
    pub(super) fn ask_remove_selected(&mut self, cx: &mut Context<Self>) {
        let picks: Vec<Pick> = self
            .selected
            .iter()
            .copied()
            .filter(|pick| !matches!(pick, Pick::Link(_)))
            .collect();
        let links = self.selected.len() - picks.len();
        self.ask_remove(picks, links, cx);
    }

    /// The question over the window, while one waits.
    pub(super) fn remove_dialog(&self, cx: &mut Context<Self>) -> Option<AlertDialog> {
        let removing = self.removing.as_ref()?;
        let count = removing.picks.len();
        let title = match count {
            1 => cx.tr("Remove this file?").to_owned(),
            count => fill(
                cx.tr("Remove {count} files?"),
                &[("count", &count.to_string())],
            ),
        };
        let mut description = cx
            .tr(
                "Removed from this computer only. The message stays in the chat, \
                 and the file can be downloaded again from it.",
            )
            .to_owned();
        if removing.links > 0 {
            description.push(' ');
            description.push_str(cx.tr("Chosen links have no file and stay as they are."));
        }
        let browser = cx.weak_entity();
        let cancel = {
            let browser = browser.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = browser.update(cx, |this, cx| {
                    this.removing = None;
                    cx.notify();
                });
            }
        };
        Some(
            AlertDialog::new(title, cancel.clone())
                .over()
                .description(description)
                .action(cx.tr("Cancel"), ButtonVariant::Ghost, cancel)
                .action(cx.tr("Remove"), ButtonVariant::Danger, move |_, cx| {
                    let _ = browser.update(cx, |this, cx| this.remove_asked(cx));
                }),
        )
    }

    /// Removes the files the question named, off the UI thread,
    /// then takes their tiles out of the window. A file that
    /// could not be removed (open in another app, say) keeps its
    /// tile, so the user can see it is still here and try again.
    fn remove_asked(&mut self, cx: &mut Context<Self>) {
        let Some(removing) = self.removing.take() else {
            return;
        };
        // The choice is spent for the files asked about; chosen
        // links stay chosen, and choosing goes on while any do.
        for pick in &removing.picks {
            self.selected.remove(pick);
        }
        if self.selected.is_empty() {
            self.selecting = false;
            self.select_anchor = None;
        }
        let mut jobs: Vec<(Pick, Option<PathBuf>, Vec<PathBuf>)> = Vec::new();
        for pick in removing.picks {
            let Some(item) = self.shelved(pick) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = Vec::new();
            let mut seen: HashSet<PathBuf> = HashSet::new();
            let mut add = |path: Option<PathBuf>, paths: &mut Vec<PathBuf>| {
                if let Some(path) = path
                    && seen.insert(path.clone())
                {
                    paths.push(path);
                }
            };
            add(item.media.file.clone(), &mut paths);
            add(item.media.poster.clone(), &mut paths);
            add(Some(item.small_path.clone()), &mut paths);
            add(Some(item.small_path.with_extension("part")), &mut paths);
            if let Pick::Media(index) = pick {
                add(self.made.get(&index).cloned(), &mut paths);
            }
            jobs.push((pick, item.media.file.clone(), paths));
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let gone = cx
                .background_spawn(async move {
                    jobs.into_iter()
                        .filter_map(|(pick, file, paths)| {
                            for path in &paths {
                                if let Err(error) = std::fs::remove_file(path)
                                    && error.kind() != std::io::ErrorKind::NotFound
                                {
                                    tracing::warn!(
                                        %error,
                                        path = %path.display(),
                                        "a file the user removed could not be removed"
                                    );
                                }
                            }
                            // Gone when its file is: a still or small
                            // copy left behind does not keep the tile.
                            file.is_none_or(|file| !file.exists()).then_some(pick)
                        })
                        .collect::<Vec<Pick>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(library) = &mut this.library {
                    let library = Arc::make_mut(library);
                    for pick in &gone {
                        let item = match pick {
                            Pick::Media(index) => library.media.get_mut(*index),
                            Pick::Doc(index) => library.docs.get_mut(*index),
                            Pick::Link(_) => None,
                        };
                        if let Some(item) = item {
                            item.downloaded = false;
                            item.small = None;
                            item.original = None;
                        }
                        if let Pick::Media(index) = pick {
                            Arc::make_mut(&mut this.made).remove(index);
                        }
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }
}
