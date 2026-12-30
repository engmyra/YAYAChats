//! Football and prayer places, each hidden whole when its
//! remote switch is false.

use gpui::prelude::*;
use gpui::{
    AppContext as _, Bounds, Context, Div, FontWeight, SharedString, Stateful, Window,
    WindowBounds, WindowHandle, WindowKind, div, point, px, rgb, size, svg,
};
use natizap_extras::{AzanCall, ExtrasMode, ExtrasPane};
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
            cx.observe(&pane, |root, _, cx| {
                root.reconcile_azkar_float(cx);
                root.reconcile_azan_float(cx);
                cx.notify();
            })
            .detach();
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
        // While the floating pill shows over the desktop, the
        // in-window one stays down: never both at once.
        if self.azkar_float.is_some() || !natizap_ui::prayer_enabled() {
            return None;
        }
        let pane = self.places.prayer.clone()?;
        let (text, seq) = pane.read(cx).azkar()?;
        let theme = *cx.theme();
        // A long azkar takes the pill's full width so its text
        // wraps inside it: shrink-to-fit let the single line run
        // past the pill and cut both ends off (fix315).
        let long = azkar_lines(&text) > 1;
        Some(
            div()
                .absolute()
                .top(natizap_ui::TITLE_STRIP_HEIGHT + px(8.0))
                .right(px(12.0))
                .max_w(px(460.0))
                .when(long, |pill| pill.w(px(460.0)))
                .child(fade_in(
                    SharedString::from(format!("azkar-pill-{seq}")),
                    theme
                        .glass(div())
                        .id("azkar-pill")
                        .w_full()
                        .px_4()
                        .py_2()
                        .rounded(px(18.0))
                        .bg(rgb(theme.raised))
                        .border_1()
                        .border_color(rgb(theme.accent))
                        .text_size(px(15.0))
                        .line_height(gpui::relative(1.5))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .max_w_full()
                                .text_center()
                                .child(text),
                        )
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

    /// The changelog card on the first start of a newer version,
    /// like the azan card over whatever place is open: what
    /// changed in this version, once, until dismissed. Its
    /// minimize button shrinks it to a pill in the window's
    /// corner; the pill's chevron expands it again and its cross
    /// dismisses it for good. Nothing on any later start.
    pub(super) fn changelog_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (version, notes, minimized) = self.shared.updater.read(cx).changelog()?;
        let theme = *cx.theme();
        let updater = self.shared.updater.clone();
        if minimized {
            return Some(
                div()
                    .absolute()
                    .top(natizap_ui::TITLE_STRIP_HEIGHT + px(8.0))
                    .right(px(12.0))
                    .child(
                        theme
                            .glass(div())
                            .id("changelog-minimized")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(px(18.0))
                            .bg(rgb(theme.raised))
                            .border_1()
                            .border_color(rgb(theme.accent))
                            .text_color(rgb(theme.text))
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded_full()
                                    .bg(rgb(theme.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        svg()
                                            .path(Icon::Download.path())
                                            .size(px(16.0))
                                            .text_color(rgb(theme.accent_ink)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("Updated to {version}")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(theme.muted))
                                            .child("What's new"),
                                    ),
                            )
                            .child(
                                Button::new("changelog-expand")
                                    .icon(Icon::ChevronUp)
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Small)
                                    .round()
                                    .tooltip("Expand")
                                    .on_click({
                                        let updater = updater.clone();
                                        move |_, _, cx| {
                                            updater.update(cx, |updater, cx| {
                                                updater.set_changelog_minimized(false, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("changelog-minimized-dismiss")
                                    .icon(Icon::Close)
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Small)
                                    .round()
                                    .tooltip("Dismiss")
                                    .on_click(move |_, _, cx| {
                                        updater.update(cx, |updater, cx| {
                                            updater.dismiss_changelog(cx);
                                        });
                                    }),
                            ),
                    ),
            );
        }
        let lines: Vec<Div> = if notes.is_empty() {
            vec![div().child("This version is installed. Its release notes could not be loaded.")]
        } else {
            notes
                .lines()
                .map(|line| {
                    if line.is_empty() {
                        div().h(px(8.0))
                    } else {
                        div().w_full().min_w_0().child(line.to_owned())
                    }
                })
                .collect()
        };
        let card = theme
            .glass(div())
            .id("changelog-card")
            .relative()
            .w(px(420.0))
            .max_w_full()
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(52.0))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(theme.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        svg()
                                            .path(Icon::Download.path())
                                            .size(px(26.0))
                                            .text_color(rgb(theme.accent_ink)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .font_family(DISPLAY_FONT)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(20.0))
                                            .child(format!("Updated to YAYAChats {version}")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(rgb(theme.muted))
                                            .child("What's new in this version"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("changelog-notes")
                            .mt_4()
                            .max_h(px(320.0))
                            .overflow_y_scroll()
                            .pr_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(px(13.5))
                            .line_height(gpui::relative(1.45))
                            .children(lines),
                    )
                    .child(
                        div()
                            .pt_5()
                            .w_full()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("changelog-release-page")
                                    .label("View release")
                                    .variant(ButtonVariant::Secondary)
                                    .on_click({
                                        let updater = updater.clone();
                                        move |_, _, cx| {
                                            updater.update(cx, |updater, cx| {
                                                updater.open_changelog_page(cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("changelog-ok")
                                    .label("OK")
                                    .variant(ButtonVariant::Primary)
                                    .on_click(move |_, _, cx| {
                                        updater.update(cx, |updater, cx| {
                                            updater.dismiss_changelog(cx);
                                        });
                                    }),
                            ),
                    ),
            )
            .child(
                div().absolute().top(px(6.0)).right(px(6.0)).child(
                    Button::new("changelog-minimize")
                        .icon(Icon::Minimize)
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Small)
                        .round()
                        .tooltip("Minimize")
                        .on_click({
                            let updater = self.shared.updater.clone();
                            move |_, _, cx| {
                                updater.update(cx, |updater, cx| {
                                    updater.set_changelog_minimized(true, cx);
                                });
                            }
                        }),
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
                    SharedString::from(format!("changelog-card-{version}")),
                    card,
                    -12.0,
                )),
        )
    }

    /// The azan ringing now, as a card like an incoming call over
    /// whatever place is open: the prayer, its time and details, and
    /// Silence, Open Prayer and Dismiss under it. Nothing while no
    /// azan rings, and nothing at all while the remote prayer switch
    /// is false (the pane also silences it then).
    pub(super) fn azan_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        // While the floating card shows over the desktop, the
        // in-window one stays down: never both at once.
        if self.azan_float.is_some() || !natizap_ui::prayer_enabled() {
            return None;
        }
        let pane = self.places.prayer.clone()?;
        let call = pane.read(cx).azan_call()?;
        let theme = *cx.theme();
        if call.minimized {
            return Some(
                div()
                    .absolute()
                    .top(natizap_ui::TITLE_STRIP_HEIGHT + px(8.0))
                    .right(px(12.0))
                    .child(azan_minimized_pill(
                        &call,
                        theme,
                        cx.listener(|root, _, _, cx| {
                            root.azan_auto_minimized = None;
                            root.azan_float_expanded = None;
                            if let Some(pane) = root.places.prayer.clone() {
                                pane.update(cx, |pane, cx| {
                                    pane.restore_azan();
                                    cx.notify();
                                });
                            }
                            cx.notify();
                        }),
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
            );
        }
        let card = azan_card_div(
            &call,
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
            cx.listener(|root, _, _, cx| {
                // The pane itself carries the banner and Stop azan
                // from here; the sound keeps ringing unless silenced.
                if let Some(pane) = root.places.prayer.clone() {
                    pane.update(cx, |pane, cx| {
                        pane.dismiss_azan_keep_sound();
                        cx.notify();
                    });
                }
                root.show_extras_place(Place::Prayer, cx);
            }),
            cx.listener(|root, _, _, cx| {
                if let Some(pane) = root.places.prayer.clone() {
                    pane.update(cx, |pane, cx| {
                        pane.dismiss_azan();
                        cx.notify();
                    });
                }
                cx.notify();
            }),
            cx.listener(|root, _, _, cx| {
                root.azan_auto_minimized = None;
                root.azan_float_expanded = None;
                if let Some(pane) = root.places.prayer.clone() {
                    pane.update(cx, |pane, cx| {
                        pane.minimize_azan(cx);
                        cx.notify();
                    });
                }
                cx.notify();
            }),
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

/// The azan card itself, shared by the window and the floating
/// card over the desktop, so both show the same prayer, time,
/// details and answers.
fn azan_card_div(
    call: &AzanCall,
    theme: Theme,
    on_silence: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_open: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_dismiss: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_minimize: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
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
                            on_silence,
                        ))
                        .child(azan_answer(
                            (
                                "azan-open-prayer",
                                Icon::Prayer,
                                ButtonVariant::Primary,
                                "Open Prayer",
                            ),
                            theme,
                            on_open,
                        ))
                        .child(azan_answer(
                            (
                                "azan-dismiss",
                                Icon::Close,
                                ButtonVariant::Secondary,
                                "Dismiss",
                            ),
                            theme,
                            on_dismiss,
                        )),
                ),
        )
        .child(
            div().absolute().top(px(6.0)).right(px(6.0)).child(
                Button::new("azan-minimize")
                    .icon(Icon::Minimize)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Small)
                    .round()
                    .tooltip("Minimize")
                    .on_click(on_minimize),
            ),
        );
    card
}

/// The minimized azan pill's own size, and its floating
/// window's: the pill plus a 6px transparent margin each side
/// for its resting shadow, as the azkar pill's window is. The
/// window was 320x76 around a ~240x50 pill, and the floating
/// glass shadow darkened that margin and clipped at the
/// window's edge, so the pill stood in a dead dark rectangle
/// over the desktop (fix366).
const AZAN_PILL_SIZE: (f32, f32) = (252.0, 50.0);
const AZAN_PILL_FLOAT_SIZE: (f32, f32) = (AZAN_PILL_SIZE.0 + 12.0, AZAN_PILL_SIZE.1 + 12.0);

/// The minimized azan: a small pill naming the prayer while the
/// sound plays, closing by itself when the sound ends. The
/// chevron expands it back to the full card; the cross dismisses
/// it, silencing what still sounds.
fn azan_minimized_pill(
    call: &AzanCall,
    theme: Theme,
    on_expand: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_dismiss: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    theme
        .glass_low(div())
        .id("azan-minimized")
        .w(px(AZAN_PILL_SIZE.0))
        .h(px(AZAN_PILL_SIZE.1))
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(18.0))
        .bg(rgb(theme.raised))
        .border_1()
        .border_color(rgb(theme.accent))
        .text_color(rgb(theme.text))
        .child(
            div()
                .size(px(28.0))
                .rounded_full()
                .bg(rgb(theme.accent))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(Icon::Prayer.path())
                        .size(px(16.0))
                        .text_color(rgb(theme.accent_ink)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} \u{b7} {}", call.name, call.time)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.muted))
                        .child(if call.silenced {
                            "Azan silenced"
                        } else {
                            "Azan ringing"
                        }),
                ),
        )
        .child(
            Button::new("azan-expand")
                .icon(Icon::ChevronUp)
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Small)
                .round()
                .tooltip("Expand")
                .on_click(on_expand),
        )
        .child(
            Button::new("azan-minimized-dismiss")
                .icon(Icon::Close)
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Small)
                .round()
                .tooltip("Dismiss")
                .on_click(on_dismiss),
        )
}

/// How wide the floating azkar pill is, over the desktop's
/// corner. Its height grows with the text (fix264): a fixed
/// 64px cut long azkar off, so the window is sized for the
/// lines the text wraps to, up to ten.
const AZKAR_FLOAT_WIDTH: f32 = 440.0;
const AZKAR_FLOAT_MIN_HEIGHT: f32 = 64.0;
const AZKAR_FLOAT_MAX_LINES: usize = 10;

/// Lines `text` wraps to in the pill: about 38 visible
/// characters a line at its size and width, Arabic vowel marks
/// riding on their letters and taking no width of their own,
/// and a line the text itself breaks counting its own lines.
fn azkar_lines(text: &str) -> usize {
    text.lines()
        .map(|line| {
            let visible = line
                .chars()
                .filter(|ch| !matches!(ch, '\u{64b}'..='\u{652}' | '\u{670}'))
                .count();
            visible.div_ceil(38).max(1)
        })
        .sum::<usize>()
        .clamp(1, AZKAR_FLOAT_MAX_LINES)
}

/// The floating pill's window size for `text`: its width, and
/// a height for its lines -- 24px a line at 16px text, the
/// pill's padding and the transparent margin around it.
fn azkar_float_size(text: &str) -> gpui::Size<gpui::Pixels> {
    let lines = azkar_lines(text) as f32;
    size(
        px(AZKAR_FLOAT_WIDTH),
        px((lines * 24.0 + 28.0).max(AZKAR_FLOAT_MIN_HEIGHT)),
    )
}
/// How far from the screen's corner it sits, clear of the taskbar
/// through the display's visible bounds.
const AZKAR_FLOAT_CORNER: gpui::Pixels = px(24.0);

/// The floating azkar pill while it is open, and which showing it
/// carries, so a newer azkar replaces it and the same one is not
/// opened twice.
pub(super) struct AzkarFloat {
    window: WindowHandle<AzkarFloatView>,
    seq: u64,
}

/// The azkar pill in a window of its own, over the desktop while
/// the main window is minimized or behind another. It exists only
/// for the azkar's five seconds: the root opens it when an azkar
/// comes due away from the window and removes it when the azkar
/// ends, is dismissed, or the window comes back. A click dismisses
/// the azkar, as a click on the in-window pill does.
pub(super) struct AzkarFloatView {
    text: String,
    seq: u64,
    pane: gpui::Entity<ExtrasPane>,
}

impl Render for AzkarFloatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let pane = self.pane.clone();
        // No window frame around the pill: the frame drew its own
        // rounded rectangle (pane, line border, client inset)
        // around the pill's oval, so the showing carried two
        // borders with the desktop shut out between them. The
        // pill is its own surface in a transparent window, as
        // the floating notification cards are: one accent border
        // following the oval, the corners and the small margin
        // around it see-through to the desktop, which also gives
        // the glass shadow room to fall instead of clipping at
        // the window's edge.
        div()
            .size_full()
            .p(px(6.0))
            .child(fade_in(
                SharedString::from(format!("azkar-float-{}", self.seq)),
                theme
                    .glass(div())
                    .id("azkar-float-pill")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_5()
                    .py_2()
                    .rounded(px(20.0))
                    .overflow_hidden()
                    .bg(rgb(theme.raised))
                    .border_1()
                    .border_color(rgb(theme.accent))
                    .text_size(px(16.0))
                    .line_height(gpui::relative(1.5))
                    .text_color(rgb(theme.text))
                    .cursor_pointer()
                    // flex_1 + min_w_0: without them the text
                    // keeps its single-line width inside the
                    // flex pill, centered, and overflow_hidden
                    // cuts both ends instead of wrapping (fix315).
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w_full()
                            .text_center()
                            .child(self.text.clone()),
                    )
                    .on_click(move |_, window, cx| {
                        pane.update(cx, |pane, cx| {
                            pane.dismiss_azkar();
                            cx.notify();
                        });
                        window.remove_window();
                    }),
            ))
            .into_any_element()
    }
}

