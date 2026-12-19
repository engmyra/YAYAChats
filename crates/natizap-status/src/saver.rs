//! The status saver: keeping a copy of a status photo or video in the
//! download folder, under the account's number, the poster's name,
//! `Status` and the post's local date, as chat and channel downloads
//! are laid out. A copy stays after the status itself expires or is
//! deleted. Status media downloads only when opened or asked to
//! be kept (see `StatusBook::fetch_next`), so saving a favourite
//! asks for its file and copies it when it lands; it never marks
//! a status seen — only watching it in the viewer does that.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui::{AppContext as _, Context};
use natizap_protocol::{ChatId, ContentKind};

use crate::book::StatusBook;
use crate::post::Post;
use crate::store::Change;

/// A kept copy of one status photo or video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedStatus {
    /// Who posted it.
    pub poster: ChatId,
    /// WhatsApp's id for the post.
    pub id: String,
    /// When it was posted, in Unix seconds.
    pub sent_at: i64,
    /// A photo or a video.
    pub kind: ContentKind,
    /// Its caption, if any.
    pub text: Option<String>,
    /// The kept copy, in the download folder.
    pub file: PathBuf,
}

impl StatusBook {
    /// Whether `chat`'s statuses are favourites of the saver.
    #[must_use]
    pub fn is_favourite(&self, chat: &ChatId) -> bool {
        self.favourite_list()
            .iter()
            .any(|(favourite, _)| self.same_person(favourite, chat))
    }

    /// The saver favourites, in the order they were added, a
    /// person kept under two addresses shown once.
    #[must_use]
    pub fn favourites(&self) -> Vec<ChatId> {
        self.favourite_choices()
            .into_iter()
            .map(|(chat, _)| chat)
            .collect()
    }

    /// The saver favourites with each one's auto-save choice, in
    /// the order they were added, a person kept under two
    /// addresses shown once.
    #[must_use]
    pub fn favourite_choices(&self) -> Vec<(ChatId, bool)> {
        let mut choices: Vec<(ChatId, bool)> = Vec::new();
        for (chat, auto_save) in self.favourite_list() {
            if !choices
                .iter()
                .any(|(known, _)| self.same_person(known, chat))
            {
                choices.push((chat.clone(), *auto_save));
            }
        }
        choices
    }

    /// Whether `chat`'s statuses save on their own while they are
    /// a favourite; a new favourite's do, until chosen otherwise.
    #[must_use]
    pub fn favourite_auto_save(&self, chat: &ChatId) -> bool {
        self.favourite_list()
            .iter()
            .find(|(favourite, _)| self.same_person(favourite, chat))
            .is_some_and(|(_, auto_save)| *auto_save)
    }

    /// Chooses whether favourite `chat`'s statuses save on their
    /// own. Turning it on, with auto-save on, saves their statuses
    /// of the last day that are already here.
    pub fn set_favourite_auto_save(&mut self, chat: &ChatId, on: bool, cx: &mut Context<Self>) {
        // The choice is kept under whichever address the favourite
        // was added by, which may not be the one asked with.
        let kept: Vec<ChatId> = self
            .favourite_list()
            .iter()
            .filter(|(favourite, _)| self.same_person(favourite, chat))
            .map(|(favourite, _)| favourite.clone())
            .collect();
        if kept.is_empty() {
            self.note_favourite_auto_save(chat, on);
            self.send(Change::FavouriteAutoSave {
                chat: chat.clone(),
                on,
            });
        }
        for chat in kept {
            self.note_favourite_auto_save(&chat, on);
            self.send(Change::FavouriteAutoSave { chat, on });
        }
        cx.notify();
    }

    /// Adds `chat` to the saver favourites, or takes them out. With
    /// auto-save on, a new favourite's statuses of the last day that
    /// are already here save at once.
    pub fn set_favourite(&mut self, chat: &ChatId, on: bool, cx: &mut Context<Self>) {
        if on {
            // Already a favourite under another address: keeping
            // them twice would list the same person twice.
            if !self.is_favourite(chat) {
                self.note_favourite(chat, on);
                self.send(Change::Favourite {
                    chat: chat.clone(),
                    on,
                });
            }
        } else {
            // Removed under every address they were kept by, or
            // un-starring one address would leave the other.
            let kept: Vec<ChatId> = self
                .favourite_list()
                .iter()
                .filter(|(favourite, _)| self.same_person(favourite, chat))
                .map(|(favourite, _)| favourite.clone())
                .collect();
            if kept.is_empty() {
                self.note_favourite(chat, on);
                self.send(Change::Favourite {
                    chat: chat.clone(),
                    on,
                });
            }
            for chat in kept {
                self.note_favourite(&chat, on);
                self.send(Change::Favourite { chat, on });
            }
        }
        cx.notify();
    }

    /// Whether favourite posters' statuses save on their own.
    #[must_use]
    pub fn auto_save(&self) -> bool {
        self.auto_save_kept()
    }

