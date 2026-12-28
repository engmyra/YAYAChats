//! Sending photos, videos, voice notes, audio, documents and stickers.

use std::sync::Arc;

use whatsapp_rust::Jid;
use whatsapp_rust::prelude::{Client, MessageBuilderExt as _, MessageExt as _, MessageField, wa};
use whatsapp_rust::upload::UploadOptions;
use whatsapp_rust::wacore::download::MediaType;

use crate::actions::{ActionError, Reply, send_quoted, send_stanza};
use crate::content::Extra;
use crate::{ContentKind, Media};

/// A file to send, with what the other side shows before downloading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// What it is; text, locations, contacts and polls are not files.
    pub kind: ContentKind,
    /// The file itself.
    pub bytes: Vec<u8>,
    /// MIME type, e.g. `image/jpeg`.
    pub mime: String,
    /// The name documents are shown and saved under.
    pub file_name: Option<String>,
    /// Text under a photo, video or document.
    pub caption: Option<String>,
    /// A small JPEG preview, for photos, videos and documents.
    pub thumbnail: Option<Vec<u8>>,
    /// Width in pixels, for photos, videos and stickers.
    pub width: Option<u32>,
    /// Height in pixels, for photos, videos and stickers.
    pub height: Option<u32>,
    /// Length in seconds, for videos and sound.
    pub seconds: Option<u32>,
    /// Loudness bars of a voice note, 0 to 100 each.
    pub waveform: Option<Vec<u8>>,
    /// A photo, video or voice message the other side may open only once.
    pub view_once: bool,
    /// A video to play as a GIF: silent, looping, started on sight.
    pub gif: bool,
    /// A video note: a short round video, played inside a circle.
    pub round: bool,
    /// A sticker's sound, already on WhatsApp's servers, to send beside
    /// the sticker image being uploaded. Only stickers carry one.
    pub sound: Option<Box<Media>>,
}

/// A file WhatsApp accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentMedia {
    /// WhatsApp's id for the message.
    pub id: String,
    /// Where the file now lives, as a received message would describe it.
    pub media: Media,
}

/// A message to send again to another chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    /// What it carries.
    pub kind: ContentKind,
    /// Its text or caption.
    pub text: Option<String>,
    /// Its file, already on WhatsApp's servers; `None` for text.
    pub media: Option<Media>,
    /// A scheduled-call invitation being forwarded as itself
    /// (fix394): the copy goes out as the invitation message
    /// again, never as its title in a plain text. `None` for
    /// everything else, which forwards by kind/text/media.
    pub extra: Option<Extra>,
}

/// Sends `forward` to `to`, marked as forwarded. A file goes up
/// again from `file`, this computer's copy, or is fetched first
/// when it is not here: the stored media reference carries no
/// `url` or `media_key_timestamp` (both are dropped when a
/// message is received and never stored), so a forward rebuilt
/// from the reference alone points at the old server copy
/// without them. WhatsApp's server accepts that stanza and
/// gives it an id, but neither the recipient nor this account's
/// own phone ever shows it — single tick forever (Boss,
/// 2026-12-24, forwarded document). A fresh upload carries the
/// same fields a new send does, which devices accept; the
/// forwarded mark rides in the context either way. When the
/// file can neither be read here nor fetched, the forward
/// fails visibly instead of being accepted and lost.
pub(crate) async fn forward(
    client: Arc<Client>,
    to: Jid,
    forward: Forward,
    file: Option<std::path::PathBuf>,
) -> Result<String, ActionError> {
    let mut context = wa::ContextInfo::default();
    context.is_forwarded = Some(true);
    context.forwarding_score = Some(1);
    let mut message = match forward.media {
        Some(mut media) => {
            // A sticker forwarded after its sound's link expired goes
            // silent rather than pointing at a dropped file and losing
            // the whole sticker; no local copy reaches this path to put
            // the sound up again from.
            if media
                .sound
                .as_deref()
                .is_some_and(|sound| sound.link_expired())
            {
                media.sound = None;
            }
            let bytes = match &file {
                Some(file) => tokio::fs::read(file).await.ok(),
                None => None,
            };
            let bytes = match bytes {
                Some(bytes) => bytes,
                None => crate::media::download(client.clone(), forward.kind, media.clone())
                    .await
                    .map_err(|error| {
                        ActionError::Rejected(format!(
                            "forward: the file is not here and could not be fetched: {error}"
                        ))
                    })?,
            };
            let outgoing = Outgoing {
                kind: forward.kind,
                bytes,
                mime: media.mime.clone().unwrap_or_else(|| {
                    match forward.kind {
                        ContentKind::Photo => "image/jpeg",
                        ContentKind::Video => "video/mp4",
                        ContentKind::VoiceMessage | ContentKind::Audio => "audio/ogg; codecs=opus",
                        ContentKind::Sticker => "image/webp",
                        _ => "application/octet-stream",
                    }
                    .to_owned()
                }),
                file_name: media.file_name.clone(),
                caption: forward.text.clone(),
                thumbnail: media.thumbnail.clone(),
                width: media.width,
                height: media.height,
                seconds: media.seconds,
                waveform: media.waveform.clone(),
                view_once: false,
                gif: media.gif,
                round: media.round,
                sound: media.sound.take(),
            };
            let (uploaded, fresh) = upload(&client, outgoing)
                .await
                .map_err(|error| ActionError::Rejected(format!("forward upload: {error}")))?;
            media_message(forward.kind, &uploaded, forward.text, Some(fresh))
        }
        None => wa::Message::text(forward.text.unwrap_or_default()),
    };
    attach_context(&mut message, context);
    send_stanza(&client, to, || message.clone()).await
}

