//! YAYAChats' own floating notification cards, over the desktop's
//! corner instead of the system's toast: the same words the system
//! notification would carry, drawn by natizap, stacked, draggable
//! where the user allows it, and gone by themselves. The window
//! exists only while a card shows; nothing polls.

use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, FontWeight, MouseButton, SharedString, SystemNotification, WeakEntity,
    Window, WindowControlArea, div, px, rgb,
};
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, bare_window_frame};

use crate::popup::{AWAY_TAG, HIDDEN_TAG, MARK_READ, REPLY};
use crate::{NotificationMarkedRead, NotificationOpened, Notifier};

/// How wide a card is, and how tall each one stands in the stack.
pub(crate) const CARD_WIDTH: f32 = 380.0;
pub(crate) const CARD_HEIGHT: f32 = 88.0;
/// The gap between stacked cards, and the stack's own padding.
pub(crate) const CARD_GAP: f32 = 8.0;
/// The most cards shown at once; older ones make way.
pub(crate) const MOST_CARDS: usize = 3;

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
}

impl Card {
    pub(crate) fn of(seq: u64, popup: &SystemNotification) -> Self {
        let tag = popup.tag.to_string();
        let chat = (![AWAY_TAG, HIDDEN_TAG, ""].contains(&tag.as_str())).then(|| ChatId::new(&tag));
        Self {
            seq,
            actions: chat.is_some()
                && popup
                    .actions
                    .iter()
                    .any(|action| action.id.as_ref() == REPLY),
            chat,
            tag,
            title: unescaped(&popup.title),
            body: unescaped(&popup.body),
        }
    }
}

/// The popup text was escaped for notification servers that read
/// markup; a card drawn here shows the words themselves.
fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// What a press on a card asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardAction {
    Open,
    Reply,
    MarkRead,
    Dismiss,
}

/// The stack of cards in a window of its own. It reads the cards
/// from its notifier, so a newer message in a chat replaces that
/// chat's card where it stands.
pub(crate) struct FloatView {
    notifier: WeakEntity<Notifier>,
    /// A press on a card, which a drag turns into moving the stack
    /// where the user allows moving it.
    armed: bool,
}

impl FloatView {
    pub(crate) fn new(
        notifier: WeakEntity<Notifier>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(notifier) = notifier.upgrade() {
            cx.observe(&notifier, |_, _, cx| cx.notify()).detach();
        }
        // Where the stack rests is remembered as it moves, as the
        // ringing call's box remembers its place; it is kept on
        // disk when the press lets go, not on every step.
        let told = notifier.clone();
        cx.observe_window_bounds(window, move |_, window, cx| {
            let origin = window.bounds().origin;
            let _ = told.update(cx, |notifier, _| {
                notifier.float_moved((f32::from(origin.x), f32::from(origin.y)));
            });
        })
        .detach();
        Self {
            notifier,
            armed: false,
        }
    }

    fn act(&self, seq: u64, action: CardAction, cx: &mut gpui::App) {
        let _ = self.notifier.update(cx, |notifier, cx| {
            notifier.float_act(seq, action, cx);
        });
    }
}

impl Render for FloatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let cards = self
            .notifier
            .upgrade()
            .map(|notifier| notifier.read(cx).float_cards())
            .unwrap_or_default();
        let movable = self
            .notifier
            .upgrade()
            .is_some_and(|notifier| notifier.read(cx).preferences().float_movable);
        let mut stack = div()
            .id("floating-notifications")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .font(base_font())
            .text_color(rgb(theme.text));
        for card in cards {
            stack = stack.child(self.card(&card, movable, theme, cx));
        }
        bare_window_frame(window, stack, theme).into_any_element()
    }
}

impl FloatView {
    fn card(
        &self,
        card: &Card,
        movable: bool,
        theme: natizap_ui::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let seq = card.seq;
        let seed = if card.tag.is_empty() {
            card.title.clone()
        } else {
            card.tag.clone()
        };
        let mut body = div()
            .id(SharedString::from(format!("floating-card-{seq}")))
            .h(px(CARD_HEIGHT))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_2xl()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.act(seq, CardAction::Open, cx)))
            .child(avatar(&seed, &card.title, None, px(40.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(card.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(card.body.clone()),
                    )
                    .when(card.actions, |text| {
                        text.child(
                            div()
                                .flex()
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
                                .child(self.button(
                                    seq,
                                    CardAction::Open,
                                    cx.tr("Open"),
                                    ButtonVariant::Ghost,
                                    cx,
                                )),
                        )
                    }),
            )
            .child(
                div()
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
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, _, _| view.armed = true),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _, _, cx| {
                        view.armed = false;
                        let _ = view.notifier.update(cx, |notifier, cx| {
                            notifier.float_place_kept(cx);
                        });
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|view, _, _, _| view.armed = false),
                )
                .on_mouse_move(
                    cx.listener(|view, event: &gpui::MouseMoveEvent, window, _| {
                        if view.armed && event.dragging() {
                            view.armed = false;
                            window.start_window_move();
                        }
                    }),
                );
        }
        body
    }

    fn button(
        &self,
        seq: u64,
        action: CardAction,
        label: &'static str,
        variant: ButtonVariant,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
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
    use super::{Card, unescaped};
    use gpui::{SharedString, SystemNotification, SystemNotificationAction};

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
        let card = Card::of(1, &popup);
        assert_eq!(card.title, "Ana & Co");
        assert_eq!(card.body, "a < b && c");
        assert!(card.actions);
        assert_eq!(
            card.chat.map(|chat| chat.as_str().to_owned()),
            Some("5511@s.whatsapp.net".to_owned())
        );
        assert_eq!(unescaped("&amp;lt;"), "&lt;");
        let _ = SharedString::default();
    }
}