    /// Turns saving favourite posters' statuses on its own on or off.
    /// Turning it on saves the favourites' statuses of the last day
    /// that are already here; nothing older can be fetched, as
    /// WhatsApp only ever sends the last day.
    pub fn set_auto_save(&mut self, on: bool, cx: &mut Context<Self>) {
        self.note_auto_save(on);
        self.send(Change::AutoSave(on));
        cx.notify();
    }

    /// Every kept copy, newest first. These stay after the status
    /// expires (24 hours) or its poster deletes it.
    #[must_use]
    pub fn saved_statuses(&self) -> Vec<SavedStatus> {
        self.saved_list().to_vec()
    }

    /// Whether a copy of `post` is already kept.
    #[must_use]
    pub fn is_saved(&self, post: &Post) -> bool {
        self.saved_list()
            .iter()
            .any(|saved| saved.poster == post.poster && saved.id == post.id)
    }

    /// Whether `post` is on its way to being kept.
    #[must_use]
    pub fn is_saving(&self, post: &Post) -> bool {
        let key = (post.poster.clone(), post.id.clone());
        self.pending_saves.contains(&key) || self.copying.contains(&key)
    }

    /// Keeps a copy of `post`'s photo or video in the download
    /// folder. The file is usually already downloaded; when it is
    /// not, it downloads first (as it would anyway) and the copy is
    /// made when it lands. Saving never marks the status seen.
    pub fn save_post(&mut self, post: &Post, cx: &mut Context<Self>) {
        if !natizap_ui::status_download_enabled() {
            return;
        }
        if !matches!(post.kind, ContentKind::Photo | ContentKind::Video) || self.is_saved(post) {
            return;
        }
        self.pending_saves
            .insert((post.poster.clone(), post.id.clone()));
        self.want(post, cx);
        self.saver_tick(cx);
        cx.notify();
    }

    /// Keeps copies of every photo and video in `posts` not kept yet.
    pub fn save_posts(&mut self, posts: &[Post], cx: &mut Context<Self>) {
        for post in posts {
            self.save_post(post, cx);
        }
    }

    /// Deletes a kept copy and its file. The status itself, if it is
    /// still up, is untouched.
    pub fn delete_saved(&mut self, saved: &SavedStatus, cx: &mut Context<Self>) {
        self.send(Change::SavedRemoved {
            poster: saved.poster.clone(),
            id: saved.id.clone(),
        });
        let file = saved.file.clone();
        cx.background_spawn(async move {
            if let Err(error) = std::fs::remove_file(&file) {
                tracing::warn!(%error, "could not delete a saved status copy");
            }
        })
        .detach();
        cx.notify();
    }

    /// Where kept copies go, said plainly for the settings: the
    /// chosen download folder, or natizap's own media folder while
    /// none is chosen (or the account's number is not known yet, so
    /// accounts never mix in one folder).
    #[must_use]
    pub fn saver_folder(&self, cx: &gpui::App) -> PathBuf {
        match (self.chosen_folder(), self.own_folder(cx)) {
            (Some(chosen), Some(account)) => chosen.join(account),
            _ => self.data_dir.join("media").join("status-saved"),
        }
    }

    /// Copies every post that should be kept and whose file is here:
    /// ones asked for by hand, and, with auto-save on, favourite
    /// posters' posts. Called whenever the kept state changes.
    pub(crate) fn saver_tick(&mut self, cx: &mut Context<Self>) {
        if !natizap_ui::status_download_enabled() {
            return;
        }
        // Favourites kept on their own may still need their file
        // downloaded; fetch_next asks only for those and for
        // saves asked by hand.
        self.fetch_next(cx);
        let auto = self.auto_save_kept();
        // Only the favourites chosen for it save on their own; the
        // one switch above them all still turns the whole saver off.
        let favourites: Vec<ChatId> = self
            .favourite_list()
            .iter()
            .filter(|(_, auto_save)| *auto_save)
            .map(|(chat, _)| chat.clone())
            .collect();
        let ready: Vec<Post> = self
            .posts()
            .iter()
            .filter(|post| {
                matches!(post.kind, ContentKind::Photo | ContentKind::Video)
                    && post.file.is_some()
                    && !self.is_saved(post)
                    && !self
                        .copying
                        .contains(&(post.poster.clone(), post.id.clone()))
                    && (self
                        .pending_saves
                        .contains(&(post.poster.clone(), post.id.clone()))
                        || (auto
                            && !post.mine
                            && favourites
                                .iter()
                                .any(|favourite| self.same_person(favourite, &post.poster))))
            })
            .cloned()
            .collect();
        for post in ready {
            self.copy_post(&post, cx);
        }
    }

