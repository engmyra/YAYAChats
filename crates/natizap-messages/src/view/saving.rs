//! Saving an attachment where the user picks, copying a picture, and
//! stopping a download.

use gpui::{AppContext as _, Context, PathPromptOptions};
use natizap_ui::Tr as _;

use super::ConversationView;
use crate::items::{Bubble, MediaView};
use crate::media_browser::MediaBatchChosen;

impl ConversationView {
    /// Stops downloading `media`, as the ring around its button asked.
    pub(crate) fn stop_download(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let id = media.fetch.message_id.clone();
        self.log.update(cx, |log, cx| log.stop_download(&id, cx));
    }

    /// Asks where to save `media`'s file, then saves it there, downloading
    /// it first if it is not here yet.
    pub(crate) fn save_media_as(media: &MediaView, cx: &mut Context<Self>) {
        let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else {
            tracing::warn!("no folder to offer for saving an attachment");
            return;
        };
        let picking = cx.prompt_for_new_path(&dir, Some(&media.fetch.save_name()));
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        cx.spawn(async move |this, cx| {
            let dest = match picking.await {
                Ok(Ok(Some(dest))) => dest,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save an attachment");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.log
                    .update(cx, |log, cx| log.save_as(fetch, file.as_deref(), dest, cx));
            });
        })
        .detach();
    }

    /// Shows `media`'s file in the file manager, downloading it first.
    pub(crate) fn show_media_in_folder(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.show_in_folder(fetch, file.as_deref(), cx));
    }

    /// Opens `media` with the system's app for it, downloading it first.
    pub(crate) fn open_media_external(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if self.media_refused(media, cx) {
            return;
        }
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.open_external(fetch, file.as_deref(), cx));
    }

    /// Right-click "Remove block" (fix551): rename `.exe.blocked`
    /// back to `.exe` in its folder and show it; never opens it.
    /// Rename only, no copy (fix562): the recorded path may
    /// still name the plain file while the blocked sibling is
    /// the one on disk, so it is tried as it stands, not only
    /// while it exists — falling back to Show in folder there
    /// re-downloaded a second plain copy beside the blocked one.
    pub(crate) fn remove_media_block(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if let Some(file) = media.file.as_deref() {
            if let Some(real) = crate::log::downloads::unblock_dangerous(file) {
                cx.reveal_path(&real);
                return;
            }
        }
        self.show_media_in_folder(media, cx);
    }

    /// Redownloads the original of `media`, replacing the copy on
    /// disk only after a verified temp download (fix479).
    pub(crate) fn redownload_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        if self.media_refused(media, cx) {
            return;
        }
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.redownload(fetch, file.as_deref(), cx));
    }

    /// Downloads `media`, as its bubble's download button asked: a
    /// manual press, whatever the automatic rules say.
    pub(crate) fn download_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let fetch = media.fetch.clone();
        self.log.update(cx, |log, cx| log.download_press(fetch, cx));
    }

    /// Downloads every picture and video of `bubble`'s album from
    /// WhatsApp into the download folder, as Download all says.
    /// What is already here is kept where it is.
    pub(crate) fn download_album(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        let medias: Vec<MediaView> = bubble.media.iter().chain(&bubble.album).cloned().collect();
        self.log.update(cx, |log, cx| {
            for media in medias {
                log.download_press(media.fetch, cx);
            }
        });
    }

    /// Asks for a folder, then copies every already-downloaded
    /// picture and video of `bubble`'s album into it, as Save all
    /// to… says. What is not downloaded yet is left out, never
    /// fetched: Download all fetches it into the download folder.
    pub(crate) fn save_downloaded_album(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        let medias: Vec<MediaView> = bubble.media.iter().chain(&bubble.album).cloned().collect();
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Save copies here").into()),
        });
        cx.spawn(async move |this, cx| {
            let into = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save an album");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.log.update(cx, |log, cx| {
                    let mut used = std::collections::HashSet::new();
                    for media in medias {
                        let mut name = media.fetch.save_name();
                        let mut copy = 1;
                        while !used.insert(name.clone()) {
                            copy += 1;
                            name = format!("{copy}-{}", media.fetch.save_name());
                        }
                        log.copy_saved(&media.fetch, media.file.as_deref(), into.join(name), cx);
                    }
                });
            });
        })
        .detach();
    }

    /// Downloads every file chosen in the media, links and docs
    /// window where downloads live, or saves copies of them —
    /// and the chosen links as `links.txt` — into a folder the
    /// user picks, downloading first what is not here yet. A name
    /// already taken in the folder is numbered, never replaced.
    pub(crate) fn act_on_batch(&mut self, batch: MediaBatchChosen, cx: &mut Context<Self>) {
        if !batch.save_as {
            self.log.update(cx, |log, cx| {
                for media in batch.items {
                    log.download(media.fetch, cx);
                }
            });
            return;
        }
        let picking = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(cx.tr("Save copies here").into()),
        });
        cx.spawn(async move |this, cx| {
            let into = match picking.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not ask where to save the selection");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.log.update(cx, |log, cx| {
                    let mut used = std::collections::HashSet::new();
                    let mut numbered = |name: String| {
                        let mut candidate = name.clone();
                        let mut copy = 1;
                        while !used.insert(candidate.clone()) {
                            copy += 1;
                            candidate = format!("{copy}-{name}");
                        }
                        candidate
                    };
                    for media in batch.items {
                        let name = numbered(media.fetch.save_name());
                        log.save_as(media.fetch, media.file.as_deref(), into.join(name), cx);
                    }
                    if !batch.links.is_empty() {
                        let dest = into.join(numbered("links.txt".to_owned()));
                        let text = batch
                            .links
                            .iter()
                            .map(|link| link.as_ref())
                            .collect::<Vec<_>>()
                            .join("\n")
                            + "\n";
                        cx.background_spawn(async move {
                            if let Err(error) = std::fs::write(&dest, text) {
                                tracing::warn!(
                                    %error,
                                    dest = %dest.display(),
                                    "could not save the chosen links"
                                );
                            }
                        })
                        .detach();
                    }
                });
            });
        })
        .detach();
    }

    /// Puts `media`'s picture on the clipboard, downloading it first if it
    /// is not here yet.
    pub(crate) fn copy_media_image(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.copy_image(fetch, file.as_deref(), cx));
    }
}
