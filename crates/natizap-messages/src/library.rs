//! Everything a chat shared, sorted the way its media, docs and links
//! screen shows it: photos and videos, documents and audio files, and the
//! web links written in its messages, newest first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Image, ImageFormat, ImageSource, SharedString};
use natizap_protocol::{ChatId, ContentKind, LinkKind, Mark, Marked};

use crate::items::{MediaView, Summary, media_view};
use crate::message::Message;
use crate::store::MessageStore;
use crate::thumbs;

/// A chat's media, docs and links.
#[derive(Debug, Clone, Default)]
pub(crate) struct Library {
    /// Photos and videos, newest first. Status updates never
    /// sit here: they have their own shelf below.
    pub(crate) media: Vec<Shelved>,
    /// Status photos and videos (`status@broadcast`), newest
    /// first, each naming the contact who posted it.
    pub(crate) status: Vec<Shelved>,
    /// Documents and audio files, newest first.
    pub(crate) docs: Vec<Shelved>,
    /// Web links in messages, newest first.
    pub(crate) links: Vec<SharedLink>,
    /// Messages this account starred, newest first.
    pub(crate) starred: Vec<Starred>,
    /// Call recordings, newest first: only in the all-chats
    /// browser, read from the recordings folder.
    pub(crate) recordings: Vec<RecordingFile>,
}

/// A call recording file.
#[derive(Debug, Clone)]
pub(crate) struct RecordingFile {
    pub(crate) path: PathBuf,
    /// Its file name, to show and search by.
    pub(crate) name: String,
    /// The contact and date folders it sits in, to search by.
    pub(crate) words: String,
    /// When it was made, in Unix seconds.
    pub(crate) sent_at: i64,
    pub(crate) bytes: u64,
    /// Whether the user removed it from this computer in the
    /// browser: its row goes, the other recordings keep their
    /// places (and any selection of them stays valid).
    pub(crate) removed: bool,
}

/// A message this account starred.
#[derive(Debug, Clone)]
pub(crate) struct Starred {
    /// What it says, or what it holds.
    pub(crate) summary: Summary,
    /// Who wrote it: `None` for this account.
    pub(crate) author: Option<SharedString>,
    /// The chat it is in, and what that chat is called: named in the
    /// all-chats browser, empty in a chat's own.
    pub(crate) chat: ChatId,
    pub(crate) chat_title: SharedString,
    /// Its id, to go to it.
    pub(crate) message_id: SharedString,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
}

/// A photo, video, document or audio file.
#[derive(Debug, Clone)]
pub(crate) struct Shelved {
    pub(crate) media: MediaView,
    /// Its small copy, once made.
    pub(crate) small: Option<PathBuf>,
    /// The downloaded photo or video still a small copy is made from, while
    /// there is none.
    pub(crate) original: Option<PathBuf>,
    /// Where its small copy goes.
    pub(crate) small_path: PathBuf,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
    /// Whether its file is on this computer. The media browser
    /// and the carousel strip hide ones that are not (what the
    /// carousel shows keeps its tile either way).
    pub(crate) downloaded: bool,
    /// Its caption, or a document's file name, to search by.
    pub(crate) words: String,
    /// Its caption as written, when it has one: shown under a
    /// status item's contact and date.
    pub(crate) caption: Option<String>,
    /// The chat it is in, and what that chat is called: named in the
    /// all-chats browser, empty in a chat's own.
    pub(crate) chat: ChatId,
    pub(crate) chat_title: SharedString,
}

/// What a link's page looks like, as the sender's phone previewed it.
#[derive(Debug, Clone)]
pub(crate) struct PagePreview {
    pub(crate) title: Option<SharedString>,
    pub(crate) description: Option<SharedString>,
    pub(crate) picture: Option<Arc<Image>>,
}