pub(crate) async fn send(
    client: Arc<Client>,
    to: Jid,
    mut outgoing: Outgoing,
    reply: Option<Reply>,
) -> Result<SentMedia, ActionError> {
    let (kind, caption, view_once) = (outgoing.kind, outgoing.caption.take(), outgoing.view_once);
    // Stage-named errors: the send log must tell an upload refusal
    // from a refused message stanza and from a bad reply quote,
    // which used to collapse into one "Not sent" bubble.
    let (media, fresh) = upload(&client, outgoing)
        .await
        .map_err(|error| ActionError::Rejected(format!("upload: {error}")))?;
    // The file is uploaded once; only the stanza is retried in
    // other quote shapes on an explicit 400 (see `send_quoted`),
    // pointing at the same uploaded copy.
    let id = send_quoted(&client, to, reply, |context| {
        let mut message = media_message(kind, &media, caption.clone(), Some(fresh.clone()));
        if let Some(context) = context {
            attach_context(&mut message, context);
        }
        if view_once {
            message = seal_once(message);
        }
        message
    })
    .await?;
    Ok(SentMedia { id, media })
}

/// Sends the file `media` describes to `to` again, as a `kind` message of
/// this account's own, not marked as forwarded. The file is not uploaded
/// again while WhatsApp's servers still hold it; once its link expired it
/// goes up again from `file`, this computer's copy, so the answer says
/// where it now lives.
pub(crate) async fn send_again(
    client: Arc<Client>,
    to: Jid,
    kind: ContentKind,
    mut media: Media,
    file: Option<std::path::PathBuf>,
) -> Result<SentMedia, ActionError> {
    // A sticker's sound has a link of its own, expiring on its own day:
    // a dead one goes up again from the copy beside the sticker file, or
    // is left off rather than sent pointing at a file WhatsApp dropped,
    // which loses the whole sticker.
    if kind == ContentKind::Sticker
        && let Some(sound) = media.sound.take()
    {
        media.sound = fresh_sound(&client, *sound, file.as_deref()).await;
    }
    if !media.link_expired() {
        let message = media_message(kind, &media, None, None);
        let id = send_stanza(&client, to, || message.clone()).await?;
        return Ok(SentMedia { id, media });
    }
    // Files kept for long point at copies WhatsApp's servers no longer
    // hold: the phone shows them from its own copy, anyone else could not
    // download them.
    let file = file.ok_or_else(|| ActionError::Rejected(GONE.to_owned()))?;
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|_| ActionError::Rejected(GONE.to_owned()))?;
    let outgoing = Outgoing {
        kind,
        bytes,
        mime: media.mime.clone().unwrap_or_else(|| {
            match kind {
                ContentKind::Sticker => "image/webp",
                _ => "video/mp4",
            }
            .to_owned()
        }),
        file_name: None,
        caption: None,
        thumbnail: media.thumbnail.clone(),
        width: media.width,
        height: media.height,
        seconds: media.seconds,
        waveform: None,
        view_once: false,
        gif: media.gif,
        round: media.round,
        sound: media.sound.clone(),
    };
    send(client, to, outgoing, None).await
}

