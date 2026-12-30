//! Where a channel post's attachment lives once downloaded, and
//! downloading it: in the chosen download folder, or by default
//! `Downloads/YAYAChats`, under the account's number, the
//! channel's name and the post's local date (`YYYY-MM-DD`), as chat
//! downloads are laid out; files in the older layouts keep being
//! found where they are. Channel media is never fetched on sight by
//! default: a press downloads it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, ClipboardItem, Context, Image, ImageFormat};
use natizap_protocol::{Channel, ChatId, ContentKind, Media};

use crate::book::{ChannelBook, apply_rules, lock, queue_rule};
use crate::folder::{
    candidate_paths, download_path, download_roots, folder_name, is_own_media_folder,
};
use crate::store::Post;

/// What to do with a post's file once it is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// Just keep it where downloads live.
    Keep,
    /// Open it with the system's app for it.
    Open,
    /// Show it in the file manager.
    ShowInFolder,
    /// Copy it to this path, where the user asked to save it.
    SaveAs(PathBuf),
    /// Put the picture itself on the clipboard.
    CopyImage,
}

/// The downloads of the open channel's posts, by post.
#[derive(Debug, Default)]
pub(crate) struct Downloads {
    /// Files already here.
    pub(crate) files: HashMap<u64, PathBuf>,
    /// Posts downloading now.
    pub(crate) busy: HashSet<u64>,
    /// Posts whose last download failed; a press tries again.
    pub(crate) failed: HashSet<u64>,
}

/// Whether a channel's media downloads on its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AutoRule {
    /// Follow the account setting, which is off unless turned on.
    #[default]
    Default,
    /// Always download this channel's media.
    Always,
    /// Never download this channel's media on its own.
    Never,
}

impl AutoRule {
    pub(crate) fn key(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Always => Some("always"),
            Self::Never => Some("never"),
        }
    }

    pub(crate) fn of(key: &str) -> Self {
        match key {
            "always" => Self::Always,
            "never" => Self::Never,
            _ => Self::Default,
        }
    }
}

impl ChannelBook {
    /// Whether every channel's media downloads on sight.
    pub fn auto_download(&self) -> bool {
        self.auto_global
    }

    /// Turns downloading every channel's media on sight on or off,
    /// keeping the choice in `channels.conf`. Off is the default:
    /// channel media waits for a press.
    pub fn set_auto_download(&mut self, on: bool, cx: &mut Context<Self>) {
        self.auto_global = on;
        let path = self.dir.join("channels.conf");
        let text = if on {
            "autodownload=on\n"
        } else {
            "autodownload=off\n"
        };
        cx.background_spawn(async move {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "could not keep the channel download setting");
            }
        })
        .detach();
        cx.notify();
    }

    /// The open channel's automatic-download rule.
    pub(crate) fn auto_rule(&self) -> AutoRule {
        self.open
            .as_ref()
            .map_or_else(AutoRule::default, |open| self.auto_rule_of(open))
    }

    /// `channel`'s automatic-download rule, open or not: its name's
    /// menu in the list sets it without opening the channel first.
    pub(crate) fn auto_rule_of(&self, channel: &ChatId) -> AutoRule {
        self.auto_rules.get(channel).copied().unwrap_or_default()
    }

    /// Sets `channel`'s automatic-download rule; the open channel set
    /// to Always starts downloading what is shown at once.
    pub(crate) fn set_auto_rule_for(
        &mut self,
        channel: &ChatId,
        rule: AutoRule,
        cx: &mut Context<Self>,
    ) {
        apply_rules(&mut self.auto_rules, &[(channel.clone(), rule)]);
        // While the store is still opening (or its queued rules
        // are still replaying) the choice queues, `Default`
        // tombstone included, and replays when the store lands:
        // writing to the missing store would lose it, and the
        // store's older rule would then win on merge.
        if let Some(pending) = &mut self.pending_auto_rules {
            queue_rule(pending, channel, rule);
        } else if let Some(mut store) = lock(self.store.as_ref())
            && let Err(error) = store.set_auto_rule(channel, rule.key())
        {
            tracing::error!(%error, "could not keep a channel's download rule");
        }
        cx.notify();
        if rule == AutoRule::Always && self.open.as_ref() == Some(channel) {
            self.download_on_sight(cx);
        }
    }

    /// Downloads the open channel's media that is not here yet, when
    /// its rule allows it. Only the posts shown, never over the size
    /// chats use for automatic downloads.
    pub(crate) fn download_on_sight(&mut self, cx: &mut Context<Self>) {
        let allowed = match self.auto_rule() {
            AutoRule::Always => true,
            AutoRule::Never => false,
            AutoRule::Default => self.auto_global,
        };
        if !allowed {
            return;
        }
        let waiting: Vec<u64> = self
            .posts
            .iter()
            .filter(|post| {
                post.media
                    .as_ref()
                    .is_some_and(|media| media.size.is_none_or(|size| size <= 130 * 1024 * 1024))
                    && !self.downloads.files.contains_key(&post.server_id)
                    && !self.downloads.busy.contains(&post.server_id)
            })
            .map(|post| post.server_id)
            .collect();
        for server_id in waiting {
            self.download(server_id, Then::Keep, cx);
        }
    }
}

