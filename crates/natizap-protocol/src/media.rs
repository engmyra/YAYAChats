use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use whatsapp_rust::download::{DownloadLimits, DownloadParams};
use whatsapp_rust::features::{MediaRetryResult, MediaReuploadRequest};
use whatsapp_rust::prelude::{Client, wa};
use whatsapp_rust::wacore::download::{DownloadWriter, MediaType};
use whatsapp_rust::wacore_binary::JidExt as _;

use crate::actions::{jid, message_ref};
use crate::{ActionError, ChatId, ContentKind};

/// A photo, video, voice note, audio file, document or sticker attached to a
/// message: what it is, a preview, and what is needed to download it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Media {
    /// MIME type, e.g. `image/jpeg`.
    pub mime: Option<String>,
    /// Original file name, for documents.
    pub file_name: Option<String>,
    /// Size in bytes.
    pub size: Option<u64>,
    /// Width in pixels, for images, videos and stickers.
    pub width: Option<u32>,
    /// Height in pixels, for images, videos and stickers.
    pub height: Option<u32>,
    /// Length in seconds, for videos and audio.
    pub seconds: Option<u32>,
    /// A tiny inline preview (JPEG, or PNG for stickers) that needs no
    /// download.
    pub thumbnail: Option<Vec<u8>>,
    /// A sharper preview of a video, stored apart from the video.
    pub hd_thumbnail: Option<HdThumbnail>,
    /// Loudness over the length of a voice note: 64 values, 0 to 100, as
    /// the sender's phone measured it.
    pub waveform: Option<Vec<u8>>,
    /// How many pages a document has.
    pub pages: Option<u32>,
    /// A video that plays as a GIF: silent, looping, started on sight.
    pub gif: bool,
    /// A video note: a short round video, recorded with the camera, that
    /// plays inside a circle.
    pub round: bool,
    /// A sticker's sound: WhatsApp sends it as a separate audio file
    /// beside the sticker image, never inside it. Only stickers carry
    /// one, and its own `sound` is always empty.
    pub sound: Option<Box<Media>>,
    /// Where the encrypted file lives on WhatsApp's servers.
    pub direct_path: String,
    /// Key to decrypt the file; empty for unencrypted channel media.
    pub media_key: Vec<u8>,
    /// Hash of the decrypted file.
    pub file_sha256: Vec<u8>,
    /// Hash of the encrypted file; empty for unencrypted channel media.
    pub file_enc_sha256: Vec<u8>,
}

/// The message an attachment came in, as WhatsApp needs it to ask the
/// sender's phone to upload the file again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaOrigin {
    /// The chat it was sent in.
    pub chat: ChatId,
    /// WhatsApp's id for the message.
    pub message_id: String,
    /// This account sent it.
    pub from_me: bool,
    /// Who sent it, in groups.
    pub sender: Option<ChatId>,
}

/// Where a video's sharper preview lives on WhatsApp's servers. It is
/// encrypted with the video's key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HdThumbnail {
    /// Where the encrypted preview lives.
    pub direct_path: String,
    /// Hash of the decrypted preview.
    pub sha256: Vec<u8>,
    /// Hash of the encrypted preview.
    pub enc_sha256: Vec<u8>,
}

impl HdThumbnail {
    /// `video`'s sharper preview, when it says where one is. Phones leave
    /// it out at times, e.g. for forwarded or old videos.
    fn of(video: &wa::message::VideoMessage) -> Option<Self> {
        Some(Self {
            direct_path: video.thumbnail_direct_path.clone()?,
            sha256: video.thumbnail_sha256.clone()?,
            enc_sha256: video.thumbnail_enc_sha256.clone()?,
        })
    }
}

impl Media {
    /// Whether the link to the file on WhatsApp's servers has expired. The
    /// file cannot be downloaded through it any more, and every try makes
    /// the client ask for a new media connection, which WhatsApp
    /// rate-limits for the whole account.
    #[must_use]
    pub fn link_expired(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        expires_at(&self.direct_path).is_some_and(|at| at <= now)
    }

    /// The sharper preview as an attachment of its own, to hand to
    /// [`crate::Protocol::download`] with the video's kind.
    #[must_use]
    pub fn hd_thumbnail_download(&self) -> Option<Self> {
        let thumbnail = self.hd_thumbnail.as_ref()?;
        Some(Self {
            mime: Some("image/jpeg".to_owned()),
            direct_path: thumbnail.direct_path.clone(),
            media_key: self.media_key.clone(),
            file_sha256: thumbnail.sha256.clone(),
            file_enc_sha256: thumbnail.enc_sha256.clone(),
            ..Self::default()
        })
    }