/// A web link someone wrote.
#[derive(Debug, Clone)]
pub(crate) struct SharedLink {
    /// The site it leads to: `github.com`.
    pub(crate) site: SharedString,
    /// The page's preview, when the sender's phone made one.
    pub(crate) preview: Option<PagePreview>,
    /// The address to open.
    pub(crate) target: SharedString,
    /// The link as written.
    pub(crate) shown: SharedString,
    /// The message it was written in.
    pub(crate) message: SharedString,
    /// That message's id, to go to it.
    pub(crate) message_id: SharedString,
    /// When it was sent, in Unix seconds.
    pub(crate) sent_at: i64,
    /// The chat it was written in, and what that chat is called:
    /// named in the all-chats browser, empty in a chat's own.
    pub(crate) chat: ChatId,
    pub(crate) chat_title: SharedString,
}

impl Shelved {
    /// What a photo or video shows as a tile: its small copy (`made`, when
    /// made since the library was read), else the preview that came with
    /// the message, else the downloaded file itself scaled down, so a
    /// downloaded photo never sits as a blank tile.
    /// What the viewer's strip shows: the tile picture, else the
    /// preview that came with the message even before download,
    /// so the strip is pictures, not camera placeholders. The
    /// browser keeps its no-thumb rule via `tile_picture`.
    pub(crate) fn strip_picture(&self, made: Option<&PathBuf>) -> Option<ImageSource> {
        self.tile_picture(made)
            .or_else(|| self.media.preview.clone().map(Into::into))
            .or_else(|| {
                self.media
                    .poster
                    .clone()
                    .filter(|poster| poster.exists())
                    .map(Into::into)
            })
    }

    pub(crate) fn tile_picture(&self, made: Option<&PathBuf>) -> Option<ImageSource> {
        if !self.downloaded {
            return None;
        }
        self.small
            .as_ref()
            .or(made)
            .cloned()
            .map(Into::into)
            .or_else(|| self.media.preview.clone().map(Into::into))
            // No small copy yet (still being made, or making it
            // failed) and no preview came with the message: show
            // the downloaded photo itself, scaled into the tile,
            // or a video's still, rather than a blank grey tile.
            // Nothing is downloaded for this; once the small copy
            // is made and cached it takes over above.
            .or_else(|| {
                match self.media.fetch.kind {
                    ContentKind::Photo => self.media.file.clone(),
                    ContentKind::Video => self.media.poster.clone(),
                    _ => None,
                }
                .filter(|file| file.exists())
                .map(Into::into)
            })
    }
}

impl Library {
    /// Drops everything from channels (`…@newsletter`): they have
    /// their own screen, so the media browser — a chat's own and
    /// the all-chats one alike — never shows channel posts among
    /// chats' media, docs, links or starred messages. The
    /// carousel strip reads its own library and is untouched.
    pub(crate) fn drop_channels(&mut self) {
        let from_chat = |chat: &ChatId| !chat.as_str().ends_with("@newsletter");
        self.media.retain(|item| from_chat(&item.chat));
        self.status.retain(|item| from_chat(&item.chat));
        self.docs.retain(|item| from_chat(&item.chat));
        self.links.retain(|link| from_chat(&link.chat));
        self.starred.retain(|starred| from_chat(&starred.chat));
    }

    /// Drops every status item: while the owner's remote switch
    /// disables status downloading, the browser shows no Status
    /// tab and no status item anywhere in it.
    pub(crate) fn drop_status(&mut self) {
        self.status.clear();
    }

    /// The small copies the photos and videos lack, newest first,
    /// status items after the media ones: the index is the place
    /// in media-then-status order, as the carousel shelves them.
    pub(crate) fn small_copies_wanted(&self) -> Vec<thumbs::Wanted> {
        self.media
            .iter()
            .chain(&self.status)
            .enumerate()
            .filter_map(|(index, item)| {
                Some((index, item.original.clone()?, item.small_path.clone()))
            })
            .collect()
    }

    /// Reads `chats`' library from the store at `path`, with the small
    /// copies already made in the media folder `media_dir`.
    ///
    /// Blocks on the database; run it off the UI thread.
    pub(crate) fn read(
        path: &Path,
        media_dir: &Path,
        chats: &[ChatId],
        titles: &HashMap<ChatId, SharedString>,
    ) -> Self {
        let messages = MessageStore::open_reading(path).and_then(|store| store.library(chats));
        match messages {
            Ok(messages) => Self::of(&messages, media_dir, false, titles),
            Err(error) => {
                tracing::warn!(%error, "could not read the chat's media, docs and links");
                Self::default()
            }
        }
    }

