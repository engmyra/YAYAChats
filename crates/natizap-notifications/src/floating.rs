//! YAYAChats' own floating notification cards, over the desktop's
//! corner instead of the system's toast: the same words the system
//! notification would carry, drawn by natizap, stacked, draggable
//! where the user allows it, and gone by themselves. The window
//! exists only while a card shows; nothing polls.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, FontWeight, Image, ImageFormat, MouseButton,
    MouseMoveEvent, MouseUpEvent, ObjectFit, SharedString, SystemNotification, WeakEntity,
    Window, canvas, div, img, point, px, rgb, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, PictureSize, Submitted, TextInput, Tr as _, avatar,
    pictures,
};

use crate::popup::{AWAY_TAG, HIDDEN_TAG, MARK_READ, REPLY};
use crate::{NotificationMarkedRead, NotificationOpened, Notifier};

/// How wide a card is, and how tall each one stands in the stack.
/// The height is fixed whatever the message says: title, a preview
/// of at most two lines, and the buttons always fit inside it, so
/// a long message can never push the name or buttons out of the
/// card. The stack window is sized from this same height. The
/// height is the content's own sum with slack to spare -- the
/// title's line, two preview lines, the gaps between them, the
/// buttons' row, the card's vertical padding and its border --
/// because at the old 104 the sum met the height exactly on a
/// two-line group preview, and the buttons' bottom borders
/// clipped against the card's edge (fix452).
pub(crate) const CARD_WIDTH: f32 = 344.0;
pub(crate) const CARD_HEIGHT: f32 = 116.0;
/// A card's corner radius, and the line heights its title and
/// preview are held to, so the fixed height above is arithmetic
/// rather than whatever the font's default line height makes it.
const CARD_RADIUS: f32 = 16.0;
const TITLE_LINE: f32 = 18.0;
const BODY_LINE: f32 = 16.0;
/// The buttons' row: `ButtonSize::Small`'s height.
const ACTION_HEIGHT: f32 = 28.0;
/// The card's vertical padding, top and bottom each.
const CARD_PAD_Y: f32 = 12.0;
/// The transparent pad kept around the whole stack inside its
/// window, so no card's border ever stands flush with the
/// window's edge, where fractional display scaling clipped it
/// (fix452). The window is sized with the pad included, and
/// the stack's resting place is the window's, so a card rests
/// this far inside the corner it rested in before.
const STACK_PAD: f32 = 6.0;
/// A bubble is a Zeus-style chat head: a round 56px account or
/// group picture in a transparent pad, the close disc outside
/// its top-left corner and an unread badge outside its top-right.
/// It stands while the chat's bubble is enabled, message or not.
pub(crate) const BUBBLE_HEAD: f32 = 56.0;
/// The open bubble's mini chat card, Zeus's size, beside the
/// column of circles.
pub(crate) const MINI_WIDTH: f32 = 360.0;
pub(crate) const MINI_HEIGHT: f32 = 520.0;
pub(crate) const MINI_GAP: f32 = 10.0;
pub(crate) const BUBBLE_WIDTH: f32 = 84.0;
pub(crate) const BUBBLE_HEIGHT: f32 = 84.0;
/// The most preview characters a card carries. Two lines at the
/// card's width show far fewer; the cap only bounds what layout
/// ever sees, so a very long message, one unbroken word, or a
/// wall of newlines cannot grow the card.
const PREVIEW_CHARS: usize = 160;
/// The gap between stacked cards, and the stack's own padding.
pub(crate) const CARD_GAP: f32 = 8.0;
/// The most cards shown at once; older ones make way.
pub(crate) const MOST_CARDS: usize = 3;

/// How tall a stack of `cards` stands, gaps included: a bubble
/// stands shorter than a card.
pub(crate) fn stack_height(cards: &[Card], mini_open: bool) -> f32 {
    if cards.is_empty() && !mini_open {
        return 0.0;
    }
    let column: f32 = cards
        .iter()
        .map(|card| {
            if card.bubble {
                BUBBLE_HEIGHT
            } else {
                CARD_HEIGHT
            }
        })
        .sum::<f32>()
        + cards.len().saturating_sub(1) as f32 * CARD_GAP;
    let column = if mini_open {
        column.max(MINI_HEIGHT)
    } else {
        column
    };
    column + 2.0 * STACK_PAD
}

/// How wide a stack stands: its widest card, so a lone bubble's
/// window is the bubble's own width, not a card's.
pub(crate) fn stack_width(cards: &[Card], mini_open: bool) -> f32 {
    let column = cards
        .iter()
        .map(|card| {
            if card.bubble {
                BUBBLE_WIDTH
            } else {
                CARD_WIDTH
            }
        })
        .fold(0.0, f32::max);
    let column = if mini_open {
        MINI_WIDTH + MINI_GAP + column
    } else {
        column
    };
    column + 2.0 * STACK_PAD
}

/// Where a stack rests: its left edge and its bottom edge, the
/// bottom being the edge that stays put as cards arrive and go,
/// so the stack grows upward and shrinks downward to the same
/// resting line instead of sinking under the taskbar. `area` is
/// the visible bounds of the display holding the stack -- left,
/// top, right, bottom, taskbar already left out -- and the
/// resting place is clamped inside it, so a stack dragged partly
/// under the taskbar or off an edge is pulled back into sight.
/// The bottom and right edges win where the stack is larger than
/// the area, which a three-card stack on a real display is not.
pub(crate) fn resting_place(
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
    area: Option<(f32, f32, f32, f32)>,
) -> (f32, f32) {
    let Some((area_left, area_top, area_right, area_bottom)) = area else {
        return (left, bottom);
    };
    (
        left.max(area_left).min(area_right - width),
        bottom.max(area_top + height).min(area_bottom),
    )
}