impl Root {
    /// Shows or removes the floating azkar pill as the window and
    /// the azkar now stand. Event-driven only: heard from the
    /// prayer pane (an azkar due, ended or dismissed), the main
    /// window's visibility and activation, and Do Not Disturb and
    /// the app lock turning. No timer or polling of its own; the
    /// pane's existing five-second timer ends the showing, which
    /// is heard here and removes the window. While the main window
    /// is presented the in-window pill shows instead, never both.
    pub(super) fn reconcile_azkar_float(&mut self, cx: &mut Context<Self>) {
        let away = !self.main_visible || !self.main_active;
        let showing = (away
            && natizap_ui::prayer_enabled()
            && !self.shared.focus.read(cx).is_on()
            && !self.shared.lock.read(cx).is_locked())
        .then(|| self.places.prayer.clone())
        .flatten()
        .and_then(|pane| pane.read(cx).azkar().map(|(text, seq)| (pane, text, seq)));
        let Some((pane, text, seq)) = showing else {
            self.close_azkar_float(cx);
            self.notifier
                .update(cx, |notifier, cx| notifier.set_azkar_lane(0.0, cx));
            return;
        };
        if self
            .azkar_float
            .as_ref()
            .is_some_and(|float| float.seq == seq)
        {
            return;
        }
        self.close_azkar_float(cx);
        // Sized for its lines (fix264), bottom anchored at the
        // corner: a long azkar grows upward, never under the
        // taskbar, and the notification lane rests above it.
        let float_size = azkar_float_size(&text);
        self.notifier.update(cx, |notifier, cx| {
            notifier.set_azkar_lane(f32::from(float_size.height) + 12.0, cx)
        });
        // Above every other window, out of the taskbar, taking no
        // focus: on Windows a popup is a topmost tool window, as
        // the floating call's is, so it never steals the keyboard
        // from what the user minimized natizap to do.
        let mut options = crate::window_options("YAYAChats azkar", float_size, float_size, cx);
        options.kind = WindowKind::PopUp;
        options.focus = false;
        options.is_resizable = false;
        options.is_minimizable = false;
        // The primary display's bottom-right corner, inside its
        // visible bounds so the taskbar stays clear; GPUI sizes
        // and places in logical pixels, so the pill keeps its
        // size on any display scaling.
        let origin =
            cx.primary_display()
                .map_or(point(AZKAR_FLOAT_CORNER, AZKAR_FLOAT_CORNER), |display| {
                    let area = display.visible_bounds();
                    point(
                        area.right() - float_size.width - AZKAR_FLOAT_CORNER,
                        area.bottom() - float_size.height - AZKAR_FLOAT_CORNER,
                    )
                });
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(origin, float_size)));
        match cx.open_window(options, |_, cx| {
            cx.new(|_| AzkarFloatView { text, seq, pane })
        }) {
            Ok(window) => self.azkar_float = Some(AzkarFloat { window, seq }),
            Err(error) => {
                tracing::error!(?error, "could not open the floating azkar pill");
            }
        }
        cx.notify();
    }

    fn close_azkar_float(&mut self, cx: &mut Context<Self>) {
        let Some(float) = self.azkar_float.take() else {
            return;
        };
        // As the floating call closes: from inside the root's own
        // update, removing it at once would update the root again.
        cx.defer(move |cx| {
            // Already closed by a click on it, when this fails.
            let _ = float
                .window
                .update(cx, |_, window, _| window.remove_window());
        });
        cx.notify();
    }
}

