# AGENTS.md

This fork is **YAYAChats**, modified from natizap (AGPL-3.0-or-later,
original copyright notices kept). Display name and brand icon are
YAYAChats (`brand/yayachats-icon.svg`). Cargo builds the binary as
`YAYAChats` (`[[bin]]` in `crates/natizap/Cargo.toml`, `autobins` off),
so on Windows the process is `YAYAChats.exe` everywhere — Task Manager,
taskbar, restart and MCP child launches (they run `current_exe`) — with
the brand icon embedded as resource 1 and YAYAChats
FileDescription/ProductName/OriginalFilename in its version
information (`crates/natizap/natizap.rc` via `build.rs`). The installer
lays it down in `Programs\YAYAChats` (a fresh install; Inno reuses the
previous folder on upgrade and deletes the old `natizap.exe` and loose
`.ico` files there); shortcuts take their icon from the executable
itself. The Windows AppUserModelID is `YAYAChats` in both
`set_app_identity` and the installer shortcuts, and the GPUI window
classes are `YAYAChats::Window`/`YAYAChats::PlatformWindow`: an old
taskbar pin (AUMID `natizap`) keeps the old icon until the user unpins
and re-pins once. The name shown on the phone under Linked devices is `YAYAChats`
(`DEVICE_NAME` in `natizap-protocol`, sent as the device props OS on
pairing; an already-linked device keeps its old name until relinked).
Internal crate names, the Linux and macOS installed
executable name (`natizap`; packages rename the Cargo output), the
Linux Wayland `app_id`, the data directory (`natizap`) and config files
stay `natizap` so existing logins and settings survive.

