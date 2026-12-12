//! Saving an attachment where the user picks, copying a picture, and
//! stopping a download.

use gpui::{Context, PathPromptOptions};
use natizap_ui::Tr as _;

use super::ConversationView;
use crate::items::{Bubble, MediaView};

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
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.open_external(fetch, file.as_deref(), cx));
    }

    /// Downloads `media`, as its bubble's download button asked: a
    /// manual press, whatever the automatic rules say.
    pub(crate) fn download_media(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let fetch = media.fetch.clone();
        self.log.update(cx, |log, cx| log.download(fetch, cx));
    }

    /// Downloads every picture and video of `bubble`'s album from
    /// WhatsApp into the download folder, as Download all says.
    /// What is already here is kept where it is.
    pub(crate) fn download_album(&mut self, bubble: &Bubble, cx: &mut Context<Self>) {
        // Only what is missing: one already here needs no disk
        // checks on the UI thread, and the rest queue behind the
        // download cap in the log.
        let medias: Vec<MediaView> = bubble
            .media
            .iter()
            .chain(&bubble.album)
            .filter(|media| media.file.is_none())
            .cloned()
            .collect();
        self.log.update(cx, |log, cx| {
            for media in medias {
                log.download(media.fetch, cx);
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

    /// Puts `media`'s picture on the clipboard, downloading it first if it
    /// is not here yet.
    pub(crate) fn copy_media_image(&mut self, media: &MediaView, cx: &mut Context<Self>) {
        let (fetch, file) = (media.fetch.clone(), media.file.clone());
        self.log
            .update(cx, |log, cx| log.copy_image(fetch, file.as_deref(), cx));
    }
}
