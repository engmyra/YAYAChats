//! The call under way over the chats column: who, how long, and
//! its controls; and the controls the call's other views share.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FontWeight, MouseButton, MouseDownEvent, Pixels, Point,
    Window, div, px, rgb,
};
use natizap_profiles::ProfilePictures;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, fill};

use crate::desk::{CallDesk, CallLayout, CallShown, CameraState, Phase, Sharing};
use crate::keys::{CAMERA, HANG_UP, MUTE};
use crate::look::{quality_bars, quality_word, ringed};
use crate::pane::CallChatRequested;
use crate::person_menu::{peer_marks, person_menu};
use crate::quality::Quality;
use crate::recording::{record_button, recording_badge_compact, recording_dialog};

/// The user asked for the call in a window of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallPoppedOut;

/// The call under way, as a pill over the chats column: who, how
/// long, and its controls. Draws nothing without a call.
pub struct CallBar {
    desk: Entity<CallDesk>,
    pictures: Entity<ProfilePictures>,
    /// Where the menu of how the other end is heard opened, while open.
    person_menu: Option<Point<Pixels>>,
}

impl std::fmt::Debug for CallBar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallBar").finish_non_exhaustive()
    }
}

impl EventEmitter<CallChatRequested> for CallBar {}
impl EventEmitter<CallPoppedOut> for CallBar {}

impl CallBar {
    /// Shows `desk`'s call.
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
            person_menu: None,
        }
    }
}

impl Render for CallBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let Some(call) = self.desk.read(cx).call(cx) else {
            // An approval request before joining (fix410): the
            // prompt shows in the bar's place, since no call bar
            // exists yet to carry it.
            if let Some((user, name, title, more, answer)) =
                self.desk.read(cx).pending_approval(cx)
            {
                return pending_approval_prompt(
                    &self.desk, user, &name, &title, more, answer, cx,
                )
                .into_any_element();
            }
            // fix435: somebody joined an approval-off
            // meeting; Join now / Snooze / Cancel in the
            // calling place, like Approve/Decline.
            return match joined_notice_prompt(&self.desk, cx) {
                Some(prompt) => prompt.into_any_element(),
                None => div().into_any_element(),
            };
        };
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&call.peer, cx));
        let ended = matches!(call.phase, Phase::Ended(_));
        let stage_shown = matches!(
            self.desk.read(cx).layout(),
            CallLayout::Docked | CallLayout::Filled
        );
        let peer = call.peer.clone();
        // A pill in the window's title bar: the call takes no row of its
        // own above the chats. The controls never shrink (see
        // `controls`): a long name truncates instead of squeezing the
        // icons together into one merged strip.
        div()
            .id("call-bar")
            .h(px(36.0))
            .max_w_full()
            .flex()
            .items_center()
            .gap_2()
            .pl_1p5()
            .pr_2()
            .rounded_full()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line))
            // Pressing it is not moving the window by its title bar.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("call-bar-peer")
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .pr_0p5()
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(CallChatRequested(peer.clone()));
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|bar, event: &MouseDownEvent, _, cx| {
                            bar.person_menu = Some(event.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(ringed(
                        "call-bar-speaking",
                        avatar(call.peer.as_str(), &call.title, picture, px(24.0)),
                        24.0,
                        call.speaking,
                        theme,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(call.title.clone()),
                    )
                    .children(peer_marks(&call, cx))
                    .child(bar_phase(&call, cx))
                    .children(recording_badge_compact(&call, cx)),
            )
            // A call docked or filling the chat's area has its controls on
            // its stage.
            .when(!ended && !stage_shown, |bar| {
                bar.child(div().flex_none().w(px(1.0)).h(px(18.0)).bg(rgb(theme.line)))
                    .child(self.controls(&call, cx))
            })
            .children(recording_dialog(&self.desk, cx))
            .children(self.person_menu.map(|at| {
                person_menu(
                    cx,
                    |bar: &mut Self| &mut bar.person_menu,
                    &self.desk,
                    &call,
                    at,
                )
            }))
            .into_any_element()
    }
}

