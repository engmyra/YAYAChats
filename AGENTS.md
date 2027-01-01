# AGENTS.md

This fork is **YAYAChats**, modified from natizap (AGPL-3.0-or-later,
original copyright notices kept). Display name and brand icon are
YAYAChats (`brand/yayachats-icon.svg`) everywhere the system shows the
app: the rail mark, tray and splash draw `natizap-ui`'s `brand_icon` /
`app_icon`, the chat list heads itself YAYAChats with its first letter
in the brand icon's green, and on Windows the brand icon is embedded
in the executable
as resource 1 (`crates/natizap/natizap.rc`; the release workflow makes
`packaging/windows/yayachats.ico` from the brand PNG before Cargo runs,
never after). On Windows the installer lays the executable down as
`YAYAChats.exe` in `Programs\YAYAChats` (a fresh install; Inno reuses
the previous folder on upgrade and deletes the old `natizap.exe`, any
loose `.ico` files and the old `natizap` Start/desktop shortcuts there),
with YAYAChats in its version information; Start and desktop shortcuts
take their icon from the executable itself. The Windows AppUserModelID
is `YAYAChats` in both `set_app_identity` and the installer shortcuts
(the toast registration names the executable as its `IconUri`), and in
the patched `gpui_windows` the visible windows' class is
`YAYAChats::Window` (the hidden platform window's is
`YAYAChats::PlatformWindow`), not Zed's: an old taskbar pin made under
the `natizap` identity keeps the old icon until the user unpins and
re-pins once. Internal crate names, the Cargo binary name, the Linux
and macOS executable name, the Linux Wayland `app_id`, the data
directory is `YAYAChats` since fix60 — the first start renames an
existing `natizap` data folder whole (one rename on the same disk,
login and history untouched; an older copy still running from it, or
a rename that fails, keeps that start on the old folder and retries
the next, and a data-less `YAYAChats` folder in the way is set aside
as `YAYAChats.before-migration`, never deleted; stored media paths
naming the old folder are pointed at the new one once, before any
store opens, under a `.data-folder-renamed` marker) — and config
file names stay `natizap`'s. The old natizap icon files in `brand/`
are upstream's and are referenced nowhere. The name a new link
shows on the phone under Linked devices is `YAYAChats`
(`DEVICE_NAME` in `natizap-protocol`, sent in the device props at
pairing; a link made before the rename keeps the old name until
the account is relinked).

Rules for AI agents and contributors working in this repository. They are
binding: follow them on every change, and update this file in the same commit
when a rule changes.

## Remote switches

`remote-switches.json` at the repository top is the owner's signal
to every YAYAChats copy: `recording` and `status_download`, true =
allowed, false = disabled for all users (lowercase, as JSON
writes them; the reader also forgives `False`/`TRUE`/`"off"`/`0`
and kin, because a capital `False` once failed strict JSON and
both features stayed allowed, silently). The app reads it from
GitHub at startup and every five minutes (`remote_switches` in
`natizap-ui`), keeps the last answer in the data folder, notes
each answer and failure in `yayachats.log`, and enforces it where
recording starts and where a status is saved. A switch off also
hides its surfaces, not only blocks them: recording off hides the
record button on every call view (a recording already going keeps
its stop button and badge, never silent), the Call recording
settings section and the media window's Recordings tab; status
download off hides the viewer's Save, the saver stars, menus,
gallery, settings page and the all-chats media window's Status
tab (status photos and videos live only in that tab, never in
its Media images/videos, and no status item shows anywhere in
the window while the switch is off). The recorded auto-answer message is
not call recording and stays.
Never rename the file, its keys, or the branch in its URL without
shipping that change first, or the signal stops reaching copies
already out.

## Remote azkar

`azkar.txt` at the repository top is the owner's azkar list for
every YAYAChats copy: one azkar per line, blank lines and `#`
comment lines ignored. The app reads it from GitHub at startup
and every thirty minutes (`remote_azkar` in `natizap-ui`), keeps
the last good list in the data folder, notes only the count in
`yayachats.log`, and shows the list in turn in the pill at the
window's top; with no good list yet, or GitHub unreachable, the
twelve azkar built into the app show instead. Never rename the
file or the branch in its URL without shipping that change
first, or the list stops reaching copies already out. While the
main window is minimized or behind another app, an azkar due
shows instead as a small floating pill over the desktop's corner
for its five seconds (a click dismisses it; it takes no focus,
and Do Not Disturb or the app lock keeps it down) — never both
pills at once, and restoring the window moves a showing azkar
back to the window's top. The floating pill is event-driven
only, reusing the pane's existing timer: no polling, and its
window exists only while an azkar shows away from the window.
A long azkar wraps inside both pills (the in-window pill takes
its full 460px width, the floating text shrinks with min_w_0);
never let the single line run past the pill and cut its ends.
The azan card likewise floats over
the desktop, taking no focus, while the main window is
minimized, hidden in the tray or behind another app, but away
from the window it shows minimized by itself, as the small pill
in the desktop's corner, never the full card centered over
another app; its chevron expands the full floating card, with
the same Silence, Open Prayer (bringing the window back) and
Dismiss, which stays until minimized, dismissed or the window
comes back. Never both cards at once, and restoring the window
moves a ringing azan back inside, full when the window itself
minimized it, still a pill when the user did. The card's
minimize button shrinks it to the same small pill (in the
window's corner, or the desktop's while floating) while the
sound keeps playing; the pill closes by itself when the sound
ends, and its chevron expands the card again.

## Language

English only, everywhere: code identifiers, comments, doc comments,
documentation, commit messages, branch names, log and error messages.

## Project overview

