//! Planning a download-folder move: every file to move and the
//! exact place it goes to, decided before anything moves, so the
//! plan can be kept on disk and a move interrupted by closing the
//! app resumes to the same destinations instead of choosing new
//! names beside the files already moved. A name already taken, on
//! disk or by an earlier planned file, is never replaced: the file
//! takes the next free name and the conflict is counted.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Local;
use natizap_protocol::{ChatId, ContentKind};

use super::move_job::MoveEntry;
use super::{free_name_where, kind_folder};
use crate::export::file_name;
use crate::store::MediaLocation;

/// What one move will do, before it does it.
#[derive(Debug, Default)]
pub(super) struct MovePlan {
    /// Files to move, in the order they move.
    pub(super) entries: Vec<MoveEntry>,
    /// Files left where they are on purpose (what opens once and
    /// is not kept).
    pub(super) left: usize,
    /// Name conflicts that are not one file's own (a folder whose
    /// name was taken by a file), counted with the entries' own.
    pub(super) extra_conflicts: usize,
}

/// Gathers a plan, reserving each destination as it is chosen so
/// two planned files never take one name.
#[derive(Debug, Default)]
struct Planner {
    entries: Vec<MoveEntry>,
    planned: HashMap<PathBuf, PathBuf>,
    reserved: HashSet<PathBuf>,
    seen: HashSet<PathBuf>,
    left_paths: HashSet<PathBuf>,
    left: usize,
    extra_conflicts: usize,
}

impl Planner {
    /// Plans `was` into `desired`, or the next free name beside it
    /// when that name is taken; says where it will land. A file
    /// already planned, already there, or left on purpose is not
    /// planned again, so running a plan twice moves nothing twice.
    fn add(&mut self, was: &Path, desired: PathBuf) -> Option<PathBuf> {
        if self.left_paths.contains(was) {
            return None;
        }
        if let Some(now) = self.planned.get(was) {
            return Some(now.clone());
        }
        if !self.seen.insert(was.to_owned()) {
            return None;
        }
        if was == desired {
            self.planned.insert(was.to_owned(), desired.clone());
            return Some(desired);
        }
        let Some(folder) = desired.parent() else {
            return None;
        };
        let name = desired
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        if name.is_empty() {
            return None;
        }
        let reserved = &self.reserved;
        let now = free_name_where(folder, &name, &|path| {
            path.exists() || reserved.contains(path)
        });
        let conflict = now != desired;
        let bytes = std::fs::metadata(was).map_or(0, |meta| meta.len());
        self.reserved.insert(now.clone());
        self.planned.insert(was.to_owned(), now.clone());
        self.entries.push(MoveEntry {
            was: was.to_owned(),
            now: now.clone(),
            bytes,
            conflict,
        });
        Some(now)
    }

    /// Leaves `was` where it is on purpose, counted once.
    fn leave(&mut self, was: &Path) {
        if self.left_paths.insert(was.to_owned()) {
            self.left += 1;
        }
    }

    fn finish(self) -> MovePlan {
        MovePlan {
            entries: self.entries,
            left: self.left,
            extra_conflicts: self.extra_conflicts,
        }
    }
}

/// Plans the whole move into `new_root`: the account folders from
/// the old root — the canonical number folder and any legacy
/// account-name folder alike — merged into the canonical folder
/// there (an explicit move the user asked for; nothing moves on
/// its own), the recorded files still in natizap's
/// media folder reorganized by their chat, date and direction,
/// and what the store does not record swept out of the media
/// folder. Nothing moves here.
#[expect(
    clippy::too_many_arguments,
    reason = "one move's parts, gathered by the job"
)]
pub(super) fn plan_move(
    old_root: Option<&Path>,
    new_root: &Path,
    accounts: &[String],
    media_dir: &Path,
    locations: &[MediaLocation],
    keep_view_once_sent: bool,
    chat_title: &dyn Fn(&ChatId) -> String,
    sender_folder: &dyn Fn(&ChatId, bool, Option<&ChatId>, Option<&ChatId>) -> Option<String>,
) -> MovePlan {
    let mut planner = Planner::default();
    if let Some(old_root) = old_root
        && old_root != new_root
    {
        if let Some(canonical) = accounts.first() {
            for account in accounts {
                plan_tree(
                    &old_root.join(account),
                    &new_root.join(canonical),
                    &mut planner,
                );
            }
        }
    }
    let Some(account) = accounts.first() else {
        return planner.finish();
    };
    plan_recorded(
        media_dir,
        new_root,
        account,
        locations,
        keep_view_once_sent,
        chat_title,
        sender_folder,
        &mut planner,
    );
    plan_sweep(media_dir, new_root, account, &mut planner);
    planner.finish()
}

