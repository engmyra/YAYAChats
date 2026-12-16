use std::borrow::Cow;

use gpui::{App, AssetSource, SharedString};

const FIGTREE_BOLD: &[u8] = include_bytes!("../assets/fonts/figtree/Figtree-Bold.ttf");
const EMOJI: &[u8] = include_bytes!("../assets/fonts/emoji/NatizapEmoji.ttf");

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf"),
    include_bytes!("../assets/fonts/figtree/Figtree-Medium.ttf"),
    include_bytes!("../assets/fonts/figtree/Figtree-SemiBold.ttf"),
    FIGTREE_BOLD,
    include_bytes!("../assets/fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf"),
    include_bytes!("../assets/fonts/noto-sans-arabic/NotoSansArabic-Bold.ttf"),
    include_bytes!("../assets/fonts/bricolage/BricolageGrotesque-SemiBold.ttf"),
    include_bytes!("../assets/fonts/bricolage/BricolageGrotesque-Bold.ttf"),
    EMOJI,
    include_bytes!("../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/jetbrains-mono/JetBrainsMono-Bold.ttf"),
];

/// Declares the icon set once: the enum, its asset paths and its bytes.
macro_rules! icons {
    ($($(#[doc = $doc:literal])* $variant:ident => $file:literal,)*) => {
        /// An icon from the bundled set, for `gpui::svg().path(icon.path())`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($(#[doc = $doc])* $variant,)*
        }

        impl Icon {
            const ALL: &[Icon] = &[$(Icon::$variant),*];

            /// Asset path served by [`Assets`].
            #[must_use]
            pub fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $file),)*
                }
            }

            fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => include_bytes!(concat!("../assets/icons/", $file)),)*
                }
            }
        }
    };
}

