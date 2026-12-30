//! A call ringing here, as a card floating over the main window: who
//! calls, and the answers. It rings in the middle of the window and goes
//! wherever the user drags it, as on Discord, staying there for the next
//! calls and runs.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, Entity, FontWeight, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Window, div, point, px, rgb, size, svg,
};
use natizap_profiles::ProfilePictures;
use natizap_protocol::Ring;
use natizap_ui::motion::rise_in;
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, fill};

use crate::desk::CallDesk;
use crate::look::ringed;
use crate::pointer::{DRAG_SLOP, Held, follower, inside};

/// The card's width: Decline, Message, Reject with message and
/// Answer in a row, named under each.
const WIDTH: f32 = 340.0;
/// About the card's height, before it is first drawn.
const FIRST_HEIGHT: f32 = 290.0;

/// The call ringing here, as a card floating over the window. Draws
/// nothing while nothing rings.
pub struct RingCard {
    desk: Entity<CallDesk>,
    pictures: Entity<ProfilePictures>,
    /// Where the pointer dragging the card put its top left corner in the
    /// area it floats over, while it does.
    dragged: Option<Point<Pixels>>,
    /// The pointer holding the card: where it went down, where in the card
    /// it took hold, and whether it went far enough to be a drag.
    held: Option<(Point<Pixels>, Point<Pixels>, bool)>,
    /// The area the card floats over, and the card, as last painted.
    area: Rc<Cell<Bounds<Pixels>>>,
    card: Rc<Cell<Bounds<Pixels>>>,
}

impl std::fmt::Debug for RingCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RingCard").finish_non_exhaustive()
    }
}

impl RingCard {
    /// Shows the calls ringing on `desk`.
    pub fn new(
        desk: Entity<CallDesk>,
        pictures: Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self {
            desk,
            pictures,
            dragged: None,
            held: None,
            area: Rc::default(),
            card: Rc::default(),
        }
    }

    /// Where the card's top left corner sits in its area: where it is
    /// dragged, else where the user last put it, the middle at first.
    fn place(&self, cx: &App) -> Point<Pixels> {
        let area = self.area.get();
        // Before it was first drawn, about its size: it rings in place.
        let card = Some(self.card.get().size)
            .filter(|card| card.width > px(0.0))
            .unwrap_or(size(px(WIDTH), px(FIRST_HEIGHT)));
        if let Some(dragged) = self.dragged {
            return inside(dragged, card, area);
        }
        let (across, down) = self.desk.read(cx).ring_card_place();
        let room = area.size - card;
        point(room.width * across, room.height * down)
    }
}

impl Held for RingCard {
    fn moved(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((from, grip, moved)) = self.held.as_mut() else {
            return;
        };
        let away = at - *from;
        if !*moved && f32::from(away.x).hypot(f32::from(away.y)) < DRAG_SLOP {
            return;
        }
        *moved = true;
        let area = self.area.get();
        self.dragged = Some(inside(at - *grip - area.origin, self.card.get().size, area));
        cx.notify();
    }

    fn released(&mut self, _: bool, cx: &mut Context<Self>) {
        self.held = None;
        // Kept as fractions of the room the card has, so it stays where
        // it was put however the window is sized next.
        if let Some(dragged) = self.dragged.take() {
            let room = self.area.get().size - self.card.get().size;
            let fraction = |at: Pixels, room: Pixels| {
                if room > px(0.0) { at / room } else { 0.5 }
            };
            let place = (
                fraction(dragged.x, room.width),
                fraction(dragged.y, room.height),
            );
            self.desk
                .update(cx, |desk, cx| desk.set_ring_card_place(place, cx));
        }
        cx.notify();
    }
}

impl Render for RingCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        // The floating box over the clock carries it instead.
        if self.desk.read(cx).floating_ring_wanted() {
            return div().into_any_element();
        }
        let Some(ring) = self.desk.read(cx).ringing().cloned() else {
            return div().into_any_element();
        };
        // A group call shows the group, and who called under its name.
        let shown = ring.group.clone().unwrap_or_else(|| ring.caller.clone());
        let title = self.desk.read(cx).title(&shown, cx);
        let caller = ring
            .group
            .is_some()
            .then(|| self.desk.read(cx).title(&ring.caller, cx));
        let in_call = self.desk.read(cx).call(cx).is_some();
        let message = self.desk.read(cx).message_answerable();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&shown, cx));
        let place = self.place(cx);
        let dragging = self.held.is_some_and(|(_, _, moved)| moved);
        let measure = Rc::clone(&self.card);
        let card = theme
            .glass(div())
            .id("ring-card")
            .relative()
            .w(px(WIDTH))
            .overflow_hidden()
            .rounded_2xl()
            .bg(rgb(theme.raised))
            // The same one-pixel line border the notification
            // cards and prompt pills carry (fix452).
            .border_1()
            .border_color(rgb(theme.line))
            .when_else(dragging, Styled::cursor_grabbing, Styled::cursor_grab)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|card, event: &MouseDownEvent, _, cx| {
                    let grip = event.position - card.area.get().origin - card.place(cx);
                    card.held = Some((event.position, grip, false));
                    cx.notify();
                }),
            )
            .child(
                gpui::canvas(move |bounds, _, _| measure.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(Self::body(
                &ring,
                (title, caller),
                picture,
                (in_call, message),
                theme,
                cx,
            ));
        div()
            .absolute()
            .inset_0()
            .child(follower(
                cx.weak_entity(),
                self.held.is_some(),
                Rc::clone(&self.area),
            ))
            .child(
                div()
                    .absolute()
                    .left(place.x)
                    .top(place.y)
                    .occlude()
                    .child(rise_in(
                        SharedString::from(format!("ring-card-{}", ring.id)),
                        card,
                        -12.0,
                    )),
            )
            .into_any_element()
    }
}

