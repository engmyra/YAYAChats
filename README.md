<p align="center">
  <img src="brand/yayachats-icon.svg" alt="YAYAChats" width="160">
</p>

<h1 align="center">YAYAChats</h1>

<p align="center">
  A native, fast desktop WhatsApp client for Windows — with proper Arabic/RTL
  message display, organised downloads, labels, scheduled messages, floating
  call window and encrypted cloud backup.
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-2ea44f"></a>
  <img alt="Platform: Windows" src="https://img.shields.io/badge/platform-Windows-1a1d22">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-1a1d22">
</p>

> **YAYAChats is a modified fork of
> [natizap](https://github.com/Murilinho145SG/natizap)** by Murilinho145SG,
> written in Rust with [GPUI](https://gpui.rs), the GPU-accelerated UI
> framework behind Zed. Original copyright and licence notices are kept.
> YAYAChats is not affiliated with, endorsed by, or connected to WhatsApp
> or Meta.

It links to your phone as a companion device, exactly like WhatsApp Web, and
speaks the WhatsApp multi-device protocol directly. Messages stay
end-to-end encrypted; your keys, history and downloads live on your own
computer. There is no browser inside, so it starts instantly and uses a
fraction of the memory of WhatsApp Web or the official Windows app.

<!-- Screenshots: replace these placeholders with real captures.
<p align="center">
  <img src="docs/screenshots/hero.png" alt="YAYAChats main window" width="100%">
  <br><sub>Main window — chat list, conversation and media.</sub>
</p>
<p align="center">
  <img src="docs/screenshots/arabic.png" alt="Arabic RTL messages" width="88%">
  <br><sub>Arabic messages with correct right-to-left display.</sub>
</p>
<p align="center">
  <img src="docs/screenshots/backup.png" alt="Backup settings" width="88%">
  <br><sub>Full and Settings backup, with progress and resume.</sub>
</p>
<p align="center">
  <img src="docs/screenshots/floating-call.png" alt="Floating call window" width="60%">
  <br><sub>Floating call window while the main window is minimised.</sub>
</p>
-->

## Features

### Arabic / RTL

- Arabic messages display right-to-left with correct letter order and
  shaping (Noto Sans Arabic), in bubbles, chat-list previews, quoted
  replies, link cards and picture captions.
- Bubble time and ticks flip with the text direction.
- Windows DirectWrite rendering fix so Arabic does not render reversed.
- Mixed Arabic/English messages keep each part in its own direction.
- Message translation (Arabic ↔ English) with auto-translate per chat,
  translation shown under the bubble, Show original and Copy translation.

### Accounts and chats

- QR linking as a companion device; chat list and history synced from the
  phone and cached locally, so it opens instantly, even offline.
  "Load earlier messages" for older history.
- Several accounts at once, all connected and notifying, with unread
  badges and Ctrl+1…9 switching; add account and log out from Profile /
  Settings. Log out deletes all account data except local downloads — it
  asks first whether downloads should go too.
- Tabs and split panes, active-tab frame, Esc closes the active tab,
  hide-chat-list option, start-with-no-chat option.
- Chat search by name or phone number, search inside a chat, unread /
  group / label filters, archive (with archived rail), pin, mute, block,
  clear, delete, snooze (1 hour / tonight / tomorrow / custom).
- Contact picker with search by name or number, number shown, and
  multi-select.
- Drafts auto-save per chat (text, image and caption), lift the chat in
  the list like a sent message until cleared or sent, and restore when
  you return; no manual Save button. At most 3 staged-file drafts per
  chat: saving a 4th removes the oldest automatically.

### Messages

- Send text, photos, videos, documents, voice notes, stickers (including
  stickers with sound), locations, contacts and polls; paste a screenshot
  straight into a chat, drag files in to send, composer Paste as plain
  text / Paste image / Insert image.
- Replies (including double-click a bubble or the empty space beside it
  to reply), reactions, forwarding with caption edit/remove/add,
  starring, editing, deleting, bulk select (download all / forward /
  export / delete).
- **Tasks:** right-click a message → Add to Tasks, or add one in the
  Tasks place (Alt+7) — assignee, due time with reminder, priority,
  open/doing/done status, checklist inside each task, open/overdue/
  high/done filters, and a link back to the chat it came from.
- Message reminders with custom date/time (calendar + time picker),
  scheduled messages with a manager window and daily/weekly/monthly
  repeat, smart reply chips, spell checking.
- Voice notes with waveform and playback speed, local transcription
  (whisper, on your computer — audio never leaves it).
- View-once media, disappearing messages, link cards, quoted replies
  that jump to the original message.
- Export a chat as TXT, HTML (print to PDF from the browser) or ZIP,
  with date range.

### Labels, notes and group tools

- Coloured labels: create, edit, delete, assign from a submenu, dots in
  the chat list, label filter tabs with unread counts, and label sync
  both ways with the phone.
- CRM-style contact notes, tags and follow-ups per chat, shown from the
  chat header.
- Group tools: member list, copy phone numbers, export numbers to CSV,
  find inactive members, bulk add.

### Media and downloads

- Downloads are organised for you:
  `Downloads\YAYAChats\<account>\<contact or chat>\<date>\Download|Sent`
  (you can choose a different root folder; moving the data folder shows
  progress and resumes if the app is closed mid-transfer).
- Auto-download rules by type (photos, videos, documents, audio), age
  limits and size cap, per-chat and per-channel
  Default/Always/Never overrides; large files wait for your click, with
  a download queue page (pause / resume / retry / cancel) and a glass
  download button on media bubbles.
- Global **Media, links and docs** browser across all chats (and per
  chat): Media / Docs / Links / Starred / Recordings tabs, contact
  filters, Images/Videos filters, search, date range, multi-select,
  Download all (fetch from WhatsApp) / Save all (copy downloaded files
  to a folder you pick). Locked chats are excluded.
- Media right-click: Show in folder, Open file, Open with system player.
- Full photo viewer: zoom, next/previous with preload (neighbouring
  photos are ready before you press), reply, forward, share, save as,
  copy, show in folder; album Download/Save all.
- Built-in image editor (crop, draw, text, shapes, filters) with
  Back to editing, Forward, Share, Send, Save as, Copy, Undo/Redo.
- Storage manager with sizes, duplicates and cleanup.

### Calls — floating call window and call bubbles

- Voice and video calls, group calls, call bar that floats over the
  chats, camera/microphone/speaker choice, captions (CC), and a calls
  list with recordings.
- **Floating call window (call bubble):** when a call is answered and
  the main window is minimised or closed to the tray, a small
  always-on-top floating window stays on screen showing who is calling
  and how long, with mute, camera, speaker, record and hang-up
  controls. Drag it anywhere — where it rests is remembered — and click
  it to bring the main window back on the call's account. It closes by
  itself when the call ends or the main window returns.
- **Call bubbles in chats:** every call leaves a bubble in its chat
  (voice/video badge, direction, duration or how it ended); click the
  bubble to call back the same way.
- Call recording (both sides mixed, with consent notice) saved to your
  downloads and listed under Recordings; block calls from a contact.
  The owner can disable call recording and status saving for all
  users, and re-enable them, by editing `remote-switches.json` in
  this repository; copies pick the change up within five minutes.

### Status and channels

- Status viewer with progress, reactions and reply, favourite users,
  auto-download choice, and status saver (save status media to your
  downloads).
- Channels: follow, full-width posts, compact reactions, forward posts
  with added text, edit channel photos, X/Facebook link cards,
  download-policy menu on the channel name, no surprise auto-downloads,
  and the same media viewer as chats.

### Privacy and notifications

- Privacy blur per chat with panic shortcut Ctrl+Shift+H, lock chat,
  app lock, blocked contacts.
- Notifications with sender name (mentions show the name, not an ID),
  sound and box rules when the app is open, alert words, archived
  mention/reply notifications, do-not-disturb.
- Tray icon with minimise-to-tray / keep-running-after-close setting;
  the tray/taskbar icon pinning survives restarts.

### Backup and restore

Two separate, password-encrypted backups:

- **Full backup** — everything: all accounts, messages, chats, media,
  recordings, stickers, settings, labels, notes and schedules.
- **Settings backup** — settings, themes, labels, notes/tags, scheduled
  messages, reminders and rules only; no messages or media.

Each can go to a **local folder**, **Google Drive** or **OneDrive**
(after you connect, backups upload to *your own* account, sealed before
they leave the computer; the newest 2 of each kind are kept). Backup and download show
progress and support resume after interruption or restart.

Restore works **before linking**: install YAYAChats on the new PC, restore
the backup, enter the password, and the app restarts with your data and
shows the QR code automatically — scan it with your phone to relink.
WhatsApp login keys are deliberately never backed up, so a relink is
always required; your restored history, media and settings are already
there when you do.

### Appearance and more

- 21 built-in themes plus your own theme editor, glass/blur effects,
  custom title bar in the theme colour with its own minimise/maximise/
  close buttons, submenu flyouts.
- Settings search, per-account settings, update check against this fork
  (upstream updates are compared and cherry-picked, never overwriting
  YAYAChats changes).
- Diagnostics copy and a capped local log for troubleshooting.

## Installing (Windows)

1. Download the latest `windows-x86_64` build from this fork's
   [Actions](https://github.com/engmyra/natizap-arabic/actions) runs or
   Releases, and unzip it.
2. If an older YAYAChats/natizap is running, quit it from the tray (near
   the clock) first — the app is single-instance, so opening the new exe
   while the old one runs just shows the old app.
3. Run the exe. Windows SmartScreen may warn because the build is not
   code-signed: click **More info → Run anyway**.
4. Scan the QR code with WhatsApp on your phone
   (Settings → Linked devices → Link a device).

Your data lives in `%APPDATA%\YAYAChats`. Older versions kept it in
`%APPDATA%\natizap`; the first start of this version renames that
folder whole, so your login and history carry over — quit the old app
from the tray before the first run, and if the rename cannot happen
that start, the app keeps using the old folder and tries again next
start. Do not delete or move the folder by hand; use the
backup/restore features instead.

## Building from source

Requirements: Rust (stable), and on Windows the MSVC build tools.

```powershell
git clone https://github.com/engmyra/natizap-arabic.git
cd natizap-arabic
git checkout batch5-base
cargo build --release
```

The fork's GitHub Actions workflow builds a Windows-only
`windows-x86_64` artifact. Note for contributors: the whisper
transcription helper must be built with an SSE4.2 baseline
(`GGML_NATIVE=OFF`, AVX/AVX2/AVX512 off) or it crashes with
`0xc000001d` on CPUs without those instructions.

Upstream updates are merged in carefully and cherry-picked so the
YAYAChats modifications are never overwritten; the Windows-only CI
configuration is fork-only and is not part of any upstream pull request.

## Contributing

Issues and pull requests are welcome on this fork. For changes to the
upstream app itself, please also consider
[natizap](https://github.com/Murilinho145SG/natizap). Note that upstream
requires signing its CLA before contributions can be merged there.

## Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

Only Windows binaries built by GitHub Actions from tagged releases of this
repository are submitted for signing; locally built binaries are never signed.
Team roles: Author, Reviewer and Approver — engmyra (project maintainer).
Each signing request is manually approved by the Approver before release.
Release checksums (SHA256SUMS) are generated after code signing and signed
with the project's minisign release key for the in-app updater.

Privacy: YAYAChats is local-first and has no telemetry or ads. It connects to
WhatsApp as a companion device; optional Google Drive backup uses your own
Drive; optional football data comes from ESPN; remote switches and azkar text
are fetched from this GitHub repository. See the privacy policy linked from
this page.

## Licence and credit

YAYAChats is free software under the
**GNU Affero General Public License v3.0 or later** (AGPL-3.0-or-later),
the same licence as natizap. See [LICENSE](LICENSE). If you distribute a
modified version, you must make its source available under the same
licence, keep the original copyright and licence notices, and mark your
changes.

Credit: [natizap](https://github.com/Murilinho145SG/natizap) by
Murilinho145SG and its contributors, [GPUI](https://gpui.rs) by Zed
Industries, and the whatsapp-rust protocol library. WhatsApp is a
trademark of Meta Platforms, Inc.; this project is an unofficial client
and is not affiliated with Meta.

Football (ESPN live events, unofficial, no key) and prayer times (calculated locally, no API) are rail places in `natizap-extras`; `remote-switches.json` keys `football`/`prayer` false hide each whole and stop polling/reminders, like `recording`.