/// A sticker's sound ready to send: itself while its link works and
/// its copy stands beside the sticker `file`; otherwise a fresh
/// upload -- of that copy once the link expired, or of the sound
/// fetched by its still-working link and written beside the sticker
/// first, so the sent bubble's badge has a file to play instead of
/// metadata alone (`placed=false`, fix347b) -- and nothing when
/// neither is there.
async fn fresh_sound(
    client: &Arc<Client>,
    sound: Media,
    file: Option<&std::path::Path>,
) -> Option<Box<Media>> {
    if !sound.link_expired() && file.is_none_or(|file| sound_beside(file).is_some()) {
        return Some(Box::new(sound));
    }
    let file = file?;
    let (beside, bytes) = match sound_beside(file) {
        Some(beside) => {
            let bytes = tokio::fs::read(&beside).await.ok()?;
            (beside, bytes)
        }
        None if !sound.link_expired() => {
            // Fresh link, no local copy: fetch it once and keep
            // it beside the sticker under its mime's extension,
            // then upload those bytes. A failed fetch still
            // sends by the working link rather than silent.
            let Ok(bytes) =
                crate::media::download(client.clone(), ContentKind::Audio, sound.clone()).await
            else {
                return Some(Box::new(sound));
            };
            let extension = match sound.mime.as_deref() {
                Some(mime) if mime.starts_with("audio/ogg") => "ogg",
                Some(mime) if mime.starts_with("audio/mpeg") => "mp3",
                _ => "m4a",
            };
            let stem = file.file_stem()?.to_str()?;
            let beside = file.with_file_name(format!("{stem}-sound.{extension}"));
            if let Some(dir) = beside.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            let _ = tokio::fs::write(&beside, &bytes).await;
            (beside, bytes)
        }
        None => return None,
    };
    // The name the copy was kept under says what it is when the sound
    // itself does not; an ogg named without its codec plays silent.
    let mime = match sound.mime.as_deref() {
        Some("audio/ogg") => "audio/ogg; codecs=opus".to_owned(),
        Some(mime) => mime.to_owned(),
        None => match beside.extension().and_then(|ext| ext.to_str()) {
            Some("ogg") => "audio/ogg; codecs=opus",
            Some("mp3") => "audio/mpeg",
            _ => "audio/mp4",
        }
        .to_owned(),
    };
    let outgoing = Outgoing {
        kind: ContentKind::Audio,
        bytes,
        mime,
        file_name: None,
        caption: None,
        thumbnail: None,
        width: None,
        height: None,
        seconds: sound.seconds,
        waveform: sound.waveform.clone(),
        view_once: false,
        gif: false,
        round: false,
        sound: None,
    };
    match upload(client, outgoing).await {
        Ok((mut uploaded, _)) => {
            uploaded.seconds = sound.seconds;
            uploaded.waveform = sound.waveform;
            Some(Box::new(uploaded))
        }
        Err(error) => {
            tracing::warn!(%error, "a sticker's sound could not go up again; sending it silent");
            None
        }
    }
}

/// Where a sticker's sound file sits beside the sticker `file`: its name
/// with `-sound` before the sound's extension, as the shelf keeps it.
fn sound_beside(file: &std::path::Path) -> Option<std::path::PathBuf> {
    let stem = file.file_stem()?.to_str()?;
    ["m4a", "ogg", "mp3", "bin"]
        .into_iter()
        .map(|extension| file.with_file_name(format!("{stem}-sound.{extension}")))
        .find(|path| path.is_file())
}

/// Why a file whose link expired cannot be sent without its copy here.
const GONE: &str = "the file is no longer on WhatsApp's servers and its copy is not here";