/// Plans every file under `from` to the same place under `to`,
/// keeping the account/chat/date/`Download`-`Sent` shape. A
/// folder whose name is taken by a file takes the next free name
/// beside it, counted as one conflict.
fn plan_tree(from: &Path, to: &Path, planner: &mut Planner) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let was = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // A link is planned as a file, never walked through: what
        // it points at is not this account's to move.
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir {
            let desired = to.join(&name);
            let now =
                if (desired.exists() && !desired.is_dir()) || planner.reserved.contains(&desired) {
                    planner.extra_conflicts += 1;
                    let reserved = &planner.reserved;
                    free_name_where(to, &name, &|path| path.exists() || reserved.contains(path))
                } else {
                    desired
                };
            plan_tree(&was, &now, planner);
        } else {
            planner.add(&was, to.join(&name));
        }
    }
}

/// Plans the recorded media files still in natizap's own media
/// folder into `new_root`, reorganized as new downloads land:
/// account, chat, date, `Download` or `Sent` (a group's inside a
/// folder named by its sender, a sticker's inside
/// `Stickers` there, its sound beside it), under the file's own name or
/// the name a download of it would take. What opens once and is
/// not kept stays, counted as left, and the sweep leaves it too.
#[expect(
    clippy::too_many_arguments,
    reason = "one move's parts, gathered by plan_move"
)]
fn plan_recorded(
    media_dir: &Path,
    new_root: &Path,
    account: &str,
    locations: &[MediaLocation],
    keep_view_once_sent: bool,
    chat_title: &dyn Fn(&ChatId) -> String,
    sender_folder: &dyn Fn(&ChatId, bool, Option<&ChatId>, Option<&ChatId>) -> Option<String>,
    planner: &mut Planner,
) {
    for location in locations {
        let was = &location.file;
        if !was.starts_with(media_dir) {
            continue;
        }
        if location.view_once && !(location.from_me && keep_view_once_sent) {
            if was.is_file() {
                planner.leave(was);
            }
            continue;
        }
        if !was.is_file() {
            continue;
        }
        let sender = sender_folder(
            &location.chat,
            location.from_me,
            location.sender.as_ref(),
            location.sender_phone.as_ref(),
        );
        let folder = kind_folder(
            new_root,
            account,
            &chat_title(&location.chat),
            location.sent_at,
            location.from_me,
            location.kind,
            sender.as_deref(),
        );
        let name = location
            .name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .map(file_name)
            .unwrap_or_else(|| {
                let id: String = location
                    .id
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect();
                let extension = was
                    .extension()
                    .map(|extension| extension.to_string_lossy().into_owned())
                    .filter(|extension| !extension.is_empty())
                    .unwrap_or_else(|| "bin".to_owned());
                format!("WhatsApp {} {id}.{extension}", location.kind.label())
            });
        let Some(now) = planner.add(was, folder.join(&name)) else {
            continue;
        };
        if location.kind == ContentKind::Sticker
            && let Some(folder) = now.parent()
        {
            plan_sticker_sound(media_dir, folder, &location.id, planner);
        }
    }
}

/// Plans a sticker's sound file (`<message>-sound.<ext>` in the
/// media folder) beside the sticker's new home.
fn plan_sticker_sound(media_dir: &Path, folder: &Path, message_id: &str, planner: &mut Planner) {
    let id: String = message_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let prefix = format!("{id}-sound.");
    let Ok(entries) = std::fs::read_dir(media_dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let was = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if was.is_file() && name.starts_with(&prefix) {
            planner.add(&was, folder.join(&name));
        }
    }
}

