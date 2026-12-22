//! Removing a downloaded file or a call recording from this
//! computer, from the window: a right click's Remove file, or
//! Remove selected while choosing. Local only, either way: a
//! downloaded file's message stays in its chat untouched and
//! the file can be downloaded again from it; only the local
//! copy (with a video's still and the tile's small copy) goes,
//! and its tile with it. A recording exists only as this local
//! file, so removing it deletes the recording itself and
//! nothing can download it again — the question says so.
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
    /// How many of `picks` are recordings, whose wording in
    /// the question differs: they cannot be downloaded again.
    recordings: usize,
}

impl MediaBrowser {
    /// The shelved thing `pick` names, when it is a file.
    fn shelved(&self, pick: Pick) -> Option<&Shelved> {
        let library = self.library.as_ref()?;
        match pick {
            Pick::Media(index) => library.media.get(index),
            Pick::Doc(index) => library.docs.get(index),
            Pick::Status(index) => library.status.get(index),
            Pick::Link(_) | Pick::Recording(_) => None,
        }
    }

    /// Asks before removing the files `picks` name; `links` chosen
    /// links are only mentioned, never removed. Picks with no
    /// downloaded file here are left out of the question.
    pub(super) fn ask_remove(&mut self, picks: Vec<Pick>, links: usize, cx: &mut Context<Self>) {
        let picks: Vec<Pick> = picks
            .into_iter()
            .filter(|pick| match pick {
                // A recording whose file is already gone from
                // disk still asks: answering yes clears its row.
                Pick::Recording(index) => self
                    .library
                    .as_ref()
                    .and_then(|library| library.recordings.get(*index))
                    .is_some_and(|recording| !recording.removed),
                _ => self
                    .shelved(*pick)
                    .is_some_and(|item| item.downloaded && item.media.file.is_some()),
            })
            .collect();
        if picks.is_empty() {
            return;
        }
        let recordings = picks
            .iter()
            .filter(|pick| matches!(pick, Pick::Recording(_)))
            .count();
        self.menu = None;
        self.removing = Some(Removing {
            picks,
            links,
            recordings,
        });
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
        let only_recordings = removing.recordings == count;
        let title = match (only_recordings, count) {
            (true, 1) => cx.tr("Remove this recording?").to_owned(),
            (true, count) => fill(
                cx.tr("Remove {count} recordings?"),
                &[("count", &count.to_string())],
            ),
            (false, 1) => cx.tr("Remove this file?").to_owned(),
            (false, count) => fill(
                cx.tr("Remove {count} files?"),
                &[("count", &count.to_string())],
            ),
        };
        let mut description = cx
            .tr(if only_recordings {
                "Removed from this computer only. This deletes the recording \
                 file itself, and it cannot be downloaded again."
            } else {
                "Removed from this computer only. The message stays in the chat, \
                 and the file can be downloaded again from it."
            })
            .to_owned();
        if !only_recordings && removing.recordings > 0 {
            description.push(' ');
            description.push_str(cx.tr(
                "Chosen recordings are deleted from this computer and cannot \
                 be downloaded again.",
            ));
        }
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
            if let Pick::Recording(index) = pick {
                if let Some(recording) = self
                    .library
                    .as_ref()
                    .and_then(|library| library.recordings.get(index))
                {
                    let path = recording.path.clone();
                    jobs.push((pick, Some(path.clone()), vec![path]));
                }
                continue;
            }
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
            add(self.made.get(&pick).cloned(), &mut paths);
            jobs.push((pick, item.media.file.clone(), paths));
        }
        cx.notify();
        let generation = self.generation;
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
                if this.global && generation != this.generation && !gone.is_empty() {
                    // The page changed while the files were
                    // being removed: the picks name places on
                    // the old page, so read this one again
                    // instead of taking tiles out of it.
                    this.reload(true, cx);
                    return;
                }
                if let Some(library) = &mut this.library {
                    let library = Arc::make_mut(library);
                    for pick in &gone {
                        if let Pick::Recording(index) = pick
                            && let Some(recording) = library.recordings.get_mut(*index)
                        {
                            recording.removed = true;
                        }
                        let item = match pick {
                            Pick::Media(index) => library.media.get_mut(*index),
                            Pick::Doc(index) => library.docs.get_mut(*index),
                            Pick::Status(index) => library.status.get_mut(*index),
                            Pick::Link(_) | Pick::Recording(_) => None,
                        };
                        if let Some(item) = item {
                            // A downloaded file removed here
                            // leaves the shelf, the page total
                            // and its tab's total with it; a
                            // status item stays listed, badged
                            // not downloaded, as before.
                            let was_downloaded = item.downloaded;
                            item.downloaded = false;
                            item.small = None;
                            item.original = None;
                            if this.global && was_downloaded {
                                match pick {
                                    Pick::Media(_) => {
                                        this.totals.media = this.totals.media.saturating_sub(1);
                                        if this.tab == super::Tab::Media {
                                            this.total = this.total.saturating_sub(1);
                                        }
                                    }
                                    Pick::Doc(_) => {
                                        this.totals.docs = this.totals.docs.saturating_sub(1);
                                        if this.tab == super::Tab::Docs {
                                            this.total = this.total.saturating_sub(1);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Arc::make_mut(&mut this.made).remove(pick);
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }
}