icons! {
    /// AI agents that use natizap.
    Agent => "agent.svg",
    /// Runs a group: makes or unmakes an admin.
    Admin => "admin.svg",
    /// Something went wrong, e.g. a message was not sent.
    Alert => "alert.svg",
    /// Archived chats.
    Archive => "archive.svg",
    /// Backups of the local data.
    Backup => "backup.svg",
    /// Something comes down, e.g. into the drop tray.
    ArrowDown => "arrow-down.svg",
    /// Go back to the previous screen.
    Back => "back.svg",
    /// Notifications and how they sound.
    Bell => "bell.svg",
    /// Block someone, or unblock them.
    Block => "block.svg",
    /// Sent.
    Check => "check.svg",
    /// Delivered, or read when tinted.
    Checks => "checks.svg",
    /// Opens a menu below it.
    ChevronDown => "chevron-down.svg",
    /// Back to an earlier item above, e.g. the previous search hit.
    ChevronUp => "chevron-up.svg",
    /// Back to an earlier item, e.g. the previous photo.
    ChevronLeft => "chevron-left.svg",
    /// On to a later item, e.g. the next photo.
    ChevronRight => "chevron-right.svg",
    /// The calendar, and a day on it.
    Calendar => "calendar.svg",
    /// Tasks to do.
    Tasks => "tasks.svg",
    /// Football live events.
    Football => "football.svg",
    /// Prayer times.
    Prayer => "prayer.svg",
    /// A channel, which broadcasts to its followers.
    Channel => "channel.svg",
    /// A community, which gathers groups.
    Community => "community.svg",
    /// Waiting, e.g. a message still sending.
    Clock => "clock.svg",
    /// A photo.
    Camera => "camera.svg",
    /// A phone call to make, e.g. a business's call button.
    Call => "call.svg",
    /// Ends a call.
    CallEnd => "call-end.svg",
    /// A call nobody answered.
    CallMissed => "call-missed.svg",
    /// A conversation.
    Chats => "chats.svg",
    /// Starts a new chat.
    Compose => "compose.svg",
    /// Clear a chat's messages, keeping the chat.
    Clear => "clear.svg",
    /// Close the window.
    Close => "close.svg",
    /// A person, e.g. a shared contact.
    Contact => "contact.svg",
    /// Copy to the clipboard.
    Copy => "copy.svg",
    /// Download a file the server holds, e.g. an old sticker.
    Download => "download.svg",
    /// Pick an emoji or react.
    Emoji => "emoji.svg",
    /// Change something written, e.g. your name.
    Edit => "edit.svg",
    /// Draws by hand on a photo.
    Brush => "brush.svg",
    /// Hides part of a photo behind big squares.
    Blur => "blur.svg",
    /// Cuts a photo down to part of it.
    Crop => "crop.svg",
    /// Mirrors a photo left to right.
    Flip => "flip.svg",
    /// Does again what was undone.
    Redo => "redo.svg",
    /// Turns a photo a quarter turn.
    Rotate => "rotate.svg",
    /// Writes on a photo.
    Text => "text.svg",
    /// Points at part of a photo with an arrow or a shape.
    Arrow => "arrow.svg",
    /// Draws a rectangle or circle on a photo.
    Rectangle => "rectangle.svg",
    /// Highlights part of a photo.
    Highlight => "highlight.svg",
    /// Takes drawn marks off a photo.
    Eraser => "eraser.svg",
    /// Picks a color from a photo.
    Eyedropper => "eyedropper.svg",
    /// Adjusts a photo's brightness and the like.
    Sliders => "sliders.svg",
    /// Filters a photo, as grayscale or sepia.
    Filter => "filter.svg",
    /// Frames a photo with a border.
    Frame => "frame.svg",
    /// Mirrors a photo top to bottom.
    FlipV => "flip-v.svg",
    /// Hides part of a photo behind big squares, brushed on.
    Mosaic => "mosaic.svg",
    /// Writes a watermark in a photo's corner.
    Watermark => "watermark.svg",
    /// Takes back the last change.
    Undo => "undo.svg",
    /// A shared or live location.
    Location => "location.svg",
    /// A document.
    File => "file.svg",
    /// A document's page, folded at its corner, drawn large on its card.
    Page => "page.svg",
    /// Forward a message to another chat.
    Forward => "forward.svg",
    /// A web link.
    Link => "link.svg",
    /// Leaves a group.
    Leave => "leave.svg",
    /// End-to-end encryption.
    Lock => "lock.svg",
    /// Fills the whole screen.
    FullScreen => "fullscreen.svg",
    /// Leaves the whole screen.
    FullScreenExit => "fullscreen-exit.svg",
    /// A GIF: a short silent video that loops.
    Gif => "gif.svg",
    /// Shows things side by side, in a grid.
    Grid => "grid.svg",
    /// A message's info: who got it and who read it.
    Info => "info.svg",
    /// Maximize the window.
    Maximize => "maximize.svg",
    /// A voice message.
    Mic => "mic.svg",
    /// The microphone silenced in a call.
    MicOff => "mic-off.svg",
    /// Minimize the window.
    Minimize => "minimize.svg",
    /// Take something away, e.g. zoom out.
    Minus => "minus.svg",
    /// Do Not Disturb.
    Moon => "moon.svg",
    /// More actions, in a menu.
    More => "more.svg",
    /// Notifications silenced.
    Muted => "muted.svg",
    /// Chooses where something shows in the window.
    Layout => "layout.svg",
    /// A voice call that came in.
    CallIncoming => "call-incoming.svg",
    /// A voice call that was made.
    CallOutgoing => "call-outgoing.svg",
    /// A video call that came in.
    VideoIncoming => "video-incoming.svg",
    /// A video call that was made.
    VideoOutgoing => "video-outgoing.svg",
    /// Moves something into a window of its own.
    PopOut => "pop-out.svg",
    /// Shares the screen in a call.
    ScreenShare => "screen-share.svg",
    /// How the app looks: its theme.
    Palette => "palette.svg",
    /// Pause what is playing.
    Pause => "pause.svg",
    /// Pinned to the top.
    Pin => "pin.svg",
    /// Play a video or audio.
    Play => "play.svg",
    /// Add something, e.g. attach a file.
    Plus => "plus.svg",
    /// A poll.
    Poll => "poll.svg",
    /// Reply to a message.
    Reply => "reply.svg",
    /// Restore a maximized window.
    Restore => "restore.svg",
    /// Search.
    Search => "search.svg",
    /// Shows or hides the chat list beside the conversation.
    Sidebar => "sidebar.svg",
    /// Send a message.
    Send => "send.svg",
    /// Settings.
    Settings => "settings.svg",
    /// A sticker.
    Sticker => "sticker.svg",
    /// A tag kept on a contact, with their notes.
    Tag => "tag.svg",
    /// A starred message.
    /// Status updates, the place that shows them.
    Status => "status.svg",
    Star => "star.svg",
    /// Where dropped files land.
    Tray => "tray.svg",
    /// Delete.
    Trash => "trash.svg",
    /// Mark a chat as unread.
    Unread => "unread.svg",
    /// A business WhatsApp vouches for.
    Verified => "verified.svg",
    /// A video.
    Video => "video.svg",
    /// The camera turned off in a call.
    VideoOff => "video-off.svg",
    /// A photo, video or voice message that opens only once.
    ViewOnce => "view-once.svg",
    /// Live captions in a call.
    Captions => "captions.svg",
    /// What was said in a chat while the user was away, summed up.
    Summary => "summary.svg",
    /// Translates a message.
    Translate => "translate.svg",
    /// Sound: marks voice notes.
    Waveform => "waveform.svg",
    /// Records a call, or stops the recording.
    Record => "record.svg",
    /// A sticker with a sound, and playing it.
    Volume => "volume.svg",
}

/// Serves the bundled icons; register with `Application::with_assets`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.bytes())))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|name| name.starts_with(path))
            .map(SharedString::new_static)
            .collect())
    }
}

/// The typefaces text is written into pictures in, such as words put on
/// a photo before sending it: bold Figtree, falling back on the emoji
/// font: the families [`crate::theme::UI_FONT`] and
/// [`crate::theme::EMOJI_FONT`].
pub const PICTURE_FONTS: [&[u8]; 2] = [FIGTREE_BOLD, EMOJI];

/// Registers the bundled typefaces, so text looks the same on every system.
///
/// # Errors
///
/// Fails if a bundled font cannot be parsed.
pub fn load_fonts(cx: &App) -> anyhow::Result<()> {
    cx.text_system()
        .add_fonts(FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect())
}