/// One floating card: what the system notification would have said,
/// with the chat its buttons act on where it names one.
#[derive(Debug, Clone)]
pub(crate) struct Card {
    pub(crate) seq: u64,
    pub(crate) tag: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) chat: Option<ChatId>,
    pub(crate) actions: bool,
    /// The photo preview to draw at the card's right edge, where
    /// the image-preview choice let it show: the thumbnail
    /// WhatsApp sent with the photo, decoded at tile size through
    /// the picture cache, so a card holds no whole picture and
    /// nothing was downloaded for it. `photo` without bytes draws
    /// the camera mark instead. Both stay off where the preview
    /// is hidden, so the card leaks neither picture nor kind.
    pub(crate) photo: bool,
    pub(crate) thumbnail: Option<Arc<Image>>,
    /// A chat-head bubble for a chat chosen in its profile:
    /// drawn as a pill -- avatar, name, preview, close -- with
    /// no Reply or Mark as read buttons; a press opens the
    /// chat, the close dismisses it, and it goes by itself
    /// like any card. It stands in the same stack, in the same
    /// no-focus window, whatever the popup style says.
    pub(crate) bubble: bool,
    /// A bubble head's account/group picture, where one is kept.
    pub(crate) picture: Option<PathBuf>,
    /// Messages arrived for a bubble head since it was opened.
    pub(crate) unread: u32,
}

impl Card {
    pub(crate) fn of(
        seq: u64,
        popup: &SystemNotification,
        thumbnail: Option<Option<Arc<[u8]>>>,
        bubble: bool,
    ) -> Self {
        let tag = popup.tag.to_string();
        let chat = (![AWAY_TAG, HIDDEN_TAG, ""].contains(&tag.as_str())).then(|| ChatId::new(&tag));
        Self {
            seq,
            // A bubble carries no buttons but its close: the
            // press itself opens the chat.
            actions: !bubble
                && chat.is_some()
                && popup
                    .actions
                    .iter()
                    .any(|action| action.id.as_ref() == REPLY),
            bubble,
            picture: None,
            unread: 0,
            chat,
            tag,
            title: {
                let title = preview(&unescaped(&popup.title));
                if title.is_empty() {
                    "YAYAChats".to_owned()
                } else {
                    title
                }
            },
            body: preview(&unescaped(&popup.body)),
            photo: thumbnail.is_some(),
            thumbnail: thumbnail.flatten().map(|bytes| {
                let format = if bytes.starts_with(b"\x89PNG") {
                    ImageFormat::Png
                } else {
                    ImageFormat::Jpeg
                };
                Arc::new(Image::from_bytes(format, bytes.to_vec()))
            }),
        }
    }
}

impl Card {
    /// A standing bubble head for `chat`: round picture, title
    /// for its tooltip, no preview until a message arrives.
    pub(crate) fn head(seq: u64, chat: ChatId, title: String, picture: Option<PathBuf>) -> Self {
        Self {
            seq,
            tag: chat.as_str().to_owned(),
            title,
            body: String::new(),
            chat: Some(chat),
            actions: false,
            photo: false,
            thumbnail: None,
            bubble: true,
            picture,
            unread: 0,
        }
    }
}

/// One line of the mini card's transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleLine {
    /// WhatsApp's id where known, for live-append dedupe.
    pub id: Option<String>,
    /// Who wrote it, in a group; `None` for this account.
    pub author: Option<String>,
    /// Its words, or what kind it is.
    pub text: String,
    /// This account sent it: drawn on the right.
    pub from_me: bool,
    /// When, as the card shows it; empty where unknown.
    pub time: String,
    /// A downloaded photo or sticker to draw, where kept.
    pub image: Option<PathBuf>,
    /// A sticker's sound file on disk, where kept: the mini
    /// card badges it and plays it on press, as the chat does.
    pub sound: Option<PathBuf>,
}

/// The open bubble's mini chat: header, transcript, composer.
#[derive(Debug, Clone)]
pub(crate) struct BubbleCard {
    pub(crate) chat: ChatId,
    /// Every address this chat's messages may arrive under
    /// (phone and LID): the live append matches any of them,
    /// as the history fill reads all of them. Matching only
    /// `chat` silently dropped arrivals under the other
    /// address until close/reopen (fix335).
    pub(crate) addresses: Vec<ChatId>,
    pub(crate) title: String,
    pub(crate) picture: Option<PathBuf>,
    pub(crate) lines: Vec<BubbleLine>,
}

/// The popup text was escaped for notification servers that read
/// markup; a card drawn here shows the words themselves.
fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A card's words on at most two lines: every run of whitespace --
/// newlines above all, which `truncate` does not stop -- folds to
/// one space, and the result is capped, so layout only ever sees a
/// short paragraph however long the message was. The two-line
/// clamp in the card draws the ellipsis where even this overflows.
fn preview(text: &str) -> String {
    let folded = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.chars().count() <= PREVIEW_CHARS {
        return folded;
    }
    let mut capped: String = folded.chars().take(PREVIEW_CHARS - 1).collect();
    capped.push('…');
    capped
}

/// What a press on a card asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardAction {
    Open,
    Reply,
    MarkRead,
    Dismiss,
    /// Fold the mini card back into its circle; the bubble stays.
    CloseCard,
}

