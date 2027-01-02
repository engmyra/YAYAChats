use super::*;
use crate::{AccountId, accounts, add_account};

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("make folder");
    }
    fs::write(path, text).expect("write file");
}

/// An account's folder as a linked account leaves it: stores and
/// their sidecars and backups, settings, avatar and media cache,
/// and the downloaded files among them.
fn fill_account(dir: &Path) {
    for name in ALWAYS_DELETED {
        // The done files are log-out state, not account data:
        // writing them here would make every deletion below take
        // the relink path and spare the stores it must delete.
        // The relink tests write them themselves.
        if *name == LOGGED_OUT_MESSAGES_CLEARED || *name == LOGGED_OUT_CHATS_CLEARED {
            continue;
        }
        if *name == "avatars" || *name == "drafts" {
            write(&dir.join(name).join("me.jpg"), "avatar");
        } else {
            write(&dir.join(name), "data");
        }
    }
    for name in [
        "messages.db-wal",
        "messages.db-shm",
        "messages.db-journal",
        "messages.db.bak",
        "messages.db.bak-20260101-120000",
        "messages.db.restore-aside",
        "messages.db.key",
        "messages.db.encrypted.tmp",
        "chats.db.bak-20260101-120000",
        "session.db-wal",
    ] {
        write(&dir.join(name), "sidecar");
    }
    // Downloads in the account's own folder, and the cache among
    // them.
    write(&dir.join("media").join("3EB0-photo.jpg"), "download");
    write(
        &dir.join("media")
            .join("channels")
            .join("News")
            .join("post.jpg"),
        "channel download",
    );
    write(
        &dir.join("media")
            .join("status-saved")
            .join("Ana")
            .join("Status")
            .join("kept.jpg"),
        "saved status",
    );
    write(&dir.join("recordings").join("Ana").join("call.wav"), "call");
    write(&dir.join("media").join("thumbs").join("small.jpg"), "thumb");
    write(
        &dir.join("media").join("youtube").join("preview.jpg"),
        "preview",
    );
    write(&dir.join("media").join("maps").join("tile.png"), "tile");
    write(
        &dir.join("media").join("status").join("today.jpg"),
        "status",
    );
    write(&dir.join("media").join("3EB0-poster.jpg"), "poster");
    write(&dir.join("media").join("half.jpg.part"), "partial");
}

/// What the first account shares the data folder with, and must
/// never take with it.
fn fill_shared(root: &Path) {
    for name in [
        "themes.conf",
        "lock.conf",
        "focus.conf",
        "layout.conf",
        "tray.conf",
        "autodownload.conf",
        "backup.conf",
        "azkar.txt",
        "mcp.conf",
        "extras.conf",
        "data-folder.txt",
        "natizap.lock",
        "natizap.port",
    ] {
        write(&root.join(name), "shared");
    }
    for name in [
        "themes",
        "models",
        "dictionaries",
        "icons",
        "updates",
        "accounts",
    ] {
        write(&root.join(name).join("kept"), "shared");
    }
}

fn assert_shared(root: &Path) {
    for name in [
        "themes.conf",
        "lock.conf",
        "models",
        "themes",
        "accounts",
    ] {
        assert!(root.join(name).exists(), "{name} stays");
    }
}

fn assert_account_data_gone(dir: &Path) {
    for name in [
        "session.db",
        "messages.db",
        "messages.db-wal",
        "messages.db.bak",
        "messages.db.bak-20260101-120000",
        "chats.db",
        "chats.db.bak-20260101-120000",
        "labels.conf",
        "account.conf",
        "avatars",
        "drafts",
        "messages.db.restore-aside",
        "messages.db.key",
        "messages.db.encrypted.tmp",
        "logged-out",
    ] {
        assert!(!dir.join(name).exists(), "{name} is deleted");
    }
    // `conversation.conf` is trimmed, not always deleted:
    // keeping the media keeps its folder-choice lines (and the
    // storage-mode lines either way), so the file may stand
    // holding only those. Every other setting in it is gone.
    if let Ok(conf) = fs::read_to_string(dir.join("conversation.conf")) {
        for line in conf.lines() {
            assert!(
                line.starts_with("media_copies=")
                    || line.starts_with("media_folder_chosen=")
                    || line.starts_with("media_storage=")
                    || line.starts_with("media_cache="),
                "conversation.conf setting is deleted: {line}"
            );
        }
    }
    for cache in ["thumbs", "maps", "status", "youtube"] {
        assert!(
            !dir.join("media").join(cache).exists(),
            "media/{cache} is deleted"
        );
    }
    assert!(!dir.join("media").join("3EB0-poster.jpg").exists());
}