impl ChannelBook {
    /// The file of post `server_id`, once downloaded.
    pub(crate) fn file_of(&self, server_id: u64) -> Option<&Path> {
        self.downloads.files.get(&server_id).map(PathBuf::as_path)
    }

    pub(crate) fn downloading(&self, server_id: u64) -> bool {
        self.downloads.busy.contains(&server_id)
    }

    pub(crate) fn download_failed(&self, server_id: u64) -> bool {
        self.downloads.failed.contains(&server_id)
    }

    /// Notes which of the open channel's posts are already downloaded,
    /// by looking where their files would live.
    pub(crate) fn note_files(&mut self) {
        let Some(channel) = self.open_channel().cloned() else {
            return;
        };
        for post in &self.posts {
            if post.media.is_none() || self.downloads.files.contains_key(&post.server_id) {
                continue;
            }
            if let Some(path) = self.existing(&channel, post) {
                self.downloads.files.insert(post.server_id, path);
            }
        }
    }

    /// Downloads post `server_id`'s attachment, then does `then` with
    /// it. A press always downloads, whatever the automatic rule says;
    /// a file already here is used as it is.
    pub(crate) fn download(&mut self, server_id: u64, then: Then, cx: &mut Context<Self>) {
        self.refresh_me(cx);
        let Some(channel) = self.open_channel().cloned() else {
            return;
        };
        let Some(post) = self.posts.iter().find(|post| post.server_id == server_id) else {
            return;
        };
        let (Some(kind), Some(media)) = (post.kind, post.media.clone()) else {
            return;
        };
        if let Some(file) = self
            .downloads
            .files
            .get(&server_id)
            .cloned()
            .filter(|file| file.exists())
            .or_else(|| self.existing(&channel, post))
        {
            self.downloads.files.insert(server_id, file.clone());
            act(&then, &file, cx);
            return;
        }
        if !self.downloads.busy.insert(server_id) {
            return;
        }
        self.downloads.failed.remove(&server_id);
        cx.notify();
        let target = self.target(&channel, post);
        let fetching = self.protocol.read(cx).download(kind, media, cx);
        cx.spawn(async move |this, cx| {
            let written = match fetching.await {
                Ok(bytes) => {
                    let target = target.clone();
                    cx.background_spawn(async move { write(&target, &bytes) })
                        .await
                }
                Err(error) => {
                    tracing::warn!(%error, "could not download a channel post's media");
                    Err(())
                }
            };
            let _ = this.update(cx, |book, cx| {
                book.downloads.busy.remove(&server_id);
                match written {
                    Ok(()) => {
                        book.downloads.files.insert(server_id, target.clone());
                        act(&then, &target, cx);
                    }
                    Err(()) => {
                        book.downloads.failed.insert(server_id);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where `post`'s file goes in `channel` when it downloads: the
    /// download root (the chosen folder, else `Downloads/YAYAChats`)
    /// under the account's number, the channel's name and
    /// the post's local date; or natizap's own media folder while no
    /// root or account folder is known yet, so accounts never mix. A
    /// sticker is not a file to keep and stays in the media folder.
    /// A date that cannot be read keeps the channel's folder itself,
    /// as before date folders.
    fn target(&self, channel: &Channel, post: &Post) -> PathBuf {
        let root = download_roots(self.chosen_folder().as_deref())
            .into_iter()
            .next();
        match (root, self.account_folders.first()) {
            (Some(root), Some(account)) if post.kind != Some(ContentKind::Sticker) => {
                download_path(
                    &root,
                    account,
                    &channel.name,
                    post.sent_at,
                    &file_name(post),
                )
            }
            _ => self.internal_folder(channel).join(file_name(post)),
        }
    }

    /// `post`'s file where it already is, if it is: its date folder
    /// first, then where downloads went before date folders and
    /// before each account got its own folder, in the root in use
    /// and the other root, then natizap's own media folder. Looked
    /// in, never written to.
    fn existing(&self, channel: &Channel, post: &Post) -> Option<PathBuf> {
        if post.kind == Some(ContentKind::Sticker) {
            let path = self.internal_folder(channel).join(file_name(post));
            return path.exists().then_some(path);
        }
        let chosen = self.chosen_folder();
        candidate_paths(
            &download_roots(chosen.as_deref()),
            &self.account_folders,
            &channel.name,
            post.sent_at,
            &file_name(post),
            chosen.as_deref(),
            &self.internal_folder(channel),
        )
        .into_iter()
        .find(|path| path.exists())
    }

    /// Natizap's own folder for `channel`'s files, used while no
    /// download root or account folder is known, and for stickers.
    fn internal_folder(&self, channel: &Channel) -> PathBuf {
        self.dir
            .join("media")
            .join("channels")
            .join(folder_name(&channel.name))
    }

    /// The download folder chosen in the chat settings, read afresh so
    /// changing it there moves channel downloads too. The choice lives
    /// in `conversation.conf`; only that one line is read here.
    fn chosen_folder(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.dir.join("conversation.conf")).ok()?;
        text.lines()
            .find_map(|line| line.strip_prefix("media_copies="))
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
            .filter(|folder| !is_own_media_folder(folder, &self.dir))
    }
}

/// Does `then` with `file`.
fn act(then: &Then, file: &Path, cx: &mut Context<ChannelBook>) {
    match then {
        Then::Keep => {}
        Then::Open => cx.open_with_system(file),
        Then::ShowInFolder => cx.reveal_path(file),
        Then::SaveAs(dest) => {
            let (from, dest) = (file.to_owned(), dest.clone());
            cx.background_spawn(async move {
                // Saving onto the file itself would empty it.
                if same_file(&from, &dest) {
                    return;
                }
                if let Err(error) = std::fs::copy(&from, &dest) {
                    tracing::warn!(%error, "could not save a channel post's media");
                }
            })
            .detach();
        }
        Then::CopyImage => {
            let file = file.to_owned();
            let reading = cx.background_spawn(async move { std::fs::read(&file) });
            cx.spawn(async move |_, cx| match reading.await {
                Ok(bytes) => {
                    let Some(format) = picture_format(&bytes) else {
                        tracing::warn!("cannot copy: the file is not a picture");
                        return;
                    };
                    let image = Image::from_bytes(format, bytes);
                    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
                }
                Err(error) => tracing::warn!(%error, "could not read a picture to copy"),
            })
            .detach();
        }
    }
}

/// A picture file's format, from its first bytes.
fn picture_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xFF, 0xD8, 0xFF, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        [b'B', b'M', ..] => Some(ImageFormat::Bmp),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(ImageFormat::Tiff),
        _ => None,
    }
}

/// Whether `from` and `dest` are the same file on disk.
pub(crate) fn same_file(from: &Path, dest: &Path) -> bool {
    match (std::fs::canonicalize(from), std::fs::canonicalize(dest)) {
        (Ok(from), Ok(dest)) => from == dest,
        _ => from == dest,
    }
}

/// Writes `bytes` to `target`, making its folder.
fn write(target: &Path, bytes: &[u8]) -> Result<(), ()> {
    if let Some(folder) = target.parent()
        && let Err(error) = std::fs::create_dir_all(folder)
    {
        tracing::warn!(%error, "could not make a channel download folder");
        return Err(());
    }
    std::fs::write(target, bytes).map_err(|error| {
        tracing::warn!(%error, "could not keep a channel post's media");
    })
}

/// A post's file name: the document's own name when it has one, else
/// what it is, always carrying the post's number so two posts never
/// claim one file and a kept file is found again by name.
pub(crate) fn file_name(post: &Post) -> String {
    let media = post.media.as_ref();
    let own = media
        .and_then(|media| media.file_name.as_deref())
        .map(folder_name)
        .filter(|name| !name.is_empty());
    match own {
        Some(name) => format!("{}-{name}", post.server_id),
        None => format!(
            "{}-{}.{}",
            post.server_id,
            post.kind.map_or("file", ContentKind::label).to_lowercase(),
            extension(media)
        ),
    }
}

/// The extension a post's file is kept under, from its type.
fn extension(media: Option<&Media>) -> &'static str {
    match media.and_then(|media| media.mime.as_deref()) {
        Some("image/png") => "png",
        Some("image/webp") => "webp",
        Some("image/gif") => "gif",
        Some("video/quicktime") => "mov",
        Some(mime) if mime.starts_with("video/") => "mp4",
        Some("audio/ogg") | Some("audio/opus") => "ogg",
        Some("audio/mpeg") => "mp3",
        Some("audio/mp4") => "m4a",
        Some("application/pdf") => "pdf",
        _ => "jpg",
    }
}

/// How big a file is, as a person reads it.
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut amount = bytes as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{amount:.1} {}", UNITS[unit])
    }
}

/// How long a video or audio runs, `m:ss`.
pub(crate) fn length(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(kind: ContentKind, media: Media) -> Post {
        Post {
            server_id: 42,
            sent_at: 0,
            kind: Some(kind),
            text: None,
            media: Some(media),
            reactions: Vec::new(),
            own_reaction: None,
            edited: false,
            forwarding: None,
            album: None,
        }
    }

    #[test]
    fn names_files_by_post_and_kind() {
        let photo = post(
            ContentKind::Photo,
            Media {
                mime: Some("image/jpeg".into()),
                ..Media::default()
            },
        );
        assert_eq!(file_name(&photo), "42-photo.jpg");
        let document = post(
            ContentKind::Document,
            Media {
                file_name: Some("plan: 2026.pdf".into()),
                ..Media::default()
            },
        );
        assert_eq!(file_name(&document), "42-plan_ 2026.pdf");
        assert_eq!(folder_name("News / Daily"), "News _ Daily");
        assert_eq!(folder_name("..."), "channel");
        assert_eq!(folder_name("CON"), "CON_");
    }

    #[test]
    fn reads_sizes_and_lengths() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(length(75), "1:15");
    }
}