Rules for AI agents and contributors working in this repository. They are
binding: follow them on every change, and update this file in the same commit
when a rule changes.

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
list, `labels.conf` for the colored labels put on chats, synced with the phone's custom lists (the built-in lists stay the phone's; sync can be turned off in the settings' Labels page, and a failed send never undoes a local change), `crm.conf` for the contact notes, tags and follow-ups kept here (a picked date, or a no-reply timer from my last outgoing message that their reply cancels; due ones ring through the `Notifier` and group in the chat list's Follow-ups filter), `messages.db` for messages, `notifications.conf` for notification
settings and the alert words that notify even in muted chats, `focus.conf` for Do Not Disturb (by hand, its schedule and the chats let through), `calls.conf` for the call settings (ringtone, devices, volumes, the ringing card's place, the docked call's height, the floating one's width, the small floating call window's place and the recording choices: its folder, auto-record, the consent note and telling the other end), `conversation.conf` for chat settings (the translation target, the chats set to auto-translate, and the smart-reply switch, its per-chat hides and the user's templates; kept translations live in `messages.db`), `themes.conf` for the chosen theme, language, glass and motion and `themes/` for the user's own, `stickers.db` for favorite stickers, `status.db` for the last
day's status updates, the status saver's favourites, its auto-save
switch and the copies it kept, and `media/status/` for their files
(a saved copy is copied into the chosen download folder under the
account's number, the poster's name, `Status` and the post's date,
else `media/status-saved/` in the same shape; it stays after the
status expires or is deleted, and saving never marks a status seen
— status media already downloads in the background for everyone, so
saving only copies the file), `calls.db` for
the call history, `calendar.db` for the calendar's events and the plans
waiting to be added, `channels.db` for the channels followed, their
latest posts, the account's own reactions and each channel's
automatic-download rule, `channels.conf` for whether channel media
downloads on sight (off by default; a press always downloads, into
the chosen download folder under the account's number, the
channel's name and the post's date, else `media/channels/`;
chat downloads likewise land under the account's number, the
chat's name and the message's date, and files in the older
undated or pre-account folders keep being found where they are;
Download all shows only while files remain, saying how many,
and fetches them into the download folder, while Save all to…
copies only the already-downloaded files to a folder the user
picks — album pills, message and channel menus, the marking bar
and the channel feed's media row all follow this), `communities.db` for the communities and their groups, `mcp.conf` for what AI agents may do, `lock.conf` for the app lock's password (kept only as a slow hash), when it locks and how much the privacy blur hides, `tray.conf` for whether closing leaves natizap in the tray, `autodownload.conf` for the app-wide hold on automatic downloads in archived chats, `layout.conf` for the sizes the user dragged the window's parts to, whether the chat list is hidden and the spaces the chat area holds, their panes and the chats each holds
as tabs, `backup.conf` for where and how often backups go, `models/` for the speech model voice notes are transcribed, dictation written down and calls captioned with, the models photos are read with for search and the ones messages are translated with (each downloaded
once, when the user agrees), `dictionaries/` for the spelling
dictionaries the system lacks and `spelling.txt` for the words the user
added to them, `media/` for downloaded
attachments, `media/thumbs/` for the small copies media grids draw,
`media/maps/` for the OpenStreetMap tiles and the maps of shared places
drawn from them,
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

Pairing advertises the win_hybrid device-props row whole (UWP,
require_full_sync, 365-day limit, on_demand_ready and
complete_on_demand_ready, os YAYAChats): the browser row left fresh
links with chat names but no messages and the phone ignored
on-demand history requests, so an empty chat asked and asked and
nothing arrived. Device props travel at pairing; a link made
before this keeps its old row until relinked. An empty chat's
on-demand request counts back from just after its latest known
message, never a future anchor, retries a few times while
unanswered, and its card says what the last ask did.

A bubble's time sits under its text in a column, never beside it in
a wrapping row: that row squeezed the styled text to its minimum
width on Windows, collapsing the bubble to a dot and the clock with
the words invisible (call cards, plain text, still showed). The
chat list keeps its preview message's id (`preview_id` in
`chats.db`), and an empty chat's on-demand history request anchors
on that real message; an empty anchor id is one the phone does not
know and it answered nothing. Storing a slice of changes isolates
each change under its own savepoint, so one bad row in a history
chunk cannot roll back the whole slice. Rows with nothing to show
are not drawn. An empty or stuck chat's card offers Copy
diagnostics: history-sync counts this run, store totals, rows for
the chat and its addresses, the store fallback state, the store
file's size and modified time, its WAL, and the recent store/history
log lines (also appended to `yayachats.log` beside the store, capped
at 1 MiB and rotated to `yayachats.log.1`; a Windows release has no
console, so the log file and the diagnostics are the evidence). A
`LoggedOut` event alone never clears the message store or the chat
cache — it also fires on a phone unlink or a dropped session, and
the history cannot be synced again. Each store keeps its owner's
JID (the linked account's, device part stripped, in an `owner`
table), and the one clear there is a pairing whose JID differs from
the owner's, so relinking the same account keeps everything and a
different account never reads the previous one's history; explicit
log out deletes the account folder at the next start by the user's
choice. If `messages.db` will not open, only a busy/locked store is
retried (another copy still closing); any other error banners over
the conversation at once and the run falls back to memory, with the
file left exactly where it was — never moved aside, replaced or
deleted, since a fresh store in its place would bury history
WhatsApp will not send again.

A chat whose rows have not been read in 15 seconds says so and offers a
retry (`MessageLog::reopen`) instead of loading forever; the store
worker shows its seats between bounded batches of queued inputs, so a
history-sync backlog cannot starve an opened chat, and opening
`messages.db` retries a busy/locked store for a while before falling
back to an in-memory store (which would make every chat look empty),
logging the path either way. At start, if the `natizap` data folder has no link or
messages yet but a sibling `YAYAChats` folder does, its files are
copied in (nothing overwritten or deleted), so a rename can never
orphan the history.

Local stores are migrated, never dropped and rebuilt: WhatsApp sends the
history only once, right after linking, so lost data cannot be synced
again. Each store keeps an append-only `MIGRATIONS` list. A migration
that cannot run stops the whole store opening (the translations table
once named a column `into`, a reserved word in SQLite, and every chat
looked empty while calls still showed from `calls.db`): never name a
column a reserved word, and the message store's `every_migration_runs`
test opens a fresh store so a bad migration is caught. A migration that
never succeeded anywhere may be edited in place, since no store has it
applied and the failed transaction left `user_version` and the rows
untouched.

Features talk to each other only through the binary: the chat list emits
`ChatSelected`, the binary opens that chat in `MessageLog` and tells
`ChatList` it is on screen; its `ChatOpenedBeside` (Open beside, or a
Ctrl+click) splits the focused pane and opens the chat there: the chat
area is the layout's `PaneTree`, rows and columns split as an editor
splits its own, as many as fit at `LEAST_PANE` each, the gaps between
them dragged to resize them (a double click evens them out). A chat
dragged from the list (`DraggedChat`) opens in the pane it is let go in,
or in one split off the edge it is let go on; one already on screen
moves its pane there. Each pane holds its chats as tabs (the layout's
`Tabs`), headed by a row of them: a click in the list shows the chat
in the pane's passing tab, which the next click takes over, until a
message sent there (`MessageSent`) or a double click keeps it; the
list's `ChatOpenedInTab` (a middle click, or Open in new tab) and Ctrl+T
open a kept one beside it; only the tab shown is open in `MessageLog`, and a pane closes with
its last tab; the tab shown (a space's, in the title strip, likewise)
is framed in the theme's accent, a passing one's frame fainter. A tab dragged out of its row moves to the pane it is let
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
binary forwards to the chat list's preview. `ConversationView` emits
`DraftsChanged`, which the binary hands to `ChatListView::set_drafts`, so
a chat left with unsent text says so. A right click on a chat in the list
archives, mutes, pins, marks it read or blocks through `ChatList`
itself; its submenus (download files automatically, labels and their
edit picker, snooze) fly out beside the menu, which stays showing,
flipping to its left when the window has no room on the right; a
flyout (every `natizap-ui` `Menu` flyout, the channels' included)
hides shortly after the pointer leaves both its parent entry and the
flyout panel — a short grace lets a diagonal move into the flyout
land, hovering another parent swaps to it at once with no rest delay
(menus draw instantly, no entrance animation to replay on a swap, and
both panels keep their estimated width so the pair never shifts), and a row opening no
submenu or leaving the menu counts as away — while Escape or a press
outside both panels closes them; clearing or deleting it emits `ChatForgotten`, which the binary
answers with `MessageLog::forget`, closing the chat if it was open. Photos and videos open in the
conversation's carousel, whose bar and right-click menu (and a photo
message's menu) offer Edit and Edit and resend: `natizap-ui`'s photo
editor (crop, rotate/flip/straighten, filters and adjustment sliders,
pen, shapes, highlight, text, emoji stamps, numbered markers, mosaic,
eraser, eyedropper, border, watermark, export size/format/quality,
undo/redo/reset over every step) over the window, then a preview bar
to send the edited copy as a new photo through the attach preview
(pasted, dropped or picked files wait in a capped panel over the
chat alone, inside its borders clear of header and composer, the
picture fitted inside it with caption, send and thumbnails always
showing), save it as `yayachats-edited-<date>` or copy it, the original
untouched; Edit and resend skips the bar straight to the attach
preview; when it lands on a video, `ConversationView` emits
`PlayRequested`, which the binary answers with a `PlayerView` handed back
through `ConversationView::show_player`. Voice notes and audio files play
inside their bubble; both players share `natizap-playback`. A sticker
with a sound (WhatsApp sends it as a separate audio file beside the
sticker image) shows a speaker badge and plays or pauses it on click,
never on sight, through the same player as voice notes. A double click anywhere in a message's row, the empty space beside the bubble included, replies to it (controls and links keep their own double clicks, and bulk-select marking wins over it), as its
Reply action does; links keep their own clicks, and a thumbnail's
single click waits a beat to tell the two apart. `MessageLog`
also emits `ForwardRequested`, which the binary answers with the chats'
`ChatPicker`, handing the chosen chats back to `MessageLog::forward`. The
conversation emits `ProfileRequested` from its header, which the binary
answers by showing the contacts' `ProfilePanel` beside it; its tag button
and tag chips beside the call buttons ask with `notes` set, so the panel
opens on the contact's notes and tags at its top, ready to edit, and the
binary tells each pane on every draw what tags its header shows and
whether anything is kept (`ConversationView::set_header_notes`, from the
chat list's book; a group keeps its notes, tags and follow-up under
its own JID and shows the same chips and button, channels and your
own chat show no button).
The panel emits `TileOpened`, `MediaRequested` and `StarredRequested`, which the binary
answers with `ConversationView::show_tile`, `ConversationView::browse_media`
and `ConversationView::browse_starred`. A group's profile runs the group
for its admins (name, description, picture, members, rules, invite link,
join requests, and group tools: member list CSV (name, number as
`+` and digits, admin, saved contact, joined blank; all, saved-only
or unsaved-only, and copying the numbers), inactive members by the
history on this computer only, and adding members in bulk one by one from
pasted numbers; non-admins see why those are not theirs) and lets anyone leave; its `MembersAddRequested` the binary
answers with the chats' `ChatPicker::people`, handing the people chosen
to `ProfilePanel::add_members`. `Notifier` hears
new messages itself; the binary tells it whether the window is focused,
which chat `MessageLog` has open and which chats `ChatList` has muted or
archived, and it chimes for messages anywhere else. While the window is in the
background it also posts system notifications; clicking one emits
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
grid button opens the all-chats media browser (`MediaBrowser::new_global`
in `natizap-messages`), every account's media, docs, links and starred
messages in one window (each account's first read capped, locked chats
left out altogether, archived ones badged, blurred names hidden while
the privacy blur holds, the channels' kept posts behind a switch),
searchable by chat, account, sender, file name and caption with
account and chat filter dropdowns; the shell keeps every account as
the browser reads it (`Shared::media_accounts`, channels' kept posts
cached until that account's channels change), a pick belonging to
another account switches to it first (`Shared::pending_media`), and
right clicks download, save, show in folder and forward through the
item's own account or channel. Its Settings button opens `natizap-ui`'s `SettingsWindow`, a sidebar of
categories whose pages each feature brings, headed by a search box that
finds settings across every page by name or meaning (each page lists its
settings with `SettingsPage::searchable`; a match jumps to its page
naming the setting, Escape clears the search): the themes' `ThemeSettings`,
the notifications' `NotificationSettings` and `FocusSettings`, the messages'
`ChatSettings`, the chats' `LabelSettings`, `DownloadSettings` (the download queue: active, queued,
paused and failed attachments, pausing stops one and resuming restarts
the file, as WhatsApp serves whole files only; only a few attachments
download at once, asked-for ones included, the rest queueing, and an
expired link whose sender's phone does not upload it again in time
fails instead of hanging) and `StorageSettings`
(what downloaded attachments take per chat and type, the largest files,
duplicates and cleaning up old media, a chat's Clean up… opening the
cleanup dialog scoped to that chat; every deletion asks first with
the count, size and what goes, and reports what went and what could
not; deleting a file clears its recorded path and remembers the
message as forgotten, so it can be downloaded again when asked for
but never downloads again on its own, and locked chats and view-once
media are counted but never swept), the calls' `CallSettings`, the channels' `ChannelSettings`, the
status saver's `StatusSettings` (auto-save favourite contacts'
statuses and who they are; favourites are also set from a status
row's right click, a post is saved from the viewer's save button,
and the kept copies show in the status pane's Saved statuses
gallery, opening in its own viewer with show-in-folder and delete), the accounts'
`AccountSettings`, the agents' `AgentSettings`, the backups'
`BackupSettings` and the lock's `LockSettings`, and
your avatar opens the contacts' `OwnProfile` in place of the chat list,
which emits `OwnProfileClosed` to go back. Its Status button shows the
status' `StatusPane` there instead; the pane's `StatusOpened` and the chat
list's `StatusRequested` (a ringed avatar) open a `StatusViewer` over the
window, whose `StatusPlayRequested` the binary answers with a `PlayerView`
and whose `StatusReply` it sends through `MessageLog` in the poster's chat.
The binary tells the `StatusBook` who people are and who the account's
contacts are, and the chat list who has a status
(`ChatListView::set_status_rings`). Its Calls button shows the calls'
`CallsPane`, whose `CallChatRequested` opens that chat. The call history
(`CallLog`) emits `CallsFiled` for the calls it files, which the binary
hands to `MessageLog::file_calls` so each shows in its chat. The calls'
`CallDesk` lives in the `Shell` with the other features, so a call goes
on with the window closed; its `CallRang` opens a closed window. The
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
share where the desktop has none of its own. A call records only when
the user presses Record in the bar, the stage, the panel or the small
floating window (or turns auto-record on in Settings → Calls, off by
default): the first time a consent note is asked (don't-show-again and
telling the other end, both remembered), a red dot and clock show on
every call view while it goes, and both sides — the microphone as heard
here, even while muted, and the other end as they reach the speaker,
through `CallAudio::record` taps apart from the captions' — mix into a
WAV file in the recording folder chosen in Settings → Calls, else beside
the downloads under the account's number (the binary tells the desk the
download folder and number), else `recordings/` in the data folder, in
each a folder per contact and date; the settings list them and open
their folder, and a started recording's announcement goes through
`MessageLog::send_to` on the desk's `RecordingAnnounced`. The stage and the panel
show the desk's live captions: the other end's sound, overheard on its
way to the speaker (`CallAudio::overhear`), written down on a thread of
the calls' own with the shared speech model and, if asked, translated
with the shared translation models, both loaded only while captions are
on. The binary hands the
conversation the stickers' `StickerPicker` to show from its composer, sends what it emits as
`StickerPicked` through `MessageLog::send_sticker`, tells the conversation
which stickers are favorites, and passes its `StickerFavoriteToggled` to
the `StickerShelf`. The `Updater` stands alone: the binary only shows it in
the title strip. The `Calendar` hears messages itself and reads plans agreed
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
their `ChannelFeed` in the chat's area, both reading the `ChannelBook`;
a right click on a channel's name in the list opens its menu, its
automatic-download rule a ticked submenu flying out beside it as a
chat's does, and a right click on a post offers react (its own
flyout), forward (through the chats' picker, by `PostForwardRequested`
answered with `MessageLog::forward_request`), download, save as and
copy text or the channel's link; a channel photo or video opens in
the feed's own viewer over the window, where a photo's Edit opens the
same editor, its Done preview fitted inside the window with margins
and its bar in a row of its own under it (zoom controls, wheel, drag
and double click as in a viewer) with Forward
to…/Share/Send on its bar beside save/copy: a channel cannot be
posted to from here, so those ask through the chats' picker (by
`EditedPhotoForwardRequested`, answered with
`MessageLog::send_file_to`) and the edited copy goes to the picked
chats as a new photo, the chat carousel's bar,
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
`NewGroupForm`, whose `GroupCreated` opens the new group's chat.

