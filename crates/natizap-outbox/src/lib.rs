//! Turning a file the user picked, or a video note just recorded, into
//! something to send, as a message or a status update: what kind of
//! message it makes, and the preview, size and length WhatsApp shows
//! before it downloads.

use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat};
use natizap_playback::{NoteError, NoteTake, gif_to_mp4, probe, save_note, still_jpeg};
use natizap_protocol::{ContentKind, Outgoing};

mod faststart;

/// Longest side of the preview sent along with photos and videos.
const PREVIEW_SIDE: u32 = 96;
/// WhatsApp's own ceiling for a single file: 2 GB. A file past it is
/// refused before sending, with its name and size, so the user can
/// remove it and send the rest.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Why a file cannot be sent.
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    /// The file could not be read.
    #[error("could not read {name}: {source}")]
    Read {
        /// The file's name, as the user picked it.
        name: String,
        /// Why reading it failed.
        source: std::io::Error,
    },
    /// The file is larger than WhatsApp takes.
    #[error("{name} is {size} — larger than WhatsApp's 2 GB limit")]
    TooLarge {
        /// The file's name, as the user picked it.
        name: String,
        /// Its size, written for a person.
        size: String,
    },
    /// The file holds nothing; WhatsApp refuses an empty upload.
    #[error("{name} is empty and cannot be sent")]
    Empty {
        /// The file's name, as the user picked it.
        name: String,
    },
    /// A photo could not be decoded or re-encoded.
    #[error("could not read the picture {name}: {source}")]
    Picture {
        /// The file's name, as the user picked it.
        name: String,
        /// Why reading it failed.
        source: image::ImageError,
    },
    /// A video note could not be saved.
    #[error(transparent)]
    Note(#[from] NoteError),
}