fn assert_downloads_kept(dir: &Path) {
    assert!(dir.join("media").join("3EB0-photo.jpg").exists());
    assert!(
        dir.join("media")
            .join("channels")
            .join("News")
            .join("post.jpg")
            .exists()
    );
    assert!(
        dir.join("media")
            .join("status-saved")
            .join("Ana")
            .join("Status")
            .join("kept.jpg")
            .exists()
    );
    assert!(dir.join("recordings").join("Ana").join("call.wav").exists());
}

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("natizap-accounts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("make root");
    root
}

#[test]
fn keeping_downloads_is_the_default_and_spares_them_everywhere() -> Result<(), AccountError> {
    let root = root("logout-keep");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    write(&chosen.join("+222").join("Ana").join("photo.jpg"), "other");
    let first = accounts(&root).remove(0);
    let second = add_account(&root, std::slice::from_ref(&first))?;
    fill_account(&first.path);
    fill_account(&second.path);
    fill_shared(&root);

    // No mark, no deletion: a phone unlink alone (which leaves no
    // mark) keeps every store for a same-account relink.
    assert_eq!(accounts(&root).len(), 2);
    assert!(first.path.join("messages.db").exists());

    // Explicit log out, downloads kept (the default), then linking
    // again in the same run calls the whole deletion off.
    let keep = LogOutChoice {
        delete_downloads: false,
        download_folders: vec![chosen.clone()],
        account_folders: vec!["+111".into()],
        ..LogOutChoice::default()
    };
    mark_logged_out(&first, &keep)?;
    clear_logged_out(&first);
    assert_eq!(accounts(&root).len(), 2);
    assert!(first.path.join("messages.db").exists());
    assert_downloads_kept(&first.path);

    // The same log out, not called off: at the next start the
    // account's data and cache go, the downloads stay in the
    // account's folder and in the chosen folder, and the shared
    // files and the other account stay whole.
    mark_logged_out(&first, &keep)?;
    let left = accounts(&root);
    assert_eq!(left.len(), 2);
    assert_account_data_gone(&first.path);
    assert_downloads_kept(&first.path);
    assert!(chosen.join("+111").join("Ana").join("photo.jpg").exists());
    assert!(second.path.join("messages.db").exists());
    assert_shared(&root);

    // An account added after the first, logged out keeping its
    // downloads: its folder stays as a fresh slot holding them.
    mark_logged_out(
        &second,
        &LogOutChoice {
            download_folders: vec![chosen.clone()],
            account_folders: vec!["+222".into()],
            ..LogOutChoice::default()
        },
    )?;
    let left = accounts(&root);
    assert_eq!(left.len(), 2);
    assert_account_data_gone(&second.path);
    assert_downloads_kept(&second.path);
    assert!(chosen.join("+222").join("Ana").join("photo.jpg").exists());
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn deleting_at_log_out_is_immediate_and_keeps_the_media_choice() -> Result<(), AccountError> {
    let root = root("logout-now");
    let first = accounts(&root).remove(0);
    let second = add_account(&root, std::slice::from_ref(&first))?;
    fill_account(&first.path);
    fill_account(&second.path);
    fill_shared(&root);
    // The media-folder choice is not private settings: it stays,
    // every other line of the file goes with the account.
    write(
        &first.path.join("conversation.conf"),
        "media_copies=D:\\WA-Data\nmedia_folder_chosen=yes\nsecret_setting=1\n",
    );

    // Log out keeping the downloads: the deletion happens now,
    // not at a later start — marker consumed, privacy files
    // gone, downloads and shared files and the other account
    // whole.
    // Keep-media on: the index in the download root stays.
    let chosen = root.join("chosen-downloads");
    write(
        &chosen.join("yayachats-media-index.json"),
        "{\"message_id\":\"1\",\"path\":\"+111/Ana/photo.jpg\",\"caption\":\"hi\"}\n",
    );
    mark_logged_out(
        &first,
        &LogOutChoice {
            download_folders: vec![chosen.clone()],
            account_folders: vec!["+111".into()],
            ..LogOutChoice::default()
        },
    )?;
    assert!(delete_logged_out_now(&first, true));
    assert!(
        chosen.join("yayachats-media-index.json").exists(),
        "keep-media on keeps the index"
    );
    assert!(!first.path.join(LOGGED_OUT).exists());
    for name in [
        "session.db",
        "messages.db",
        "chats.db",
        "account.conf",
        "avatars",
    ] {
        assert!(
            !first.path.join(name).exists(),
            "{name} is deleted at log out"
        );
    }
    let conf = fs::read_to_string(first.path.join("conversation.conf")).expect("read conf");
    assert!(conf.contains("media_copies="), "media choice stays: {conf}");
    assert!(!conf.contains("secret_setting"), "settings go: {conf}");
    assert_downloads_kept(&first.path);
    assert!(second.path.join("messages.db").exists());
    assert_shared(&root);
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn keep_media_off_prunes_only_this_accounts_index_lines() -> Result<(), AccountError> {
    let root = root("logout-index");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    write(&chosen.join("+222").join("Ana").join("photo.jpg"), "other");
    write(
        &chosen.join("yayachats-media-index.json"),
        "{\"message_id\":\"1\",\"path\":\"+111/Ana/photo.jpg\",\"caption\":\"mine\"}\n\
         {\"message_id\":\"2\",\"path\":\"+222/Ana/photo.jpg\",\"caption\":\"other\"}\n",
    );
    let first = accounts(&root).remove(0);
    fill_account(&first.path);
    let choice = LogOutChoice {
        delete_downloads: true,
        download_folders: vec![chosen.clone()],
        account_folders: vec!["+111".into()],
        ..LogOutChoice::default()
    };
    mark_logged_out(&first, &choice)?;
    delete_downloads_now(&first, &choice);
    assert!(!chosen.join("+111").exists(), "own downloads go");
    assert!(chosen.join("+222").join("Ana").join("photo.jpg").exists());
    let index = fs::read_to_string(chosen.join("yayachats-media-index.json")).expect("read index");
    assert!(!index.contains("+111"), "own index lines go: {index}");
    assert!(index.contains("+222"), "other lines stay: {index}");
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn remove_media_log_out_clears_the_folder_choice() -> Result<(), AccountError> {
    let root = root("logout-remove-choice");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    let first = accounts(&root).remove(0);
    fill_account(&first.path);
    write(
        &first.path.join("conversation.conf"),
        "media_copies=D:\\WA_Data\nmedia_folder_chosen=on\nmedia_storage=folders\nsecret_setting=1\n",
    );
    let choice = LogOutChoice {
        delete_downloads: true,
        download_folders: vec![chosen.clone()],
        account_folders: vec!["+111".into()],
        ..LogOutChoice::default()
    };
    mark_logged_out(&first, &choice)?;
    assert!(delete_logged_out_now(&first, true));
    assert!(!chosen.join("+111").exists(), "own downloads go");
    // The choice goes with the removed media, so the next
    // linking's media window preselects nothing; the storage
    // mode line is not a folder choice and stays.
    let conf = fs::read_to_string(first.path.join("conversation.conf")).expect("read conf");
    assert!(!conf.contains("media_copies="), "choice cleared: {conf}");
    assert!(
        !conf.contains("media_folder_chosen="),
        "choice cleared: {conf}"
    );
    assert!(conf.contains("media_storage="), "mode stays: {conf}");
    assert!(!conf.contains("secret_setting"), "settings go: {conf}");
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn temp_previews_are_cleaned_and_nothing_else() {
    let root = root("temp-previews");
    write(
        &root
            .join("yayachats-pdf")
            .join("1-abc-doc.pdf")
            .join("page-0-800.jpg"),
        "page",
    );
    write(&root.join("yayachats-pasted-20261220-120000.png"), "pasted");
    write(&root.join("yayachats-edited-20261220-120000.jpg"), "edited");
    write(
        &root.join("yayachats-draft-send-abc").join("photo.jpg"),
        "draft",
    );
    write(&root.join("someone-elses.txt"), "keep");
    clean_temp_previews_in(&root);
    for name in [
        "yayachats-pdf",
        "yayachats-pasted-20261220-120000.png",
        "yayachats-edited-20261220-120000.jpg",
        "yayachats-draft-send-abc",
    ] {
        assert!(!root.join(name).exists(), "{name} is deleted");
    }
    assert!(root.join("someone-elses.txt").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn relink_cleared_stores_consume_the_marker() -> Result<(), AccountError> {
    let root = root("logout-relinked");
    let first = accounts(&root).remove(0);
    fill_account(&first.path);
    mark_logged_out(&first, &LogOutChoice::default())?;
    // Linking again in the same run cleared both stores with no
    // `.bak` copy and left the done files: the next start must
    // not delete the new account's data, only marker and done.
    write(&first.path.join(LOGGED_OUT_MESSAGES_CLEARED), "");
    write(&first.path.join(LOGGED_OUT_CHATS_CLEARED), "");
    // The new account's media-folder choice stands in
    // conversation.conf among the old account's settings.
    write(
        &first.path.join("conversation.conf"),
        "typing=on\nmedia_copies=D:\\WA-Data\nmedia_folder_chosen=on\nrestore_done=on\n",
    );
    assert_eq!(accounts(&root).len(), 1);
    assert!(first.path.join("messages.db").exists());
    let conf = fs::read_to_string(first.path.join("conversation.conf")).expect("choice kept");
    assert!(conf.contains("media_copies=D:\\WA-Data"), "{conf}");
    assert!(conf.contains("media_folder_chosen=on"), "{conf}");
    assert!(!conf.contains("typing"), "{conf}");
    assert!(!conf.contains("restore_done"), "{conf}");
    assert!(first.path.join("chats.db").exists());
    assert!(first.path.join("session.db").exists());
    assert!(first.path.join("account.conf").exists());
    // Everything else the logged-out account owned goes too:
    // pairing cleared only messages and chats, so its settings
    // and small stores must not carry into the new account.
    for name in [
        "labels.conf",
        "crm.conf",
        "notifications.conf",
        "calls.conf",
        "stickers.db",
        "status.db",
        "calls.db",
        "calendar.db",
        "tasks.db",
        "channels.db",
        "channels.conf",
        "communities.db",
        "avatars",
        "drafts",
        "messages.db.bak-20260101-120000",
    ] {
        assert!(!first.path.join(name).exists(), "{name} goes");
    }
    // Downloads kept by choice stay; the media cache goes.
    assert!(first.path.join("media").join("3EB0-photo.jpg").exists());
    assert!(!first.path.join("media").join("thumbs").exists());
    assert!(!first.path.join(LOGGED_OUT).exists());
    assert!(!first.path.join(LOGGED_OUT_MESSAGES_CLEARED).exists());
    assert!(!first.path.join(LOGGED_OUT_CHATS_CLEARED).exists());
    // A fresh log out removes stale done files first, so it is
    // never excused by the earlier one.
    write(&first.path.join(LOGGED_OUT_MESSAGES_CLEARED), "");
    write(&first.path.join(LOGGED_OUT_CHATS_CLEARED), "");
    mark_logged_out(&first, &LogOutChoice::default())?;
    assert!(!first.path.join(LOGGED_OUT_MESSAGES_CLEARED).exists());
    assert_eq!(accounts(&root).len(), 1);
    assert!(!first.path.join("messages.db").exists());
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn relink_cleared_stores_still_delete_the_downloads_asked_to_go() -> Result<(), AccountError> {
    let root = root("logout-relinked-delete");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    write(&chosen.join("+222").join("Ana").join("photo.jpg"), "other");
    write(&chosen.join("keep.txt"), "the user's own");
    let first = accounts(&root).remove(0);
    let second = add_account(&root, std::slice::from_ref(&first))?;
    fill_account(&first.path);
    fill_account(&second.path);
    fill_shared(&root);

    // Keep-media off, then linking again in the same run cleared
    // both stores and left the done files. The new account's
    // stores stay, but the downloads the log out asked to go are
    // still deleted at the next start — only this account's own
    // folders, internal and external.
    mark_logged_out(
        &first,
        &LogOutChoice {
            delete_downloads: true,
            download_folders: vec![chosen.clone()],
            account_folders: vec!["+111".into()],
            ..LogOutChoice::default()
        },
    )?;
    write(&first.path.join(LOGGED_OUT_MESSAGES_CLEARED), "");
    write(&first.path.join(LOGGED_OUT_CHATS_CLEARED), "");
    assert_eq!(accounts(&root).len(), 2);
    assert!(
        first.path.join("messages.db").exists(),
        "the new account's store stays"
    );
    assert!(!first.path.join("media").exists(), "its media goes");
    assert!(!first.path.join("recordings").exists());
    assert!(!chosen.join("+111").exists(), "its downloads go");
    assert!(chosen.join("+222").join("Ana").join("photo.jpg").exists());
    assert!(chosen.join("keep.txt").exists());
    assert!(second.path.join("messages.db").exists());
    assert_downloads_kept(&second.path);
    assert!(!first.path.join(LOGGED_OUT).exists());
    assert_shared(&root);

    // The same for an account added after the first: its folder
    // and stores stay for the relink, its downloads go.
    mark_logged_out(
        &second,
        &LogOutChoice {
            delete_downloads: true,
            download_folders: vec![chosen.clone()],
            account_folders: vec!["+222".into()],
            ..LogOutChoice::default()
        },
    )?;
    write(&second.path.join(LOGGED_OUT_MESSAGES_CLEARED), "");
    write(&second.path.join(LOGGED_OUT_CHATS_CLEARED), "");
    assert_eq!(accounts(&root).len(), 2);
    assert!(second.path.join("messages.db").exists());
    assert!(!second.path.join("media").exists());
    assert!(!chosen.join("+222").exists());
    assert!(chosen.join("keep.txt").exists());
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn deleting_downloads_at_log_out_spares_the_relinks_new_ones() -> Result<(), AccountError> {
    let root = root("logout-delete-now");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    write(&chosen.join("+222").join("Ana").join("photo.jpg"), "other");
    let first = accounts(&root).remove(0);
    fill_account(&first.path);
    fill_shared(&root);

    // Keep-media off deletes as the log out happens, scoped to
    // this account, and the marker then says they already went.
    let delete = LogOutChoice {
        delete_downloads: true,
        download_folders: vec![chosen.clone()],
        account_folders: vec!["+111".into()],
        ..LogOutChoice::default()
    };
    mark_logged_out(&first, &delete)?;
    delete_downloads_now(&first, &delete);
    assert!(!first.path.join("media").exists());
    assert!(!first.path.join("recordings").exists());
    assert!(!chosen.join("+111").exists());
    assert!(chosen.join("+222").join("Ana").join("photo.jpg").exists());
    assert!(first.path.join("messages.db").exists(), "stores untouched");
    let marker = fs::read_to_string(first.path.join(LOGGED_OUT)).expect("read marker");
    assert!(marker.contains("downloads_deleted=yes"), "{marker}");
    assert_eq!(
        LogOutChoice::parse(&marker),
        LogOutChoice {
            downloads_deleted: true,
            ..delete.clone()
        }
    );

    // Linking again in the same run downloads into the same
    // folders: the next start must not take the new account's
    // files, only consume marker and done files.
    write(&chosen.join("+111").join("Ana").join("new.jpg"), "new");
    write(&first.path.join("media").join("new.jpg"), "new");
    write(&first.path.join(LOGGED_OUT_MESSAGES_CLEARED), "");
    write(&first.path.join(LOGGED_OUT_CHATS_CLEARED), "");
    assert_eq!(accounts(&root).len(), 1);
    assert!(chosen.join("+111").join("Ana").join("new.jpg").exists());
    assert!(first.path.join("media").join("new.jpg").exists());
    assert!(first.path.join("messages.db").exists());
    assert!(!first.path.join(LOGGED_OUT).exists());
    assert_shared(&root);
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn deleting_downloads_takes_only_this_accounts() -> Result<(), AccountError> {
    let root = root("logout-delete");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("Ana").join("photo.jpg"), "mine");
    write(
        &chosen.join("+111").join("Ana").join("call.wav"),
        "recording",
    );
    write(&chosen.join("+222").join("Ana").join("photo.jpg"), "other");
    // The same account under its name, and in the default root.
    write(
        &chosen.join("Mahmoud").join("Ana").join("photo.jpg"),
        "named",
    );
    let default_root = root.join("Downloads").join("YAYAChats");
    write(
        &default_root.join("Mahmoud").join("Ana").join("photo.jpg"),
        "default",
    );
    write(
        &default_root.join("+222").join("Ana").join("photo.jpg"),
        "other default",
    );
    write(&chosen.join("Ana").join("old.jpg"), "before accounts");
    write(&chosen.join("keep.txt"), "the user's own");
    let first = accounts(&root).remove(0);
    let second = add_account(&root, std::slice::from_ref(&first))?;
    fill_account(&first.path);
    fill_account(&second.path);
    fill_shared(&root);

    // The choice is written in the marker, so it survives the
    // restart it is honoured at.
    let delete = LogOutChoice {
        delete_downloads: true,
        download_folders: vec![chosen.clone(), default_root.clone()],
        account_folders: vec!["Mahmoud".into(), "+111".into()],
        ..LogOutChoice::default()
    };
    mark_logged_out(&first, &delete)?;
    let marker = fs::read_to_string(first.path.join(LOGGED_OUT)).expect("read marker");
    assert!(marker.contains("delete_downloads=yes"), "{marker}");
    assert_eq!(LogOutChoice::parse(&marker), delete);

    let left = accounts(&root);
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].id, AccountId::FIRST);
    assert_account_data_gone(&first.path);
    assert!(!first.path.join("media").exists());
    assert!(!first.path.join("recordings").exists());
    assert!(!chosen.join("+111").exists(), "its downloads go");
    assert!(!chosen.join("Mahmoud").exists(), "its named folder goes");
    assert!(
        !default_root.join("Mahmoud").exists(),
        "its default-root folder goes"
    );
    assert!(
        default_root
            .join("+222")
            .join("Ana")
            .join("photo.jpg")
            .exists(),
        "the other account's default-root downloads stay"
    );
    assert!(chosen.join("+222").join("Ana").join("photo.jpg").exists());
    assert!(chosen.join("Ana").join("old.jpg").exists());
    assert!(chosen.join("keep.txt").exists());
    assert!(second.path.join("messages.db").exists());
    assert_shared(&root);

    // The second account, downloads and all: its folder goes
    // whole, and only its folder in the chosen folder with it.
    mark_logged_out(
        &second,
        &LogOutChoice {
            delete_downloads: true,
            download_folders: vec![chosen.clone()],
            account_folders: vec!["+222".into()],
            ..LogOutChoice::default()
        },
    )?;
    let left = accounts(&root);
    assert_eq!(left.len(), 1);
    assert!(!second.path.exists());
    assert!(!chosen.join("+222").exists());
    assert!(chosen.join("keep.txt").exists());
    assert_shared(&root);
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn an_empty_marker_and_an_unknown_number_keep_the_external_downloads() -> Result<(), AccountError> {
    let root = root("logout-legacy");
    let chosen = root.join("chosen-downloads");
    write(&chosen.join("+111").join("photo.jpg"), "mine");
    let first = accounts(&root).remove(0);
    fill_account(&first.path);
    // The chosen folder is in the chat settings, as a marker from
    // before the choice existed would leave it to be found.
    write(
        &first.path.join("conversation.conf"),
        &format!("media_copies={}\n", chosen.display()),
    );
    write(&first.path.join(LOGGED_OUT), "");
    accounts(&root);
    assert_account_data_gone(&first.path);
    // An empty marker keeps the downloads (the default), so it
    // keeps the folder choice that finds them too:
    // `conversation.conf` stands trimmed to that one line.
    let conf = fs::read_to_string(first.path.join("conversation.conf")).expect("choice kept");
    assert_eq!(conf, format!("media_copies={}\n", chosen.display()));
    assert_downloads_kept(&first.path);
    assert!(chosen.join("+111").join("photo.jpg").exists());

    // Asked to delete, but the number was never known: the
    // internal downloads go, the external folder is not guessed
    // at, and the marker does not stay to try again forever.
    fill_account(&first.path);
    write(
        &first.path.join("conversation.conf"),
        &format!("media_copies={}\n", chosen.display()),
    );
    mark_logged_out(
        &first,
        &LogOutChoice {
            delete_downloads: true,
            download_folders: vec![chosen.clone()],
            account_folders: Vec::new(),
            ..LogOutChoice::default()
        },
    )?;
    accounts(&root);
    assert!(!first.path.join("media").exists());
    // Deleting the downloads clears the folder choice with
    // them; with no kept line left, the file itself goes.
    assert!(
        !first.path.join("conversation.conf").exists(),
        "choice cleared with the downloads"
    );
    assert!(!first.path.join(LOGGED_OUT).exists());
    assert!(chosen.join("+111").join("photo.jpg").exists());
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn sidecars_and_backups_go_with_their_database_and_nothing_else_does() {
    for name in [
        "messages.db",
        "messages.db-wal",
        "messages.db-shm",
        "messages.db-journal",
        "messages.db.bak",
        "messages.db.bak-20260101-120000",
        "messages.db.restore-aside",
        "messages.db.key",
        "messages.db.encrypted.tmp",
        "session.db-wal",
        "avatars",
        "drafts",
        "cloud.conf",
        "learned-words.txt",
        "spelling.txt",
        "yayachats.log",
        "yayachats.log.1",
        "chats.db.bak-20261220-003348",
    ] {
        assert!(account_owns(name, false), "{name}");
    }
    for name in [
        "themes.conf",
        "models",
        "dictionaries",
        "backup.conf",
        "azkar.txt",
        "accounts",
        "messages2.db",
        "messages.db.bakery",
        "messages.db.restore-aside2",
        "media",
        "recordings",
    ] {
        assert!(!account_owns(name, false), "{name} kept");
    }
    assert!(account_owns("media", true));
    assert!(account_owns("recordings", true));
}

/// Every store, settings file and folder name in the codebase is
/// classified: the account's own (deleted on log out, downloads
/// following the choice), the app's shared own (kept), a folder
/// inside one of those, or no part of the data folder at all. A
/// new account-owned file added anywhere fails here until it is
/// put in `ALWAYS_DELETED` or `DOWNLOADS`, so it cannot survive a
/// log out unnoticed.
#[test]
fn every_store_conf_and_folder_in_the_codebase_is_classified() {
    // The app's own, shared by every account: kept on log out.
    const SHARED: &[&str] = &[
        "themes.conf",
        "themes",
        "models",
        "dictionaries",
        "icons",
        "updates",
        "lock.conf",
        "focus.conf",
        "layout.conf",
        "tray.conf",
        "autodownload.conf",
        "backup.conf",
        "mcp.conf",
        "extras.conf",
        "azkar.txt",
        "data-folder.txt",
        "natizap.lock",
        "natizap.port",
        "accounts",
        "restore.partial",
        "restore.pending",
        "natizap-backup",
        // Data-folder move/merge markers and the return marker:
        // the app's own, whichever account is linked.
        ".data-folder-renamed",
        "return-to-default-data.txt",
        ".settings-merged",
        ".channels-merged",
        // Updater choices and the bundled azan recording, written
        // beside the shared settings.
        "update.conf",
        "azan-default.mp3",
        // Cloud upload session and staging: the app's own, cleared
        // with the sign-ins when no linked account remains (see
        // `clear_cloud_sign_ins`), never one account's to delete
        // while another stays linked.
        "cloud-upload.conf",
        "cloud-staging",
    ];
    // Inside a folder already classified: the media cache and
    // downloads' own folders, and the translation models'.
    const INSIDE: &[&str] = &[
        "thumbs",
        "maps",
        "tiles",
        "status",
        "status-saved",
        "channels",
        "stickers",
        "translation",
        // Link-preview thumbnails inside `media/`, deleted with
        // the media cache (see `MEDIA_CACHE`).
        "youtube",
    ];
    // No part of the data folder: tests, exports, the system, and
    // names inside folders the user chose.
    const ELSEWHERE: &[&str] = &[
        ".natizap.desktop.part",
        "2",
        "abc-sound.m4a",
        "abc.webp",
        "already-gone.jpg",
        "backup.db",
        "draft-2",
        "draft-3",
        "missing.db",
        "missing.webp",
        "one.jpg",
        "photo-poster.jpg",
        "photo.jpg",
        "restored.db",
        // A database's restore-aside copy: deleted with its
        // database by `account_owns`, not a name of its own.
        "messages.db.restore-aside",
        "two.jpg",
        "a",
        "b",
        "old",
        "new",
        "applications",
        "index",
        "name",
        "natizap",
        "install-kind",
        "natizap-outbox",
        "natizap-poster-test",
        "natizap-posters-on-sight",
        "natizap-profile-files",
        "a.jpg",
        "bad.zip",
        "chat.html",
        "chat.txt",
        "clip-poster.jpg",
        "clip.mp4",
        "gone.jpg",
        "mine.toml",
        "missing.jpg",
        "missing.mp4",
        "model.safetensors",
        "natizap-crm-test.conf",
        "natizap-record-test.ogg",
        "natizap.desktop",
        "natizap.part",
        "natizap.tar.gz",
        "one.natizap-backup",
        "pytorch_model.bin",
        "scan.png",
        "settings.zip",
        "shot.png",
        "square.jpg",
        "square.pdf",
        "tall.png",
        "unins000.exe",
        "wave.gif",
        "yayachats.png",
        "messages.db-wal",
        // Test fixtures, download-root and export names, temp
        // previews and build output: no part of the data folder.
        // (`yayachats-media-index.json` and `fuel-groups.json`
        // live in the download root; `chat.json` is an export;
        // `yayachats-pdf` is in the system temp folder.)
        "sub",
        "source",
        "a.bin",
        "b.bin",
        "c.bin",
        "cut.webp",
        "whole.webp",
        "empty.mp4",
        "full.mp4",
        "gone.mp4",
        "src",
        "clip.m4a",
        "empty.eml",
        "big.zip",
        "pole.jpg",
        "2026-12-14",
        "2026-12-16",
        "2026-12-18",
        "other.jpg",
        "shared.jpg",
        "own.jpg",
        "b.jpg",
        "c.jpg",
        "old.jpg",
        "loose.pdf",
        "squares.pdf",
        "notes.pdf",
        "gone.pdf",
        "kept.pdf",
        "plan.pdf",
        "kept.jpg",
        "other.xls",
        "kept.xls",
        "notes.md",
        "notes.txt",
        "fake.docx",
        "fuel-groups.json",
        "chat.json",
        "yayachats-pdf",
        "chat",
        "sent",
        "chosen",
        "nested",
        "old-downloads",
        "blocker",
        "0",
        "yayachats-open",
        "winbox.exe",
        "winbox.exe.blocked",
        "yayachats-labels-reorder-test.conf",
        "call-message.ogg",
        "cloud.conf.partial",
        "half.partial",
        "waiting.yayachats-backup",
        "done.yayachats-backup",
        "yayachats-full-x.yayachats-backup",
        "one.yayachats-backup",
        "natizap-settings-x.natizap-backup",
        "yayachats-media-index.json",
    ];
    let classified = |name: &str| {
        // The log-out marker itself: consumed by the deletion it
        // asks for, never a file that survives it.
        name == LOGGED_OUT
            || account_owns(name, false)
            || ALWAYS_DELETED.contains(&name)
            || DOWNLOADS.contains(&name)
            || SHARED.contains(&name)
            || INSIDE.contains(&name)
            || ELSEWHERE.contains(&name)
    };
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = Vec::new();
    collect_sources(&crates, &mut sources);
    assert!(!sources.is_empty(), "the guard found no sources to scan");
    let mut seen = std::collections::BTreeSet::new();
    let mut unclassified = Vec::new();
    for source in &sources {
        let Ok(text) = fs::read_to_string(source) else {
            continue;
        };
        for name in literal_names(&text) {
            if seen.insert(name.clone()) && !classified(&name) {
                unclassified.push(name);
            }
        }
    }
    // The scan is not vacuous: it finds the stores it guards.
    for name in ["messages.db", "session.db", "media", "themes.conf"] {
        assert!(seen.contains(name), "the guard never saw {name}");
    }
    assert!(
        unclassified.is_empty(),
        "unclassified data-folder names {unclassified:?}: put each in \
         ALWAYS_DELETED or DOWNLOADS in logout.rs if an account owns it, \
         or in this test's SHARED, INSIDE or ELSEWHERE list if it does not"
    );
}

fn collect_sources(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in read_entries(dir) {
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, into);
        } else if path.extension().is_some_and(|kind| kind == "rs")
            // This file's own fixtures are not data-folder names.
            && !(path.file_name().is_some_and(|name| name == "tests.rs")
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == "logout"))
        {
            into.push(path);
        }
    }
}

/// The names a source file gives folders and files: every
/// `join("…")` and `with_file_name("…")`, and every plain
/// `"….db"` or `"….conf"` literal, wherever a store or settings
/// file is named.
fn literal_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for marker in ["join(\"", "with_file_name(\""] {
        for rest in text.split(marker).skip(1) {
            if let Some(end) = rest.find('"') {
                let name = &rest[..end];
                if !name.is_empty()
                    && name.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b)
                    })
                {
                    names.push(name.to_owned());
                }
            }
        }
    }
    for literal in text.split('"').skip(1).step_by(2) {
        let stem = literal
            .strip_suffix(".db")
            .or_else(|| literal.strip_suffix(".conf"));
        if let Some(stem) = stem
            && !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
        {
            names.push(literal.to_owned());
        }
    }
    names
}