/// Uploads `outgoing`'s file, encrypted, to WhatsApp's servers: what a
/// message pointing at it needs.
pub(crate) async fn upload(
    client: &Client,
    mut outgoing: Outgoing,
) -> Result<(Media, Fresh), ActionError> {
    let rejected = |error: &dyn std::fmt::Display| ActionError::Rejected(error.to_string());
    let media_type = match outgoing.kind {
        ContentKind::Photo => MediaType::Image,
        ContentKind::Video => MediaType::Video,
        ContentKind::VoiceMessage | ContentKind::Audio => MediaType::Audio,
        ContentKind::Sticker => MediaType::Sticker,
        _ => MediaType::Document,
    };
    // Moved, not copied: a video can be large.
    let bytes = std::mem::take(&mut outgoing.bytes);
    let upload = client
        .upload(bytes, media_type, UploadOptions::default())
        .await
        .map_err(|error| rejected(&error))?;
    let media = Media {
        mime: Some(outgoing.mime.clone()),
        file_name: outgoing.file_name.clone(),
        size: Some(upload.file_length),
        width: outgoing.width,
        height: outgoing.height,
        seconds: outgoing.seconds,
        thumbnail: outgoing.thumbnail.clone(),
        hd_thumbnail: None,
        waveform: outgoing.waveform.clone(),
        pages: None,
        gif: outgoing.gif,
        round: outgoing.round,
        sound: outgoing.sound.take(),
        direct_path: upload.direct_path.clone(),
        media_key: upload.media_key.to_vec(),
        file_sha256: upload.file_sha256.to_vec(),
        file_enc_sha256: upload.file_enc_sha256.to_vec(),
    };
    let fresh = Fresh {
        url: upload.url,
        timestamp: upload.media_key_timestamp,
        sidecar: upload.streaming_sidecar,
    };
    Ok((media, fresh))
}

/// `message` as a view-once message: the flag on its photo, video or
/// sound, and the wrapper older phones look for, as WhatsApp Web sends it.
fn seal_once(mut message: wa::Message) -> wa::Message {
    if let Some(image) = message.image_message.as_option_mut() {
        image.view_once = Some(true);
    }
    if let Some(video) = message.video_message.as_option_mut() {
        video.view_once = Some(true);
    }
    if let Some(audio) = message.audio_message.as_option_mut() {
        audio.view_once = Some(true);
    }
    let mut sealed = wa::Message::default();
    sealed.view_once_message = MessageField::some({
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(message);
        wrapper
    });
    sealed
}

/// Puts `context` on `message`, descending into the wrapper a sticker
/// with sound travels in: `set_context_info` only looks at the outer
/// message, so a forward mark or reply quote put there would be lost.
fn attach_context(message: &mut wa::Message, context: wa::ContextInfo) {
    if let Some(inner) = message
        .audio_sticker_message
        .as_option_mut()
        .and_then(|wrapper| wrapper.message.as_option_mut())
    {
        inner.set_context_info(context);
    } else {
        message.set_context_info(context);
    }
}

/// What only a fresh upload knows; a forwarded file goes without.
/// Cloned per send attempt: a quote refused 400 is resent pointing
/// at the same uploaded copy, url and all (fix271).
#[derive(Clone)]
pub(crate) struct Fresh {
    url: String,
    timestamp: i64,
    sidecar: Option<Vec<u8>>,
}