/// What kind of message a file makes, and its MIME type, by extension: as
/// the phone does, photos go as photos, MP4 as video, common sound files as
/// audio, and anything else as a document. Other video formats go as
/// documents because WhatsApp only plays MP4.
pub fn kind_of(path: &Path) -> (ContentKind, &'static str) {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map_or_default(str::to_ascii_lowercase);
    match extension.as_str() {
        "jpg" | "jpeg" => (ContentKind::Photo, "image/jpeg"),
        "png" => (ContentKind::Photo, "image/png"),
        "webp" => (ContentKind::Photo, "image/webp"),
        // A GIF is made into a looping video, which is how WhatsApp sends
        // GIFs.
        "mp4" | "m4v" | "gif" => (ContentKind::Video, "video/mp4"),
        "mp3" => (ContentKind::Audio, "audio/mpeg"),
        "m4a" | "aac" => (ContentKind::Audio, "audio/mp4"),
        "ogg" | "opus" => (ContentKind::Audio, "audio/ogg; codecs=opus"),
        // Everything else goes as a document, which WhatsApp takes for
        // any file; its MIME type is named from the extension where one
        // is known, so the other side can open it (an .eml as mail, not
        // as anonymous bytes), and octet-stream where none is.
        "pdf" => (ContentKind::Document, "application/pdf"),
        "txt" | "log" => (ContentKind::Document, "text/plain"),
        "md" => (ContentKind::Document, "text/markdown"),
        "csv" => (ContentKind::Document, "text/csv"),
        "html" | "htm" => (ContentKind::Document, "text/html"),
        "json" => (ContentKind::Document, "application/json"),
        "xml" => (ContentKind::Document, "application/xml"),
        "rtf" => (ContentKind::Document, "application/rtf"),
        "eml" => (ContentKind::Document, "message/rfc822"),
        "msg" => (ContentKind::Document, "application/vnd.ms-outlook"),
        "mbox" => (ContentKind::Document, "application/mbox"),
        "ics" => (ContentKind::Document, "text/calendar"),
        "vcf" => (ContentKind::Document, "text/vcard"),
        "zip" => (ContentKind::Document, "application/zip"),
        "rar" => (ContentKind::Document, "application/vnd.rar"),
        "7z" => (ContentKind::Document, "application/x-7z-compressed"),
        "tar" => (ContentKind::Document, "application/x-tar"),
        "gz" | "tgz" => (ContentKind::Document, "application/gzip"),
        "bz2" => (ContentKind::Document, "application/x-bzip2"),
        "xz" => (ContentKind::Document, "application/x-xz"),
        "doc" => (ContentKind::Document, "application/msword"),
        "docx" => (
            ContentKind::Document,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        "xls" => (ContentKind::Document, "application/vnd.ms-excel"),
        "xlsx" => (
            ContentKind::Document,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        "ppt" => (ContentKind::Document, "application/vnd.ms-powerpoint"),
        "pptx" => (
            ContentKind::Document,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        "odt" => (
            ContentKind::Document,
            "application/vnd.oasis.opendocument.text",
        ),
        "ods" => (
            ContentKind::Document,
            "application/vnd.oasis.opendocument.spreadsheet",
        ),
        "odp" => (
            ContentKind::Document,
            "application/vnd.oasis.opendocument.presentation",
        ),
        "epub" => (ContentKind::Document, "application/epub+zip"),
        "apk" => (
            ContentKind::Document,
            "application/vnd.android.package-archive",
        ),
        "exe" | "msi" | "dmg" | "iso" | "bin" | "deb" | "rpm" => {
            (ContentKind::Document, "application/octet-stream")
        }
        "bmp" => (ContentKind::Document, "image/bmp"),
        "tif" | "tiff" => (ContentKind::Document, "image/tiff"),
        "heic" => (ContentKind::Document, "image/heic"),
        "heif" => (ContentKind::Document, "image/heif"),
        "avif" => (ContentKind::Document, "image/avif"),
        "svg" => (ContentKind::Document, "image/svg+xml"),
        "ico" => (ContentKind::Document, "image/x-icon"),
        "mov" => (ContentKind::Document, "video/quicktime"),
        "mkv" => (ContentKind::Document, "video/x-matroska"),
        "avi" => (ContentKind::Document, "video/x-msvideo"),
        "webm" => (ContentKind::Document, "video/webm"),
        "wmv" => (ContentKind::Document, "video/x-ms-wmv"),
        "flv" => (ContentKind::Document, "video/x-flv"),
        "3gp" => (ContentKind::Document, "video/3gpp"),
        "wav" => (ContentKind::Document, "audio/wav"),
        "flac" => (ContentKind::Document, "audio/flac"),
        "wma" => (ContentKind::Document, "audio/x-ms-wma"),
        "amr" => (ContentKind::Document, "audio/amr"),
        "dwg" => (ContentKind::Document, "image/vnd.dwg"),
        "dxf" => (ContentKind::Document, "image/vnd.dxf"),
        _ => (ContentKind::Document, "application/octet-stream"),
    }
}

/// Reads `path` and makes it ready to send with `caption`, as a document
/// when `as_document`, whatever it is, so pictures keep their quality. A
/// picked MP4 sent as a video has its index moved ahead of its media
/// when it is not there already, so it can start playing before it has
/// all downloaded; a document keeps its exact bytes.
///
/// Blocks on file reads and decoding; run it off the UI thread.
///
/// # Errors
///
/// Fails when the file cannot be read, is too large, or is a photo that
/// cannot be decoded.
pub fn prepare(
    path: &Path,
    caption: Option<String>,
    as_document: bool,
) -> Result<Outgoing, PrepareError> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let shown = file_name.clone().unwrap_or_else(|| "the file".to_owned());
    let size = std::fs::metadata(path)
        .map_err(|source| PrepareError::Read {
            name: shown.clone(),
            source,
        })?
        .len();
    if size == 0 {
        return Err(PrepareError::Empty { name: shown });
    }
    if size > MAX_FILE_BYTES {
        return Err(PrepareError::TooLarge {
            name: shown,
            size: written_size(size),
        });
    }
    let (kind, mime) = kind_of(path);
    let kind = if as_document {
        ContentKind::Document
    } else {
        kind
    };
    let mut outgoing = Outgoing {
        kind,
        bytes: Vec::new(),
        mime: mime.to_owned(),
        file_name: None,
        caption,
        thumbnail: None,
        width: None,
        height: None,
        seconds: None,
        waveform: None,
        view_once: false,
        gif: false,
        round: false,
        sound: None,
    };
    if kind == ContentKind::Video && is_gif(path) {
        let gif = read_file(path, &shown)?;
        // FFmpeg writes the video to a file; one name per run and file.
        let scratch = std::env::temp_dir().join(format!(
            "natizap-{}-{}.mp4",
            std::process::id(),
            file_name.as_deref().unwrap_or("gif")
        ));
        match gif_to_mp4(&gif, &scratch) {
            Ok(video) => {
                outgoing.bytes = video.mp4;
                outgoing.width = Some(video.width);
                outgoing.height = Some(video.height);
                outgoing.seconds = Some(video.seconds);
                let first = DynamicImage::ImageRgba8(video.first);
                outgoing.thumbnail = Some(
                    jpeg(&first.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE), 70)
                        .map_err(named_picture(&shown))?,
                );
                outgoing.gif = true;
                return Ok(outgoing);
            }
            // Still sent, as the file it is, which anyone can save.
            Err(error) => {
                tracing::warn!(%error, "could not make the GIF into a video");
                outgoing.kind = ContentKind::Document;
                "image/gif".clone_into(&mut outgoing.mime);
                outgoing.bytes = gif;
                outgoing.file_name = file_name;
                return Ok(outgoing);
            }
        }
    }
    match kind {
        ContentKind::Photo => {
            let bytes = read_file(path, &shown)?;
            let picture = image::load_from_memory(&bytes).map_err(named_picture(&shown))?;
            outgoing.width = Some(picture.width());
            outgoing.height = Some(picture.height());
            outgoing.thumbnail = Some(
                jpeg(&picture.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE), 70)
                    .map_err(named_picture(&shown))?,
            );
            // WhatsApp shows photos as JPEG; others are converted, as the
            // phone does.
            "image/jpeg".clone_into(&mut outgoing.mime);
            outgoing.bytes = if image::guess_format(&bytes).ok() == Some(ImageFormat::Jpeg) {
                bytes
            } else {
                jpeg(&picture, 90).map_err(named_picture(&shown))?
            };
        }
        ContentKind::Video | ContentKind::Audio => {
            outgoing.bytes = read_file(path, &shown)?;
            if kind == ContentKind::Video {
                // The index first, so the other side can start playing
                // before all arrived, as the GIF and video-note writes
                // already arrange. A file whose index cannot be moved
                // still sends, exactly as picked.
                match faststart::faststart(&mut outgoing.bytes) {
                    Ok(true) => {
                        tracing::info!(name = %shown, "moved the video index before its media");
                    }
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            name = %shown,
                            "sending the video as picked; its index stays where it is"
                        );
                    }
                }
            }
            // A file FFmpeg cannot read still sends; the other side just
            // learns its length when it plays.
            if let Ok(found) = probe(path) {
                outgoing.seconds = found
                    .duration
                    .and_then(|duration| u32::try_from(duration.as_secs()).ok());
                outgoing.width = found.width;
                outgoing.height = found.height;
            }
            if kind == ContentKind::Video {
                outgoing.thumbnail = still_jpeg(path, PREVIEW_SIDE).ok();
            }
        }
        _ => {
            outgoing.bytes = read_file(path, &shown)?;
            outgoing.file_name = file_name;
        }
    }
    Ok(outgoing)
}

