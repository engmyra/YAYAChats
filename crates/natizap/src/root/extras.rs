//! Football and prayer places, each hidden whole when its
//! remote switch is false.

use gpui::prelude::*;
use gpui::{AppContext as _, Context, Div, FontWeight, SharedString, div, px, rgb, svg};
use natizap_extras::{ExtrasMode, ExtrasPane};
use natizap_ui::motion::{fade_in, rise_in};
use natizap_ui::theme::{ActiveTheme as _, DISPLAY_FONT, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon};

use super::{Place, Root};

impl Root {
    pub(super) fn show_extras_place(&mut self, place: Place, cx: &mut Context<Self>) {
        let (mode, enabled) = match place {
            Place::Football => (ExtrasMode::Football, natizap_ui::football_enabled()),
            _ => (ExtrasMode::Prayer, natizap_ui::prayer_enabled()),
        };
        if !enabled {
            self.place = Place::Chats;
            cx.notify();
            return;
        }
        let slot = match place {
            Place::Football => &mut self.places.football,
            _ => &mut self.places.prayer,
        };
        if slot.is_none() {
            let notifier = self.notifier.clone();
            let pane = cx.new(|cx| ExtrasPane::new(mode, notifier, cx));
            // The rail's live dot is read from the pane, so the rail has
            // to be drawn again when the pane has news. The azan card
            // below is read from the prayer pane the same way, so it
            // shows over any place the moment the reminder fires.
            cx.observe(&pane, |_, _, cx| cx.notify()).detach();
            *slot = Some(pane);
        }
        self.own_shown = false;
        self.place = place;
        cx.notify();
    }

    /// The azkar pill at the window's top, under the title strip
    /// and clear of the window buttons at its right: five seconds,
    /// then it goes by itself; a click takes it down sooner.
    /// Nothing while no azkar shows or the remote prayer switch
    /// is false.
    pub(super) fn azkar_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !natizap_ui::prayer_enabled() {
            return None;
        }
        let pane = self.places.prayer.clone()?;
        let (text, seq) = pane.read(cx).azkar()?;
        let theme = *cx.theme();
        Some(
            div()
                .absolute()
                .top(natizap_ui::TITLE_STRIP_HEIGHT + px(8.0))
                .right(px(12.0))
                .max_w(px(380.0))
                .child(fade_in(
                    SharedString::from(format!("azkar-pill-{seq}")),
                    theme
                        .glass(div())
                        .id("azkar-pill")
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .bg(rgb(theme.raised))
                        .border_1()
                        .border_color(rgb(theme.accent))
                        .text_size(px(15.0))
                        .child(text)
                        .on_click(cx.listener(|root, _, _, cx| {
                            if let Some(pane) = root.places.prayer.clone() {
                                pane.update(cx, |pane, cx| {
                                    pane.dismiss_azkar();
                                    cx.notify();
                                });
                            }
                            cx.notify();
                        })),
                )),
        )
    }

    /// The azan ringing now, as a card like an incoming call over
    /// whatever place is open: the prayer, its time and details, and
    /// Silence, Open Prayer and Dismiss under it. Nothing while no
    /// azan rings, and nothing at all while the remote prayer switch
    /// is false (the pane also silences it then).
    pub(super) fn azan_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !natizap_ui::prayer_enabled() {
            return None;
        }
        let pane = self.places.prayer.clone()?;
        let call = pane.read(cx).azan_call()?;
        let theme = *cx.theme();
        let card = theme
            .glass(div())
            .id("azan-card")
            .relative()
            .w(px(340.0))
            .overflow_hidden()
            .rounded_2xl()
            .bg(rgb(theme.raised))
            .occlude()
            .child(
                div()
                    .relative()
                    .px_5()
                    .pt_6()
                    .pb_5()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .size(px(84.0))
                            .rounded_full()
                            .bg(rgb(theme.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(Icon::Prayer.path())
                                    .size(px(40.0))
                                    .text_color(rgb(theme.accent_ink)),
                            ),
                    )
                    .child(
                        div()
                            .pt_4()
                            .max_w_full()
                            .truncate()
                            .font_family(DISPLAY_FONT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.0))
                            .child(format!("{} · {}", call.name, call.time)),
                    )
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(
                                svg()
                                    .path(Icon::Bell.path())
                                    .size(px(13.0))
                                    .text_color(rgb(theme.accent)),
                            )
                            .child(if call.silenced {
                                "Azan silenced".to_owned()
                            } else {
                                "Azan ringing".to_owned()
                            }),
                    )
                    .child(
                        div()
                            .pt_1()
                            .max_w_full()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(theme.muted))
                            .child(call.details.clone()),
                    )
                    .child(
                        div()
                            .pt_6()
                            .w_full()
                            .flex()
                            .justify_around()
                            .child(azan_answer(
                                (
                                    "azan-silence",
                                    Icon::Muted,
                                    if call.silenced {
                                        ButtonVariant::Ghost
                                    } else {
                                        ButtonVariant::Danger
                                    },
                                    if call.silenced { "Silenced" } else { "Silence" },
                                ),
                                theme,
                                cx.listener(|root, _, _, cx| {
                                    if let Some(pane) = root.places.prayer.clone() {
                                        pane.update(cx, |pane, cx| {
                                            pane.silence_azan();
                                            cx.notify();
                                        });
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(azan_answer(
                                (
                                    "azan-open-prayer",
                                    Icon::Prayer,
                                    ButtonVariant::Primary,
                                    "Open Prayer",
                                ),
                                theme,
                                cx.listener(|root, _, _, cx| {
                                    // The pane itself carries the banner
                                    // and Stop azan from here; the sound
                                    // keeps ringing unless silenced.
                                    if let Some(pane) = root.places.prayer.clone() {
                                        pane.update(cx, |pane, cx| {
                                            pane.dismiss_azan_keep_sound();
                                            cx.notify();
                                        });
                                    }
                                    root.show_extras_place(Place::Prayer, cx);
                                }),
                            ))
                            .child(azan_answer(
                                (
                                    "azan-dismiss",
                                    Icon::Close,
                                    ButtonVariant::Secondary,
                                    "Dismiss",
                                ),
                                theme,
                                cx.listener(|root, _, _, cx| {
                                    if let Some(pane) = root.places.prayer.clone() {
                                        pane.update(cx, |pane, cx| {
                                            pane.dismiss_azan();
                                            cx.notify();
                                        });
                                    }
                                    cx.notify();
                                }),
                            )),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(rise_in(
                    SharedString::from(format!("azan-card-{}-{}", call.name, call.time)),
                    card,
                    -12.0,
                )),
        )
    }
}

/// A round answer to the azan card, named under it, as the ringing
/// call card names its answers.
fn azan_answer(
    (id, icon, variant, label): (&'static str, Icon, ButtonVariant, &'static str),
    theme: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .child(
            Button::new(id)
                .icon(icon)
                .variant(variant)
                .size(ButtonSize::Large)
                .round()
                .tooltip(label)
                .on_click(on_click),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}