/// The stack of cards in a window of its own. The notifier hands
/// it a snapshot whenever the cards change, so a newer message in
/// a chat replaces that chat's card where it stands.
pub(crate) struct FloatView {
    notifier: WeakEntity<Notifier>,
    /// The cards to draw, handed over by the notifier whenever they
    /// change. The view never reads the notifier back while
    /// rendering: the window is opened from inside the notifier's
    /// own update, so a render that reached back into it could
    /// paint an empty stack and never be told to paint again --
    /// the blank transparent card of fix250's first live test.
    cards: Vec<Card>,
    /// The open bubble's mini chat card, beside the circles.
    open: Option<BubbleCard>,
    /// The mini card's composer.
    input: gpui::Entity<TextInput>,
    movable: bool,
    pub(crate) bubbles: bool,
    transcript_scroll: gpui::ScrollHandle,
    /// A press on a card, which a drag turns into moving the stack
    /// where the user allows moving it.
    pub(crate) armed: bool,
    /// Where the stack stood when the press began, so letting go
    /// can tell a drag from a plain click and only a drag is
    /// remembered as the stack's place.
    press_place: Option<(f32, f32)>,
    press_at: Option<(f32, f32)>,
    dragged: bool,
    /// Last origin a manual drag applied, so a move step under
    /// a pixel does not repaint the stack again.
    drag_place: Option<(f32, f32)>,
    /// The mini-card sticker sound now playing, by line id.
    sticker_sound: Option<(String, natizap_playback::Playback)>,
}

impl FloatView {
    pub(crate) fn new(
        notifier: WeakEntity<Notifier>,
        cards: Vec<Card>,
        open: Option<BubbleCard>,
        movable: bool,
        bubbles: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Where the stack rests is remembered as it moves, as the
        // ringing call's box remembers its place; it is kept on
        // disk when the press lets go, not on every step.
        let told = notifier.clone();
        cx.observe_window_bounds(window, move |view, window, cx| {
            // Only a drag moves the stack's remembered place. The
            // notifier also moves the window itself -- the stack
            // grows upward from its resting bottom edge as cards
            // arrive -- and remembering that as a drag would walk
            // the place up the screen a card at a time.
            if !view.armed {
                return;
            }
            let origin = window.bounds().origin;
            let place = (f32::from(origin.x), f32::from(origin.y));
            // Deferred: bounds also change when the notifier itself
            // resizes the stack from inside its own update, and
            // updating it back from there is re-entrant -- the
            // likely kill behind the blank box of the first live
            // test. A beat later is soon enough to remember a drag.
            let told = told.clone();
            cx.defer(move |cx| {
                let _ = told.update(cx, |notifier, _| notifier.float_moved(place, bubbles));
            });
        })
        .detach();
        let input = cx.new(|cx| TextInput::new(cx.tr("Type a message"), cx));
        cx.subscribe(&input, |view, _, _: &Submitted, cx| view.send(cx))
            .detach();
        Self {
            notifier,
            cards,
            open,
            input,
            movable,
            bubbles,
            transcript_scroll: gpui::ScrollHandle::new(),
            armed: false,
            press_place: None,
            press_at: None,
            dragged: false,
            drag_place: None,
            sticker_sound: None,
        }
    }