    fn copy_post(&mut self, post: &Post, cx: &mut Context<Self>) {
        let Some(source) = post.file.clone() else {
            return;
        };
        let key = (post.poster.clone(), post.id.clone());
        self.copying.insert(key.clone());
        let dest = self.destination(post, &source, cx);
        let saved = SavedStatus {
            poster: post.poster.clone(),
            id: post.id.clone(),
            sent_at: post.sent_at,
            kind: post.kind,
            text: post.text.clone(),
            file: dest.clone(),
        };
        cx.spawn(async move |this, cx| {
            let from = source.clone();
            let to = dest.clone();
            let copied = cx
                .background_spawn(async move { copy_kept(&from, &to) })
                .await;
            let _ = this.update(cx, |book, cx| {
                book.copying.remove(&key);
                match copied {
                    Ok(()) if !natizap_ui::status_download_enabled() => {
                        // The owner's remote switch went off while
                        // the copy was being made: the copy does
                        // not stay, and nothing is recorded saved.
                        book.pending_saves.remove(&key);
                        let file = saved.file.clone();
                        cx.background_spawn(async move {
                            let _ = std::fs::remove_file(&file);
                        })
                        .detach();
                    }
                    Ok(()) => {
                        book.pending_saves.remove(&key);
                        book.send(Change::Saved(Box::new(saved)));
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not keep a copy of a status");
                        // A hand-asked save stays pending for the next
                        // change; an auto-save simply tries again then.
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where `post`'s copy goes: the chosen download folder under
    /// the account's number, the poster's name, `Status` and the
    /// post's local date — or natizap's media folder in the same
    /// shape while no download folder is chosen.
    fn destination(&self, post: &Post, source: &Path, cx: &gpui::App) -> PathBuf {
        let mut folder = self
            .saver_folder(cx)
            .join(folder_name(&self.title(&post.poster).to_string()))
            .join("Status");
        if let Some(date) = date_folder_name(post.sent_at) {
            folder = folder.join(date);
        }
        folder.join(copy_name(post, source))
    }

    /// The download folder chosen in the chat settings, read afresh
    /// so changing it there moves saved statuses too, as it does
    /// channel downloads. The choice lives in `conversation.conf`.
    fn chosen_folder(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.data_dir.join("conversation.conf")).ok()?;
        text.lines()
            .find_map(|line| line.strip_prefix("media_copies="))
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
            .filter(|folder| !is_own_media_folder(folder, &self.data_dir))
    }

    /// The account's own folder in the chosen download folder, named
    /// by its phone number as the messages crate names it.
    fn own_folder(&self, cx: &gpui::App) -> Option<String> {
        let me = self.protocol.read(cx).me()?;
        let digits: String = me
            .phone
            .as_str()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        (!digits.is_empty()).then(|| format!("+{digits}"))
    }
}

/// Copies `from` to `to`, making its folder. A copy already there
/// with the same size is the same post kept before: it is left as
/// it is, so saving twice never duplicates or replaces a file.
fn copy_kept(from: &Path, to: &Path) -> std::io::Result<()> {
    if let (Ok(here), Ok(there)) = (std::fs::metadata(from), std::fs::metadata(to))
        && here.len() == there.len()
    {
        return Ok(());
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::copy(from, to)?;
    Ok(())
}

/// A kept copy's name: when the status went up and its id, so two
/// posts never claim one file and the folder sorts by time.
fn copy_name(post: &Post, source: &Path) -> String {
    let id: String = post
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned())
        .filter(|extension| !extension.is_empty())
        .unwrap_or_else(|| match post.kind {
            ContentKind::Video => "mp4".to_owned(),
            _ => "jpg".to_owned(),
        });
    match Local.timestamp_opt(post.sent_at, 0).single() {
        Some(sent) => format!(
            "status-{}-{id}.{extension}",
            sent.format("%Y-%m-%d_%H-%M-%S")
        ),
        None => format!("status-{id}.{extension}"),
    }
}

/// A post's date folder name, `YYYY-MM-DD` in local time.
fn date_folder_name(sent_at: i64) -> Option<String> {
    Local
        .timestamp_opt(sent_at, 0)
        .single()
        .map(|sent| sent.format("%Y-%m-%d").to_string())
}

/// A poster's folder name: their name with what a path cannot hold
/// replaced, never empty.
fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        "status".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Whether `folder` is natizap's own media folder — `media`
/// inside the data folder `dir`, anything inside it, or another
/// account's or install's (`.../natizap/media`,
/// `.../accounts/<n>/media`) — and so can never be the chosen
/// download folder, however it got stored as the choice. The
/// messages crate drops such a choice at startup; reading it
/// afresh here must not bring it back.
fn is_own_media_folder(folder: &Path, dir: &Path) -> bool {
    let media = dir.join("media");
    if folder == media || folder.starts_with(&media) {
        return true;
    }
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    parts
        .windows(2)
        .any(|pair| (pair[0] == "natizap" || pair[0] == "yayachats") && pair[1] == "media")
        || parts
            .windows(3)
            .any(|three| three[0] == "accounts" && three[2] == "media")
}