/// A picture error naming the file `shown`, for `map_err`.
fn named_picture(shown: &str) -> impl Fn(image::ImageError) -> PrepareError {
    let name = shown.to_owned();
    move |source| PrepareError::Picture {
        name: name.clone(),
        source,
    }
}

/// Reads `path`, naming it `shown` in the error when it cannot be read.
fn read_file(path: &Path, shown: &str) -> Result<Vec<u8>, PrepareError> {
    std::fs::read(path).map_err(|source| PrepareError::Read {
        name: shown.to_owned(),
        source,
    })
}

/// `bytes` written for a person, as the preview writes a file's size.
fn written_size(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a size shown to one decimal needs no more"
    )]
    let size = bytes as f64;
    if size >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", size / (1024.0 * 1024.0 * 1024.0))
    } else if size >= 1024.0 * 1024.0 {
        format!("{:.1} MB", size / (1024.0 * 1024.0))
    } else if size >= 1024.0 {
        format!("{:.1} KB", size / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Whether `path` names a GIF, by its extension.
fn is_gif(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("gif"))
}

/// Saves the video note `take` at `path` and makes it ready to send.
///
/// Blocks while it encodes and writes; run it off the UI thread.
///
/// # Errors
///
/// Fails when nothing was recorded or the file cannot be written or read.
pub fn video_note(take: &NoteTake, path: &Path) -> Result<Outgoing, PrepareError> {
    let note = save_note(take, path)?;
    let first = DynamicImage::ImageRgba8(note.first);
    Ok(Outgoing {
        kind: ContentKind::Video,
        bytes: read_file(path, "the video note")?,
        mime: "video/mp4".to_owned(),
        file_name: None,
        caption: None,
        thumbnail: Some(
            jpeg(&first.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE), 70)
                .map_err(named_picture("the video note"))?,
        ),
        width: Some(note.side),
        height: Some(note.side),
        seconds: Some(note.seconds),
        waveform: None,
        view_once: false,
        gif: false,
        round: true,
        sound: None,
    })
}