/// Plans what the store does not record out of natizap's own
/// media folder: loose media files (a sent file whose message
/// was rejected, a forwarded copy, an orphan sticker) into the
/// account's `Unsorted` folder by the file's own date, stickers
/// in its `Stickers`; a `media/sent` tree merged into the
/// account folder as it stands; and the favorite stickers
/// (`media/stickers`) into the account's `Stickers`, where the
/// shelf follows once the setting switches. Still posters and
/// the other caches (`thumbs`, `maps`, `status`, `channels`)
/// stay: they are made again from the files, not downloads.
fn plan_sweep(media_dir: &Path, new_root: &Path, account: &str, planner: &mut Planner) {
    if let Ok(entries) = std::fs::read_dir(media_dir) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let was = entry.path();
            if !was.is_file() || planner.left_paths.contains(&was) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with("-poster.jpg") {
                continue;
            }
            let date = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .map(|modified| {
                    chrono::DateTime::<Local>::from(modified)
                        .format("%Y-%m-%d")
                        .to_string()
                })
                .unwrap_or_else(|_| "Undated".to_owned());
            let mut folder = new_root
                .join(account)
                .join("Unsorted")
                .join(date)
                .join("Download");
            if name.ends_with(".webp") || name.contains("-sound.") {
                folder.push("Stickers");
            }
            planner.add(&was, folder.join(&name));
        }
    }
    plan_tree(&media_dir.join("sent"), &new_root.join(account), planner);
    plan_tree(
        &media_dir.join("stickers"),
        &new_root.join(account).join("Stickers"),
        planner,
    );
}

/// The chat titles a plan was made with, by chat address, so a
/// resumed plan names the same folders the first attempt would.
pub(super) type Titles = HashMap<String, String>;