natizap is a native desktop WhatsApp client written in Rust with
[GPUI](https://gpui.rs/), the GPU-accelerated UI framework behind Zed.

**Why it exists:** WhatsApp Web and the official Windows client are slow,
memory-hungry and unreliable; only the mobile apps are good. natizap aims to
give the desktop the same quality: instant startup, smooth scrolling through
long chats, low memory use, and an interface that never makes the user wait.

**How it works:** natizap pairs with the user's phone as a linked device
(QR code or pairing code), exactly like WhatsApp Web, and speaks the
WhatsApp multi-device protocol directly. Messages stay end-to-end encrypted;
keys and history are stored locally on the user's machine.

**Scope: full feature parity.** natizap targets everything WhatsApp offers,
not a messaging-only subset: chats, groups, communities, channels, status,
media, stickers, polls, and **voice and video calls**, including group calls.
Calls are a flagship feature: the official desktop calls are poorly made, and
natizap must do them properly (low latency, stable audio/video, correct device
handling).

**Product principles** (use them to settle design decisions):

- **Performance is the feature.** Never block the UI thread; protocol, crypto,
  storage and media work run in the background. Large chat lists and message
  histories must render lazily and stay smooth.
- **Behave like the mobile app.** When in doubt, match how WhatsApp mobile
  behaves, not WhatsApp Web.
- **Local first.** What has been synced is readable offline and opens
  instantly from local storage.

**Caveat:** this is an unofficial client using a reverse-engineered protocol.
WhatsApp may change the protocol or restrict accounts that use unofficial
clients. Keep protocol code isolated so protocol changes land in one crate.

### Planned feature crates

Crates are created when their feature is implemented, not before. The
expected split, for orientation:

| Crate                      | Feature                                                    |
| -------------------------- | ---------------------------------------------------------- |
| `natizap-session`          | Device pairing (QR/code) and connection state.             |
| `natizap-chats`            | Chat list: ordering, unread counts, pin, archive, mute.    |
| `natizap-calls`            | Voice and video calls, 1:1 and group; audio/video devices. |
| `natizap-contacts`         | Contacts, profiles, presence, blocking.                    |
| `natizap-groups`           | Groups and communities: metadata and administration.       |
| `natizap-status`           | Status updates: view, post, privacy.                       |
| `natizap-channels`         | Channels: follow, read, react.                             |
| `natizap-notifications`    | Native desktop notifications.                              |

Each feature crate owns its GPUI views, logic and local cache together
(colocation); `natizap-ui` holds only components that several features
share. Local data lives in the platform's per-user data directory, one
file per owner (`session.db` for protocol keys, `chats.db` for the chat
list, `labels.conf` for the colored labels put on chats, synced with the phone's custom lists (the built-in lists stay the phone's; sync can be turned off in the settings' Labels page, and a failed send never undoes a local change, the failure shows in the Labels settings with the send button as retry, and a label counts as on the phone only once a send landed or the phone sent it back; eight labels in total at most — making a ninth is refused with a message, a set already past eight is kept and scrolls, and none can be made until deletions bring it below eight; a pill's right-click menu moves it left or right among the pills, the arrangement is kept in `labels.conf` and sent to the phone for labels it holds), `crm.conf` for the contact notes, tags and follow-ups kept here (a picked date, or a no-reply timer from my last outgoing message that their reply cancels; due ones ring through the `Notifier` and group in the chat list's Follow-ups filter), `messages.db` for messages, `notifications.conf` for notification
settings (a custom sound file may replace the built-in chime tones for messages and groups alike, falling back to the chosen tone when it cannot be read; whether a system notification shows a message's text or a photo's preview is chosen apart for contacts and for groups, and a chat hidden from its menu or the settings list shows neither even when its kind may, and the chats chosen in their profile to bubble new messages up over the desktop) and the alert words that notify even in muted and archived chats but never through a snooze, a locked chat or the app lock, `focus.conf` for Do Not Disturb (by hand, its schedule and the chats let through), `calls.conf` for the call settings (ringtone or a custom ringtone file in its place, falling back to the default tone when it cannot be read and ringing for the file's own length, the floating ringing box choice, the block-all-incoming-calls choice (turned down unseen, filed as missed), devices, volumes, the ringing card's place, the docked call's height, the floating one's width and the small floating call window's place, the floating ringing box's place, and whether an incoming one-to-one call is answered by itself with a recorded message — one of several custom audio files chosen (several at once) or recorded in the Calls settings, the kept list and the one played both in `calls.conf`, a recording kept as `call-message.ogg` beside it — played to the caller in the microphone's place, the microphone itself never heard, then hung up; with that automatic answering off, a ringing one-to-one call still offers a Reject with message button (ring card and floating box) that answers, plays the message and hangs up the same way, as long as a message file is chosen; group calls are never answered this way, and a message file that cannot be read leaves the call ringing as usual), `conversation.conf` for chat settings (the translation target, whether translation is online — Google's free service, message text leaving the computer, asked once before the first message goes and never for auto-translate before that agreement, a failed or blocked translation naming its reason under the message (rate-limited, refused, the online or local detail, no agreement yet, models not downloaded) instead of a bare failure — or by the local models, the chats set to auto-translate, and the smart-reply switch, its per-chat hides and the user's templates; kept translations live in `messages.db`), `themes.conf` for the chosen theme, language, glass and motion and `themes/` for the user's own, `stickers.db` for favorite stickers, `status.db` for the last
day's status updates, the status saver's favourites, its auto-save
switch and the copies it kept, and `media/status/` for their files
(a saved copy is copied into the chosen download folder under the
account's number, the poster's name, `Status` and the post's date,
else `media/status-saved/` in the same shape; it stays after the
status expires or is deleted, and saving never marks a status seen
— status media already downloads in the background for everyone, so
saving only copies the file), `calls.db` for
the call history, `tasks.db` for the tasks made by hand or from a message (assignee, due time and its reminder, priority, status, checklist, the chat and message it came from), `calendar.db` for the calendar's events and the plans
waiting to be added, `channels.db` for the channels followed, their
latest posts, the account's own reactions and each channel's
automatic-download rule, `channels.conf` for whether channel media
downloads on sight (off by default; a press always downloads, into
the chosen download folder or, with none chosen, `YAYAChats` in the
system's Downloads folder, under the account's number — the one
canonical account folder everywhere (chat downloads, `Sent`,
channels, status copies, recordings, favorite stickers), so an
account never gets a second folder named by its account name; that
name folder, where downloads once landed, is only looked in and
read, never created again, moved or deleted on its own — the
channel's name and the post's date, else `media/channels/` while the
account's number is not known;
chat downloads land under the account's number, the
chat's name, the message's date and `Download` inside it (a
group's under a folder named by its sender there: the name saved
for them, else their number, else their address, made safe for a
folder name, and this account's own number for what it sent, so
one member's files do not bury another's and a sender WhatsApp
knows both by LID and by number lands in one folder, and a
sender WhatsApp does not name lands straight in `Download`; a
one-to-one chat keeps the layout it had, and a sticker's
`Stickers` folder sits inside its sender's) — a
stored choice naming natizap's own `media/` folder is never the
download folder: it is ignored and dropped from the setting at
startup, downloads go to the default `Downloads/YAYAChats`, and
the root in use is noted in `yayachats.log` — and a
copy of media this account sends (view-once included while the
keep-view-once-sent setting is on, as it is by default; off keeps
none, and turning it off removes nothing already kept), forwarded
media included — fetched into `Sent` after acceptance when it was
not downloaded here — is kept in the same chat and date's `Sent`
(in a group under this account's own number there)
once WhatsApp accepts it, under the picked file's own name prefixed with the message's local date and time (`YYYY-MM-DD_HH-MM-SS_name.ext`, new `Download` and `Sent` files alike, stickers excepted, applied once and never doubled; files already there keep their plain names, are never renamed, and keep being found under them — plain, prefixed and numbered/`- Copy` twins alike — so nothing downloads or copies twice; the chat still shows the original name), the
account refreshed before the folder is decided and the exact
`Sent` path, or any reason there is no copy, noted in
`yayachats.log` (a press on own media already on disk also keeps
its `Sent` copy; media already on disk — recorded path, this run's
downloads, or the download folder, documents by name and size,
numbered/`- Copy` twins included — is never downloaded again, and
opening a chat records it and clears its download sign without a
download, whatever the automatic-download rules say) — stickers stay in `media/`, as does view-once media
that arrived or is sent with the keep setting off — Settings can
move the download folder: this account's account/chat/date/
`Download`-`Sent` folders move to the picked root as they are, a
legacy account-name folder merging into the canonical number
folder there (only on that explicit move; nothing moves on its
own)
(and what earlier fallbacks left in `media/` is reorganized into
the same shape), as a job kept in `download-move.conf` beside
`conversation.conf` — the plan, every file and its exact
destination, is kept before anything moves, the settings show
progress (files and bytes done of the total, the file moving
now, and the done or not-done result), and closing the app
mid-move resumes the job by itself on the next start, a file
already at its destination counting as done. A name already
taken there is never replaced: the file takes the next free
name and the conflict is counted. Recorded
`media_file`/`media_poster` paths are pointed at the moved
files in batches as they land and once more at the end, the
setting switches only after every file moved and those paths
are updated, and the job file goes only after that setting is
kept, so files, recorded paths and setting agree at any
interruption or the job remains to finish; while a move runs or
waits to resume, the folder cannot be chosen by hand under it
(a move that ended not done can be stopped in the settings,
leaving every file where it is) —
and files in the older account/date/`Download`-or-`Sent`, account/chat/date, undated,
name-named, pre-account or other-root folders keep being found
where they are, never moved, and a group's are looked for in the
sender's folders first (the number/address folder from before a
saved name or LID pairing was known, and the other sender
folders beside it after a rename) and straight in
`Download`/`Sent` after them, so what landed before the sender
level keeps being found;
Download all shows only while files remain, saying how many
(or the percent, only while every downloading file's size is
known — an unknown size falls back to the count, never inflating
the percent), and fetches them into the download folder, while Save all to…
copies only the already-downloaded files to a folder the user
picks — album pills, message and channel menus, the marking bar
and the channel feed's media row all follow this), `communities.db` for the communities and their groups, `mcp.conf` for what AI agents may do, `lock.conf` for the app lock's password (kept only as a slow hash), when it locks and how much the privacy blur hides, `tray.conf` for whether natizap's icon shows in the tray while it runs (off, no tray icon shows; closing the window hides it in the tray while its icon shows, exits otherwise), `autodownload.conf` for the app-wide hold on automatic downloads in archived chats, `layout.conf` for the sizes the user dragged the window's parts to, whether the chat list is hidden and the spaces the chat area holds, their panes and the chats each holds
as tabs, `backup.conf` for where and how often backups go, `cloud.conf` for the cloud sign-in tokens and backup password (never backed up), `models/` for the speech model voice notes are transcribed, dictation written down and calls captioned with, the models photos are read with for search and the ones messages are translated with (each downloaded
once, when the user agrees), `dictionaries/` for the spelling
dictionaries the system lacks and `spelling.txt` for the words the user
added to them, `learned-words.txt` beside each account's
`conversation.conf` for the words its sent messages taught the typing
suggestions (local only, most used first, capped; the bundled wordlist
needs no download), `media/` for downloaded
attachments, `media/thumbs/` for the small copies media grids draw,
`media/maps/` for the OpenStreetMap tiles and the maps of shared places
drawn from them, `media/youtube/` for a YouTube link's kept preview
(thumbnail, title, channel, duration; fetched once per video, the card
opens the link),
`media/stickers/` for favorite stickers' files, `icons/` for the app icon
drawn in the theme in use and `updates/` for downloaded update packages).
The first account keeps its files there; each account added after it
keeps its own, laid out the same, in `accounts/<n>/`, beside an
`account.conf` naming it while it is offline. Ctrl+1 to Ctrl+9
switches to the account at that place at once (with one account, or
past the last, it still picks that chat in the list); every account
on the rail, the shown one included, carries its unread-chats badge
and a tooltip naming it, its number and its shortcut, and with more
than one account each notification's title names its account. Themes, the speech,
reading and translation models, the dictionaries, updates, agents, the lock, the window's layout, Do Not Disturb and backups stay natizap's own, in the
data folder.

Explicit Log out (Settings, Accounts, or your own profile — both ask, with the same delete-downloads switch) deletes that account's data at the next start, stores and backups included; downloaded files stay unless the dialog's switch, off by default, is turned on. A phone unlink alone never deletes anything, and linking again in the same run calls the deletion off.

Local stores are migrated, never dropped and rebuilt: WhatsApp sends the
history only once, right after linking, so lost data cannot be synced
again. Each store keeps an append-only `MIGRATIONS` list. The messages
store runs WAL with `synchronous = NORMAL`: a deliberate durability
tradeoff — an OS crash or power loss can lose the last committed
transactions (the file itself stays consistent), in exchange for sync
writes not stalling on an fsync per batch. No store opens
on the UI thread at startup: channels and communities, like chats,
messages, status, calls, calendar and stickers, open in the background
behind an empty placeholder, with a short SQLite busy timeout so a
leftover copy holding the file fails fast into the in-memory fallback
instead of freezing the window per account. A store that falls back to
memory says so through its `store_notice`, so the shell can show it
instead of the feature failing silently.

Features talk to each other only through the binary: the chat list emits
`ChatSelected`, the binary opens that chat in `MessageLog` and tells
`ChatList` it is on screen; its `ChatOpenedBeside` (Open beside, or a
Ctrl+Shift+click) splits the focused pane and opens the chat there: the chat
area is the layout's `PaneTree`, rows and columns split as an editor
splits its own, as many as fit at `LEAST_PANE` each, the gaps between
them dragged to resize them (a double click evens them out). A swipe left on a chat row opens choosing several chats at once, that
chat checked and a box on every row; clicks then check and uncheck,
the bar archives or marks read the checked ones, and a swipe right,
Escape or the bar's close leaves it. A chat
dragged from the list (`DraggedChat`) opens in the pane it is let go in,
or in one split off the edge it is let go on; one already on screen
moves its pane there. Each pane holds its chats as tabs (the layout's
`Tabs`), headed by a row of them: a click in the list shows the chat
in the pane's passing tab, which the next click takes over, until a
message sent there (`MessageSent`) or a double click keeps it; the
list's `ChatOpenedInTab` (Ctrl+click, a middle click, or Open in new tab) and Ctrl+T
open a kept one beside it; its `ChatOpenedInWindow` (Open in new window)
opens a second main window on the same account with that chat open —
the features are shared, each window keeps its own panes. A call
with video records to MP4 even while neither end is showing yet (the canvas is black until a
picture arrives, and the taps follow peer, camera and share
changes); if the video writer cannot start, the sound-alone WAV
fallback is shown to the user with its reason, never silent, and
the fragmented MP4's header carries the avcC parameter sets
(primed from the encoder) so players show the video, not only the
sound. Call
recordings are listed in the all-chats media window's Recordings tab
(Open / Show in folder, searched by contact and date folder), not in
Settings; only the tab shown is open in `MessageLog`, and a pane closes with
its last tab; the tab shown (a space's, in the title strip, likewise)
is framed in the theme's accent on the raised fill, the same fill,
frame and text for a direct chat and a group alike, kept or passing
(fix448; passing is told by its tooltip alone, never dimmed, which
read as a darker tab for whichever chat was passing). A tab dragged out of its row moves to the pane it is let
go in, or to one split off the edge it is let go on. The chat area holds
spaces, each with its own panes and tabs, as an editor keeps
workspaces: the title strip lists them while there is more than one,
and only the space shown has its chats open in `MessageLog`. With other panes beside, a conversation's header
drags its pane (`DraggedPane`) and maximizes or closes it
(`MaximizeToggled`, `ChatClosed`); the binary tells each conversation
how its pane sits (`ConversationView::set_tiling`). The binary's own
shortcuts split, close and maximize the focused pane and move the
keyboard between panes, the arrows finding the pane that way
(`PaneTree::neighbour`). `MessageLog`
keeps one chat open per `Pane`, each drawn by a `ConversationView` of its
own; the focused pane takes what the list, search and the keyboard open,
closing a chat closes its pane, and the binary hides the chat list while
the window is too narrow for it and two panes; `MessageLog` emits `MessageSent`, which the
binary forwards to the chat list's preview. A chat whose latest
message this account sent shows its delivery ticks at the left of
the preview, as in its bubble (clock sending, one check sent, two
delivered, tinted read; a group follows the bubble's first receipt),
kept in `chats.preview_delivery` and moved only forward by receipts
and history. A group's preview names its sender before the message
in that sender's own colour, as their bubble does (fix437): the
saved name, else the verified business name, else the chosen name
after a `~`, else `@username`, else the number, resolved from the
sender's address kept in `chats.preview_author_id`; search hits
name their writer the same way. `ConversationView` emits
`DraftsChanged` (what a chat holds unsent with when it last changed:
draft text, kept in the store's `drafts.updated_at`, and media drafts,
kept in `photo_drafts.updated_at`, previewed by their first caption
or file name), which the binary hands to
`ChatListView::set_drafts`, so a chat with an unsent draft says so —
one line under its name, shown once the chat is left, not while it is
open — and stands in the list where that time puts it, as if a message
had been sent then; merely typing in the open chat tells the list
nothing and moves nothing, the draft is handed over on leaving the
chat (a sent message moves it by its own time); clearing, discarding
or sending the draft lets it
fall back to its last message's place, and a draft never lifts a chat
past the pinned group or a locked-shut chat. Files staged in the send
preview keep themselves as that chat's draft automatically — on
staging, on every change (debounced, updated in place in the drafts
folder, `updated_at` stamped afresh so the chat lifts then and stays
lifted on leaving), and on closing the preview or leaving the chat;
there is no save button, Discard (or removing every file) throws the
draft away, sending clears it, and the bar over the composer offers
it again on return; a chat keeps at most three such staged-file
drafts, saving a fourth removes the oldest by when it was last saved
(folder and index alike, drafts under the chat's phone and LID
addresses counting together), and the draft just saved or being
edited is never the one removed — unsent text stays its own single
draft per chat. A right click on a chat in the list
archives, mutes, pins, adds it to or removes it from Favorites
(the phone's whole list, kept as sent and sent back whole, so a
favorite whose chat is unknown here is never dropped), marks it
read or blocks through `ChatList`
itself; its submenus (download files automatically, labels and their
edit picker, snooze) fly out beside the menu, which stays showing,
flipping to its left when the window has no room on the right; a
flyout (every `natizap-ui` `Menu` flyout, the channels' included)
hides shortly after the pointer leaves both its parent entry and the
flyout panel — a short grace lets a diagonal move into the flyout
land, hovering another parent swaps to it, and a row opening no
submenu or leaving the menu counts as away — while Escape or a press
outside both panels closes them; clearing or deleting it emits `ChatForgotten`, which the binary
answers with `MessageLog::forget`, closing the chat if it was open. A deleted chat leaves a
tombstone in `chats.db` (`deleted_chats`, fix444), even when no row was here: the connect-time
replay of its mute, pin, lock, read, unarchive, disappearing, snooze, download, blur, clear and
accepted indexes makes no empty stub row again, and neither does a message, call, history snapshot
or subject no newer than the deletion; activity newer than the deletion is the chat come back and
clears the tombstone, a stale delete replay never re-deletes a resurrected chat, and the tombstone
sweeps onto the surviving address when a LID and number merge or heal, while restore drops empty
stub rows an earlier run persisted and reconciles a row against its tombstone by activity.
Photos and videos open in the
conversation's carousel (what opens and the downloaded photo each side of it are decoded into
the full-size picture cache ahead of drawing, `preload_picture`, so opening and stepping next
or previous show at once; nothing downloads for the preload), whose bar offers Scan text on a photo: the
words are read on this computer with the same `natizap-ocr` models
photo search uses (asking before their one download; ocrs finds the
lines and reads Latin, PaddleOCR's English PP-OCRv5 model re-reads
every line and its Arabic recognition model reads
Arabic lines, the fitting reading kept per line), shown selectable
in a side panel with Copy all, never for what opens only once; a
received view-once photo, video or voice message opens here on a
click (downloading first, its file deleted and WhatsApp told it was
read once closed or heard out) — WhatsApp withholds view-once
ciphertext from web/UWP-class companions, fanning out a bare stub,
so pairing declares an Android-class platform type (with the
Android login profile) while keeping the full-history sync row,
which takes effect only on the next link; a stub already here
asks the phone to resend its content on a click instead of sending
the user to their phone, and sealed content overwrites the stub
even when the two were filed under the chat's LID and phone
addresses apart; its bar and right-click menu (and a photo
message's menu) offer Edit and Edit and resend: `natizap-ui`'s photo
editor (crop, rotate/flip/straighten, filters and adjustment sliders,
pen, shapes, highlight, text, emoji stamps, numbered markers, mosaic,
eraser, eyedropper, border, watermark, export size/format/quality,
undo/redo/reset over every step, labelled Undo/Redo buttons and
Ctrl+Z/Ctrl+Y, the stage capped at 1040x620 so a large window does
not make the photo huge, the close X and Escape leaving at once
when nothing changed and asking only when edits were made) over
the window, then a preview bar
to send the edited copy as a new photo through the attach preview,
save it as `yayachats-edited-<date>` or copy it, the original
untouched, the edited copy shown small, fitted and clipped inside
a 720x480 cap centered over the pane, never full screen (top bar
with its close X, and a tools-height bar under it holding
Back to editing, Send where it can, Save as, Copy image, Undo,
Redo and Close; Escape closes the preview), never grown over the whole
window (a channel photo's
editor likewise, its picture bounded inside the editor and the
preview); while it is open the carousel/viewer under it is hidden (state kept, back on close) so it cannot paint over the editor or take its keyboard; Edit and resend skips the bar straight to the attach
preview, where pasted, dropped or picked files of any type wait
(a mail program's drag, which carries no file paths, drops its
virtual `.msg`/`.eml` file the same way on Windows) in a capped
panel inside the chat's borders under the header (the main composer
and its icon row are not drawn while the preview shows — the
preview's caption field is where the user writes, with its own
emoji button and picker beside it (emoji into the caption only;
stickers and GIFs send at once, so they stay out of the preview),
and the composer,
its draft, reply and edit state kept, returns when the preview
closes; the preview header's minimize button, and Escape, collapse
it to the Photo draft bar over the composer instead: staged files
and captions stay staged, the conversation and the full composer
with its icons work — text can be sent, staging more files restores
the preview — Open on the bar restores the panel as it was, its
trash discards, and leaving the chat keeps the auto-saved draft as
closing does), the picture fitted and clipped in its own room at its
own aspect (the preview box follows the file's dimensions, an
edited copy's included, never stretched to a fixed shape), the
caption in its own opaque row below it, a thumbnail strip only when
more than one file waits (adding more lives in the caption bar for
one file), and the options always showing; removing a file leaves
its caption behind as composer text (under anything already typed
there), so removing the picture never deletes the words — only
Discard throws files and captions away together; when it lands on a
video, `ConversationView` emits
`PlayRequested`, which the binary answers with a `PlayerView` handed back
through `ConversationView::show_player`. Voice notes and audio files play
inside their bubble; both players share `natizap-playback`. A voice note
keeps playing when its chat is left: the chain of voice notes right after
it in that chat is captured when it starts and plays on in order, and a
player bar top-left above the pane's tabs (play/pause, seek track, time,
speed, next, stop, the chat it came from) controls it from any chat.
There is no transcribe button in a voice note's player (removed at the
owner's request; composer dictation stays). A sticker
with a sound (WhatsApp wraps it in `audioStickerMessage`, its sound a
separate audio file beside the sticker image; sent bare, the other
side never receives it) shows a speaker badge and plays or pauses it on click,
never on sight, through the same player as voice notes. WhatsApp's
favorite-sticker list carries no sound, so a sound learned from a
message is kept with the favorite on this computer (`stickers.db` and
the sound file beside the sticker file in `media/stickers/`), the
picker badges it only where the sound can still play (a fresh
link or its file beside the sticker, in the current stickers
folder or one it moved away from — a folder change never orphans
a favorite's file), and sending the favorite sends the sound with it,
putting an expired sound link up again from that file or leaving the
sound off rather than losing the sticker. Every text field
(`natizap-ui`'s `TextInput`) selects with the mouse (double click a
word, triple click a line, dragging past its edge still extends) and
opens its own right-click Copy/Cut/Paste/Select all/Delete menu; the
composer's owner menu (corrections, formatting) replaces that one. A double click anywhere in a message's row, the empty space beside the bubble included, replies to it (controls and links keep their own double clicks, and bulk-select marking wins over it), as its
Reply action does, and however a reply is picked — hover button,
menu, double click, thread panel, carousel or keyboard — the
keyboard lands in the composer (focused again after the press and
at the next draw, since a press that picks a reply would otherwise
take the keyboard back out of it); hovering a bubble also offers Copy beside its
react button when it has text or a caption, confirming with a brief
Copied note over the composer. A message with replies carries a replies-count chip under it and a View replies menu action, opening a local thread panel that gathers the message and every loaded message quoting it, directly or through another reply; replying from the panel quotes the thread's message as an ordinary WhatsApp reply, so the phone sees a normal reply and no thread exists outside this computer. Links keep their own clicks, and a thumbnail's
single click waits a beat to tell the two apart. `MessageLog`
also emits `ForwardRequested`, which the binary answers with the chats'
`ChatPicker`, handing the chosen chats back to `MessageLog::forward`. The
conversation emits `ProfileRequested` from its header, which the binary
answers by showing the contacts' `ProfilePanel` beside it; its tag button
and tag chips beside the call buttons ask with `notes` set, so the panel
opens on the contact's notes and tags at its top, ready to edit, and the
binary tells each pane on every draw what tags its header shows and
whether anything is kept (`ConversationView::set_header_notes`, from the
chat list's book; groups, channels and your own chat show no button).
A person's contact info (fix383) heads with a large ringed picture,
the bold name with a pencil that edits the saved contact name, the
`@username · +number` line, a blue Message pill, then Copy name, Copy
number and Copy both as outline pills (the name over the identity
line as shown; only the name when no line shows, and none of them
for a group), saying what was copied under the buttons; the header
overflow menu offers message and copy actions only — the pencil
beside the name is the one rename entry.
Business and group info keep their own heads. The panel emits `TileOpened`,
`MediaRequested` and `StarredRequested`, which the binary answers
with `ConversationView::show_tile`, `ConversationView::browse_media`
and `ConversationView::browse_starred`. In that media, links and
docs window, only downloaded photos, videos and documents show
(not-downloaded ones are hidden, tab counts likewise; links and
starred messages always show); Select (or a right click's Select)
chooses several items across tabs, Shift-click for a range; Download selected
fetches the files into the download folder, Save selected to…
copies them (names numbered
never replaced) and the chosen links as `links.txt` into a folder
the user picks, and Copy links copies the chosen addresses. A
right click's Remove file, and Remove selected while choosing, ask
first, then remove the downloaded file (with its still and small
copy) from this computer only: the message stays in the chat, its
tile goes, and the file can be downloaded again from the message;
links have no file and are left alone. The
rail's media button, and the camera icon at the left of the
label pills over the chat list, open the same window over every
chat of the account shown (the rail's star button under Calendar
opens it on its Starred tab, and a star in a chat's header opens
that chat's own window on Starred; both rail buttons open it with
no chat open too, over the empty pane), downloaded files only (links
and starred messages all show; locked chats are left out
altogether), each thing
naming its chat and searchable by it, filterable by contact
(only contacts who have something on the tab, found by a search
box in a droplist floating over the window under the Contacts
chip — a press outside it, the chip again, or Escape shuts it —
and ticked several at a time) and, on Media, by images or
videos, with the same Select,
Download selected and Save selected to…. A group's profile runs the group
for its admins (name, description, picture, members — searched from the
field under the member count by saved, business or chosen name,
`@username`, number or admin, the count saying how many of the group
match — rules, invite link,
join requests, and group tools: member list CSV (name, number as
`+` and digits, admin, saved contact, joined blank; all, saved-only
or unsaved-only, and copying the numbers), inactive members by the
history on this computer only, and adding members in bulk from pasted numbers, all
picked people in the one add zapfast sends (fix356: local LID-to-phone
canonicalization only, no pre-add contacts query, self/existing/duplicates
filtered, 409 already-in-group counts as added, 403/408/500 reported by
name, invite link suggested only; no one-person cap, invite-only guard,
add cooldown or one-by-one bulk loop); non-admins see why those are not theirs), and a member's
menu there shares the group's recent messages with a member who joined
lately (last 25, 50 or 100 text messages from the history on this
computer, accepted and neither deleted nor edited, never while messages
disappear in the group; an admin always, a member only where the group's
history rule lets everyone, and WhatsApp still decides who may receive
them and how many fit its limits, the result said in the profile) and
lets anyone leave; its `MembersAddRequested` the binary
answers with the chats' `ChatPicker::people`, handing the people chosen
to `ProfilePanel::add_members`. `Notifier` hears
new messages itself; the binary tells it whether the window is focused,
which chat `MessageLog` has open and which chats `ChatList` has muted or
archived, and it chimes for messages anywhere else. While the window is in the
background it also posts notifications — by default YAYAChats' own
floating cards stacked over the desktop's bottom-right corner (in a
lane above the floating azkar pill, draggable where the Movable
setting allows and remembered there, at most three, each gone by
itself in eight seconds, Reply/Mark as read/Open on the card, no
focus taken, the window existing only while a card shows), or the
system's notifications, or no popup, as the Notifications settings
choose; never both — except a chat whose Bubble new messages switch is on (profile or chat menu): a Zeus-style round chat head (56px account/group picture, close disc outside its top-left corner, unread badge outside its top-right) stands over the desktop while enabled, message or not, minimized or not; a press opens its Zeus-style mini chat card beside the column (live transcript, composer; new messages land in it at once while it stands open, focused or not) and clears the badge, the close turns the bubble off, and its live new messages badge the head instead of the ordinary popup, whatever the popup style says; while the app or that chat is locked the named head stays down and the nameless popup stands — showing a message's text or a photo's preview as the contacts and groups choices in the notification settings allow, and neither for a chat whose preview is hidden (`PreviewHiddenToggled` from its menu, listed and liftable in those settings), its mentions named as the bubble and the chat list's preview name them (the saved name, else the chosen one, else the number as its country writes it, unknown digits kept), in the reply window's quoted lines and in reminders too; clicking one emits
`NotificationOpened`, which the binary answers by opening that chat. Its
Mark as read button emits `NotificationMarkedRead`, which the binary
answers through `ChatList`; its Reply button emits `ReplyRequested`,
which the `Shell` answers with a small window of its own in the screen's
corner, window or not, holding the notifications' `QuickReply`: the
chat's last lines and a field, whose `QuickReplySent` it sends through
`MessageLog::send_to` and reads the chat (a desktop notification cannot
hold a text field everywhere; GNOME shows none). A message's menu sets a reminder of it,
kept in `messages.db`; `MessageLog` emits `ReminderDue` when it comes,
which the binary hands to the same account's `Notifier::remind`. Scheduled messages and
reminders repeat daily, weekly or monthly when asked, skipping missed
occurrences, and the chat settings list them all to edit or cancel. The
chat list's header row holds its search field narrowed beside hide and
new-chat buttons: `HideChatsRequested` hides the list, the chat area
taking its room, with a slim strip beside the rail whose button shows it
again (kept in `layout.conf`; the rail's other places and your own
profile still show in the side column), and `NewChatRequested` opens the
same switcher as Ctrl+N. The chat list emits `QueryChanged` as its search
field is typed in; the binary
hands it the messages' `MessageSearch` through
`ChatListView::set_message_results`, passes the query on, and answers its
`SearchHitOpened` with `ConversationView::go_to`. The
binary draws the navigation rail (`natizap-ui`'s `Rail`) itself: its
Settings button opens `natizap-ui`'s `SettingsWindow`, a sidebar of
categories whose pages each feature brings, headed by a search box that
finds settings across every page by name or meaning (each page lists its
settings with `SettingsPage::searchable`; a match jumps to its page
naming the setting, Escape clears the search): the themes' `ThemeSettings`,
the notifications' `NotificationSettings` and `FocusSettings`, the messages'
`ChatSettings`, the chats' `LabelSettings`, `DownloadSettings` (the download queue: active, queued,
paused and failed attachments, a long file name truncated in its row
and shown whole, wrapped, in its hover tooltip with the message's
caption under it, pausing stops one and resuming restarts
the file, as WhatsApp serves whole files only; three asked-for and two
automatic downloads run at once, counted apart, the rest wait, a
download silent for ninety seconds gives up whatever its size
(a sender's phone uploading again gets three minutes), and
only a press asks a sender's phone to upload a refused file again, a failed download leaves the Downloads list after a day (dismissing or clearing it sooner never retries it; an explicit press on the file does);
release note: voice notes and documents now auto-download by
default for everyone who never opened the automatic-download
setting, not only new installs, so say so where data cost
matters, and a written setting is never changed) and `StorageSettings`
(what downloaded attachments take per chat and type, the largest files,
duplicates and cleaning up old media, a chat's Clean up opening its preview at once, an empty preview saying so and offering the shorter age in the same dialog, the cleanup button naming how many files it would delete, and a confirmed deletion saying it is deleting, then reporting and rescanning; duplicates are grouped by content hash off the UI thread, previewed by group count, reclaimable size and their paths with a checkbox per group and per extra copy (Select all/Select none beside the ticked count and size, all ticked on a fresh scan), and deleting takes only the ticked extra copies, keeping one per group — the copy in the current `Download`/`Sent` layout when there is one, else a recorded one, else the newest — then rescans and reports what went; every deletion asks first with
the count, size and what goes, and reports what went, what was already
missing and what could not; deleting a file clears its recorded path and remembers the
message as forgotten, so it can be downloaded again when asked for
but never downloads again on its own, and locked chats and view-once
media are counted but never swept), the calls' `CallSettings`, the channels' `ChannelSettings`, the
status saver's `StatusSettings` (auto-save favourite contacts'
statuses and who they are, chosen in a searchable droplist of the
contacts known, each favourite with its own auto-download switch
beside it under the one switch for the whole saver; favourites are
also set from a status row's star button or right click and from
the star switch in a person's contact info, favourites with no
status today still show in the pane under Favourite contacts, a
post is saved from the viewer's save button,
and the kept copies show in the status pane's Saved statuses
gallery, opening in its own viewer with show-in-folder and delete), the accounts'
`AccountSettings`, the agents' `AgentSettings`, the backups'
`BackupSettings`, the lock's `LockSettings` and `natizap-ui`'s
`AboutSettings` (the version, and Copy diagnostics: version, build,
system, the shown account's store banners and recent store notes and
the recent tail of `yayachats.log`, built off the UI thread with chat
addresses, phone numbers and the home folder scrubbed out and no
message contents; the same button sits on the message-store banner
in the conversation, whose text asks for it), and
your avatar opens the contacts' `OwnProfile` in place of the chat list,
which emits `OwnProfileClosed` to go back. Its Status button shows the
status' `StatusPane` there instead; the pane's `StatusOpened` and the chat
list's `StatusRequested` (a ringed avatar) open a `StatusViewer` over the
window, whose `StatusPlayRequested` the binary answers with a `PlayerView`
(and its `Timing`, so the viewer's bar follows the video's own
position, length and pause, and the next post comes when the video
ends) and whose `StatusReply` it sends through `MessageLog` in the
poster's chat.
The binary tells the `StatusBook` who people are and who the account's
contacts are, and the chat list who has a status
(`ChatListView::set_status_rings`). Its Calls button shows the calls'
`CallsPane`, whose `CallChatRequested` opens that chat. Scheduled
calls (fix382) show there under Upcoming and as an invitation card
in their chat (title, when, WhatsApp video/voice call, Join call,
Add to calendar): WhatsApp's event message with `isScheduleCall`
or a call link (a phone-made one may omit the flag, write its
start in milliseconds, or both; fix397), the older
scheduled-call creation message (no link, so no Join), a
sharable event invite with or without a call link, and
the phone's Upcoming call-log records are all read, each
receipt noting its shape and mapping in `yayachats.log`; a
plain event shows its name as text rather than vanishing.
Join joins the
link through the library's call-link call, Add to calendar puts it
on the app's calendar once with its link and window, and at its
start the calendar rings a reminder and a Join prompt (Join call /
Snooze 5 min / Dismiss, once, missed-while-closed inside the
window included, past its end never; fix403), and the pane's Schedule button writes
one (title, when, duration, video or voice), picks who is invited,
makes one call link and sends each picked chat the invitation
(a direct chat as WhatsApp's event invite with the call link,
naming the event first created in the organiser's own chat and
carrying its message secret, fix405 -- an invented event id
with no secret showed null on the invited phone; a group as
its event message). The call history
(`CallLog`) emits `CallsFiled` for the calls it files, which the binary
hands to `MessageLog::file_calls` so each shows in its chat; calls the
phone made or took, which put no signalling on this socket, file from
the phone's app-state call-log sync (`CallLogSync`, direction from the
mutation index, never the record's `is_incoming`), so they show in the
history and their chats too. The calls'
`CallDesk` lives in the `Shell` with the other features, so a call goes
on with the window closed; its `CallRang` opens a closed window. A call ringing shows as the
calls' `RingWindow`, a compact always-on-top box (380x84) over the
clock with who calls, icon-only Silence, Message and Reject with
message, and Answer and Decline, instead of a system notification
and without opening the main window, unless that choice is turned
off in the Calls settings; it goes when the ringing ends, and Do Not
Disturb still keeps a hushed call in the window only. The
conversation emits `CallRequested` from its header, voice or video,
which the binary answers with `CallDesk::place`. The binary draws the
desk's `CallBar` floating over the chats column (the column moves down clear of it during a call), and its `RingCard`
over the corner, and places the call as `CallDesk::layout` arranges it: the
`CallStage` docked over the chat (`CallDesk::docked_height`) or filling
the chat's area, or the `VideoPanel` floating over the window; the bar's
`CallChatRequested` opens the call's chat, and the bar's, the stage's and
the panel's `CallPoppedOut` open a `CallWindow`, the call in a window of
its own. While an answered call is under way and the main window is
minimized or closed to the tray, the `Shell` shows the calls'
`CallMiniWindow`, a small always-on-top window with who, how long and
the mute, speaker, camera and hang-up controls; a click on it brings
the main window back, dragging it moves it, and where it rests is kept
in `calls.conf`. While `CallDesk::full_screen` holds, the binary makes the
window fill the screen with the stage alone; Escape gives it back. The
binary also draws the desk's `SharePicker`, the dialog asking what to
share where the desktop has none of its own. The stage and the panel
show the desk's live captions: the other end's sound, overheard on its
way to the speaker (`CallAudio::overhear`), written down on a thread of
the calls' own by the shared speech model in a helper child (never in
the app: whisper's native abort there once took the window with it;
in the child it turns captions off with the reason shown) and, if
asked, translated
with the shared translation models, both loaded only while captions are
on. The binary hands the
conversation the stickers' `StickerPicker` to show from its composer, sends what it emits as
`StickerPicked` through `MessageLog::send_sticker`, tells the conversation
which stickers are favorites, and passes its `StickerFavoriteToggled` to
the `StickerShelf`. The `Updater` stands alone: the binary only shows it in
the title strip. It reads releases only from Mahmoud's fork
(`engmyra/natizap-arabic`, named in `natizap-update`, never the
workspace repository metadata) and refuses a release page outside
that fork, so upstream natizap can never overwrite YAYAChats;
Settings → About says so and opens the fork's releases page.
A downloaded update installs on Restart, or on a real close
(the tray's Exit, or the close warning answered) when auto
update is on and it was not put off with Later; hiding to the
tray installs nothing yet. Its package is kept in `updates/`
and reused by checksum on a later look, never downloaded
twice, and lands through a `.part` file so a close
mid-download leaves no half package. The offered version's
release notes are kept in `updates/update-notes.txt`; the
first start of a newer version shows them once on a changelog
card like the azan card (minimize to a pill, expand, dismiss,
View release), fetching that version's notes from GitHub when
none were kept, and no later start shows it again. The `Calendar` hears messages itself and reads plans agreed
in them by rules, on this computer; the binary hands it the messages sent
from here (`Calendar::heard_sent`, from `MessageSent`) and what people
are called. Its Calendar button on the rail shows the calendar's
`CalendarPane`, whose `CalendarChatRequested` opens that chat. The binary
offers each chat's waiting plans to the conversation
(`ConversationView::set_plans`), answering its `PlanTaken` and
`PlanDismissed` through the `Calendar`, and hands the profile what is
coming up with that person (`ProfilePanel::set_upcoming`). A plan is only
ever suggested: nothing enters the calendar until the user adds it. The
rail's Channels button shows the channels' `ChannelsPane` beside and
their `ChannelFeed` in the chat's area, both reading the `ChannelBook` (a channel's follower count is read per channel from the one-channel MEX query, the only newsletter query carrying `subscribers_count` — the subscribed-list query has no such field, and the library's parser reads the JSON number as a string and drops it to zero; a count WhatsApp sends shows as sent, zero included, an unread one keeps the last known count, and only a truly unknown count shows no line);
a right click on a channel's name in the list opens its menu, its
automatic-download rule a ticked submenu flying out beside it as a
chat's does, and a right click on a post offers react (its own
flyout), forward (a labelled Forward button on the post and in its viewer; through the chats' picker, where a caption can be edited on a photo/video/document and text added to send with the forward as the user's own message after it, by `PostForwardRequested`
answered with `MessageLog::forward_request`), download, save as and
copy text or the channel's link; a channel photo or video opens in
the feed's own viewer over the window, where a photo's Edit opens the
same editor with save/copy on its preview bar (no send: a channel
cannot be posted to from here), the chat carousel's bar,
stage, strip and zoom (the zoom geometry is `natizap-ui`'s `Zoom`,
shared by both) walking the channel's media, its videos played by a
`PlayerView` the binary hands back on `ChannelPlayRequested`, as a
status's are;
its Communities button shows the groups' `CommunitiesPane`, whose
`CommunityGroupOpened` opens that group's chat, and the binary tells the
`CommunityBook` which group chats the account is in
(`CommunityBook::set_member_of`) so the others offer to be joined. The
groups' `NewGroup` action (Ctrl+Shift+N) makes the binary ask who to put
in a new group with `ChatPicker::people`, then show the groups'
`NewGroupForm`, whose `GroupCreated` opens the new group's chat, seeding its subject into the chat list and the people put in it under its header (a new group has no history sync to name it, and its creation stub makes an unnamed row), fetching its picture afresh and its metadata again until it answers; a group whose subject is not known yet reads "Group", never "Unknown contact", and a group's header lists its participants counted first, then by name.

The window lays itself out by its width: from 1280 pixels the chat
list, the conversation and a profile sit side by side; narrower, the
list folds to its pictures and a profile shows over the conversation;
under 900 the side column leaves for a drawer the rail slides out. The
sizes the user drags the parts to are the shared `Layout`'s.

Text is written in English and looked up when drawn (`natizap-ui`'s
`i18n`, `cx.tr`): each crate keeps its Portuguese catalog (`PT_BR`) beside
its code, the binary installs them all (`natizap::i18n`) in the language
the `ThemeBook` keeps and again on its `LanguageChosen`, and a test checks
every catalog and that every shortcut has a translation. Settings text
stays short: a label and at most a few words under it, no explanatory
paragraphs (the About page is version and buttons only).

Each feature with keyboard shortcuts hands them over as
`natizap-ui`'s `Hotkey`s (its `hotkeys()`); the binary binds them all at
once (`bind_hotkeys`) and lists them in the shortcuts sheet (Ctrl+/), so
a shortcut is declared in one place. The same table feeds `natizap-ui`'s
`CommandPalette` (Ctrl+Shift+P), whose `CommandChosen` the binary
dispatches where the keyboard was. The chats' `SwitchChat` (Ctrl+K)
and `NewChat` (Ctrl+N) make the binary show their `ChatSwitcher`, whose
`ChatSelected` opens that chat as the list's does and whose
`PersonChosen`, a contact or a number with no chat yet, starts one.
Escape cancels innermost first, one layer per press: a dialog (the
shared `dialog` layer dismisses on Escape, and owners answer it too
when the keyboard may be outside), the viewer's scan panel and zoom,
panels, menus, choosing and marking, the reply or edit being composed,
then the settings, the chat list's menu, choosing and search, a
profile, and last the active tab. Leaving the photo editor by Escape
or its close button asks first when changes were made; backing out of
that question keeps editing.
The conversation header's filter button narrows the open chat to the
ticked people's messages alone: its Contacts picker lists everyone
who wrote in the loaded messages with their counts — one person
under both a LID and a phone-number address is one entry, counts
added, and ticking it shows their messages under either address —
searched and ticked several at once, nothing ticked shows
everyone, and Escape closes the picker first, then the filter.

With no chat open, the binary shows its own empty state for the place
the rail shows (`natizap-ui`'s `empty_state`) instead of the
conversation. The `ThemeBook` emits `ThemeChosen`, which the binary
passes to the `Tray` (`Tray::set_theme`) and, on Linux, to the
`Launcher`; the icon (`natizap-ui`'s `app_icon`) is the brand icon in
both, not recoloured by the theme.

`natizap mcp` makes natizap an MCP server for AI agents: it relays its
standard input and output (`natizap_mcp::relay`) to the natizap already
running, over the same local port a later launch asks to be shown on,
with the secret written beside the port (`natizap.port`, readable by the
user alone). There the `Shell`'s `McpServer` speaks the protocol and emits
`AgentAsked` for what each tool needs, which the binary answers from
`ChatList` and from `MessageLog::history`, `MessageLog::find` and
`MessageLog::send_to`, window or not. Agents are kept out until the
user lets them in on the settings' Agents page (`AgentSettings`), which
also shows how to add natizap to the agents people use most and lets the
user run the same five tools by hand there — pick a chat or contact, set
the query and limit, press Run (sending asks to confirm first) — and copy
the output or save it as JSON or TXT to share with any AI; a hand run goes
through the same access switches and journal as a connected agent, never
around them. `list_chats` with archived chats included orders shown and
archived together by latest message (pinned first) before its limit, so
archived chats are never cut off behind every shown one, and the panel's
chat picker loads past any real chat count so an archived chat can be
found there by typing. A group sender filed under a LID is named as an
export names them — saved name, else the name WhatsApp verified for
their business (kept with their other names and learned from group
messages too, not only one-to-one chats or a live profile fetch),
else `~ chosen`, with the number beside it,
paired from whichever message in the store carries their phone-number
address — and the raw `@lid` shows only when nobody can pair or name
them. An export pairs them the same way and from the group's roster
besides, as the conversation does: history messages carry no pairing
of their own, so an export without the roster left their senders raw
`@lid` while the chat named them. A sender still unpaired after
roster and store — left the group, or the roster would not resolve
their number — and a roster member carried under their number alone,
whose history messages sit under their LID, is asked for by that
number when the group loads, the pairing ask naming both directions
and logging asked/disclosed/refused so a still-raw `@lid` is provable
— is asked for directly before an export is written or
an agent read answers, fifty at a time as the chat list asks for a
chat, and the roster is fetched fresh at export rather than read
from whenever the pane last loaded it; only a pairing WhatsApp will
not disclose leaves the raw `@lid`. A mention inside the text is
written out the same way in an export (text, page and JSON alike)
and in an agent read or search: `@` and the person's name with
their number beside it, paired from roster, store or a direct ask
for a mentioned person who sent nothing in the page, and the raw
digits WhatsApp wrote stay only when nobody can pair or name them;
a LID's digits are never written as a made-up phone number. A bubble sender still raw after
the roster ask — left the group, or the loaded roster does not
carry them — is asked for from the bubble itself when the chat's
rows land, once a run, and a pane restored with a group already
showing loads its metadata rather than sitting roster-less; every
group load logs its outcome (members, roster asked, disclosed, or
the metadata refusal) so a still-raw `@lid` is provable from
`yayachats.log`. A verified business name a profile fetch learns
is filed under both addresses, not only shown in the panel.
`read_messages` also takes a date range, `from` and `to` as a
local day (`2026-11-01`, whole days included, backwards ends swapped)
or a Unix second: a range read returns every message in it in one
answer, past the 500 a plain page holds, up to 20,000, saying
`truncated` and giving `older_before` to continue when even that is not
all of it; an explicit `limit` caps a range read at its newest that
many, and with no range `limit` and `before` page as they always did.
The panel's Read messages offers the range as a switch with the small
From/To calendars export uses. While an agent works, the chats it works
in say so, as someone typing does: the binary hands
`McpServer::at_work` to `ChatListView::set_agents_at_work`
and `ConversationView::set_agents_at_work`. It also shows the agents'
`AgentActivity` in the title strip, a badge that lists what they did lately
when clicked; its `AgentChatOpened` opens that chat.

natizap runs several WhatsApp accounts at once, all connected and
notifying. The binary builds every account's features (an `Account`,
from `natizap-accounts`' `AccountDir`) and shares the rest among them
(`Shared`: the shortcuts, the `ThemeBook`, the `Updater`, the
`McpServer`, which serves the first account, the `Backups`, the
`Spelling` every conversation's composer is checked with, the
`AppLock`, the notifications' `Focus`, the window's `Layout` and the accounts' `AccountBook`). The window shows one account: the rail lists
the others with their unread chats, and the book's `AccountAsked` makes
the `Shell` show another (a fresh `Root` on its features), add one to
be linked, or unlink one and delete its folder at the next start. An
account added but not yet linked is pending: it gets no rail icon
and no settings card until it connects (pending lasts through the
session's Starting and Failed states, ending only when a name or
number is learned by linking), and leaving it (or finding it left
over from a cancelled add at startup, still unlinked and not shown,
once its pairing state proves it never linked) removes it and marks
its folder to go at the next start, so a cancelled add leaves no
not-connected placeholder. A
notification or a call from an account not shown shows it.

The backups' `Backups` write two separate backups, each its own file
(`natizap-full-<time>` and `natizap-settings-<time>`), schedule, last
time, restore entry and keep-newest-two pruning per kind: a full
backup of the whole data folder — every account, messages, media,
recordings, models, icons, avatars, updates and settings — and of
the download folders (the chosen folder and the default
`Downloads/YAYAChats`), where chat media lives under account, chat
and date: they ride in the backup under `yayachats-downloads/` and a
restore puts them back into the default `Downloads/YAYAChats` root
in that shape, merging with what is there and pointing the restored
databases' file paths at it, while app data itself stays in the data
folder, with only
the login keys (`session.db` in each account), this computer's cloud
tokens/password, instance files, restore staging and half-written
`.partial`/journal files left out (journals fold into the database
snapshots) — and a settings (light) backup of the settings entries
alone (the allowlisted `.conf` files incl. `focus.conf`, themes,
spelling words, and the local chat state read out of the databases:
notes and labels ride in their `.conf` files, snoozes, download
rules, locked/blurred chats, scheduled messages, reminders and quick
replies as JSON; no message or media databases, no `mcp.conf`, no
lock password). Both are sealed with a key only the user keeps (natizap keeps just its
public half) or with a password (age's scrypt passphrase; age cannot
mix the two, so a backup uses one or the other, and restoring asks for
whichever sealed it; the password is kept only in `cloud.conf` on this
computer so scheduled backups can run, never in a backup), into a
folder they choose or the app's own folder in their Google Drive
(`drive.appdata`) or OneDrive (`Files.ReadWrite.AppFolder`), by a
schedule or when asked (each kind by its own schedule, the other
following straight away when both are due), keeping the newest two
of each kind at the destination and showing
pack/check/upload/download/restore progress in percent. Each kind runs at a chosen time of day
(`schedule_time`/`light_schedule_time` in `backup.conf`, default
02:00 local time; a weekly one also on a chosen weekday,
`schedule_day`/`light_schedule_day`, default Monday), the backups
page showing when it next runs. The schedule
is looked at thirty seconds after starting and every minute
while the app runs, so it starts at its time (closed, nothing runs;
a moment missed while closed is due at the next start, once), and a
failed scheduled backup tries again after thirty minutes, not every
minute, and a due backup that cannot run — no key or
password, no folder, cloud signed out or its sign-in expired (asked
before packing, so it fails in a second), a dead pending upload
session (cleared, the staged file resent under a fresh session) —
says why once in `yayachats.log` and on the backups page, never
silently for days; a chosen local folder that went missing is made
again, and `backup.conf` (schedule, folder, last times) is kept at
once, beside and renamed, never by a background write that closing
the app can lose or an older one can overtake;
its page in the settings is `BackupSettings`, also reachable from the
pairing screen so a restore can come before linking. Cloud sign-in is
OAuth PKCE through a loopback redirect (the client IDs in
`natizap-backup`'s cloud module are placeholders for the build's own
registered apps, overridable by environment or `cloud.conf`); tokens
live in `cloud.conf`, which no backup includes. A packed backup is
checked before it goes anywhere (read whole when password-sealed; its
age header when key-sealed, the secret half never being kept here).
Uploads use each provider's resumable session in chunks with the
session kept in `cloud-upload.conf` beside the staged file in
`cloud-staging/` (both left out of backups), so an interrupted upload
resumes where it stopped, by itself after a restart; downloads resume
into a `.partial` with `Range` requests and are size-checked before
restoring. A restore is unpacked
while natizap runs and put in place at the next start by
`natizap_backup::finish_restore`, before any store opens; the link's
keys (`session.db`) are never backed up nor replaced (an unpacked
restore has any `session.db`/cloud files stripped, and a settings
backup holding anything off the settings allowlist is refused), so
after a restore's restart YAYAChats asks to link again with a fresh
QR code; a settings restore keeps this computer's lock password and
leaves chats and messages untouched. The same page
exports the settings alone as one plain zip (the `.conf` files, the
user's themes, and the local chat state read out of the databases —
snoozes, download rules, locked and blurred chats, scheduled messages,
reminders, quick replies — never the login/session keys, the app-lock
password hash or `mcp.conf`'s agent grant, by allowlist) and imports
one back after a summary is confirmed, staged for the next start the
same way, keeping this computer's lock password.

The lock's `AppLock` keeps natizap behind a password: locked at start
and after the window has been away as long as the user chose, or at
once with Ctrl+Alt+L. While it is locked the binary draws only its
`LockScreen` (a call still rings over it) and tells every account's
`Notifier` to post nothing but "New message" (`Notifier::set_private`).
A chat locked from its menu (`ChatList::set_locked`, on this computer
only; Lock chat is always offered, and with no password set it says
one must be set first and opens the settings' Privacy page) leaves
the list for the Locked chats folder; opening it emits
`LockedChatsRequested`, which the binary answers with a `LockScreen`
asking the password before `ChatListView::show_locked`. The binary keeps
the locked chats out of message search and of notifications
(`Notifier::set_hidden`), closes them when natizap locks, and unlocks
them all once no password is set. It is a privacy screen, not
encryption: the stores stay as they were.
The privacy blur (Settings, under Privacy, kept in `lock.conf`) hides
chat names, then previews, then the open conversation's messages
behind soft bars and a cover — GPUI cannot blur what is drawn, so the
text is not drawn — returning while the pointer rests on the row,
header or messages, or on a press. Ctrl+Shift+H blurs everything at
once and again to show it, except in a call, where those keys still
hang up. A chat blurred from its menu (`chats.db`, this computer only)
hides its name, preview, header and messages whatever the setting
says. The binary tells the list and each pane what hides on every
draw (`Root::tell_blur`); tab titles hide with the names.
A chat snoozed from its menu (`ChatList::set_snoozed`, on this computer
only) leaves the list for the Snoozed folder and stays silent until it
wakes on its own; the lock outranks a snooze and an archived chat stays
archived. Archiving applies once and stays: the app-state replay of an
archive a chat already stands under (at every reconnect, under either
address) is a silent no-op, nothing rewritten or logged, and a replay
older than the newest archive decision this run never undoes a manual
unarchive (or archive); a newer phone action still lands. Muted and
archived chats stay silent unless the archived-mentions setting is on, when a group message mentioning or
replying to the user notifies with the notification box and a chime,
even while the window is in use and the chat is not on screen; alert
words notify the same way there, never through a snooze. A message
in a chat that is not on screen notifies with the box and a chime
even while the window is in use (the other-chats choice governs
both); the chat on screen neither boxes nor chimes. Exporting a chat asks its format (text, page, both, JSON in the
agent tools' shape with a media manifest, or one zip with the
attachments and the JSON), whether attachments go too and how far back;
only what is on this computer goes, and a locked chat cannot be
exported.

The notifications' `Focus` is Do Not Disturb: turned on by hand for a
while (Ctrl+Alt+D, the rail's moon, or its settings page) or by a weekly schedule. The moon is lit while it holds and says until when; a click toggles it, a right-click opens its settings page for the schedule and the chats let through. While
it holds, the binary hands every account's `Notifier` and `CallDesk` the
chats let through, by every address they go by (`Notifier::set_hushed`,
`CallDesk::set_hushed`): the rest neither chime nor notify, and their
calls show in the window without ringing. A chat's menu lets it through
(`LetThroughToggled`, answered with `Focus::allow`), and the binary tells
the chat list which are (`ChatListView::set_let_through`). Its
`FocusBadge` in the title strip says until when, and a click ends it.

`natizap headless` runs natizap without a window, for a server: the
binary builds only each account's `Stores` (the link and the stores it
fills, connected to one another as in the window) and the `McpServer`
on the first, prints each
pairing QR code (`QrMatrix::text`) on standard output, and runs an
`Updater::unattended`, which installs each update and quits for the
service running natizap (systemd, set up by
`packaging/linux/install-headless.sh`) to start the new version.

The binary builds the features once per run and keeps them in its `Shell`,
not in the window: with the tray choice on, natizap's icon shows in the
tray while it runs (`natizap-tray`'s `Tray`, whose `TrayAction`s reopen it
or quit); turning the choice off takes the icon out at once, turning it
on puts it back, and with it off no icon ever shows. Closing the main
window (its X, Alt+F4, the taskbar's Close) hides it in the tray while
the tray choice is on and its icon shows — no warning, natizap keeps
running — and the tray icon's click or Open, a notification, or
launching again brings it back as it was; turning the tray off while
hidden shows it again. With the tray off, or its icon not showing,
closing exits directly, warning first when more than one chat is open,
exactly as the tray's Exit and Cmd+Q do. On Windows the hide and the
restore are synchronous `ShowWindow` calls in the patched
`gpui_windows`, never queued foreground tasks, and a failed dispatcher
wake post clears its flag so foreground tasks cannot stall for good
behind a hidden window. A chat's own window closes only
itself. Only one natizap runs per
data directory: a later launch asks the running one to show itself and
exits.

## Document reader

Documents open inside the app, from a chat and from the media, links and
docs window alike, in one reader with tabs: opening another document adds
a tab instead of replacing the one showing (the same file already open is
switched to, not duplicated), the tab strip switches and closes tabs, and
its "Open in new tab" button picks files from disk into new tabs. Closing
the reader — its X, Escape, a click outside, Reply, Forward or Go to
message — closes every tab and deletes every tab's drawn pages. A PDF
scrolls continuously, its pages stacked and drawn lazily near the ones
showing (never the whole document at once), the page number following the
scroll; clicking a page's left or right half still turns to the page
before or after it, a drag still selects its written text, and the
arrows, page jump, zoom (buttons, Ctrl+wheel and pinch at the cursor),
copy page/all text and the header's Reply, Forward and Go to message all
keep working per tab. PDF text search (the search button or Ctrl+F)
counts its hits, steps next and previous through them, scrolls to each
and lights it up on its page; a scanned page holds no written text to
find, and the reader says so rather than finding nothing in silence.
Word, Excel and PowerPoint files (`.docx`, `.xlsx`, `.pptx`, read as the
zip of XML they are, with `zip` and `quick-xml`), Markdown and plain text
open in the same reader as text: headings, lists, tables, sheets and
slides in reading order, zoom scaling the text, copy all text, and a
"Show more" step for a long document instead of drawing it whole. It is a
reader, not Office: layout, pictures, charts, formulas as written, number
formats (dates, currency, percent show as the stored number) and slide
positions are not reproduced, and "Open external" remains for the whole
document. Reading is capped (part size, text, blocks, sheet rows and
columns) and a cut document says it was cut. Other document kinds keep
opening in the system's app.

## Architecture: one crate per feature

The project is **modular**: every feature is its own crate. This is the main
organizing rule of the codebase.

- **Feature crates** (`crates/natizap-<feature>`) own everything about one
  feature: its types, logic, errors, persistence and tests. A change to a
  feature should land in its crate and nowhere else.
- **The binary crate** (`crates/natizap`) only wires feature crates together:
  configuration, startup, and connecting features to each other. It holds no
  feature logic.
- **Shared crates** hold only what several features genuinely need (for
  example `natizap-core` for common domain types, or a crate for a shared
  infrastructure concern). Create one only when a second feature needs the same
  thing; never move code there "just in case". A shared crate must be more
  stable than the crates that use it.
- **Dependency direction:** `natizap` → feature crates → shared crates. A
  feature crate must not depend on another feature crate. If two features need
  to talk, define the contract (a trait or plain types) in a shared crate and
  let the binary connect them.
- **Public surface:** each crate exposes a small, documented API from its
  `lib.rs`; everything else is `pub(crate)` or private. Other crates never
  reach into a crate's internals.
- **Adding a feature** means adding a crate: `cargo new --lib
  crates/natizap-<feature>`, inherit workspace metadata and lints, register
  any dependency in the root `[workspace.dependencies]`, and add a row to the
  table below.

### Crates

| Crate             | Kind    | Role                                                     |
| ----------------- | ------- | -------------------------------------------------------- |
| `natizap`         | binary  | Entry point; wires the feature crates together.          |
| `natizap-session` | feature | Pairing lifecycle and the pairing screen.                 |
| `natizap-status`   | feature | Status updates: the list, the viewer, replies and posting. |
| `natizap-stickers` | feature | Favorite stickers synced with the phone, and their picker. |
| `natizap-protocol` | shared  | Owns the WhatsApp client; fans its events out to features. |
| `natizap-sqlcipher` | shared | Builds SQLCipher (LibTomCrypt) for rusqlite; depended on by protocol and backup so every binary linking libsqlite3-sys finds sqlcipher.lib. |
| `natizap-calls`    | feature | Voice and video calls placed and answered, and their history. |
| `natizap-chats`    | feature | Chat list synced from WhatsApp, cached in SQLite, and its view. |
| `natizap-contacts` | feature | Profiles of people, businesses and groups, and your own, editable. |
| `natizap-messages` | feature | Message store, the open conversation and sending.         |
| `natizap-notifications` | feature | Chimes for messages arriving outside the chat on screen, and Do Not Disturb. |
| `natizap-outbox`   | shared  | Turns a picked file into a message or status to send.     |
| `natizap-playback` | shared | Media engine: static FFmpeg decoding, cpal sound, clock. |
| `natizap-player`   | feature | The video player the media carousel plays videos on.     |
| `natizap-profiles` | shared  | Profile pictures: fetched on sight, cached on disk, made to upload. |
| `natizap-speech`   | shared  | Speech to text on this computer: whisper.cpp and its model. |
| `natizap-spelling` | shared  | Spelling checked on this computer: Hunspell dictionaries, pt-BR and en. |
| `natizap-ocr`      | shared  | Text read from photos on this computer, so search finds them: ocrs detection and Latin recognition, PaddleOCR English and Arabic recognition, banded reading of tall scans. |
| `natizap-translate` | shared | Messages translated online by Google's free service (no key, text leaves the computer) or on this computer by OPUS-MT models run by candle. |
| `natizap-ui`       | shared  | Theme, fonts, icons, window frame and the component library. |
| `natizap-themes`   | feature | Native and user-made themes, the one in use, and their editor. |
| `natizap-tray`     | feature | The tray icon that reopens or quits natizap.             |
| `natizap-launcher` | feature | The Linux desktop entry giving the dock the brand icon. |
| `natizap-update`   | feature | Finds, downloads and installs new releases from GitHub.   |
| `natizap-mcp`      | feature | MCP server: agents list chats and contacts, read, search and send messages. |
| `natizap-calendar` | feature | Calendar: plans agreed in chats, detected locally by rules, and events. |
| `natizap-channels` | feature | Channels followed: their posts, reactions, following by link, muting. |
| `natizap-groups`   | feature | Communities and their groups, opened or joined; new groups made. |
| `natizap-backup`   | feature | Encrypted backups of the local data, scheduled, and restoring one. |
| `natizap-accounts` | feature | Several accounts at once: their folders, switching, adding, removing. |
| `natizap-lock`     | feature | The app lock: a password before natizap and the locked chats show. |
| `natizap-layout`   | feature | The sizes of the window's parts and the hidden chat list, kept. |

Keep this table current when a crate is added, renamed or removed.

### Runtime model

- GPUI owns the main thread and its own executor. The protocol client
  (`whatsapp-rust`) needs Tokio, which runs on worker threads registered with
  `gpui_tokio::init`; spawn Tokio work with `gpui_tokio::Tokio::spawn`.
- Only `natizap-protocol` talks to the client's lifecycle. Features call
  `Protocol::subscribe` with the event kinds they need and translate those
  events into their own types; `whatsapp-rust` types do not leak into a
  feature's public API.
- Heavy event processing (history sync, persistence) runs on GPUI's
  background executor; only the resulting state is applied to GPUI entities
  with `entity.update`, followed by `cx.notify()`. Never block the UI thread
  on protocol, storage or network work.
- GPUI comes from Zed's Git repository pinned to one commit. The root
  `[patch.crates-io]` mirrors the patches Zed applies at that commit, and
  `patches/gpui` is GPUI itself at that commit, wrapping right-to-left
  text; update all three together when bumping the pin.
- `whatsapp-rust` comes from upstream's Git repository pinned to one commit
  of main: the 0.7.0 release drops a phone's voice in video calls, and the
  pin carries the audio-sticker unwrap (#2110) a sticker with sound needs
  to be classified and delivered. Move to a release once one carries
  those fixes. It is used without its `signal` feature: the GUI owns
  shutdown.
- `patches/` holds copies of upstream crates carrying a fix upstream has
  not made, wired through a `[patch]` section and excluded from the
  workspace; `patches/README.md` says what each changes and why. Keep the
  change minimal and marked `natizap:`, and drop the copy once a release
  carries the fix.
- Sharing the screen goes through the desktop portal and `PipeWire` on
  Linux, where the desktop asks what to share, and through `xcap` on
  Windows and macOS, where natizap's own dialog asks.
- On Linux natizap allocates with jemalloc (`tikv-jemallocator`, tuned
  in `.cargo/config.toml`): glibc's per-thread arenas kept hundreds of
  megabytes freed long ago.
- Media plays inside natizap: FFmpeg is compiled from source and linked
  statically (`ffmpeg-next`'s `build` feature), decoding runs on a dedicated
  thread, and sound goes through `cpal`. Never hand media to system players
  or link system codec libraries.

### Visual design

- Every color, font and icon comes from `natizap-ui` (`theme`, `Icon`);
  feature crates never hard-code hex colors or font names, so the look
  changes in one place.
- Colors come from the active `Theme`, a GPUI global: read it with
  `cx.theme()` (`ActiveTheme`), copy it (`let theme = *cx.theme();`) and
  pass it as a `Theme` to helpers that draw without a context. Data built
  off the UI thread never holds colors: it holds what picks one (a name's
  `Tint`), and the color is read from the theme when drawn.
- The native themes (`theme::NATIVE`) start with Graphite, natizap's own:
  near-black surfaces (`deep`, `panel`, `pane`, `raised`, `line`) with a
  single orange accent (`accent`) reserved for unread counts and primary
  actions. `mint` and `alert` only signal state. After natizap's own come
  ports of well-known palettes (Catppuccin, Dracula, GitHub, Nord, …),
  dark ones in `theme/dark.rs` and light ones in `theme/light.rs`, true to
  the original except where a colour would not read. Every native theme
  keeps text, names, links and code readable on its surfaces; a test
  checks the contrast.
- Floating surfaces (bubbles, menus, the composer field) are glass:
  `Theme::glass` gives them a faint rim (`edge`) and a soft shadow.
  There is no backdrop blur: GPUI cannot blur behind an element, and GNOME
  does not blur behind windows.
- Type: Figtree (`UI_FONT`) for interface text; Bricolage Grotesque
  (`DISPLAY_FONT`) only for the wordmark, headings and avatar initials.
- Pictures drawn with `img` sit inside `natizap-ui`'s `pictures`, with
  the `PictureSize` they are drawn at: it decodes them no bigger than
  that and lets them go once off screen. Left to GPUI, every picture is
  decoded whole and kept for the rest of the run.
- Emoji come from the bundled `Natizap Emoji` font, the fallback of
  `base_font()` set at the window root; never draw emoji as images or pick
  font weights to dodge monochrome glyphs. Rebuild the font with
  `scripts/build-emoji-font.py` (needs fontTools) to update it.
- `natizap-ui` is the component library: one module per component under
  `components/` (button, badge, tooltip, …). Features build with these
  instead of styling their own buttons, badges or menus.
- The components window (`Gallery`, Ctrl+Alt+G) renders every component in
  every state. It is where the look is reviewed, and it is the one exception
  to "no dead code": a component may exist before a feature uses it as long
  as the gallery shows it.
- The app draws its own window frame, since GNOME on Wayland leaves
  decorations to the client. The main window has no title bar
  (`bare_window_frame`): the rail, headed by natizap's mark, and the side
  column reach its top, and a `title_strip` takes a row of its own over
  the chat area, moving the window and holding its buttons; on Windows
  it replaces the system's title bar, in the theme's colour. Other windows keep a title bar
  (`window_frame`).

## Workspace conventions

Cargo workspace (resolver 3, edition 2024). Every crate lives in `crates/` and
is picked up automatically by `members = ["crates/*"]`.

- Shared metadata (`version`, `edition`, `rust-version`, `publish`) is
  inherited with `x.workspace = true`.
- Every dependency is declared once in the root `[workspace.dependencies]` and
  pulled into crates with `dep.workspace = true`. Never pin a version inside a
  member crate.
- Every crate has `[lints] workspace = true`. Do not weaken lints per crate; if
  an exception is truly needed, use a narrow `#[expect(lint, reason = "...")]`
  at the item, never `#[allow]` at the crate root.
- Do not create crates, modules or traits for features that do not exist yet.

## Design rules (untangle principles)

The guiding question for every change is: **should these pieces change
together?** Pieces that change together live together; pieces that do not are
not tied; everything depends on what changes less. These rules come from the
`untangle-codebase` skill and apply to new code from day one, so the codebase
never needs a big untangling pass.

### No hidden links

- **No copies** of logic, constants or lists. One source of truth; derive the
  rest from it.
- **No global mutable state** or files shared implicitly between modules. Pass
  dependencies explicitly (function arguments, struct fields).
- **Colocate by domain, not by layer.** A feature's types, logic, errors and
  tests live in the same module/crate, not spread across `models/`,
  `services/`, `utils/`.
- **Explicit over implicit.** If callers must follow a call order or
  convention, encode it in the type system (constructors, builders, typestate,
  RAII guards) instead of documenting it.

### No needless links

- **Encapsulate.** Keep fields and helpers private; expose the smallest `pub`
  surface. Prefer `pub(crate)` to `pub` inside a crate.
- **Dependency direction.** Stable code never imports more volatile code.
  Domain logic does not depend on I/O, frameworks or transport; those depend on
  it (use traits at the boundary when there is more than one implementation).
- **Caller vocabulary.** A general function must not take parameters only one
  caller understands. Move that logic to the caller.
- **Deep modules.** Small interface, substantial behavior. A module whose
  interface mirrors its internals is a sign it should be merged or redesigned.

### No surplus

- No pass-through wrappers.
- No speculative generality: no extension points, generic parameters, feature
  flags or config for things that do not vary today.
- No dead code. Delete it; Git remembers.

### Special cases are design feedback

An `if` for one value, a parameter for one caller, a swallowed error, a retry
or sleep, a disabled test: each one is a requirement the design does not
account for. Before adding one, look for the design change that makes it
unnecessary. If it must stay, comment on the external reason.

## Rust practices

- Before every commit, all of these must pass with zero warnings:

  ```sh
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```

- **Errors:** library crates define typed errors with `thiserror`; the binary
  may use `anyhow` at the top level. Propagate with `?` and add context. Never
  swallow an error silently.
- **No panics in normal paths:** no `unwrap`/`expect` outside tests. When an
  invariant truly cannot fail, use `expect` with a message that states the
  invariant, under `#[expect(clippy::expect_used, reason = "...")]`.
- **No `unsafe`** (forbidden at workspace level).
- **Types over primitives:** use newtypes and enums to make invalid states
  unrepresentable; prefer `&str`/`&[T]` in parameters and owned types in
  return values; avoid needless `clone`.
- **Logging:** use `tracing`, not `println!`/`eprintln!` (except CLI output
  that is the program's actual product). A panic anywhere is written,
  synced, to `yayachats.log` by the hook installed at startup, and work
  that hands sound or pictures to a native library (whisper, FFmpeg)
  notes a synced breadcrumb before each stage and catches panics into
  an error the user is shown: a native abort cannot be caught, so the
  log's last line must name the stage it died in, and the window must
  never simply vanish with no evidence and no dialog. Voice-note
  transcription goes further: whisper hears the note in a helper
  child (this executable again, hidden `transcribe-helper` argument,
  answered before the data folder is claimed), waited on off the UI
  thread with a deadline, so its abort or hang ends only the child
  and is shown under the note; live captions keep one such helper
  alive stretch after stretch (`transcribe-helper captions`), its
  abort or hang turning captions off with the reason logged and
  shown, never ending the app; the model runs on at most four threads
  and leaves the machine headroom, never starving the window. The
  Windows build pins whisper's ggml to the SSE4.2 baseline
  (`GGML_NATIVE` off, AVX/AVX2/FMA/BMI2/AVX512 off in the release
  workflow, cache key bumped with it): compiled for the runner's
  processor, the helper died on older machines with an illegal
  instruction (0xc000001d) before hearing a word. The breadcrumb
  before listening names the processor's features and the model
  file and size, and a processor without AVX2/FMA hears greedily
  instead of by beam search so it still finishes.
- **Async:** do not block inside async code; use the runtime's facilities.
- **Dependencies:** add one only when it earns its weight; prefer well
  maintained crates; enable only the features you use.

## File size

Keep source files at **500 lines or fewer**. Slightly over is acceptable when
splitting would scatter code that changes together; going well beyond that
(roughly 600+) means the file holds more than one concern and must be split
by responsibility, not by arbitrary line ranges.

## Comments and documentation

- Every `pub` item gets a `///` doc comment saying what it is for and any
  contract the type system cannot express (`# Errors`, `# Panics`).
- Every crate root has a `//!` comment describing the crate's role.
- Comments explain **why**, never **what**. Keep comments about things outside
  the code (external APIs, protocol quirks, workarounds and their cause).
  Do not write comments that restate the implementation.

## Tests

- Test behavior through public interfaces, not internals, so refactors do not
  break tests when behavior is unchanged.
- A test must be able to fail on a real regression. Do not write tests that
  mirror the implementation or that cannot fail.
- Unit tests live next to the code in `#[cfg(test)] mod tests`; cross-crate or
  end-to-end tests live in the crate's `tests/` directory.
- Never disable a test to get a change through; fix the cause.

## Commits

Follow [Conventional Commits](https://www.conventionalcommits.org/):

```
<type>(<optional scope>): <imperative summary>

<optional body: why the change was made>
```

- **Types:** `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `style`,
  `build`, `ci`, `chore`, `revert`.
- **Scope:** the crate or area, e.g. `feat(natizap): ...`.
- **Imperative mood**, lowercase, no trailing period, at most ~72 characters:
  `fix(parser): reject empty input`, not `fixed parser` or `fixes parser`.
- **Atomic:** one logical change per commit. It builds, passes the checks
  above and can be reverted on its own. Do not mix refactors, formatting,
  and behavior changes in one commit; split them.
- Breaking changes use `!` after the type/scope and a `BREAKING CHANGE:`
  footer.

Football (ESPN live events, unofficial, no key) and prayer times (calculated locally, no API) are rail places in `natizap-extras`; `remote-switches.json` keys `football`/`prayer` false hide each whole and stop polling/reminders, like `recording`. A prayer reminder also rings the azan (the user's sound file, else a built-in generated melody) and shows it as an incoming-call-like card over any place — prayer name and time, city/method details, Silence, Open Prayer and Dismiss — until dismissed or five minutes past the prayer; `prayer` false takes the card down and silences it. The prayer pane is built with the main window (not on first opening its place) so the reminder works over the chats; it also shows an azkar pill under the title strip's right end for five seconds (click dismisses), rotating a local Arabic list, with on/off, at-startup/every-hour/after-prayer and Show-now controls in the Prayer place, persisted in extras.conf (`azkar`, `azkar_when`, `azkar_at`); `prayer` false hides and stops it too.