/// The message carrying the file `media` describes, as a `kind` message
/// with `caption`.
pub(crate) fn media_message(
    kind: ContentKind,
    media: &Media,
    caption: Option<String>,
    fresh: Option<Fresh>,
) -> wa::Message {
    let m = media.clone();
    let (url, timestamp, sidecar) = match fresh {
        Some(fresh) => (Some(fresh.url), Some(fresh.timestamp), fresh.sidecar),
        None => (None, None, None),
    };
    let mut message = wa::Message::default();
    match kind {
        ContentKind::Photo => {
            message.image_message = MessageField::some({
                let mut proto = wa::message::ImageMessage::default();
                proto.url = url;
                proto.mimetype = m.mime;
                proto.caption = caption;
                proto.file_sha256 = Some(m.file_sha256);
                proto.file_length = m.size;
                proto.height = m.height;
                proto.width = m.width;
                proto.media_key = Some(m.media_key);
                proto.file_enc_sha256 = Some(m.file_enc_sha256);
                proto.direct_path = Some(m.direct_path);
                proto.media_key_timestamp = timestamp;
                proto.jpeg_thumbnail = m.thumbnail;
                proto
            });
        }
        ContentKind::Video => {
            let round = m.round;
            let video = MessageField::some(video_proto(m, caption, (url, timestamp, sidecar)));
            // A video note goes in a field of its own, as the phone sends
            // it; the same video in `video_message` plays as a plain one.
            if round {
                message.ptv_message = video;
            } else {
                message.video_message = video;
            }
        }
        ContentKind::VoiceMessage | ContentKind::Audio => {
            message.audio_message = MessageField::some({
                let mut proto = wa::message::AudioMessage::default();
                proto.url = url;
                proto.mimetype = m.mime;
                proto.file_sha256 = Some(m.file_sha256);
                proto.file_length = m.size;
                proto.seconds = m.seconds;
                proto.ptt = Some(kind == ContentKind::VoiceMessage);
                proto.media_key = Some(m.media_key);
                proto.file_enc_sha256 = Some(m.file_enc_sha256);
                proto.direct_path = Some(m.direct_path);
                proto.media_key_timestamp = timestamp;
                proto.streaming_sidecar = sidecar;
                proto.waveform = m.waveform;
                proto
            });
        }
        ContentKind::Sticker => {
            // A sticker with sound travels as the phone sends it: the
            // sticker, its sound a separate audio file beside the image,
            // wrapped in `audio_sticker_message`. Sent bare, the other
            // side never receives it; the wrapper is what tells it the
            // sound belongs to the sticker.
            let sound = m.sound.as_deref().map(|sound| {
                use wa::message::sticker_message::Audio;

                let mut audio = wa::message::AudioMessage::default();
                // Plain `audio/ogg` renders the sticker silent; the
                // phone names the codec.
                audio.mimetype = sound.mime.as_deref().map(|mime| {
                    if mime == "audio/ogg" {
                        "audio/ogg; codecs=opus".to_owned()
                    } else {
                        mime.to_owned()
                    }
                });
                audio.file_sha256 = Some(sound.file_sha256.clone());
                audio.file_length = sound.size;
                audio.seconds = sound.seconds;
                audio.ptt = Some(false);
                audio.media_key = Some(sound.media_key.clone());
                audio.file_enc_sha256 = Some(sound.file_enc_sha256.clone());
                audio.direct_path = Some(sound.direct_path.clone());
                audio.waveform.clone_from(&sound.waveform);
                Audio::AudioMessage(Box::new(audio))
            });
            let with_sound = sound.is_some();
            message.sticker_message = MessageField::some({
                let mut proto = wa::message::StickerMessage::default();
                proto.audio = sound;
                proto.url = url;
                proto.file_sha256 = Some(m.file_sha256);
                proto.file_enc_sha256 = Some(m.file_enc_sha256);
                proto.media_key = Some(m.media_key);
                proto.mimetype = m.mime;
                proto.height = m.height;
                proto.width = m.width;
                proto.direct_path = Some(m.direct_path);
                proto.file_length = m.size;
                proto.media_key_timestamp = timestamp;
                proto.png_thumbnail = m.thumbnail;
                if with_sound {
                    // The fields the phone sets on a sticker with sound:
                    // animated even when it has one frame, not premium,
                    // and the speaker as its emoji.
                    proto.is_animated = Some(true);
                    proto.premium = Some(0);
                    proto.emojis = Some("🔊".to_owned());
                }
                proto
            });
            if with_sound {
                let mut wrapped = wa::Message::default();
                wrapped.audio_sticker_message = MessageField::some({
                    let mut wrapper = wa::message::FutureProofMessage::default();
                    wrapper.message = MessageField::some(message);
                    wrapper
                });
                return wrapped;
            }
        }
        // Anything else goes as a document, which takes any file.
        _ => {
            message.document_message = MessageField::some({
                let mut proto = wa::message::DocumentMessage::default();
                proto.url = url;
                proto.mimetype = m.mime;
                proto.title.clone_from(&m.file_name);
                proto.file_sha256 = Some(m.file_sha256);
                proto.file_length = m.size;
                proto.media_key = Some(m.media_key);
                proto.file_name = m.file_name;
                proto.file_enc_sha256 = Some(m.file_enc_sha256);
                proto.direct_path = Some(m.direct_path);
                proto.media_key_timestamp = timestamp;
                proto.jpeg_thumbnail = m.thumbnail;
                proto.caption = caption;
                proto
            });
        }
    }
    message
}

