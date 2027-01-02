//! Downloading attachments to disk.

use std::path::{Path, PathBuf};

use natizap_protocol::{ChatId, ContentKind, Media, MediaOrigin};

use crate::first_page;
use crate::message::Message;

/// An attachment to fetch.
#[derive(Debug, Clone)]
pub(crate) struct Fetch {
    pub(crate) message_id: String,
    pub(crate) kind: ContentKind,
    /// When its message was sent, in Unix seconds: the automatic
    /// download age window reads it.
    pub(crate) sent_at: i64,
    /// Whether it opens only once: it never lands in the download
    /// folder, and its file goes when it is closed.
    pub(crate) view_once: bool,
    /// The message's text or caption, for the Downloads page's
    /// hover tooltip; nothing for what opens only once, whose
    /// words are the sender's to keep private there.
    pub(crate) caption: Option<String>,
    pub(crate) media: Media,
    /// Where it was saved when it downloaded before, as recorded:
    /// a document in the download folder is found by this,
    /// since its own name can belong to another document too.
    pub(crate) saved: Option<PathBuf>,
    /// Who sent it, in a group: their folder in `Download` is named
    /// by this. The address their number is read from when WhatsApp
    /// sent one beside a LID, so one person's files land in one
    /// folder rather than one for the LID and one for the number.
    pub(crate) sender_phone: Option<ChatId>,
    /// The message it came in, to ask for it again once its link expired.
    pub(crate) origin: MediaOrigin,
}

impl Fetch {
    /// The attachment of `message`, if it has one that can be fetched.
    pub(crate) fn of(message: &Message) -> Option<Self> {
        Some(Self {
            message_id: message.id.clone(),
            kind: message.kind,
            sent_at: message.sent_at,
            view_once: message.view_once.is_some(),
            caption: message
                .view_once
                .is_none()
                .then(|| message.text.clone())
                .flatten()
                .filter(|text| !text.trim().is_empty()),
            media: message.media.clone()?,
            saved: message.media_file.clone(),
            sender_phone: message.sender_phone.clone(),
            origin: MediaOrigin {
                chat: message.chat.clone(),
                message_id: message.id.clone(),
                from_me: message.from_me,
                sender: message.sender.clone(),
            },
        })
    }

    /// Where a still of the video goes inside `dir`.
    pub(crate) fn poster_path_in(&self, dir: &Path) -> PathBuf {
        let id: String = self
            .message_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        dir.join(format!("{id}-poster.jpg"))
    }

    /// Where the file goes inside `dir`. Documents keep their name so they
    /// open recognizably; the message id keeps names unique.
    pub(crate) fn path_in(&self, dir: &Path) -> PathBuf {
        let id: String = self
            .message_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let name = match &self.media.file_name {
            Some(name) => format!("{id}-{}", sanitize(name)),
            None => format!("{id}.{}", extension(self.media.mime.as_deref(), self.kind)),
        };
        dir.join(name)
    }

    /// Where a sticker's sound goes inside `dir`, beside the sticker
    /// itself, when the sticker has a sound.
    pub(crate) fn sound_path_in(&self, dir: &Path) -> Option<PathBuf> {
        let sound = self.media.sound.as_deref()?;
        let id: String = self
            .message_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        Some(dir.join(format!(
            "{id}-sound.{}",
            extension(sound.mime.as_deref(), ContentKind::Audio)
        )))
    }

    /// The name a save dialog offers for the file: a document's own name,
    /// else what it is and the message it came in, so two saves of
    /// different photos never clash.
    pub(crate) fn save_name(&self) -> String {
        if let Some(name) = &self.media.file_name {
            return sanitize(shown_name(name));
        }
        let id: String = self
            .message_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let extension = extension(self.media.mime.as_deref(), self.kind);
        format!("WhatsApp {} {id}.{extension}", self.kind.label())
    }
}

/// Every attachment on screen is a candidate to settle on sight;
/// whether it downloads is the automatic download decision's to
/// make (the chat's switch, the account's, the archived hold, the
/// age window and the size limit), where the thread is shown.
/// Expired links are included for the disk look alone: a file
/// already in the media folder settles its bubble without any
/// network, and the download itself still refuses an expired link
/// (`fetch` with `Then::Keep`), so nothing asks WhatsApp for a new
/// media connection. Excluding them here left restored/old media
/// as a placeholder bubble forever while the viewer, which looks
/// on disk, opened the same file normally. What opens only once
/// waits for its click.
pub(crate) fn fetch_on_sight(messages: &[Message]) -> Vec<Fetch> {
    messages
        .iter()
        .filter(|message| message.view_once.is_none())
        .filter(|message| {
            matches!(
                message.kind,
                ContentKind::Photo
                    | ContentKind::Sticker
                    | ContentKind::Video
                    | ContentKind::Document
                    | ContentKind::VoiceMessage
                    | ContentKind::Audio
            )
        })
        .filter(|message| on_disk(message.media_file.as_deref()).is_none())
        .filter_map(Fetch::of)
        .collect()
}