The window lays itself out by its width: from 1280 pixels the chat
list, the conversation and a profile sit side by side; narrower, the
list folds to its pictures and a profile shows over the conversation;
under 900 the side column leaves for a drawer the rail slides out. The
sizes the user drags the parts to are the shared `Layout`'s.

Text is written in English and looked up when drawn (`natizap-ui`'s
`i18n`, `cx.tr`): each crate keeps its Portuguese catalog (`PT_BR`) beside
its code, the binary installs them all (`natizap::i18n`) in the language
the `ThemeBook` keeps and again on its `LanguageChosen`, and a test checks
every catalog and that every shortcut has a translation.

Each feature with keyboard shortcuts hands them over as
`natizap-ui`'s `Hotkey`s (its `hotkeys()`); the binary binds them all at
once (`bind_hotkeys`) and lists them in the shortcuts sheet (Ctrl+/), so
a shortcut is declared in one place. The same table feeds `natizap-ui`'s
`CommandPalette` (Ctrl+Shift+P), whose `CommandChosen` the binary
dispatches where the keyboard was. The chats' `SwitchChat` (Ctrl+K)
and `NewChat` (Ctrl+N) make the binary show their `ChatSwitcher`, whose
`ChatSelected` opens that chat as the list's does and whose
`PersonChosen`, a contact or a number with no chat yet, starts one.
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
also shows how to add natizap to the agents people use most. While an
agent works, the chats it works in say so, as someone typing does: the
binary hands `McpServer::at_work` to `ChatListView::set_agents_at_work`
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
be linked, or unlink one and delete its folder at the next start. A
notification or a call from an account not shown shows it.