fn jpeg(picture: &DynamicImage, quality: u8) -> Result<Vec<u8>, image::ImageError> {
    let mut encoded = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut encoded, quality).encode_image(&picture.to_rgb8())?;
    Ok(encoded.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn picks_the_message_kind_from_the_extension() {
        let kind = |name: &str| kind_of(Path::new(name)).0;
        assert_eq!(kind("beach.JPG"), ContentKind::Photo);
        assert_eq!(kind("screen.png"), ContentKind::Photo);
        assert_eq!(kind("clip.mp4"), ContentKind::Video);
        assert_eq!(kind("clip.mkv"), ContentKind::Document);
        assert_eq!(kind("dance.GIF"), ContentKind::Video);
        assert_eq!(kind("song.mp3"), ContentKind::Audio);
        assert_eq!(kind("notes.pdf"), ContentKind::Document);
        assert_eq!(kind("no-extension"), ContentKind::Document);
    }

    #[test]
    fn sends_a_png_as_a_jpeg_photo_with_a_preview() -> TestResult {
        let dir = std::env::temp_dir().join("natizap-outbox");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("shot.png");
        image::RgbImage::from_pixel(400, 200, image::Rgb([200, 80, 20])).save(&path)?;

        let outgoing = prepare(&path, Some("look".into()), false)?;
        assert_eq!(outgoing.kind, ContentKind::Photo);
        assert_eq!(outgoing.mime, "image/jpeg");
        assert_eq!(image::guess_format(&outgoing.bytes)?, ImageFormat::Jpeg);
        assert_eq!((outgoing.width, outgoing.height), (Some(400), Some(200)));
        let preview = image::load_from_memory(&outgoing.thumbnail.ok_or("no preview")?)?;
        assert_eq!((preview.width(), preview.height()), (96, 48));
        assert_eq!(outgoing.caption.as_deref(), Some("look"));
        Ok(())
    }

    #[test]
    fn sends_a_gif_as_a_looping_video() -> TestResult {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, Rgba, RgbaImage};

        let dir = std::env::temp_dir().join("natizap-outbox");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("wave.gif");
        let mut bytes = Vec::new();
        GifEncoder::new(&mut bytes).encode_frames((0..4u8).map(|index| {
            Frame::from_parts(
                RgbaImage::from_pixel(64, 48, Rgba([index * 60, 30, 90, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(250, 1),
            )
        }))?;
        std::fs::write(&path, bytes)?;

        let outgoing = prepare(&path, None, false)?;
        assert_eq!(outgoing.kind, ContentKind::Video);
        assert!(outgoing.gif);
        assert_eq!(outgoing.mime, "video/mp4");
        assert_eq!(&outgoing.bytes[4..8], b"ftyp");
        assert_eq!((outgoing.width, outgoing.height), (Some(64), Some(48)));
        assert!(outgoing.thumbnail.is_some());
        Ok(())
    }

    /// A synthetic MP4 with its index after its media: `ftyp`, `mdat`,
    /// then `moov` holding one chunk offset into the `mdat`.
    fn synthetic_mp4() -> Vec<u8> {
        fn bx(kind: [u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(
                &u32::try_from(payload.len() + 8)
                    .unwrap_or(u32::MAX)
                    .to_be_bytes(),
            );
            out.extend_from_slice(&kind);
            out.extend_from_slice(payload);
            out
        }
        let head = bx(*b"ftyp", b"isom\0\0\0\0isomiso2");
        let media = bx(*b"mdat", b"CHUNK-DATA");
        let chunk = u32::try_from(head.len() + 8).unwrap_or(u32::MAX);
        let mut table = vec![0, 0, 0, 0];
        table.extend_from_slice(&1_u32.to_be_bytes());
        table.extend_from_slice(&chunk.to_be_bytes());
        let index = bx(
            *b"moov",
            &bx(
                *b"trak",
                &bx(
                    *b"mdia",
                    &bx(*b"minf", &bx(*b"stbl", &bx(*b"stco", &table))),
                ),
            ),
        );
        [head, media, index].concat()
    }

    #[test]
    fn a_picked_video_gets_its_index_moved_first() -> TestResult {
        let dir =
            std::env::temp_dir().join(format!("natizap-outbox-faststart-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let picked = synthetic_mp4();
        let path = dir.join("clip.mp4");
        std::fs::write(&path, &picked)?;

        let outgoing = prepare(&path, None, false)?;
        assert_eq!(outgoing.kind, ContentKind::Video);
        assert_eq!(outgoing.bytes.len(), picked.len());
        let moov_at = outgoing
            .bytes
            .windows(4)
            .position(|window| window == b"moov")
            .ok_or("no moov")?;
        let mdat_at = outgoing
            .bytes
            .windows(4)
            .position(|window| window == b"mdat")
            .ok_or("no mdat")?;
        assert!(moov_at < mdat_at, "index still after media");

        // The same file as a document, and as audio, keeps its bytes.
        let document = prepare(&path, None, true)?;
        assert_eq!(document.bytes, picked);
        let sound = dir.join("clip.m4a");
        std::fs::write(&sound, &picked)?;
        let audio = prepare(&sound, None, false)?;
        assert_eq!(audio.kind, ContentKind::Audio);
        assert_eq!(audio.bytes, picked);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn documents_keep_their_name() -> TestResult {
        let dir = std::env::temp_dir().join("natizap-outbox");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("Nota fiscal.pdf");
        std::fs::write(&path, b"%PDF-1.4")?;
        let outgoing = prepare(&path, None, false)?;
        assert_eq!(outgoing.kind, ContentKind::Document);
        assert_eq!(outgoing.file_name.as_deref(), Some("Nota fiscal.pdf"));
        assert_eq!(outgoing.bytes, b"%PDF-1.4");
        Ok(())
    }

    #[test]
    fn a_picture_sent_as_a_document_stays_untouched() -> TestResult {
        let dir = std::env::temp_dir().join("natizap-outbox");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("scan.png");
        image::RgbImage::from_pixel(40, 20, image::Rgb([1, 2, 3])).save(&path)?;
        let outgoing = prepare(&path, None, true)?;
        assert_eq!(outgoing.kind, ContentKind::Document);
        assert_eq!(outgoing.mime, "image/png");
        assert_eq!(outgoing.bytes, std::fs::read(&path)?);
        Ok(())
    }
    #[test]
    fn any_file_type_goes_as_a_document_with_its_mime() {
        let mime = |name: &str| kind_of(Path::new(name));
        assert_eq!(mime("mail.EML"), (ContentKind::Document, "message/rfc822"));
        assert_eq!(mime("mail.msg").1, "application/vnd.ms-outlook");
        assert_eq!(mime("sheet.ods").0, ContentKind::Document);
        assert_eq!(
            mime("clip.mkv"),
            (ContentKind::Document, "video/x-matroska")
        );
        assert_eq!(
            mime("mystery.xyz123"),
            (ContentKind::Document, "application/octet-stream")
        );
        assert_eq!(
            mime("no-extension"),
            (ContentKind::Document, "application/octet-stream")
        );
    }

    #[test]
    fn an_eml_keeps_its_name_bytes_and_mime_as_a_document() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-outbox-eml-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("Invoice mail.eml");
        std::fs::write(&path, b"Subject: hi\r\n\r\nbody")?;
        let outgoing = prepare(&path, Some("the mail".into()), false)?;
        assert_eq!(outgoing.kind, ContentKind::Document);
        assert_eq!(outgoing.mime, "message/rfc822");
        assert_eq!(outgoing.file_name.as_deref(), Some("Invoice mail.eml"));
        assert_eq!(outgoing.bytes, b"Subject: hi\r\n\r\nbody");
        assert_eq!(outgoing.caption.as_deref(), Some("the mail"));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn empty_and_oversize_files_are_refused_by_name() -> TestResult {
        let dir = std::env::temp_dir().join(format!("natizap-outbox-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let empty = dir.join("empty.eml");
        std::fs::write(&empty, b"")?;
        assert!(matches!(
            prepare(&empty, None, false),
            Err(PrepareError::Empty { name }) if name == "empty.eml"
        ));
        let big = dir.join("big.zip");
        std::fs::File::create(&big)?.set_len(MAX_FILE_BYTES + 1)?;
        match prepare(&big, None, false) {
            Err(PrepareError::TooLarge { name, size }) => {
                assert_eq!(name, "big.zip");
                assert_eq!(size, "2.0 GB");
            }
            other => panic!("expected TooLarge, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