    /// The attachment of `message`, if it has a downloadable one.
    pub(crate) fn of(message: &wa::Message) -> Option<Self> {
        macro_rules! locator {
            ($m:expr) => {
                Self {
                    mime: $m.mimetype.clone(),
                    size: $m.file_length,
                    direct_path: $m.direct_path.clone()?,
                    // Channel (newsletter) media is not encrypted: it
                    // carries no key and no encrypted hash, only where
                    // the plain file lives and its hash. Requiring the
                    // key here dropped the whole attachment, thumbnail
                    // included, so channel photos never showed.
                    media_key: $m.media_key.clone().unwrap_or_default(),
                    file_sha256: $m.file_sha256.clone().unwrap_or_default(),
                    file_enc_sha256: $m.file_enc_sha256.clone().unwrap_or_default(),
                    ..Self::default()
                }
            };
        }
        if let Some(m) = message.image_message.as_option() {
            Some(Self {
                width: m.width,
                height: m.height,
                thumbnail: m.jpeg_thumbnail.clone(),
                ..locator!(m)
            })
        } else if let Some((m, round)) = message
            .video_message
            .as_option()
            .map(|m| (m, false))
            .or_else(|| message.ptv_message.as_option().map(|m| (m, true)))
        {
            Some(Self {
                width: m.width,
                height: m.height,
                seconds: m.seconds,
                thumbnail: m.jpeg_thumbnail.clone(),
                hd_thumbnail: HdThumbnail::of(m),
                gif: m.gif_playback.unwrap_or(false),
                round,
                ..locator!(m)
            })
        } else if let Some(m) = message.audio_message.as_option() {
            Some(Self {
                seconds: m.seconds,
                waveform: m.waveform.clone(),
                ..locator!(m)
            })
        } else if let Some(m) = message.document_message.as_option() {
            Some(Self {
                file_name: m.file_name.clone(),
                thumbnail: m.jpeg_thumbnail.clone(),
                pages: m.page_count,
                ..locator!(m)
            })
        } else if let Some(m) = message.sticker_message.as_option() {
            Some(Self {
                width: m.width,
                height: m.height,
                thumbnail: m.png_thumbnail.clone(),
                sound: sticker_sound(m),
                ..locator!(m)
            })
        } else {
            None
        }
    }
}

/// The sound a sticker message carries, when it carries one that can be
/// downloaded. A sticker whose sound cannot be fetched still shows.
fn sticker_sound(sticker: &wa::message::StickerMessage) -> Option<Box<Media>> {
    use wa::message::sticker_message::Audio;

    let Some(Audio::AudioMessage(audio)) = sticker.audio.as_ref() else {
        return None;
    };
    Some(Box::new(Media {
        mime: audio.mimetype.clone(),
        size: audio.file_length,
        seconds: audio.seconds,
        waveform: audio.waveform.clone(),
        direct_path: audio.direct_path.clone()?,
        media_key: audio.media_key.clone()?,
        file_sha256: audio.file_sha256.clone()?,
        file_enc_sha256: audio.file_enc_sha256.clone()?,
        ..Media::default()
    }))
}

/// What WhatsApp needs to fetch and decrypt `media`.
fn params(kind: ContentKind, media: Media) -> Result<DownloadParams, ActionError> {
    let media_type = match kind {
        ContentKind::Photo => MediaType::Image,
        ContentKind::Video => MediaType::Video,
        ContentKind::VoiceMessage | ContentKind::Audio => MediaType::Audio,
        ContentKind::Sticker => MediaType::Sticker,
        _ => MediaType::Document,
    };
    // No key means the file sits on the server unencrypted, as channel
    // media does; asking for it as encrypted would be refused.
    let params = if media.media_key.is_empty() && media.file_enc_sha256.is_empty() {
        DownloadParams::plaintext(
            media.direct_path,
            &media.file_sha256,
            media.size.unwrap_or_default(),
            media_type,
        )
    } else {
        DownloadParams::encrypted(
            media.direct_path,
            &media.media_key,
            &media.file_sha256,
            &media.file_enc_sha256,
            media.size.unwrap_or_default(),
            media_type,
        )
    };
    params.map_err(|error| ActionError::Rejected(error.to_string()))
}

pub(crate) async fn download(
    client: Arc<Client>,
    kind: ContentKind,
    media: Media,
) -> Result<Vec<u8>, ActionError> {
    client
        .download(&params(kind, media)?, DownloadLimits::default())
        .await
        .map_err(|error| ActionError::refused(&error))
}

/// How much of a download has arrived, read while it goes on.
#[derive(Debug, Clone, Default)]
pub struct Received(Arc<AtomicU64>);