/// The video `m` describes, with `caption`, and what only a fresh upload
/// knows: its link, when its key was made and its streaming sidecar.
fn video_proto(
    m: Media,
    caption: Option<String>,
    (url, timestamp, sidecar): (Option<String>, Option<i64>, Option<Vec<u8>>),
) -> wa::message::VideoMessage {
    let mut proto = wa::message::VideoMessage::default();
    proto.url = url;
    proto.mimetype = m.mime;
    proto.file_sha256 = Some(m.file_sha256);
    proto.file_length = m.size;
    proto.seconds = m.seconds;
    proto.media_key = Some(m.media_key);
    proto.caption = caption;
    proto.height = m.height;
    proto.width = m.width;
    proto.file_enc_sha256 = Some(m.file_enc_sha256);
    proto.direct_path = Some(m.direct_path);
    proto.media_key_timestamp = timestamp;
    proto.jpeg_thumbnail = m.thumbnail;
    proto.streaming_sidecar = sidecar;
    proto.gif_playback = m.gif.then_some(true);
    proto
}

#[cfg(test)]
mod tests {
    use super::{media_message, sound_beside};
    use crate::{ContentKind, Media};

    #[test]
    fn a_sticker_sent_again_carries_its_sound() {
        let media = Media {
            mime: Some("image/webp".into()),
            direct_path: "/v/sticker".into(),
            sound: Some(Box::new(Media {
                mime: Some("audio/mp4".into()),
                seconds: Some(3),
                direct_path: "/v/sound".into(),
                ..Media::default()
            })),
            ..Media::default()
        };
        let message = media_message(ContentKind::Sticker, &media, None, None);
        // Wrapped as the phone wraps it; bare, the other side never
        // receives a sticker with sound.
        assert!(!message.sticker_message.is_set());
        let inner = message
            .audio_sticker_message
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .expect("the audio-sticker wrapper");
        let sticker = inner
            .sticker_message
            .as_option()
            .expect("a sticker message");
        use whatsapp_rust::prelude::wa::message::sticker_message::Audio;
        let Some(Audio::AudioMessage(audio)) = &sticker.audio else {
            panic!("the sticker's sound rides beside it");
        };
        assert_eq!(audio.direct_path.as_deref(), Some("/v/sound"));
        assert_eq!(audio.seconds, Some(3));
        assert_eq!(audio.ptt, Some(false));
        assert_eq!(sticker.is_animated, Some(true));
        assert_eq!(sticker.premium, Some(0));
    }

    #[test]
    fn a_plain_sticker_goes_unwrapped() {
        let media = Media {
            mime: Some("image/webp".into()),
            direct_path: "/v/sticker".into(),
            ..Media::default()
        };
        let message = media_message(ContentKind::Sticker, &media, None, None);
        assert!(message.sticker_message.is_set());
        assert!(!message.audio_sticker_message.is_set());
    }

    #[test]
    fn a_stickers_sound_sits_beside_its_file() {
        let dir = std::env::temp_dir().join(format!("natizap-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let sticker = dir.join("abc.webp");
        let sound = dir.join("abc-sound.m4a");
        std::fs::write(&sound, b"sound").expect("the sound file");
        assert_eq!(sound_beside(&sticker), Some(sound));
        assert_eq!(sound_beside(&dir.join("missing.webp")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_document_carries_its_name_mime_and_caption() {
        // Any file goes as a document: an .eml keeps its name and its
        // mail MIME type, so the other side can open it as mail.
        let media = Media {
            mime: Some("message/rfc822".into()),
            file_name: Some("Invoice mail.eml".into()),
            size: Some(1234),
            direct_path: "/v/document".into(),
            ..Media::default()
        };
        let message = media_message(ContentKind::Document, &media, Some("the mail".into()), None);
        let document = message
            .document_message
            .as_option()
            .expect("a document message");
        assert_eq!(document.mimetype.as_deref(), Some("message/rfc822"));
        assert_eq!(document.file_name.as_deref(), Some("Invoice mail.eml"));
        assert_eq!(document.title.as_deref(), Some("Invoice mail.eml"));
        assert_eq!(document.file_length, Some(1234));
        assert_eq!(document.caption.as_deref(), Some("the mail"));
        assert_eq!(document.direct_path.as_deref(), Some("/v/document"));
    }
}
