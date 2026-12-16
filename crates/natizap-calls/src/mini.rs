//! A call's small floating window, shown while the main window is
//! minimized or closed to the tray: who, how long, and the controls that
//! cannot wait for the main window. A click on its body asks for the main
//! window back; dragging it moves it, and where it rests is kept.

use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, Entity, EventEmitter, FontWeight, MouseButton, Window, WindowControlArea,
    div, px, rgb,
};
use natizap_playback::{Device, speakers};
use natizap_profiles::ProfilePictures;
use natizap_ui::theme::{ActiveTheme as _, base_font};
use natizap_ui::{
    Button, ButtonSize, ButtonVariant, Icon, Tr as _, avatar, bare_window_frame, fill,
};

use crate::bar::{camera_button, mute_button, phase_line};
use crate::desk::{CallDesk, DeviceKind, Phase};
use crate::keys::HANG_UP;
use crate::look::ringed;
use crate::recording::{record_button, recording_badge, recording_dialog};

/// The user clicked the floating call: the main window should come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallRestoreRequested;

/// The call under way, in a small window of its own. Draws nothing once
/// the call is over; the binary closes the window then.
pub struct CallMiniWindow {
    desk: Entity<CallDesk>,
    pictures: Entity<ProfilePictures>,
    /// The speakers there are, once listed; a click on the speaker
    /// button cycles through them and the system's own.
    speakers: Option<Vec<Device>>,
    /// A press on the body, which a drag turns into moving the window
    /// and a plain click into asking for the main window.
    armed: bool,
    /// The press became a drag, so its click is not a restore.
    moved: bool,
}

impl std::fmt::Debug for CallMiniWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallMiniWindow").finish_non_exhaustive()
    }
}

impl EventEmitter<CallRestoreRequested> for CallMiniWindow {}

impl CallMiniWindow {
    /// Shows `desk`'s call in `window`, keeping where the window rests
    /// for the next call and the next runs.
    pub fn new(
        desk: Entity<CallDesk>,
        pictures: Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        cx.observe_window_bounds(window, |mini, window, cx| {
            let origin = window.bounds().origin;
            mini.desk.update(cx, |desk, cx| {
                desk.set_mini_place((f32::from(origin.x), f32::from(origin.y)), cx);
            });
        })
        .detach();
        // Listing asks the sound server: off the UI thread, as the
        // settings page lists them.
        let listing = cx.background_spawn(async { speakers() });
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |mini, cx| {
                mini.speakers = Some(listed);
                cx.notify();
            });
        })
        .detach();
        Self {
            desk,
            pictures,
            speakers: None,
            armed: false,
            moved: false,
        }
    }

    /// What the call is heard through now, in words.
    fn speaker_name(&self, cx: &gpui::App) -> String {
        let chosen = self.desk.read(cx).devices().speaker.clone();
        chosen
            .as_ref()
            .and_then(|key| {
                self.speakers
                    .iter()
                    .flatten()
                    .find(|device| &device.key == key)
                    .map(|device| device.name.clone())
            })
            .unwrap_or_else(|| cx.tr("System default").to_owned())
    }

    /// Hears the call through the next speaker there is, the system's
    /// own among them, as choosing one in the settings does.
    fn cycle_speaker(&mut self, cx: &mut Context<Self>) {
        let Some(listed) = &self.speakers else {
            return;
        };
        if listed.is_empty() {
            return;
        }
        let options: Vec<Option<String>> = std::iter::once(None)
            .chain(listed.iter().map(|device| Some(device.key.clone())))
            .collect();
        let chosen = self.desk.read(cx).devices().speaker.clone();
        // A chosen speaker that is gone counts as the system's own, as
        // in the settings.
        let at = options
            .iter()
            .position(|option| *option == chosen)
            .unwrap_or(0);
        let next = options[(at + 1) % options.len()].clone();
        self.desk.update(cx, |desk, cx| {
            desk.set_device(DeviceKind::Speaker, next, cx)
        });
    }
}

impl Render for CallMiniWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let Some(call) = self
            .desk
            .read(cx)
            .call(cx)
            .filter(|call| !matches!(call.phase, Phase::Ended(_)))
        else {
            return div().into_any_element();
        };
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&call.peer, cx));
        let speaker = self.speaker_name(cx);
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            // A press on a control is the control's, not the body's:
            // it neither drags the window nor asks for the main one.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(speaker.clone()),
            )
            .children(recording_badge(&call, cx))
            .children(record_button(
                &call,
                cx,
                ButtonSize::Medium,
                cx.listener(|mini, _, _, cx| {
                    cx.stop_propagation();
                    mini.desk.update(cx, CallDesk::toggle_recording);
                }),
            ))
            .child(mute_button(
                &call,
                cx,
                ButtonSize::Medium,
                cx.listener(|mini, _, _, cx| {
                    cx.stop_propagation();
                    mini.desk.update(cx, CallDesk::toggle_muted);
                }),
            ))
            .child(
                Button::new("mini-call-speaker")
                    .icon(Icon::Volume)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Medium)
                    .round()
                    .tooltip(fill(
                        cx.tr("Speaker: {name} (click to change)"),
                        &[("name", &speaker)],
                    ))
                    .on_click(cx.listener(|mini, _, _, cx| {
                        cx.stop_propagation();
                        mini.cycle_speaker(cx);
                    })),
            )
            .when(call.video.is_some(), |controls| {
                controls.child(camera_button(
                    &call,
                    cx,
                    ButtonSize::Medium,
                    cx.listener(|mini, _, _, cx| {
                        cx.stop_propagation();
                        mini.desk.update(cx, CallDesk::toggle_camera);
                    }),
                ))
            })
            .child(
                Button::new("mini-call-hang-up")
                    .icon(Icon::CallEnd)
                    .variant(ButtonVariant::Danger)
                    .size(ButtonSize::Medium)
                    .round()
                    .tooltip(HANG_UP.tip(cx.tr("Hang up")))
                    .on_click(cx.listener(|mini, _, _, cx| {
                        cx.stop_propagation();
                        mini.desk.update(cx, CallDesk::hang_up);
                    })),
            );
        let content = div()
            .id("mini-call")
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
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
            // it, so a plain click still asks for the main window, as
            // the title strip tells its buttons from its drag.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|mini, _, _, _| {
                    mini.armed = true;
                    mini.moved = false;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|mini, _, _, _| mini.armed = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|mini, _, _, _| mini.armed = false),
            )
            .on_mouse_move(
                cx.listener(|mini, event: &gpui::MouseMoveEvent, window, _| {
                    if mini.armed && event.dragging() {
                        mini.armed = false;
                        mini.moved = true;
                        window.start_window_move();
                    }
                }),
            )
            .on_click(cx.listener(|mini, _, _, cx| {
                if !mini.moved {
                    cx.emit(CallRestoreRequested);
                }
                mini.moved = false;
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(ringed(
                        "mini-call-speaking",
                        avatar(call.peer.as_str(), &call.title, picture, px(40.0)),
                        40.0,
                        call.speaking,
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
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(call.title.clone()),
                            )
                            .child(phase_line(&call, cx)),
                    ),
            )
            .child(controls)
            .children(recording_dialog(&self.desk, cx));
        bare_window_frame(window, content, theme).into_any_element()
    }
}