impl CallBar {
    /// The call's controls, at the pill's right end: each icon keeps
    /// its own 28px circle with room between them, never squeezed
    /// together however long the name beside them is.
    fn controls(&self, call: &CallShown, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let layout = self.desk.read(cx).layout();
        let call = call.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .children(join_request_prompt(&call, &self.desk, cx))
            .children(joined_notice_prompt(&self.desk, cx))
            .when(call.video_requested, |controls| {
                controls.child(video_request(cx))
            })
            .child(mute_button(
                &call,
                cx,
                ButtonSize::Small,
                cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::toggle_muted);
                }),
            ))
            .child(camera_button(
                &call,
                cx,
                ButtonSize::Small,
                cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::toggle_camera);
                }),
            ))
            .child(screen_button(
                &call,
                cx,
                ButtonSize::Small,
                cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::toggle_screen);
                }),
            ))
            .children(record_button(
                &call,
                cx,
                ButtonSize::Small,
                cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::toggle_recording);
                }),
            ))
            .child(show_button(layout, cx))
            .child(
                Button::new("call-pop-out")
                    .icon(Icon::PopOut)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .round()
                    .tooltip(cx.tr("Open in its own window"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CallPoppedOut))),
            )
            .child(
                Button::new("call-hang-up")
                    .icon(Icon::CallEnd)
                    .variant(ButtonVariant::Danger)
                    .size(ButtonSize::Small)
                    .round()
                    .tooltip(HANG_UP.tip(cx.tr("Hang up")))
                    .on_click(cx.listener(|bar, _, _, cx| {
                        bar.desk.update(cx, CallDesk::hang_up);
                    })),
            )
    }
}

/// The bar's phase, in the room the pill has: the clock once live,
/// without the quality bars and word or the muted mark the wider
/// views carry — beside the recording badge and seven controls they
/// merged into one crowded strip, and the mute button already shows
/// the muted state. Never shrinks: the name truncates instead, so
/// the timer and badge keep their own space.
fn bar_phase(call: &CallShown, cx: &App) -> impl IntoElement + use<> {
    let theme = *cx.theme();
    let (text, color) = match &call.phase {
        Phase::Starting | Phase::Calling => (cx.tr("Calling…").to_owned(), theme.muted),
        Phase::Ringing => (cx.tr("Ringing…").to_owned(), theme.muted),
        Phase::Connecting => (cx.tr("Connecting…").to_owned(), theme.muted),
        Phase::WaitingApproval => (cx.tr("Waiting for approval…").to_owned(), theme.muted),
        Phase::Live { since } => (clock(since.elapsed().as_secs()), theme.mint),
        Phase::Ended(end) => (ended(end, cx), theme.alert),
    };
    div()
        .flex_none()
        .text_size(px(12.5))
        .text_color(rgb(color))
        .child(text)
}

/// What the call is doing, in a line: its clock once it is live.
pub(crate) fn phase_line(call: &CallShown, cx: &App) -> impl IntoElement + use<> {
    let theme = *cx.theme();
    let (text, color) = match &call.phase {
        Phase::Starting | Phase::Calling => (cx.tr("Calling…").to_owned(), theme.muted),
        Phase::Ringing => (cx.tr("Ringing…").to_owned(), theme.muted),
        Phase::Connecting => (cx.tr("Connecting…").to_owned(), theme.muted),
        Phase::WaitingApproval => (cx.tr("Waiting for approval…").to_owned(), theme.muted),
        Phase::Live { since } => (clock(since.elapsed().as_secs()), theme.mint),
        Phase::Ended(end) => (ended(end, cx), theme.alert),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .text_size(px(12.5))
        .text_color(rgb(color))
        .when(call.muted, |line| {
            line.child(
                gpui::svg()
                    .path(Icon::MicOff.path())
                    .size(px(13.0))
                    .text_color(rgb(theme.muted)),
            )
        })
        .child(text)
        .when_some(
            call.quality
                .filter(|_| matches!(call.phase, Phase::Live { .. })),
            |line, quality| {
                line.child(div().ml_1().child(quality_bars(quality, theme)))
                    // A good line needs no words; a bad one is worth knowing.
                    .when(quality != Quality::Good, |line| {
                        line.child(
                            div()
                                .text_color(rgb(theme.muted))
                                .child(cx.tr(quality_word(quality))),
                        )
                    })
            },
        )
}

/// The microphone's switch.
pub(crate) fn mute_button(
    call: &CallShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new("call-mute")
        .icon(if call.muted { Icon::MicOff } else { Icon::Mic })
        .variant(if call.muted {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        })
        .size(size)
        .selected(call.muted)
        .round()
        .tooltip(MUTE.tip(cx.tr(if call.muted { "Unmute" } else { "Mute" })))
        .on_click(on_click)
}

/// The button that shows the call over the chat, or only in the bar.
fn show_button(layout: CallLayout, cx: &mut Context<CallBar>) -> Button {
    let (icon, tip, to) = if layout == CallLayout::Bar {
        (
            Icon::ChevronDown,
            "Show the call over the chat",
            CallLayout::Docked,
        )
    } else {
        (Icon::ChevronUp, "Show only the bar", CallLayout::Bar)
    };
    Button::new("call-show")
        .icon(icon)
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::Small)
        .round()
        .tooltip(cx.tr(tip))
        .on_click(cx.listener(move |bar, _, _, cx| {
            bar.desk.update(cx, |desk, cx| desk.set_layout(to, cx));
        }))
}