/// A video on screen that has no still yet, and where to get one.
#[derive(Debug, Clone)]
pub(crate) struct PosterJob {
    pub(crate) fetch: Fetch,
    pub(crate) source: PosterSource,
}

/// Where a video's or document's still comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PosterSource {
    /// Taken from the downloaded video.
    Video(PathBuf),
    /// Drawn from the downloaded document's first page.
    Document(PathBuf),
    /// The sharper preview WhatsApp keeps apart from the video, small enough
    /// to download on sight.
    HdThumbnail(Box<Media>),
}

/// Videos and documents on screen whose still is missing: taken from the
/// video once it is on disk, else downloaded when WhatsApp keeps a
/// sharper preview; drawn from a downloaded document that has a page to
/// show and came without one.
pub(crate) fn posters_on_sight(messages: &[Message]) -> Vec<PosterJob> {
    messages
        .iter()
        .filter(|message| message.view_once.is_none())
        .filter(|message| {
            on_disk(message.media_poster.as_deref()).is_none()
                // Stills drawn before picture documents showed whole
                // are cut to their top half; draw those again under
                // the new name, once.
                || (message.kind == ContentKind::Document
                    && message
                        .media_poster
                        .as_deref()
                        .and_then(|poster| poster.file_name())
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.ends_with("-poster.jpg")))
        })
        .filter_map(|message| {
            let fetch = Fetch::of(message)?;
            if message.kind == ContentKind::Document {
                let document = on_disk(message.media_file.as_deref())
                    .filter(|document| first_page::has_still(document))
                    .filter(|_| fetch.media.thumbnail.is_none())?;
                return Some(PosterJob {
                    fetch,
                    source: PosterSource::Document(document.to_owned()),
                });
            }
            if message.kind != ContentKind::Video {
                return None;
            }
            let source = match on_disk(message.media_file.as_deref()) {
                Some(video) => PosterSource::Video(video.to_owned()),
                None => PosterSource::HdThumbnail(Box::new(
                    fetch
                        .media
                        .hd_thumbnail_download()
                        .filter(|preview| !preview.link_expired())?,
                )),
            };
            Some(PosterJob { fetch, source })
        })
        .collect()
}