/// The floating azan card's window size: the 340px card and a
/// transparent margin around it for its shadow.
const AZAN_FLOAT_SIZE: (f32, f32) = (364.0, 324.0);

/// The floating azan card while it is open, and which azan it
/// carries, so a newer one replaces it and the same one is not
/// opened twice.
pub(super) struct AzanFloat {
    window: WindowHandle<AzanFloatView>,
    key: String,
}

/// The azan card in a window of its own, over the desktop while
/// the main window is minimized, hidden in the tray or behind
/// another app, as the floating azkar pill is. The same card and
/// the same Silence, Open Prayer and Dismiss as in the window;
/// Open Prayer brings the main window back on the Prayer place.
pub(super) struct AzanFloatView {
    pane: gpui::Entity<ExtrasPane>,
    root: gpui::WeakEntity<Root>,
    main: gpui::AnyWindowHandle,
}

impl Render for AzanFloatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let Some(call) = self.pane.read(cx).azan_call() else {
            // Ended or dismissed: the root removes this window;
            // nothing shows in the beat before it goes.
            return div().size_full().into_any_element();
        };
        if call.minimized {
            let expand_pane = self.pane.clone();
            let expand_root = self.root.clone();
            let expand_key = format!("{}-{}", call.name, call.time);
            let dismiss_pane = self.pane.clone();
            return div()
                .size_full()
                .p(px(6.0))
                .child(azan_minimized_pill(
                    &call,
                    theme,
                    move |_, window, cx| {
                        // Marked before the pane answers, so the
                        // reconcile it wakes keeps this azan the
                        // full floating card instead of putting
                        // the pill straight back.
                        let _ = expand_root.update(cx, |root, _| {
                            root.azan_auto_minimized = None;
                            root.azan_float_expanded = Some(expand_key.clone());
                        });
                        expand_pane.update(cx, |pane, cx| {
                            pane.restore_azan();
                            cx.notify();
                        });
                        window.remove_window();
                    },
                    move |_, window, cx| {
                        dismiss_pane.update(cx, |pane, cx| {
                            pane.dismiss_azan();
                            cx.notify();
                        });
                        window.remove_window();
                    },
                ))
                .into_any_element();
        }
        let silence_pane = self.pane.clone();
        let minimize_pane = self.pane.clone();
        let minimize_root = self.root.clone();
        let open_pane = self.pane.clone();
        let open_root = self.root.clone();
        let main = self.main;
        let dismiss_pane = self.pane.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(rise_in(
                SharedString::from(format!("azan-float-{}-{}", call.name, call.time)),
                azan_card_div(
                    &call,
                    theme,
                    move |_, _, cx| {
                        silence_pane.update(cx, |pane, cx| {
                            pane.silence_azan();
                            cx.notify();
                        });
                    },
                    move |_, window, cx| {
                        open_pane.update(cx, |pane, cx| {
                            pane.dismiss_azan_keep_sound();
                            cx.notify();
                        });
                        let _ = open_root.update(cx, |root, cx| {
                            root.show_extras_place(Place::Prayer, cx);
                        });
                        natizap_ui::window_update!(main, cx, |_, window, _| window.activate_window());
                        window.remove_window();
                    },
                    move |_, window, cx| {
                        dismiss_pane.update(cx, |pane, cx| {
                            pane.dismiss_azan();
                            cx.notify();
                        });
                        window.remove_window();
                    },
                    move |_, window, cx| {
                        let _ = minimize_root.update(cx, |root, _| {
                            root.azan_auto_minimized = None;
                            root.azan_float_expanded = None;
                        });
                        minimize_pane.update(cx, |pane, cx| {
                            pane.minimize_azan(cx);
                            cx.notify();
                        });
                        window.remove_window();
                    },
                ),
                -12.0,
            ))
            .into_any_element()
    }
}