/// The screen's switch: sharing it needs no camera, and turns a voice
/// call into a video call.
pub(crate) fn screen_button(
    call: &CallShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let sharing = call
        .video
        .as_ref()
        .map_or(Sharing::Off, |video| video.sharing);
    let on = sharing != Sharing::Off;
    Button::new("call-screen")
        .icon(Icon::ScreenShare)
        .variant(if on {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        })
        .size(size)
        .selected(on)
        .round()
        .tooltip(cx.tr(match sharing {
            Sharing::Off => "Share your screen",
            Sharing::Choosing => "Choosing what to share…",
            Sharing::On => "Stop sharing your screen",
        }))
        .on_click(on_click)
}

/// The camera's switch: turning it on makes a voice call a video call.
pub(crate) fn camera_button(
    call: &CallShown,
    cx: &App,
    size: ButtonSize,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let camera = call.video.as_ref().map(|video| video.camera);
    let on = matches!(camera, Some(CameraState::On | CameraState::Opening));
    Button::new("call-camera")
        .icon(if on { Icon::Video } else { Icon::VideoOff })
        .variant(if on {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        })
        .size(size)
        .selected(on)
        .round()
        .tooltip(match camera {
            Some(CameraState::Missing) => cx.tr("No camera found").to_owned(),
            _ if on => CAMERA.tip(cx.tr("Turn camera off")),
            _ => CAMERA.tip(cx.tr("Turn camera on")),
        })
        .on_click(on_click)
}

/// An approval request heard before the organiser joined
/// (fix410), in the call bar's place: "<name> wants to join
/// <title>", Approve (joins and admits) and Decline.
fn pending_approval_prompt(
    desk: &Entity<CallDesk>,
    user: natizap_protocol::ChatId,
    name: &gpui::SharedString,
    title: &str,
    more: usize,
    answer: Option<bool>,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = *cx.theme();
    let (approve_desk, approve_user) = (desk.clone(), user.clone());
    let (decline_desk, decline_user) = (desk.clone(), user);
    div()
        .id("pending-approval")
        // fix431: the prompt floats over the Calls pane;
        // without occluding, pressing Approve/Decline also
        // pressed Clear all underneath it (Boss live).
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .h(px(36.0))
        .max_w_full()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .rounded_full()
        .bg(rgb(theme.raised))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(if more > 0 {
                    fill(
                        cx.tr("{name} wants to join {title} (+{more} waiting)"),
                        &[
                            ("name", name.as_ref()),
                            ("title", title),
                            ("more", &more.to_string()),
                        ],
                    )
                } else {
                    fill(
                        cx.tr("{name} wants to join {title}"),
                        &[("name", name.as_ref()), ("title", title)],
                    )
                }),
        )
        .when(answer.is_some(), |row| {
            // fix425: the press is being carried out --
            // joining to admit -- and the prompt says so
            // instead of vanishing and looking dead.
            row.child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(if answer == Some(true) {
                        "Approving\u{2026}"
                    } else {
                        "Declining\u{2026}"
                    })),
            )
        })
        .when(answer.is_none(), |row| {
            row.child(
                Button::new("pending-join-approve")
                    .label(cx.tr("Approve"))
                    .size(ButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        // Deferred out of the frame (fix418): a
                        // press landing inside a RefCell-borrowed
                        // frame was dropped, so Approve looked
                        // dead at random.
                        let (desk, user) = (approve_desk.clone(), approve_user.clone());
                        cx.defer(move |cx| {
                            desk.update(cx, |desk, cx| desk.approve_pending(&user, cx));
                        });
                    }),
            )
            .child(
                Button::new("pending-join-decline")
                    .label(cx.tr("Decline"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        let (desk, user) = (decline_desk.clone(), decline_user.clone());
                        cx.defer(move |cx| {
                            desk.update(cx, |desk, cx| desk.decline_pending(&user, cx));
                        });
                    }),
            )
        })
}