The backups' `Backups` write the data
folder, sealed with a key only the user keeps (natizap keeps just its
public half), into a folder they choose, by a schedule or when asked;
its page in the settings is `BackupSettings`. A restore is unpacked
while natizap runs and put in place at the next start by
`natizap_backup::finish_restore`, before any store opens; the link's
keys (`session.db`) are never backed up nor replaced. The same page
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
archived. Exporting a chat asks its format (text, page, both, or one
zip with the attachments), whether attachments go too and how far back;
only what is on this computer goes, and a locked chat cannot be
exported.

The notifications' `Focus` is Do Not Disturb: turned on by hand for a
while (Ctrl+Alt+D, or its settings page) or by a weekly schedule. While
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
not in the window: closing the window leaves natizap running in the tray
(`natizap-tray`'s `Tray`, whose `TrayAction`s reopen it or quit), still
connected and notifying, and opening it again builds a fresh `Root` on the
same features. Without a tray, closing quits. Only one natizap runs per
data directory: a later launch asks the running one to show itself and
exits.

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
| `natizap-ocr`      | shared  | Text read from photos on this computer, so search finds them: ocrs. |
| `natizap-translate` | shared | Messages translated on this computer: OPUS-MT models run by candle. |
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
- The message worker has three input lanes: control (open/close/refresh a
  chat) first, history-sync chunks next, routine bulk (receipts above
  all) last; bulk drains in time-boxed bursts of large slices with the
  open seats rebuilt once per burst, and opening a chat also reads its
  rows straight from the store file read-only, bypassing the worker. A
  single FIFO queue let a history-sync flood after relinking keep every
  chat on "Loading messages…", and one input per pass with a seat
  rebuild apiece buried the phone's history answer behind 458 receipts;
  do not merge the lanes back. The worker runs on a dedicated thread,
  never GPUI's shared background pool (blocking database work there was
  starved by other blocking work while the queues grew), with a
  heartbeat watchdog that restarts it under a new epoch if work waits
  and it stops answering. Pure readers open the store read-only
  (`open_reading`): a read-write open takes an immediate write lock to
  check migrations and fights the worker's writes.
- GPUI comes from Zed's Git repository pinned to one commit. The root
  `[patch.crates-io]` mirrors the patches Zed applies at that commit, and
  `patches/gpui` is GPUI itself at that commit, wrapping right-to-left
  text; update all three together when bumping the pin.
- `whatsapp-rust` comes from upstream's Git repository pinned to one commit
  of main: the 0.7.0 release drops a phone's voice in video calls. Move to
  a release once one carries that fix. It is used without its `signal`
  feature: the GUI owns shutdown.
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
  that is the program's actual product).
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

- A chat with no messages kept here never stands blank: it shows loading, then an empty state whose button asks the phone for its history (counting back from now when there is no oldest message), asked once on its own when it opens empty and again when the connection returns.