    /// Takes the notifier's newest cards and repaints.
    pub(crate) fn set_cards(
        &mut self,
        cards: Vec<Card>,
        open: Option<BubbleCard>,
        movable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = open.is_some() && self.open.is_none();
        let first_fill = self.open.as_ref().is_some_and(|o| o.lines.is_empty())
            && open.as_ref().is_some_and(|o| !o.lines.is_empty());
        let at_bottom = {
            let offset = self.transcript_scroll.offset();
            let max = self.transcript_scroll.max_offset();
            f32::from(offset.y) <= -f32::from(max.y) + 24.0
        };
        // A line appended live must be seen: scrolled up at all,
        // it landed below the fold and read as never arrived.
        let grew = match (&self.open, &open) {
            (Some(old), Some(new)) => {
                new.lines.len() > old.lines.len()
                    || new.lines.last().map(|l| &l.id) != old.lines.last().map(|l| &l.id)
            }
            _ => false,
        };
        self.cards = cards;
        self.open = open;
        self.movable = movable;
        if opened || first_fill || at_bottom || grew {
            self.transcript_scroll.scroll_to_bottom();
        }
        if opened {
            // The composer takes the keyboard, as Zeus's card
            // does; the circles alone never steal focus.
            window.activate_window();
            window.focus(&self.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Sends the composer's words through the notifier, which
    /// files them in the chat like any sent message.
    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        // A fresh field: clearing needs the window, which a
        // submission does not carry.
        self.input = cx.new(|cx| TextInput::new(cx.tr("Type a message"), cx));
        cx.subscribe(&self.input, |view, _, _: &Submitted, cx| view.send(cx))
            .detach();
        cx.notify();
        let notifier = self.notifier.clone();
        cx.defer(move |cx| {
            let _ = notifier.update(cx, |notifier, cx| notifier.bubble_send(text, cx));
        });
    }

    /// Plays or stops a mini-card sticker's sound; the sticker
    /// animates only while it plays.
    fn toggle_sticker_sound(
        &mut self,
        key: &str,
        sound: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if self
            .sticker_sound
            .as_ref()
            .is_some_and(|(held, _)| held == key)
        {
            self.sticker_sound = None;
            cx.notify();
            return;
        }
        self.sticker_sound = Some((
            key.to_owned(),
            natizap_playback::Playback::start(sound),
        ));
        cx.notify();
        // Repaint when it ends so the sticker rests still again.
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                let done = this.update(cx, |view, cx| {
                    let ended = view.sticker_sound.as_ref().is_some_and(
                        |(held, playback)| {
                            held == &key
                                && (playback.status().ended
                                    || playback.status().error.is_some())
                        },
                    );
                    if ended {
                        view.sticker_sound = None;
                        cx.notify();
                    }
                    ended
                        || view
                            .sticker_sound
                            .as_ref()
                            .is_none_or(|(held, _)| held != &key)
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn act(&self, seq: u64, action: CardAction, cx: &mut gpui::App) {
        // Deferred for the same reason as the bounds observer:
        // a press runs inside this view's update, and the
        // notifier answering it updates this view back.
        let notifier = self.notifier.clone();
        cx.defer(move |cx| {
            tracing::info!(seq, ?action, "floating notification action");
            let _ = notifier.update(cx, |notifier, cx| {
                notifier.float_act(seq, action, cx);
            });
        });
    }
}

impl Render for FloatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        // No window frame around the stack: the frame's pane and
        // client inset left the cards clipped inside a transparent
        // window on Windows. Each card is its own opaque surface,
        // as the azkar pill is, and the gaps and rounded corners
        // stay see-through to the desktop.
        let mut column = div().flex().flex_col().justify_end().gap(px(CARD_GAP));
        for card in &self.cards {
            column = column.child(self.card(card, self.movable, theme, cx));
        }
        let mut stack = div()
            .id("floating-notifications")
            .relative()
            .size_full()
            // The pad the window was sized with: every card's
            // border stands this far inside the window's edge,
            // never flush with it (fix452).
            .p(px(STACK_PAD))
            .flex()
            .flex_row()
            .items_end()
            .gap(px(MINI_GAP))
            .opacity(1.0)
            .font(base_font())
            .text_color(rgb(theme.text));
        if let Some(open) = &self.open {
            stack = stack.child(self.mini_card(open, theme, cx));
        }
        let mut stack = stack.child(column);
        if self.bubbles && self.movable {
            // Manual drag on the root, never the OS modal move
            // loop: fix332 entered that blocking loop from inside
            // GPUI input dispatch, and queued runnables then ran
            // re-entrantly mid-drag -- the hang/auto-close. The
            // press is captured by Windows, so moves keep
            // arriving here outside the small circle; the target
            // is press origin plus cursor travel, invariant, so
            // no stale-origin drift, and steps under a pixel are
            // coalesced instead of repainting per mousemove.
            stack = stack
                .on_mouse_move(cx.listener(
                    |view, event: &gpui::MouseMoveEvent, window, _| {
                        if event.dragging() {
                            view.drag_move(event.position, window);
                        }
                    },
                ))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.drag_finish(window, cx)),
                );
            if self.armed {
                // Window-level listening while held: the root's
                // on_mouse_move is hover-gated in GPUI, and the
                // window chases the cursor asynchronously, so a
                // fast move left the 84px circle behind and every
                // further move was dropped -- the drag stalled
                // mid-move until the cursor came back (fix336).
                // on_mouse_event has no hitbox gate, and Windows
                // capture delivers moves outside the window.
                let weak = cx.weak_entity();
                // A 1x1 canvas, never a full-stack overlay: the
                // listeners are window-level and need no area,
                // and a covering element must never stand over
                // the cards' own presses (fix337). The wrapper
                // and canvas insert no hitbox of their own.
                stack = stack.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .size(px(1.0))
                        .child(canvas(
                        |_, _, _| {},
                        move |_, (), window, _| {
                            let moving = weak.clone();
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase != DispatchPhase::Bubble {
                                        return;
                                    }
                                    let position = event.position;
                                    let dragging = event.dragging();
                                    let held = moving
                                        .update(cx, |view, cx| {
                                            if dragging {
                                                view.drag_move(position, window);
                                            } else {
                                                view.drag_finish(window, cx);
                                            }
                                            view.armed
                                        })
                                        .unwrap_or(false);
                                    // Listeners live one frame:
                                    // repaint so the canvas registers
                                    // them again, only while held --
                                    // never a refresh loop at rest.
                                    if held {
                                        window.refresh();
                                    }
                                },
                            );
                            let letting = weak.clone();
                            window.on_mouse_event(
                                move |_: &MouseUpEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Bubble {
                                        let _ = letting.update(cx, |view, cx| {
                                            view.drag_finish(window, cx);
                                        });
                                    }
                                },
                            );
                        },
                    )
                        .absolute()
                        .size(px(1.0)),
                    ),
                );
            }
        }
        stack.into_any_element()
    }
}

/// Where a drag puts the stack: press origin plus cursor
/// travel, once past the click threshold.
fn drag_target(
    press_place: (f32, f32),
    press_at: (f32, f32),
    at: (f32, f32),
) -> Option<(f32, f32)> {
    if (at.0 - press_at.0).abs() + (at.1 - press_at.1).abs() <= 4.0 {
        return None;
    }
    Some((
        press_place.0 + at.0 - press_at.0,
        press_place.1 + at.1 - press_at.1,
    ))
}

impl FloatView {
    /// One held-pointer move: the target is press origin plus
    /// cursor travel, invariant, so no stale-origin drift, and
    /// steps under a pixel are coalesced.
    fn drag_move(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window) {
        if !self.armed {
            return;
        }
        let (Some((ox, oy)), Some((px0, py0))) = (self.press_place, self.press_at) else {
            return;
        };
        let origin = window.bounds().origin;
        let at = (
            f32::from(origin.x) + f32::from(position.x),
            f32::from(origin.y) + f32::from(position.y),
        );
        let Some(target) = drag_target((ox, oy), (px0, py0), at) else {
            return;
        };
        self.dragged = true;
        if self.drag_place.is_some_and(|last| {
            (last.0 - target.0).abs() < 1.0 && (last.1 - target.1).abs() < 1.0
        }) {
            return;
        }
        self.drag_place = Some(target);
        window.set_bounds(Bounds::new(
            point(px(target.0), px(target.1)),
            window.bounds().size,
        ));
    }