fn on_disk(file: Option<&Path>) -> Option<&Path> {
    file.filter(|file| file.exists())
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn extension(mime: Option<&str>, kind: ContentKind) -> &'static str {
    let base = mime
        .and_then(|mime| mime.split(';').next())
        .unwrap_or_default()
        .trim();
    match (base, kind) {
        ("image/jpeg", _) => "jpg",
        ("image/png", _) => "png",
        ("image/webp", _) | (_, ContentKind::Sticker) => "webp",
        ("video/mp4", _) | (_, ContentKind::Video) => "mp4",
        ("audio/ogg", _) | (_, ContentKind::VoiceMessage) => "ogg",
        ("audio/mpeg", _) => "mp3",
        ("audio/mp4", _) | (_, ContentKind::Audio) => "m4a",
        ("application/pdf", _) => "pdf",
        (_, ContentKind::Photo) => "jpg",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(kind: ContentKind, mime: Option<&str>, name: Option<&str>) -> Fetch {
        Fetch {
            message_id: "3EB0:ab/c".into(),
            kind,
            sent_at: 0,
            view_once: false,
            caption: None,
            media: Media {
                mime: mime.map(str::to_owned),
                file_name: name.map(str::to_owned),
                ..Media::default()
            },
            saved: None,
            sender_phone: None,
            origin: MediaOrigin {
                chat: natizap_protocol::ChatId::new("1@lid"),
                message_id: "3EB0:ab/c".into(),
                from_me: false,
                sender: None,
            },
        }
    }

    #[test]
    fn every_attachment_is_a_candidate_on_sight() {
        let video = |id: &str, gif: bool| {
            let mut message = crate::testing::text_message(id, 1, false, "");
            message.kind = ContentKind::Video;
            message.media = Some(Media {
                gif,
                size: Some(2 * 1024 * 1024),
                thumbnail: Some(vec![1]),
                direct_path: format!("/v/{id}"),
                ..Media::default()
            });
            message
        };
        let fetched: Vec<String> = fetch_on_sight(&[video("gif", true), video("clip", false)])
            .into_iter()
            .map(|fetch| fetch.message_id)
            .collect();
        assert_eq!(fetched, ["gif", "clip"]);
    }

    #[test]
    fn offers_a_document_its_own_name() {
        let report = fetch(ContentKind::Document, None, Some("Q3 report/final.pdf"));
        assert_eq!(report.save_name(), "Q3 report_final.pdf");
        // Fix282: a renamed file's date-time prefix is for the
        // media folder only, never shown.
        let renamed = fetch(
            ContentKind::Document,
            None,
            Some("2026-12-23_21-19-32_Site report.pdf"),
        );
        assert_eq!(renamed.save_name(), "Site report.pdf");
        assert_eq!(
            super::shown_name("2026-12-23 report.pdf"),
            "2026-12-23 report.pdf"
        );
    }

    #[test]
    fn names_a_photo_by_what_it_is_and_its_message() {
        let photo = fetch(ContentKind::Photo, Some("image/png"), None);
        assert_eq!(
            photo.save_name(),
            format!("WhatsApp {} 3EB0abc.png", ContentKind::Photo.label())
        );
    }

    fn video(id: &str, file: Option<PathBuf>, poster: Option<PathBuf>) -> Message {
        Message {
            chat: natizap_protocol::ChatId::new("1@lid"),
            id: id.into(),
            from_me: false,
            sender: None,
            author: None,
            sent_at: 0,
            kind: ContentKind::Video,
            text: None,
            edited: false,
            deleted: false,
            delivery: crate::message::Delivery::Sent,
            quote: None,
            media: Some(Media::default()),
            media_file: file,
            media_poster: poster,
            starred: false,
            pinned_until: None,
            sender_phone: None,
            extra: None,
            forwarding: None,
            link: None,
            secret: None,
            view_once: None,
            local_note: None,
            separate: false,
        }
    }

    fn hd_video(id: &str) -> Message {
        let mut message = video(id, None, None);
        message.media = Some(Media {
            hd_thumbnail: Some(natizap_protocol::HdThumbnail::default()),
            ..Media::default()
        });
        message
    }

    #[test]
    fn videos_without_a_still_get_one_from_the_file_or_a_sharper_preview() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join("natizap-posters-on-sight");
        std::fs::create_dir_all(&dir)?;
        let (clip, still) = (dir.join("clip.mp4"), dir.join("clip-poster.jpg"));
        std::fs::write(&clip, b"")?;
        std::fs::write(&still, b"")?;
        let messages = [
            video("needs", Some(clip.clone()), None),
            video("has-one", Some(clip.clone()), Some(still)),
            video("stale", Some(clip.clone()), Some(dir.join("gone.jpg"))),
            video("not-downloaded", None, None),
            hd_video("sharp-preview"),
        ];
        let ids: Vec<String> = posters_on_sight(&messages)
            .into_iter()
            .map(|job| job.fetch.message_id)
            .collect();
        assert_eq!(ids, ["needs", "stale", "sharp-preview"]);
        Ok(())
    }

    fn sized_video(id: &str, size: u64, thumbnail: bool) -> Message {
        let mut message = video(id, None, None);
        message.media = Some(Media {
            size: Some(size),
            thumbnail: thumbnail.then(|| vec![0xff, 0xd8]),
            ..Media::default()
        });
        message
    }

    fn expired_photo(id: &str) -> Message {
        let mut message = video(id, None, None);
        message.kind = ContentKind::Photo;
        message.media = Some(Media {
            direct_path: "/v/t62.7118-24/1.enc?ccb=11-4&oe=5F000000".into(),
            ..Media::default()
        });
        message
    }

    #[test]
    fn fetches_small_videos_that_have_nothing_to_show() {
        let messages = [
            sized_video("small-bare", 3_000_000, false),
            sized_video("small-with-preview", 3_000_000, true),
            sized_video("large-bare", 80_000_000, false),
            hd_video("sharp-preview"),
            expired_photo("expired"),
        ];
        let ids: Vec<String> = fetch_on_sight(&messages)
            .into_iter()
            .map(|fetch| fetch.message_id)
            .collect();
        assert_eq!(
            ids,
            [
                "small-bare",
                "small-with-preview",
                "large-bare",
                "sharp-preview",
                "expired"
            ]
        );
    }

    #[test]
    fn names_files_by_message_id_and_type() {
        let dir = Path::new("/media");
        assert_eq!(
            fetch(ContentKind::Photo, Some("image/jpeg"), None).path_in(dir),
            dir.join("3EB0abc.jpg")
        );
        assert_eq!(
            fetch(
                ContentKind::VoiceMessage,
                Some("audio/ogg; codecs=opus"),
                None
            )
            .path_in(dir),
            dir.join("3EB0abc.ogg")
        );
        assert_eq!(
            fetch(
                ContentKind::Document,
                Some("application/pdf"),
                Some("Nota/fiscal.pdf")
            )
            .path_in(dir),
            dir.join("3EB0abc-Nota_fiscal.pdf")
        );
    }
}

/// A file name as shown in the app (fix282): the sending
/// date-time prefix `YYYY-MM-DD_HH-MM-SS_` belongs to the name
/// in the media folder only, never to the bubble, dialog, or
/// Global Media. A name without that prefix stands as it is.
pub(crate) fn shown_name(name: &str) -> &str {
    let bytes = name.as_bytes();
    let prefixed = bytes.len() > 20
        && [4, 7].iter().all(|at| bytes[*at] == b'-')
        && bytes[10] == b'_'
        && [13, 16].iter().all(|at| bytes[*at] == b'-')
        && bytes[19] == b'_'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|at| bytes[*at].is_ascii_digit());
    if prefixed { &name[20..] } else { name }
}