impl Root {
    /// Shows or removes the floating azan card as the window and
    /// the azan now stand. Event-driven only, heard from the same
    /// places as the floating azkar pill: the prayer pane (an
    /// azan due, silenced, dismissed or ended) and the main
    /// window's visibility and activation. While the main window
    /// is presented the in-window card shows instead, never both.
    /// Away from the window the azan shows minimized by itself,
    /// as the small pill in the desktop's corner, never the full
    /// card centered over whatever the user went to do; its
    /// chevron expands the full floating card, which then stays
    /// until minimized, dismissed or the window comes back.
    /// Bringing the window back moves the azan in again, full
    /// when the window itself minimized it, still a pill when
    /// the user did.
    pub(super) fn reconcile_azan_float(&mut self, cx: &mut Context<Self>) {
        let away = !self.main_visible || !self.main_active;
        let current = natizap_ui::prayer_enabled()
            .then(|| self.places.prayer.clone())
            .flatten()
            .and_then(|pane| pane.read(cx).azan_call().map(|call| (pane, call)));
        let Some((pane, mut call)) = current else {
            self.azan_auto_minimized = None;
            self.azan_float_expanded = None;
            self.close_azan_float(cx);
            return;
        };
        let azan_key = format!("{}-{}", call.name, call.time);
        if !away {
            self.azan_float_expanded = None;
            if self.azan_auto_minimized.as_deref() == Some(azan_key.as_str()) {
                self.azan_auto_minimized = None;
                if call.minimized {
                    // No pane notify: this reconcile is the redraw,
                    // and notifying would wake it again.
                    pane.update(cx, |pane, _| pane.restore_azan());
                }
            }
            self.close_azan_float(cx);
            return;
        }
        if !call.minimized && self.azan_float_expanded.as_deref() != Some(azan_key.as_str()) {
            // Away, the pill by itself: minimizing here also
            // starts the watch that closes it when the sound
            // ends. No pane notify, as above.
            pane.update(cx, |pane, cx| pane.minimize_azan(cx));
            call.minimized = true;
            self.azan_auto_minimized = Some(azan_key);
        }
        let key = format!(
            "{}-{}-{}",
            call.name,
            call.time,
            if call.minimized { "min" } else { "full" }
        );
        if self
            .azan_float
            .as_ref()
            .is_some_and(|float| float.key == key)
        {
            return;
        }
        self.close_azan_float(cx);
        // Minimized, the pill sits small in the desktop's corner
        // like the azkar pill; full, the card centers.
        let float_size = if call.minimized {
            size(px(AZAN_PILL_FLOAT_SIZE.0), px(AZAN_PILL_FLOAT_SIZE.1))
        } else {
            size(px(AZAN_FLOAT_SIZE.0), px(AZAN_FLOAT_SIZE.1))
        };
        // Above every other window, out of the taskbar, taking no
        // focus, as the floating azkar pill: its buttons still
        // answer a click without stealing the keyboard from what
        // the user minimized natizap to do.
        let mut options = crate::window_options("YAYAChats azan", float_size, float_size, cx);
        options.kind = WindowKind::PopUp;
        options.focus = false;
        options.is_resizable = false;
        options.is_minimizable = false;
        // Full: centered on the primary display's visible
        // bounds, as the card centers in the window and an
        // incoming call asks for its answer. Minimized: the
        // bottom-right corner, clear of the taskbar, out of the
        // way until the sound ends and it closes by itself.
        let minimized = call.minimized;
        let origin = cx
            .primary_display()
            .map_or(point(px(24.0), px(24.0)), |display| {
                let area = display.visible_bounds();
                if minimized {
                    point(
                        area.right() - float_size.width - AZKAR_FLOAT_CORNER,
                        area.bottom() - float_size.height - AZKAR_FLOAT_CORNER,
                    )
                } else {
                    point(
                        area.origin.x + (area.size.width - float_size.width) / 2.0,
                        area.origin.y + (area.size.height - float_size.height) / 2.0,
                    )
                }
            });
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(origin, float_size)));
        let root = cx.weak_entity();
        let main = self.main_window;
        match cx.open_window(options, |_, cx| {
            cx.new(|cx| {
                // Silencing from the card itself, or the azan
                // ending, redraws it saying so.
                cx.observe(&pane, |_, _, cx| cx.notify()).detach();
                AzanFloatView { pane, root, main }
            })
        }) {
            Ok(window) => self.azan_float = Some(AzanFloat { window, key }),
            Err(error) => {
                tracing::error!(?error, "could not open the floating azan card");
            }
        }
        cx.notify();
    }

    fn close_azan_float(&mut self, cx: &mut Context<Self>) {
        let Some(float) = self.azan_float.take() else {
            return;
        };
        // As the floating azkar pill closes: deferred, and already
        // closed by its own buttons when this fails.
        cx.defer(move |cx| {
            let _ = float
                .window
                .update(cx, |_, window, _| window.remove_window());
        });
        cx.notify();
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

#[cfg(test)]
mod tests {
    use super::{azkar_float_size, azkar_lines};

    #[test]
    fn a_short_azkar_is_one_or_two_lines_at_the_old_height() {
        assert_eq!(azkar_lines("سبحان الله"), 1);
        assert_eq!(f32::from(azkar_float_size("سبحان الله").height), 64.0);
    }

    #[test]
    fn a_long_azkar_wraps_to_more_lines_and_a_taller_pill() {
        let long = "حسبي الله لا إله إلا هو عليه توكلت وهو رب العرش العظيم ".repeat(4);
        assert!(azkar_lines(&long) >= 4);
        assert!(f32::from(azkar_float_size(&long).height) > 64.0);
        // Vowel marks ride on their letters: they add no lines.
        assert_eq!(azkar_lines("سُبْحَانَ اللهِ وَبِحَمْدِهِ"), 1);
        // Lines the text breaks itself each count.
        assert_eq!(azkar_lines("one\ntwo\nthree"), 3);
        // Never past ten lines, however long the remote line is.
        assert_eq!(azkar_lines(&"word ".repeat(500)), 10);
    }
}