    /// Letting go, wherever it happens: keep the final place.
    fn drag_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.armed {
            return;
        }
        self.armed = false;
        self.drag_place = None;
        self.press_at = None;
        let origin = window.bounds().origin;
        let place = (f32::from(origin.x), f32::from(origin.y));
        if self
            .press_place
            .take()
            .is_some_and(|pressed| pressed != place)
        {
            let notifier = self.notifier.clone();
            let bubbles = self.bubbles;
            cx.defer(move |cx| {
                let _ = notifier.update(cx, |notifier, cx| {
                    notifier.float_moved(place, bubbles);
                    notifier.float_place_kept(bubbles, cx);
                });
            });
        }
        cx.notify();
    }

    /// A standing chat head, Zeus style: the round account or
    /// group picture, close disc outside its top-left corner,
    /// unread badge outside its top-right. A press opens the
    /// chat; the close turns this chat's bubble off.
    fn head(
        &self,
        card: &Card,
        movable: bool,
        theme: natizap_ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let seq = card.seq;
        let mut body = div()
            .id(SharedString::from(format!("bubble-head-{seq}")))
            .relative()
            .w(px(BUBBLE_WIDTH))
            .h(px(BUBBLE_HEIGHT))
            .self_end()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(natizap_ui::Tooltip::text(card.title.clone()))
            .on_click(cx.listener(move |view, _, _, cx| {
                if view.dragged {
                    view.dragged = false;
                } else {
                    view.act(seq, CardAction::Open, cx);
                }
            }))
            .child(
                div()
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(if card.unread > 0 {
                        theme.accent
                    } else {
                        theme.line
                    }))
                    .child(avatar(
                        &card.tag,
                        &card.title,
                        card.picture.clone(),
                        px(BUBBLE_HEAD),
                    )),
            )
            .when(card.unread > 0, |body| {
                body.child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .right(px(2.0))
                        .min_w(px(20.0))
                        .h(px(20.0))
                        .px_1()
                        .rounded_full()
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.accent_ink))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if card.unread > 99 {
                            "99+".to_owned()
                        } else {
                            card.unread.to_string()
                        }),
                )
            })
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(SharedString::from(format!("bubble-close-{seq}")))
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .round()
                            .tooltip(cx.tr("Remove bubble"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.act(seq, CardAction::Dismiss, cx);
                            })),
                    ),
            );
        if movable {
            // No native Drag caption on the circle: on Windows it
            // eats the first press into the move loop, so opening
            // took a double click. Drag by hand past a threshold;
            // a plain single click opens, as Zeus.
            body = body
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                        view.armed = true;
                        // Paint the held-pointer listener in
                        // before the first move (fix336).
                        cx.notify();
                        view.dragged = false;
                        let origin = window.bounds().origin;
                        view.press_place = Some((f32::from(origin.x), f32::from(origin.y)));
                        view.press_at = Some((
                            f32::from(origin.x) + f32::from(event.position.x),
                            f32::from(origin.y) + f32::from(event.position.y),
                        ));
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| {
                        view.armed = false;
                        let origin = window.bounds().origin;
                        let place = (f32::from(origin.x), f32::from(origin.y));
                        if view
                            .press_place
                            .take()
                            .is_some_and(|pressed| pressed != place)
                        {
                            let notifier = view.notifier.clone();
                            let bubbles = view.bubbles;
                            cx.defer(move |cx| {
                                let _ = notifier.update(cx, |notifier, cx| {
                                    notifier.float_moved(place, bubbles);
                                    notifier.float_place_kept(bubbles, cx);
                                });
                            });
                        }
                    }),
                )
                ;
        }
        body
    }

    /// The open bubble's mini chat, Zeus's card: header with
    /// picture, name and close, the transcript, and a composer.
    /// Clicking its circle again, or the header close, folds it
    /// back; the circle itself stays.
    fn mini_card(
        &self,
        open: &BubbleCard,
        theme: natizap_ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let header = div()
            .flex_none()
            .h(px(56.0))
            .px_3()
            .flex()
            .items_center()
            .gap_2p5()
            .child(avatar(
                open.chat.as_str(),
                &open.title,
                open.picture.clone(),
                px(36.0),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(open.title.clone()),
            )
            .child(
                Button::new("bubble-card-close")
                    .icon(Icon::Close)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .round()
                    .tooltip(cx.tr("Close"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.act(0, CardAction::CloseCard, cx);
                    })),
            );
        let mut transcript = div()
            .id("bubble-card-transcript")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.transcript_scroll)
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1p5();
        if open.lines.is_empty() {
            transcript = transcript.child(
                div()
                    .self_center()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Loading messages…")),
            );
        }
        for line in &open.lines {
            let mut bubble = div()
                .max_w(px(260.0))
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(if line.from_me {
                    theme.outgoing
                } else {
                    theme.incoming
                }))
                .text_color(rgb(theme.text))
                .flex()
                .flex_col()
                .gap_0p5();
            if let Some(author) = &line.author {
                bubble = bubble.child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.accent))
                        .child(author.clone()),
                );
            }
            if let Some(image) = &line.image {
                // Through picture cache (downscaled, frame-capped),
                // unnamed so sticker still: no flashing/eviction.
                // A sounding sticker names its image only while
                // its sound plays here, so it animates with the
                // sound and rests still otherwise, as in the chat.
                let key = line
                    .id
                    .clone()
                    .unwrap_or_else(|| image.to_string_lossy().into_owned());
                let playing = self
                    .sticker_sound
                    .as_ref()
                    .is_some_and(|(held, _)| held == &key);
                let picture = img(image.clone())
                    .w(px(180.0))
                    .h(px(180.0))
                    .rounded(px(8.0))
                    .object_fit(ObjectFit::Contain);
                // Named only while playing: the named arm is
                // Stateful<Img>, the still arm Img; both meet
                // as AnyElement.
                let picture = if playing {
                    picture
                        .id(SharedString::from(format!("bubble-sticker-{key}")))
                        .into_any_element()
                } else {
                    picture.into_any_element()
                };
                let mut holder = div().relative().child(
                    pictures(PictureSize::Sticker)
                        .w(px(180.0))
                        .h(px(180.0))
                        .child(picture),
                );
                if let Some(sound) = &line.sound {
                    let sound = sound.clone();
                    holder = holder.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .left(px(4.0))
                            .child(
                                Button::new(SharedString::from(format!(
                                    "bubble-sticker-sound-{key}"
                                )))
                                .icon(Icon::Volume)
                                .variant(if playing {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .size(ButtonSize::Small)
                                .round()
                                .tooltip(cx.tr("Play sticker sound"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.toggle_sticker_sound(&key, &sound, cx);
                                })),
                            ),
                    );
                }
                bubble = bubble.child(holder);
            }
            if !line.text.is_empty() {
                bubble = bubble.child(div().text_size(px(13.5)).child(line.text.clone()));
            }
            if !line.time.is_empty() {
                bubble = bubble.child(
                    div()
                        .self_end()
                        .text_size(px(10.5))
                        .text_color(rgb(theme.muted))
                        .child(line.time.clone()),
                );
            }
            transcript = transcript.child(
                div()
                    .flex()
                    .when(line.from_me, |row| row.justify_end())
                    .child(bubble),
            );
        }
        let composer = div()
            .flex_none()
            .p_2p5()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(38.0))
                    .px_3p5()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(14.0))
                    .child(self.input.clone()),
            )
            .child(
                Button::new("bubble-card-send")
                    .icon(Icon::Send)
                    .round()
                    .tooltip(cx.tr("Send"))
                    .on_click(cx.listener(|view, _, _, cx| view.send(cx))),
            );
        div()
            .w(px(MINI_WIDTH))
            .h(px(MINI_HEIGHT))
            .flex_none()
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(px(24.0))
            .bg(rgb(theme.pane))
            .border_1()
            .border_color(rgb(theme.line))
            .child(header)
            .child(transcript)
            .child(composer)
    }

    fn card(
        &self,
        card: &Card,
        movable: bool,
        theme: natizap_ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if card.bubble {
            return self.head(card, movable, theme, cx);
        }
        let seq = card.seq;
        let seed = if card.tag.is_empty() {
            card.title.clone()
        } else {
            card.tag.clone()
        };
        let mut body = div()
            .id(SharedString::from(format!("floating-card-{seq}")))
            .when(card.bubble, |body| {
                body.w(px(BUBBLE_WIDTH)).h(px(BUBBLE_HEIGHT)).self_end()
            })
            .when(!card.bubble, |body| body.w(px(CARD_WIDTH)).h(px(CARD_HEIGHT)))
            .flex_none()
            .overflow_hidden()
            .opacity(1.0)
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py(px(CARD_PAD_Y))
            .rounded(px(CARD_RADIUS))
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line))
            // Hover lifts the card a step and firms its border,
            // the same answer the buttons inside it give; the
            // border is always drawn, so nothing shifts.
            .hover(|style| {
                style
                    .bg(rgb(theme.line))
                    .border_color(rgb(theme.muted))
            })
            // A bubble is a pill, ringed in the accent so it
            // reads as the chat head it is, not a popup card.
            .when(card.bubble, |body| {
                body.rounded_full()
                    .border_color(rgb(theme.accent))
                    .px_2()
                    .py_1()
                    .gap_2()
            })
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.act(seq, CardAction::Open, cx)))
            .child(div().flex_none().child(avatar(
                &seed,
                &card.title,
                None,
                px(if card.bubble { 44.0 } else { 40.0 }),
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_0p5()
                    .child(
                        div()
                            .flex_none()
                            .truncate()
                            .text_size(px(14.0))
                            .line_height(px(TITLE_LINE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(card.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .when(card.bubble, |preview| preview.truncate())
                            .when(!card.bubble, |preview| preview.line_clamp(2))
                            .text_size(px(12.5))
                            .line_height(px(BODY_LINE))
                            .text_color(rgb(theme.muted))
                            .child(card.body.clone()),
                    )
                    .when(card.actions, |text| {
                        text.child(
                            div()
                                .flex_none()
                                .flex()
                                .w_full()
                                .gap_1p5()
                                .pt_1()
                                .child(self.button(
                                    seq,
                                    CardAction::Reply,
                                    cx.tr("Reply"),
                                    ButtonVariant::Primary,
                                    cx,
                                ))
                                .child(self.button(
                                    seq,
                                    CardAction::MarkRead,
                                    cx.tr("Mark as read"),
                                    ButtonVariant::Secondary,
                                    cx,
                                ))
                                // No Open button: pressing the
                                // card already opens it, and the
                                // button pooled dead space right.
                        )
                    }),
            )
            .when(card.photo, |body| body.child(self.thumbnail(card, theme)))
            .child(
                div()
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(SharedString::from(format!("floating-dismiss-{seq}")))
                            .icon(Icon::Close)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Small)
                            .round()
                            .tooltip(cx.tr("Dismiss"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.act(seq, CardAction::Dismiss, cx);
                            })),
                    ),
            );
        if movable {
            // Dragging moves the stack, as the ringing call's box
            // moves: the caption hit-test on Windows, a press that
            // turns into a drag elsewhere. Buttons keep their own
            // presses, and a plain click still opens the chat.
            body = body
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                        view.armed = true;
                        // Paint the held-pointer listener in
                        // before the first move, as the bubble
                        // circle does (fix338).
                        cx.notify();
                        view.dragged = false;
                        let origin = window.bounds().origin;
                        view.press_place = Some((f32::from(origin.x), f32::from(origin.y)));
                        view.press_at = Some((
                            f32::from(origin.x) + f32::from(event.position.x),
                            f32::from(origin.y) + f32::from(event.position.y),
                        ));
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| {
                        view.armed = false;
                        let origin = window.bounds().origin;
                        let place = (f32::from(origin.x), f32::from(origin.y));
                        // Letting go after a drag: the final place
                        // is remembered and kept, as the bounds
                        // observer may hear the last step only after
                        // the press ends. A plain click, which never
                        // moved the stack, remembers nothing.
                        if view
                            .press_place
                            .take()
                            .is_some_and(|pressed| pressed != place)
                        {
                            let notifier = view.notifier.clone();
                            let bubbles = view.bubbles;
                            cx.defer(move |cx| {
                                let _ = notifier.update(cx, |notifier, cx| {
                                    notifier.float_moved(place, bubbles);
                                    notifier.float_place_kept(bubbles, cx);
                                });
                            });
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|view, _, _, _| {
                        view.armed = false;
                        view.press_place = None;
                    }),
                )
                .on_mouse_move(cx.listener(
                    |view, event: &gpui::MouseMoveEvent, window, _| {
                        // Manual, as the bubble root drags: never
                        // the OS modal loop (fix335).
                        if !view.armed || !event.dragging() {
                            return;
                        }
                        let (Some((ox, oy)), Some((px0, py0))) =
                            (view.press_place, view.press_at)
                        else {
                            return;
                        };
                        let origin = window.bounds().origin;
                        let at = (
                            f32::from(origin.x) + f32::from(event.position.x),
                            f32::from(origin.y) + f32::from(event.position.y),
                        );
                        if (at.0 - px0).abs() + (at.1 - py0).abs() <= 4.0 {
                            return;
                        }
                        view.dragged = true;
                        window.set_bounds(Bounds::new(
                            point(px(ox + at.0 - px0), px(oy + at.1 - py0)),
                            window.bounds().size,
                        ));
                    },
                ));
        }
        body
    }

    /// The photo at the card's right edge: its thumbnail where
    /// WhatsApp sent one, else the camera mark on the same tile,
    /// so a photo card reads as a photo either way and the text
    /// column keeps its width beside it.
    fn thumbnail(&self, card: &Card, theme: natizap_ui::theme::Theme) -> gpui::Div {
        let tile = div()
            .flex_none()
            .size(px(56.0))
            .rounded(px(10.0))
            .overflow_hidden()
            .bg(rgb(theme.deep))
            .border_1()
            .border_color(rgb(theme.line));
        match &card.thumbnail {
            Some(image) => tile.child(
                pictures(PictureSize::Tile).size_full().child(
                    img(image.clone())
                        .id(SharedString::from(format!("floating-thumb-{}", card.seq)))
                        .size_full()
                        // Inside the tile's border, so the
                        // picture's corners never cover it.
                        .rounded(px(9.0))
                        .object_fit(ObjectFit::Cover),
                ),
            ),
            None => tile.flex().items_center().justify_center().child(
                svg()
                    .path(Icon::Camera.path())
                    .size(px(24.0))
                    .text_color(rgb(theme.muted)),
            ),
        }
    }

    fn button(
        &self,
        seq: u64,
        action: CardAction,
        label: &'static str,
        variant: ButtonVariant,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // Each action takes half the row (the shared Button's
        // `wide`), so Reply and Mark as read stand the same
        // width with the same border, and neither can overflow
        // the card beside a photo tile or in a longer language.
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new(SharedString::from(format!(
                    "floating-{}-{seq}",
                    match action {
                        CardAction::Reply => REPLY,
                        CardAction::MarkRead => MARK_READ,
                        _ => "open",
                    }
                )))
                .label(label)
                .variant(variant)
                .size(ButtonSize::Small)
                .wide()
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.act(seq, action, cx);
                })),
            )
    }
}

