//! A call ringing, as a small floating box over the clock: who calls,
//! Silence, Message and the answers, instead of a system notification.
//! The binary opens it above every other window while a call rings and
//! closes it when the ringing ends, answered, declined or gone.
//! Dragging it moves it, and where it rests is kept. Message asks for
//! the reply box (`ring_reply`), as a phone offers: a quick reply or
//! one's own words, sent, and the call declined.

use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, Entity, FontWeight, MouseButton, Window, WindowControlArea, div, px, rgb,
};
use natizap_profiles::ProfilePictures;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, bare_window_frame, fill,
};

use crate::desk::CallDesk;
use crate::look::ringed;

/// The call ringing here, in a small window of its own. Draws nothing
/// once nothing rings; the binary closes the window then.
pub struct RingWindow {
    desk: Entity<CallDesk>,
    pictures: Entity<ProfilePictures>,
    /// A press on the body, which a drag turns into moving the window.
    armed: bool,
}

impl std::fmt::Debug for RingWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RingWindow").finish_non_exhaustive()
    }
}

impl RingWindow {
    /// Shows `desk`'s ringing call in `window`, keeping where the
    /// window rests for the next call and the next runs.
    pub fn new(
        desk: Entity<CallDesk>,
        pictures: Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        cx.observe_window_bounds(window, |ring, window, cx| {
            let origin = window.bounds().origin;
            ring.desk.update(cx, |desk, cx| {
                desk.set_ring_place((f32::from(origin.x), f32::from(origin.y)), cx);
            });
        })
        .detach();
        Self {
            desk,
            pictures,
            armed: false,
        }
    }
}

impl Render for RingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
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
        let silenced = self.desk.read(cx).ring_silenced();
        let message = self.desk.read(cx).message_answerable();
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&shown, cx));
        let kind = match (caller.as_deref(), in_call) {
            (Some(caller), false) => fill(
                cx.tr(if ring.video {
                    "{caller} · group video call"
                } else {
                    "{caller} · group voice call"
                }),
                &[("caller", caller)],
            ),
            _ => cx
                .tr(match (ring.video, in_call) {
                    (true, false) => "Incoming video call",
                    (false, false) => "Incoming voice call",
                    (_, true) => "Calling you · answering ends your call",
                })
                .to_owned(),
        };
        let content = div()
            .id("ring-window")
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .font(base_font())
            .text_color(rgb(theme.text))
            .cursor(CursorStyle::OpenHand)
            // On Windows this hit-tests as the caption, which is what
            // drags the window there: `start_window_move` does nothing
            // on Windows, and the drag area does nothing elsewhere.
            .window_control_area(WindowControlArea::Drag)
            // A press only arms the move; the drag that follows starts
            // it, so a plain click on the body does nothing, as the
            // floating call tells its buttons from its drag.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ring, _, _, _| ring.armed = true),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ring, _, _, _| ring.armed = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|ring, _, _, _| ring.armed = false),
            )
            .on_mouse_move(
                cx.listener(|ring, event: &gpui::MouseMoveEvent, window, _| {
                    if ring.armed && event.dragging() {
                        ring.armed = false;
                        window.start_window_move();
                    }
                }),
            )
            .child(ringed(
                "ring-window-pulse",
                avatar(shown.as_str(), &title, picture, px(52.0)),
                52.0,
                true,
                theme,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(kind),
                    ),
            )
            .child(
                // Silences the ringtone for this call; the box stays
                // until the ringing ends, and pressing again lets it
                // ring. A press here is the button's, not a drag.
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("ring-window-silence")
                            .icon(Icon::Bell)
                            .label(cx.tr(if silenced { "Silenced" } else { "Silence" }))
                            .variant(if silenced {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .size(ButtonSize::Medium)
                            .tooltip(cx.tr(if silenced {
                                "Silenced — press to ring again"
                            } else {
                                "Silence the ringtone; the box stays"
                            }))
                            .on_click(cx.listener(|ring, _, _, cx| {
                                cx.stop_propagation();
                                ring.desk.update(cx, CallDesk::toggle_ring_silence);
                            })),
                    ),
            )
            .child(
                // Replies by message, as a phone offers, and declines
                // once sent; the binary opens the small reply box.
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("ring-window-reply")
                            .icon(Icon::Chats)
                            .label(cx.tr("Message"))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Medium)
                            .tooltip(cx.tr("Reply by message and decline the call"))
                            .on_click(cx.listener(|ring, _, _, cx| {
                                cx.stop_propagation();
                                ring.desk.update(cx, CallDesk::reply_by_message);
                            })),
                    ),
            )
            .children(message.then(|| {
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("ring-window-message")
                            .icon(Icon::Record)
                            .label(cx.tr("Reject with message"))
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Medium)
                            .tooltip(cx.tr(
                                "Reject: the caller hears the recorded message, then it hangs up",
                            ))
                            .on_click(cx.listener(|ring, _, _, cx| {
                                cx.stop_propagation();
                                ring.desk.update(cx, CallDesk::answer_with_message);
                            })),
                    )
            }))
            .child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("ring-window-decline")
                            .icon(Icon::CallEnd)
                            .variant(ButtonVariant::Danger)
                            .size(ButtonSize::Large)
                            .round()
                            .tooltip(cx.tr("Decline"))
                            .on_click(cx.listener(|ring, _, _, cx| {
                                cx.stop_propagation();
                                ring.desk.update(cx, CallDesk::decline);
                            })),
                    ),
            )
            .child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("ring-window-answer")
                            .icon(if ring.video { Icon::Video } else { Icon::Call })
                            .variant(ButtonVariant::Primary)
                            .size(ButtonSize::Large)
                            .round()
                            .tooltip(cx.tr("Answer"))
                            .on_click(cx.listener(|ring, _, _, cx| {
                                cx.stop_propagation();
                                ring.desk.update(cx, CallDesk::answer);
                            })),
                    ),
            );
        bare_window_frame(window, content, theme).into_any_element()
    }
}