/// Whoever waits longest to be let in (fix400), with the
/// answers to them: "<name> wants to join", Approve and
/// Decline. One at a time, as the video request shows; the
/// next waiting person follows once this one is answered.
pub(crate) fn join_request_prompt(
    call: &CallShown,
    desk: &Entity<CallDesk>,
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    let theme = *cx.theme();
    let (user, title, answer) = call.join_requests.first()?.clone();
    let more = call.join_requests.len() - 1;
    let (approve_desk, approve_user) = (desk.clone(), user.clone());
    let (decline_desk, decline_user) = (desk.clone(), user);
    Some(
        div()
            // fix431: same click-through guard in bar/stage.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .mr_1()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(if more > 0 {
                        fill(
                            cx.tr("{name} wants to join (+{more} waiting)"),
                            &[("name", &title), ("more", &more.to_string())],
                        )
                    } else {
                        fill(cx.tr("{name} wants to join"), &[("name", &title)])
                    }),
            )
            .when(answer.is_some(), |row| {
                // fix425: Approving/Declining while WhatsApp
                // answers; the prompt asks again on a refusal.
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr(if answer == Some(true) {
                            "Approving\u{2026}"
                        } else {
                            "Declining\u{2026}"
                        })),
                )
            })
            .when(answer.is_none(), |row| {
                row.child(
                    Button::new("call-join-approve")
                        .label(cx.tr("Approve"))
                        .size(ButtonSize::Small)
                        .on_click(move |_, _, cx| {
                            let (desk, user) = (approve_desk.clone(), approve_user.clone());
                            cx.defer(move |cx| {
                                desk.update(cx, |desk, cx| desk.approve_join(&user, cx));
                            });
                        }),
                )
                .child(
                    Button::new("call-join-decline")
                        .label(cx.tr("Decline"))
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Small)
                        .on_click(move |_, _, cx| {
                            let (desk, user) = (decline_desk.clone(), decline_user.clone());
                            cx.defer(move |cx| {
                                desk.update(cx, |desk, cx| desk.decline_join(&user, cx));
                            });
                        }),
                )
            }),
    )
}

/// Somebody joined an approval-off meeting (fix435):
/// "<name> joined <title>", Join now, Snooze 5 min and
/// Cancel, in the calling place like Approve/Decline.
pub(crate) fn joined_notice_prompt(
    desk: &Entity<CallDesk>,
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    let theme = *cx.theme();
    let (user, name, title, more) = desk.read(cx).joined_prompt(cx)?;
    let (join_desk, join_user) = (desk.clone(), user.clone());
    let (snooze_desk, snooze_user) = (desk.clone(), user.clone());
    let (cancel_desk, cancel_user) = (desk.clone(), user);
    Some(
        div()
            .id("joined-notice")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .mr_1()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded_full()
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(if more > 0 {
                        fill(
                            cx.tr("{name} joined {title} (+{more} more)"),
                            &[
                                ("name", name.as_ref()),
                                ("title", &title),
                                ("more", &more.to_string()),
                            ],
                        )
                    } else {
                        fill(
                            cx.tr("{name} joined {title}"),
                            &[("name", name.as_ref()), ("title", &title)],
                        )
                    }),
            )
            .child(
                Button::new("joined-notice-join")
                    .label(cx.tr("Join now"))
                    .size(ButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        let (desk, user) = (join_desk.clone(), join_user.clone());
                        cx.defer(move |cx| {
                            desk.update(cx, |desk, cx| desk.join_joined_notice(&user, cx));
                        });
                    }),
            )
            .child(
                Button::new("joined-notice-snooze")
                    .label(cx.tr("Snooze 5 min"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        let (desk, user) = (snooze_desk.clone(), snooze_user.clone());
                        cx.defer(move |cx| {
                            desk.update(cx, |desk, cx| desk.snooze_joined_notice(&user, cx));
                        });
                    }),
            )
            .child(
                Button::new("joined-notice-cancel")
                    .label(cx.tr("Cancel"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .on_click(move |_, _, cx| {
                        let (desk, user) = (cancel_desk.clone(), cancel_user.clone());
                        cx.defer(move |cx| {
                            desk.update(cx, |desk, cx| desk.cancel_joined_notice(&user, cx));
                        });
                    }),
            ),
    )
}

/// The other end's request to turn the call into a video call, with the
/// answers to it.
fn video_request(cx: &mut Context<CallBar>) -> impl IntoElement + use<> {
    let theme = *cx.theme();
    div()
        .mr_1()
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Wants to turn on video")),
        )
        .child(
            Button::new("call-video-accept")
                .icon(Icon::Video)
                .label(cx.tr("Turn on"))
                .size(ButtonSize::Small)
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::accept_video);
                })),
        )
        .child(
            Button::new("call-video-ignore")
                .label(cx.tr("Not now"))
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Small)
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.desk.update(cx, CallDesk::ignore_video);
                })),
        )
}

/// How long a call has gone: `4:05`, or `1:02:09` past an hour.
pub(crate) fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn ended(end: &natizap_protocol::CallEnd, cx: &App) -> String {
    use natizap_protocol::CallEnd;
    match end {
        CallEnd::Finished => cx.tr("Call ended").to_owned(),
        CallEnd::Declined => cx.tr("Declined").to_owned(),
        CallEnd::Unanswered => cx.tr("No answer").to_owned(),
        CallEnd::Failed(why) => fill(cx.tr("Call failed: {why}"), &[("why", why)]),
    }
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn the_clock_shows_hours_only_past_one() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(245), "4:05");
        assert_eq!(clock(3_729), "1:02:09");
    }
}