/// The events a card's presses raise on its notifier, named here so
/// the notifier's own code stays about hearing messages.
pub(crate) fn raise(
    notifier: &mut Notifier,
    card: &Card,
    action: CardAction,
    cx: &mut Context<Notifier>,
) {
    match (action, &card.chat) {
        (CardAction::Reply, Some(chat)) => notifier.ask_reply(chat.clone(), cx),
        (CardAction::MarkRead, Some(chat)) => {
            cx.emit(NotificationMarkedRead { chat: chat.clone() });
        }
        (CardAction::Open, chat) => cx.emit(NotificationOpened { chat: chat.clone() }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ACTION_HEIGHT, BODY_LINE, BUBBLE_HEIGHT, BUBBLE_WIDTH, CARD_GAP, CARD_HEIGHT, CARD_PAD_Y,
        Card, PREVIEW_CHARS, STACK_PAD, TITLE_LINE, drag_target, preview, resting_place,
        stack_height, stack_width, unescaped,
    };
    use gpui::{SharedString, SystemNotification, SystemNotificationAction};

    #[test]
    fn a_drag_waits_for_the_threshold_then_follows_the_cursor() {
        assert_eq!(
            drag_target((100.0, 200.0), (110.0, 210.0), (112.0, 212.0)),
            None
        );
        assert_eq!(
            drag_target((100.0, 200.0), (110.0, 210.0), (60.0, 260.0)),
            Some((50.0, 250.0))
        );
    }

    #[test]
    fn a_card_shows_the_words_themselves_and_names_its_chat() {
        let popup = SystemNotification {
            tag: "5511@s.whatsapp.net".into(),
            title: "Ana &amp; Co".into(),
            body: "a &lt; b &amp;&amp; c".into(),
            actions: vec![SystemNotificationAction {
                id: "reply".into(),
                label: "Reply".into(),
            }],
        };
        let card = Card::of(1, &popup, None, false);
        assert!(!card.photo && card.thumbnail.is_none());
        assert_eq!(card.title, "Ana & Co");
        assert_eq!(card.body, "a < b && c");
        assert!(card.actions);
        assert_eq!(
            card.chat.map(|chat| chat.as_str().to_owned()),
            Some("5511@s.whatsapp.net".to_owned())
        );
        assert_eq!(unescaped("&amp;lt;"), "&lt;");
        let nameless = Card::of(
            2,
            &SystemNotification {
                tag: "".into(),
                title: "  ".into(),
                body: "Task due".into(),
                actions: Vec::new(),
            },
            None,
            false,
        );
        assert_eq!(nameless.title, "YAYAChats");
        assert!(!nameless.actions);
        let _ = SharedString::default();
    }

    #[test]
    fn a_bubble_card_is_a_pill_with_no_buttons_but_its_close() {
        let popup = SystemNotification {
            tag: "5511@s.whatsapp.net".into(),
            title: "Ana".into(),
            body: "see you at six".into(),
            actions: vec![SystemNotificationAction {
                id: "reply".into(),
                label: "Reply".into(),
            }],
        };
        let card = Card::of(4, &popup, None, true);
        assert!(card.bubble);
        assert!(!card.actions);
        assert_eq!(card.title, "Ana");
        assert_eq!(card.body, "see you at six");
        assert_eq!(
            card.chat.map(|chat| chat.as_str().to_owned()),
            Some("5511@s.whatsapp.net".to_owned())
        );
    }

    #[test]
    fn a_long_message_folds_to_a_bounded_preview() {
        // Newlines fold away: they are what pushed the name and
        // buttons out of the fixed-height card.
        assert_eq!(
            preview("one\ntwo\r\n\r\n  three\tfour"),
            "one two three four"
        );
        assert_eq!(preview("  \n  "), "");
        // Long text, one unbroken word, Arabic, and emoji all cap
        // at the same bound, ending in an ellipsis.
        for long in [
            "word ".repeat(200),
            "x".repeat(500),
            "سلام ".repeat(200),
            "🙂".repeat(500),
        ] {
            let capped = preview(&long);
            assert_eq!(capped.chars().count(), PREVIEW_CHARS);
            assert!(capped.ends_with('…'));
            assert!(!capped.contains('\n'));
        }
        // A card built from a long popup carries the bounded body.
        let card = Card::of(
            3,
            &SystemNotification {
                tag: "5511@s.whatsapp.net".into(),
                title: "Ana\n".into(),
                body: "line\n".repeat(100).into(),
                actions: vec![SystemNotificationAction {
                    id: "reply".into(),
                    label: "Reply".into(),
                }],
            },
            Some(Some(std::sync::Arc::<[u8]>::from(&[0xff, 0xd8][..]))),
            false,
        );
        assert!(card.photo && card.thumbnail.is_some());
        assert_eq!(card.title, "Ana");
        assert!(card.body.chars().count() <= PREVIEW_CHARS);
        assert!(card.actions);
    }

    #[test]
    fn the_stack_rests_on_its_bottom_edge_and_stays_in_sight() {
        // A 1920x1080 display with the taskbar's 48px left out of
        // the visible bounds, and the stack resting in the lane
        // above the azkar pill: bottom 1032 - 24 - 76 = 932.
        let area = Some((0.0, 0.0, 1920.0, 1032.0));
        let (left, bottom) = (1920.0 - 344.0 - 24.0, 932.0);
        // One, two, then three cards: the bottom never moves, the
        // top rises by a card and a gap each time, and expiry
        // brings the top back down to the same resting line.
        let plain = |bubble: bool| {
            Card::of(
                1,
                &SystemNotification {
                    tag: "5511@s.whatsapp.net".into(),
                    title: "Ana".into(),
                    body: "Hi".into(),
                    actions: Vec::new(),
                },
                None,
                bubble,
            )
        };
        for count in [1, 2, 3, 2, 1] {
            let height = stack_height(&vec![plain(false); count], false);
            let (resting_left, resting_bottom) = resting_place(left, bottom, 344.0, height, area);
            assert_eq!((resting_left, resting_bottom), (left, bottom));
            assert_eq!(resting_bottom - height, bottom - height);
        }
        // The window carries the pad around the cards, so no
        // border stands flush with its edge (fix452).
        assert_eq!(
            stack_height(&[plain(false)], false),
            CARD_HEIGHT + 2.0 * STACK_PAD
        );
        assert_eq!(
            stack_height(&[plain(false), plain(false), plain(false)], false),
            3.0 * CARD_HEIGHT + 2.0 * CARD_GAP + 2.0 * STACK_PAD
        );
        assert_eq!(
            stack_height(&[plain(true)], false),
            BUBBLE_HEIGHT + 2.0 * STACK_PAD
        );
        assert_eq!(
            stack_width(&[plain(true)], false),
            BUBBLE_WIDTH + 2.0 * STACK_PAD
        );
        // The open mini card stands beside the circles at Zeus's
        // size, however few circles there are.
        assert_eq!(
            stack_height(&[plain(true)], true),
            super::MINI_HEIGHT + 2.0 * STACK_PAD
        );
        assert_eq!(
            stack_width(&[plain(true)], true),
            super::MINI_WIDTH + super::MINI_GAP + BUBBLE_WIDTH + 2.0 * STACK_PAD
        );
        // Dragged under the taskbar and off the right edge: pulled
        // back inside the visible bounds.
        assert_eq!(
            resting_place(
                1800.0,
                1080.0,
                344.0,
                stack_height(&[plain(false), plain(false)], false),
                area
            ),
            (1920.0 - 344.0, 1032.0)
        );
        // Dragged off the left and top edges likewise.
        assert_eq!(
            resting_place(
                -100.0,
                50.0,
                344.0,
                stack_height(&[plain(false)], false),
                area
            ),
            (0.0, CARD_HEIGHT + 2.0 * STACK_PAD)
        );
        // No display known: the resting place stands as asked.
        assert_eq!(
            resting_place(
                left,
                bottom,
                344.0,
                stack_height(&[plain(false)], false),
                None
            ),
            (left, bottom)
        );
    }

    #[test]
    fn a_cards_content_fits_inside_its_border() {
        // Title line, two preview lines, the two gaps between
        // the three rows, the buttons row's top padding and
        // height, the card's own vertical padding and border:
        // the fixed height holds all of it with slack, so a
        // two-line group preview can never clip the buttons'
        // bottom borders against the card's edge (fix452).
        let content = TITLE_LINE
            + 2.0 * BODY_LINE
            + 2.0 * 2.0
            + 4.0
            + ACTION_HEIGHT
            + 2.0 * CARD_PAD_Y
            + 2.0;
        assert!(
            content < CARD_HEIGHT,
            "content {content} must fit card {CARD_HEIGHT}"
        );
    }
}