    /// Reads every chat's library from the store at `path`, newest
    /// first, at most `limit` messages, leaving out the chats filed
    /// under `excluded` (the locked ones): the all-chats browser.
    /// Only files already downloaded are shelved — nothing here asks
    /// the phone for a file — while links and starred messages,
    /// which need no download, all show. `titles` names each chat.
    ///
    /// Blocks on the database; run it off the UI thread.
    pub(crate) fn read_all(
        path: &Path,
        media_dir: &Path,
        excluded: &[ChatId],
        limit: usize,
        titles: &HashMap<ChatId, SharedString>,
        recordings_folder: Option<&Path>,
    ) -> Self {
        let messages =
            MessageStore::open_reading(path).and_then(|store| store.library_all(excluded, limit));
        let mut library = match messages {
            Ok(messages) => Self::of(&messages, media_dir, true, titles),
            Err(error) => {
                tracing::warn!(%error, "could not read every chat's media, docs and links");
                Self::default()
            }
        };
        if let Some(folder) = recordings_folder {
            library.recordings = recordings_in(folder);
        }
        library
    }

    /// Sorts `messages`, newest first, onto the library's shelves.
    /// With `downloaded_only`, a file not on this computer is left
    /// off its shelf; `titles` names the chat each thing came from.
    fn of(
        messages: &[Message],
        media_dir: &Path,
        downloaded_only: bool,
        titles: &HashMap<ChatId, SharedString>,
    ) -> Self {
        let mut library = Self::default();
        for message in messages {
            // A status update is filed under `status@broadcast`;
            // the contact who posted it is its sender. Status
            // photos and videos go to their own shelf, never the
            // Media one, and nothing else of a status (a link in
            // its caption, a star) shows in the browser at all.
            let status = message.chat.as_str() == "status@broadcast";
            let (chat, chat_title) = if status {
                let sender = message.sender.clone();
                let title = sender
                    .as_ref()
                    .and_then(|sender| titles.get(sender))
                    .cloned()
                    .filter(|title| !title.is_empty())
                    .or_else(|| {
                        message
                            .author
                            .clone()
                            .filter(|author| !author.trim().is_empty())
                            .map(Into::into)
                    })
                    .or_else(|| {
                        sender
                            .as_ref()
                            .and_then(ChatId::phone_number)
                            .map(Into::into)
                    })
                    .unwrap_or_else(|| {
                        if message.from_me {
                            "My status".into()
                        } else {
                            SharedString::default()
                        }
                    });
                (sender.unwrap_or_else(|| message.chat.clone()), title)
            } else {
                // Docs and links name their group or chat: the
                // chat list's title when it knows the chat, else
                // the number, else "Group" — never blank, and
                // never the sender of one message in a group.
                let title = titles
                    .get(&message.chat)
                    .cloned()
                    .filter(|title| !title.trim().is_empty())
                    .or_else(|| message.chat.phone_number().map(Into::into))
                    .unwrap_or_else(|| {
                        if message.chat.is_group() {
                            "Group".into()
                        } else {
                            SharedString::default()
                        }
                    });
                (message.chat.clone(), title)
            };
            if status && !matches!(message.kind, ContentKind::Photo | ContentKind::Video) {
                continue;
            }
            if message.starred && !status {
                library.starred.push(Starred {
                    summary: Summary::of(message),
                    author: (!message.from_me)
                        .then(|| message.author.clone().unwrap_or_default().into()),
                    chat: message.chat.clone(),
                    chat_title: chat_title.clone(),
                    message_id: message.id.clone().into(),
                    sent_at: message.sent_at,
                });
            }
            let text = message.text.as_deref().unwrap_or_default();
            let links = if status { Vec::new() } else { web_links(text) };
            // The phone previews one link per message: the one it names,
            // or the only one there is.
            let previewed = message.link.as_ref().and_then(|link| {
                let named = link.url.as_deref().map(|url| LinkKind::Web.target(url));
                links
                    .iter()
                    .position(|(target, _)| Some(target) == named.as_ref())
                    .or_else(|| (links.len() == 1).then_some(0))
                    .map(|index| (index, link))
            });
            for (index, (target, shown)) in links.into_iter().enumerate() {
                let preview =
                    previewed
                        .filter(|(previewed, _)| *previewed == index)
                        .map(|(_, link)| PagePreview {
                            title: link.title.clone().map(Into::into),
                            description: link.description.clone().map(Into::into),
                            picture: link
                                .thumbnail
                                .clone()
                                .map(|jpeg| Arc::new(Image::from_bytes(ImageFormat::Jpeg, jpeg))),
                        });
                library.links.push(SharedLink {
                    site: site_of(&target).into(),
                    preview,
                    target: target.into(),
                    shown: shown.into(),
                    message: text.into(),
                    message_id: message.id.clone().into(),
                    sent_at: message.sent_at,
                    chat: message.chat.clone(),
                    chat_title: chat_title.clone(),
                });
            }
            let shelf = match (status, message.kind) {
                (true, ContentKind::Photo | ContentKind::Video) => &mut library.status,
                (false, ContentKind::Photo | ContentKind::Video) => &mut library.media,
                (false, ContentKind::Document | ContentKind::Audio) => &mut library.docs,
                _ => continue,
            };
            // Status items are shelved downloaded or not: their
            // tab badges which, and opening one downloads it.
            // Everything else in the all-chats browser is
            // downloaded only.
            if downloaded_only && !status && !is_downloaded(message.media_file.as_deref()) {
                continue;
            }
            let Some(media) = media_view(message) else {
                continue;
            };
            let words = [
                media.name.as_deref(),
                message.text.as_deref(),
                Some(chat_title.as_ref()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            let small_path = thumbs::path_in(media_dir, &message.id);
            // Only a small copy that can show counts; an empty or
            // unreadable one is made again from the original below.
            let small = Some(small_path.clone()).filter(|small| thumbs::usable(small));
            let on_disk = |file: &Option<PathBuf>| file.clone().filter(|file| file.exists());
            let original = match message.kind {
                _ if small.is_some() => None,
                ContentKind::Photo => on_disk(&message.media_file),
                ContentKind::Video => on_disk(&message.media_poster),
                _ => None,
            };
            shelf.push(Shelved {
                small,
                original,
                small_path,
                downloaded: is_downloaded(message.media_file.as_deref()),
                caption: message.text.clone().filter(|text| !text.trim().is_empty()),
                media,
                sent_at: message.sent_at,
                words,
                chat,
                chat_title,
            });
        }
        library
    }
}

/// Whether `file` is a downloaded file on this computer: a real
/// file with something in it, not a missing path, a folder, or an
/// empty placeholder a stopped download left behind.
fn is_downloaded(file: Option<&Path>) -> bool {
    file.and_then(|file| file.metadata().ok())
        .is_some_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

/// The site `target` leads to, as people name it: `github.com` for
/// `https://www.github.com/natizap`.
fn site_of(target: &str) -> String {
    let rest = target.split_once("://").map_or(target, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = host.split(':').next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host).to_lowercase()
}

/// The web links in message `text`, each once: where it leads and how it
/// was written.
pub(crate) fn web_links(text: &str) -> Vec<(String, String)> {
    let marked = Marked::parse(text);
    let mut links: Vec<(String, String)> = Vec::new();
    for (range, mark) in &marked.marks {
        let Mark::Link(LinkKind::Web) = mark else {
            continue;
        };
        let Some(shown) = marked.text.get(range.clone()) else {
            continue;
        };
        let target = LinkKind::Web.target(shown);
        if !links.iter().any(|(seen, _)| *seen == target) {
            links.push((target, shown.to_owned()));
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::{is_downloaded, site_of, web_links};

    #[test]
    fn finds_web_links_and_where_they_lead() {
        assert_eq!(
            web_links("look: github.com/natizap and https://gpui.rs/docs"),
            vec![
                (
                    "https://github.com/natizap".to_owned(),
                    "github.com/natizap".to_owned()
                ),
                (
                    "https://gpui.rs/docs".to_owned(),
                    "https://gpui.rs/docs".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn leaves_out_emails_and_phone_numbers() {
        assert_eq!(
            web_links("write to ana@example.com or call +55 11 98765-0001"),
            Vec::<(String, String)>::new()
        );
    }

    #[test]
    fn only_a_file_on_disk_counts_as_downloaded() {
        assert!(!is_downloaded(None));
        assert!(!is_downloaded(Some(std::path::Path::new(
            "no-such-downloaded-file-xyz"
        ))));
        assert!(is_downloaded(Some(std::path::Path::new("Cargo.toml"))));
        // A folder and an empty placeholder do not count.
        assert!(!is_downloaded(Some(std::path::Path::new("."))));
        let empty =
            std::env::temp_dir().join(format!("natizap-empty-download-{}", std::process::id()));
        std::fs::write(&empty, b"").expect("write empty placeholder");
        assert!(!is_downloaded(Some(&empty)));
        let _ = std::fs::remove_file(&empty);
    }

    #[test]
    fn names_the_site_a_link_leads_to() {
        assert_eq!(
            site_of("https://www.github.com/natizap?tab=1"),
            "github.com"
        );
        assert_eq!(site_of("https://youtu.be/jyTXKi-Avxk"), "youtu.be");
        assert_eq!(site_of("http://Example.COM:8080/a"), "example.com");
        assert_eq!(site_of("https://user@host.dev/path"), "host.dev");
    }

    #[test]
    fn lists_a_link_written_twice_once() {
        assert_eq!(web_links("github.com, really, github.com").len(), 1);
    }
}

/// The recordings under `folder` (WAV voice, MP4 video), newest
/// first, at most five
/// hundred: contact and date folders deep, and no deeper. A header
/// left stale by a writer that died is repaired, as the recordings
/// list in Settings used to do, so the file opens in a player.
///
/// Blocks on the disk; run it off the UI thread.
fn recordings_in(folder: &Path) -> Vec<RecordingFile> {
    let mut found = Vec::new();
    let mut walk = vec![(folder.to_owned(), 0_u8)];
    while let Some((at, depth)) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 3 {
                    walk.push((path, depth + 1));
                }
                continue;
            }
            if !path.extension().is_some_and(|kind| {
                kind.eq_ignore_ascii_case("wav") || kind.eq_ignore_ascii_case("mp4")
            }) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if path
                .extension()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("wav"))
            {
                repair_wav_header(&path, meta.len());
            }
            let sent_at = meta
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
            found.push(RecordingFile {
                name: path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                words: path
                    .strip_prefix(folder)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
                path,
                sent_at,
                bytes: meta.len(),
                removed: false,
            });
        }
    }
    found.sort_by_key(|recording| std::cmp::Reverse(recording.sent_at));
    found.truncate(500);
    found
}

/// Rewrites a WAV header whose sizes do not match the file, keeping
/// its sample rate; anything else is left alone.
fn repair_wav_header(path: &Path, bytes: u64) {
    use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
    if bytes < 44 {
        return;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    else {
        return;
    };
    let mut head = [0_u8; 44];
    if file.read_exact(&mut head).is_err()
        || &head[0..4] != b"RIFF"
        || &head[8..12] != b"WAVE"
        || &head[36..40] != b"data"
    {
        return;
    }
    let rate = u32::from_le_bytes(head[24..28].try_into().unwrap_or_default());
    let said = u64::from(u32::from_le_bytes(
        head[40..44].try_into().unwrap_or_default(),
    ));
    if rate == 0 || said == bytes - 44 {
        return;
    }
    let data = u32::try_from(bytes - 44).unwrap_or(u32::MAX);
    head[4..8].copy_from_slice(&(36_u32.saturating_add(data)).to_le_bytes());
    head[40..44].copy_from_slice(&data.to_le_bytes());
    if file.seek(SeekFrom::Start(0)).is_ok() && file.write_all(&head).is_ok() {
        tracing::info!(path = %path.display(), "repaired a recording's WAV header");
    }
}