impl RingCard {
    /// The caller (the group, and who called in it, for a group call),
    /// what rings, and the answers.
    fn body(
        ring: &Ring,
        (title, caller): (SharedString, Option<SharedString>),
        picture: Option<PathBuf>,
        (in_call, message): (bool, bool),
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .relative()
            .px_5()
            .pt_6()
            .pb_5()
            .flex()
            .flex_col()
            .items_center()
            .child(ringed(
                SharedString::from(format!("ring-pulse-{}", ring.id)),
                avatar(
                    ring.group.as_ref().unwrap_or(&ring.caller).as_str(),
                    &title,
                    picture,
                    px(84.0),
                ),
                84.0,
                true,
                theme,
            ))
            .child(
                div()
                    .pt_4()
                    .max_w_full()
                    .truncate()
                    .font_family(DISPLAY_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(20.0))
                    .child(title),
            )
            .child(kind_line(ring.video, in_call, caller.as_deref(), cx))
            .child(
                div()
                    .pt_6()
                    .w_full()
                    .flex()
                    .justify_around()
                    .child(answer(
                        (
                            "ring-decline",
                            Icon::CallEnd,
                            ButtonVariant::Danger,
                            cx.tr("Decline"),
                        ),
                        (false, theme),
                        cx.listener(|card, _, _, cx| {
                            card.desk.update(cx, CallDesk::decline);
                        }),
                    ))
                    .child(answer(
                        (
                            "ring-reply",
                            Icon::Chats,
                            ButtonVariant::Secondary,
                            cx.tr("Message"),
                        ),
                        (false, theme),
                        cx.listener(|card, _, _, cx| {
                            card.desk.update(cx, CallDesk::reply_by_message);
                        }),
                    ))
                    .children(message.then(|| {
                        answer(
                            (
                                "ring-message",
                                Icon::Record,
                                ButtonVariant::Secondary,
                                cx.tr("Reject with message"),
                            ),
                            (false, theme),
                            cx.listener(|card, _, _, cx| {
                                card.desk.update(cx, CallDesk::answer_with_message);
                            }),
                        )
                    }))
                    .child(answer(
                        (
                            "ring-answer",
                            if ring.video { Icon::Video } else { Icon::Call },
                            ButtonVariant::Primary,
                            cx.tr("Answer"),
                        ),
                        (true, theme),
                        cx.listener(|card, _, _, cx| {
                            card.desk.update(cx, CallDesk::answer);
                        }),
                    )),
            )
    }
}

/// What rings, under the caller's name.
fn kind_line(video: bool, in_call: bool, group_caller: Option<&str>, cx: &App) -> Div {
    let theme = *cx.theme();
    div()
        .pt_1()
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(12.5))
        .text_color(rgb(theme.muted))
        .child(
            svg()
                .path(if video { Icon::Video } else { Icon::Call }.path())
                .size(px(13.0))
                .text_color(rgb(theme.accent)),
        )
        .child(match (group_caller, in_call) {
            (Some(caller), false) => fill(
                cx.tr(if video {
                    "{caller} · group video call"
                } else {
                    "{caller} · group voice call"
                }),
                &[("caller", caller)],
            ),
            _ => cx
                .tr(match (video, in_call) {
                    (true, false) => "Incoming video call",
                    (false, false) => "Incoming voice call",
                    // Answering ends the call under way.
                    (_, true) => "Calling you · answering ends your call",
                })
                .to_owned(),
        })
}

/// A round answer to the ringing call, named under it; the one taking
/// the call pulses, as an invitation.
fn answer(
    (id, icon, variant, label): (&'static str, Icon, ButtonVariant, &'static str),
    (pulsing, theme): (bool, Theme),
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let button = div().child(
        Button::new(id)
            .icon(icon)
            .variant(variant)
            .size(ButtonSize::Large)
            .round()
            .tooltip(label)
            .on_click(on_click),
    );
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .child(if pulsing {
            ringed(SharedString::from(id), button, 44.0, true, theme).into_any_element()
        } else {
            button.into_any_element()
        })
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}