/// The folder names the senders' saved names give, by their
/// address, kept with the job for the same reason as [`Titles`]: a
/// resumed plan must put each member's files under the same folder
/// the first attempt chose. A sender missing here has no saved
/// name, and is named by their number or address.
pub(super) type Senders = HashMap<String, String>;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn plans_the_shape_conflicts_and_appdata_reorganization() -> std::io::Result<()> {
        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 15, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        let root = std::env::temp_dir().join(format!("natizap-move-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("old/Mahmoud/Family/2026-12-15/Sent");
        let media = root.join("AppData/natizap/media");
        let new_root = root.join("chosen");
        let sent_folder = new_root.join("Mahmoud/Family/2026-12-15/Sent");
        std::fs::create_dir_all(&old)?;
        std::fs::create_dir_all(media.join("sent/Family/2026-12-15/Sent"))?;
        std::fs::create_dir_all(media.join("stickers"))?;
        std::fs::create_dir_all(&sent_folder)?;
        // In the old root, with a name already taken in the new.
        std::fs::write(old.join("a.jpg"), b"a")?;
        std::fs::write(old.join("b.jpg"), b"old b")?;
        std::fs::write(sent_folder.join("b.jpg"), b"new b")?;
        // Recorded in AppData: a sent photo (its planned name also
        // taken), a received sticker with its sound, and a
        // received view-once photo that must stay.
        std::fs::write(media.join("ABC.jpg"), b"sent")?;
        std::fs::write(media.join("DEF.webp"), b"sticker")?;
        std::fs::write(media.join("DEF-sound.ogg"), b"sound")?;
        std::fs::write(media.join("GHI.jpg"), b"once")?;
        std::fs::write(sent_folder.join("WhatsApp Photo ABC.jpg"), b"taken")?;
        // Unrecorded: a loose file, a poster cache, a sent tree
        // file and a favorite sticker.
        std::fs::write(media.join("loose.pdf"), b"loose")?;
        std::fs::write(media.join("ABC-poster.jpg"), b"poster")?;
        std::fs::write(media.join("sent/Family/2026-12-15/Sent/old.jpg"), b"old")?;
        std::fs::write(media.join("stickers/fav.webp"), b"fav")?;

        let location = |id: &str, from_me: bool, kind: ContentKind, view_once: bool, file: &str| {
            MediaLocation {
                chat: ChatId::new("1@s.whatsapp.net"),
                id: id.into(),
                from_me,
                sent_at,
                kind,
                view_once,
                name: None,
                file: media.join(file),
                sender: None,
                sender_phone: None,
            }
        };
        let locations = [
            location("ABC", true, ContentKind::Photo, false, "ABC.jpg"),
            location("DEF", false, ContentKind::Sticker, false, "DEF.webp"),
            location("GHI", false, ContentKind::Photo, true, "GHI.jpg"),
        ];
        let plan = plan_move(
            Some(&root.join("old")),
            &new_root,
            &["Mahmoud".to_owned()],
            &media,
            &locations,
            true,
            &|_| "Family".to_owned(),
            &|_, _, _, _| None,
        );

        // Nothing moved yet; every destination is decided, taken
        // names renamed in the plan and counted, view-once left.
        assert!(old.join("b.jpg").exists());
        let dest = |was: &Path| {
            plan.entries
                .iter()
                .find(|entry| entry.was == was)
                .map(|entry| (entry.now.clone(), entry.conflict))
        };
        assert_eq!(
            dest(&old.join("a.jpg")),
            Some((sent_folder.join("a.jpg"), false))
        );
        assert_eq!(
            dest(&old.join("b.jpg")),
            Some((sent_folder.join("b (2).jpg"), true))
        );
        assert_eq!(
            dest(&media.join("ABC.jpg")),
            Some((sent_folder.join("WhatsApp Photo ABC (2).jpg"), true))
        );
        let stickers = new_root.join("Mahmoud/Family/2026-12-15/Download/Stickers");
        assert_eq!(
            dest(&media.join("DEF.webp")),
            Some((stickers.join("WhatsApp Sticker DEF.webp"), false))
        );
        assert_eq!(
            dest(&media.join("DEF-sound.ogg")),
            Some((stickers.join("DEF-sound.ogg"), false))
        );
        assert_eq!(dest(&media.join("GHI.jpg")), None);
        assert_eq!(dest(&media.join("ABC-poster.jpg")), None);
        assert_eq!(plan.left, 1);
        assert_eq!(
            dest(&media.join("sent/Family/2026-12-15/Sent/old.jpg")),
            Some((sent_folder.join("old.jpg"), false))
        );
        assert_eq!(
            dest(&media.join("stickers/fav.webp")),
            Some((new_root.join("Mahmoud/Stickers/fav.webp"), false))
        );
        assert!(plan.entries.iter().any(|entry| {
            entry.now.starts_with(new_root.join("Mahmoud/Unsorted"))
                && entry.now.ends_with("loose.pdf")
        }));
        // No two planned files share a destination.
        let mut destinations: Vec<_> = plan.entries.iter().map(|entry| &entry.now).collect();
        destinations.sort();
        destinations.dedup();
        assert_eq!(destinations.len(), plan.entries.len());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn plans_a_groups_files_under_their_sender() -> std::io::Result<()> {
        let sent_at = Local
            .with_ymd_and_hms(2026, 12, 15, 9, 30, 0)
            .single()
            .expect("the test time exists")
            .timestamp();
        let root = std::env::temp_dir().join(format!("natizap-move-group-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let media = root.join("AppData/natizap/media");
        let new_root = root.join("chosen");
        std::fs::create_dir_all(&media)?;
        std::fs::write(media.join("ABC.jpg"), b"received")?;
        std::fs::write(media.join("DEF.jpg"), b"sent")?;
        let group = ChatId::new("120363000000000000@g.us");
        let sender = ChatId::new("260971234567@s.whatsapp.net");
        let locations = [
            MediaLocation {
                chat: group.clone(),
                id: "ABC".into(),
                from_me: false,
                sent_at,
                kind: ContentKind::Photo,
                view_once: false,
                name: None,
                file: media.join("ABC.jpg"),
                sender: Some(sender),
                sender_phone: None,
            },
            MediaLocation {
                chat: group,
                id: "DEF".into(),
                from_me: true,
                sent_at,
                kind: ContentKind::Photo,
                view_once: false,
                name: None,
                file: media.join("DEF.jpg"),
                sender: None,
                sender_phone: None,
            },
        ];
        // What the job's kept names and the log resolve: this
        // account's own files go under its own number.
        let plan = plan_move(
            None,
            &new_root,
            &["+260971234567".to_owned()],
            &media,
            &locations,
            true,
            &|_| "Family".to_owned(),
            &|chat: &ChatId, from_me: bool, sender: Option<&ChatId>, _: Option<&ChatId>| {
                if !chat.is_group() {
                    return None;
                }
                if from_me {
                    return Some("+260971234567".to_owned());
                }
                sender.map(|sender| {
                    sender
                        .as_str()
                        .trim_end_matches("@s.whatsapp.net")
                        .to_owned()
                })
            },
        );
        let dest = |was: &Path| {
            plan.entries
                .iter()
                .find(|entry| entry.was == was)
                .map(|entry| entry.now.clone())
        };
        assert_eq!(
            dest(&media.join("ABC.jpg")),
            Some(
                new_root
                    .join("+260971234567/Family/2026-12-15/Download/260971234567")
                    .join("WhatsApp Photo ABC.jpg")
            )
        );
        assert_eq!(
            dest(&media.join("DEF.jpg")),
            Some(
                new_root
                    .join("+260971234567/Family/2026-12-15/Sent/+260971234567")
                    .join("WhatsApp Photo DEF.jpg")
            )
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