impl Received {
    /// The bytes that arrived so far.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// Downloads `media`, telling `received` how much arrived as it comes.
pub(crate) async fn download_tracked(
    client: Arc<Client>,
    kind: ContentKind,
    media: Media,
    received: Received,
) -> Result<Vec<u8>, ActionError> {
    let writer = Tracked {
        bytes: Cursor::new(Vec::new()),
        received,
    };
    client
        .download_to_writer(&params(kind, media)?, writer, DownloadLimits::default())
        .await
        .map(|writer| writer.bytes.into_inner())
        .map_err(|error| ActionError::refused(&error))
}

/// A download's bytes, counted as the client writes them.
struct Tracked {
    bytes: Cursor<Vec<u8>>,
    received: Received,
}

impl Tracked {
    fn tell(&self) {
        self.received
            .0
            .store(self.bytes.position(), Ordering::Relaxed);
    }
}

impl Write for Tracked {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.bytes.write(buf)?;
        self.tell();
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for Tracked {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = self.bytes.seek(to)?;
        self.tell();
        Ok(at)
    }
}

impl DownloadWriter for Tracked {
    fn truncate(&mut self, len: u64) -> std::io::Result<()> {
        let len = usize::try_from(len).map_err(std::io::Error::other)?;
        self.bytes.get_mut().truncate(len);
        if self.bytes.position() > len as u64 {
            self.bytes.set_position(len as u64);
        }
        self.tell();
        Ok(())
    }
}

/// Downloads `media` after its link expired: the phone that sent `origin`
/// is asked to upload the file again, as the phone app does when a tap
/// downloads an old file. Returns the file and where it now lives.
pub(crate) async fn recover(
    client: Arc<Client>,
    kind: ContentKind,
    mut media: Media,
    origin: MediaOrigin,
) -> Result<(Vec<u8>, Media), ActionError> {
    let chat = jid(&origin.chat)?;
    // Only groups, broadcasts and statuses name who sent a message.
    let sender = match &origin.sender {
        Some(sender)
            if chat.is_group() || chat.is_broadcast_list() || chat.is_status_broadcast() =>
        {
            Some(jid(sender)?)
        }
        _ => None,
    };
    let media_key = media
        .media_key
        .as_slice()
        .try_into()
        .map_err(|_| ActionError::Rejected("the file's key is malformed".to_owned()))?;
    let request = MediaReuploadRequest {
        target: message_ref(&chat, &origin.message_id, sender.as_ref(), origin.from_me)?,
        media_key,
    };
    let answer = client
        .media_reupload()
        .request(&request)
        .await
        .map_err(|error| ActionError::Rejected(error.to_string()))?;
    media.direct_path = match answer {
        MediaRetryResult::Success { direct_path, .. } => direct_path,
        MediaRetryResult::NotFound => {
            return Err(ActionError::Rejected(
                "the phone that sent it no longer has the file".to_owned(),
            ));
        }
        other => {
            return Err(ActionError::Rejected(format!(
                "the file could not be uploaded again: {other:?}"
            )));
        }
    };
    let bytes = download(client, kind, media.clone()).await?;
    Ok((bytes, media))
}

/// When the link `direct_path` stops working, in seconds since the epoch:
/// its `oe` parameter, in hexadecimal. A link without one does not say.
fn expires_at(direct_path: &str) -> Option<u64> {
    let (_, query) = direct_path.split_once('?')?;
    let hex = query.split('&').find_map(|pair| pair.strip_prefix("oe="))?;
    u64::from_str_radix(hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::{Media, expires_at};

    #[test]
    fn reads_when_a_link_expires() {
        assert_eq!(
            expires_at("/v/t62.15575-24/1_2_n.enc?ccb=11-4&oh=01_Q5&oe=6A1B2C3D&_nc_sid=5e03e0"),
            Some(0x6A1B_2C3D)
        );
        assert_eq!(expires_at("/v/t62.15575-24/1_2_n.enc?ccb=11-4"), None);
        assert_eq!(expires_at("/mms/image/abc"), None);
    }

    #[test]
    fn channel_media_without_a_key_downloads_as_plaintext() {
        use super::params;
        use crate::ContentKind;

        // A channel photo: where it lives and its hash, no key at all.
        let plain = Media {
            direct_path: "/v/t62/channel.jpg".into(),
            file_sha256: vec![7; 32],
            ..Media::default()
        };
        assert!(params(ContentKind::Photo, plain).is_ok());
        // A chat photo keeps needing its key and both hashes.
        let sealed = Media {
            direct_path: "/v/t62/chat.enc".into(),
            media_key: vec![1; 32],
            file_sha256: vec![7; 32],
            file_enc_sha256: vec![9; 32],
            ..Media::default()
        };
        assert!(params(ContentKind::Photo, sealed).is_ok());
    }

    #[test]
    fn tells_expired_links_from_live_ones() {
        let link = |oe: &str| Media {
            direct_path: format!("/v/t62.15575-24/1.enc?ccb=11-4&oe={oe}"),
            ..Media::default()
        };
        assert!(link("5F000000").link_expired());
        assert!(!link("FFFFFFFF").link_expired());
        assert!(!Media::default().link_expired());
    }
}
