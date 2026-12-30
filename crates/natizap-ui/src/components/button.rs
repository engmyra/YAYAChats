//! Buttons: a label, an icon, or both, in one of four variants.
//! Every variant carries the same one-pixel rounded border --
//! the filled variants in their own colour, Secondary in the
//! theme's line, Ghost transparent until hover -- so a button
//! reads as a button on any surface it stands on, a raised
//! notification card included, where a borderless Secondary
//! button in the card's own raised colour vanished into it
//! (fix452). The border is always there, hover only recolours
//! it, so nothing shifts size under the pointer.

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, ElementId, FontWeight, MouseDownEvent, Pixels, SharedString, Window, div, px,
    rgb, svg,
};

use crate::Icon;
use crate::components::tooltip::Tooltip;
use crate::theme::ActiveTheme as _;

/// The hover group of a button, which its icon follows; the nearest
/// button's, so buttons inside one another still light up alone.
const GROUP: &str = "natizap-button";

/// What a button is for, which sets its colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// The one action a place is about, e.g. send.
    #[default]
    Primary,
    /// A plain action beside a primary one.
    Secondary,
    /// A quiet control that shows its surface only on hover.
    Ghost,
    /// An action that destroys something.
    Danger,
}

/// How big a button is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// 28 pixels tall, for controls inside content.
    Small,
    /// 36 pixels tall.
    #[default]
    Medium,
    /// 44 pixels tall, for a screen's main action.
    Large,
}

impl ButtonSize {
    fn height(self) -> Pixels {
        px(match self {
            Self::Small => 28.0,
            Self::Medium => 36.0,
            Self::Large => 44.0,
        })
    }

    fn icon(self) -> Pixels {
        px(match self {
            Self::Small => 15.0,
            Self::Medium => 16.0,
            Self::Large => 20.0,
        })
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type PressHandler = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// A clickable control. Build with [`Button::new`] and the builder methods.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<Icon>,
    variant: ButtonVariant,
    size: ButtonSize,
    round: bool,
    wide: bool,
    selected: bool,
    highlighted: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    on_press: Option<PressHandler>,
    on_right_click: Option<PressHandler>,
}

impl std::fmt::Debug for Button {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Button")
            .field("id", &self.id)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl Button {
    /// A medium primary button with nothing on it yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            variant: ButtonVariant::default(),
            size: ButtonSize::default(),
            round: false,
            wide: false,
            selected: false,
            highlighted: false,
            tooltip: None,
            on_click: None,
            on_press: None,
            on_right_click: None,
        }
    }

    /// Text on the button.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// An icon, before the label if there is one.
    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Its colors.
    #[must_use]
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Its height.
    #[must_use]
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Fully rounded: a circle for an icon alone, a pill otherwise.
    #[must_use]
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// Stretches to share its row equally with its neighbours
    /// instead of sizing to its label, e.g. a notification
    /// card's Reply and Mark as read: equal halves that can
    /// never overflow the card, whatever the labels' language
    /// or a photo tile beside them. A label too long for its
    /// half truncates rather than pushing the border out.
    #[must_use]
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Keeps its hover surface while what it toggles is open, e.g. a picker.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Clearly on, in the accent with its ink, however quiet its
    /// variant: for a toggle whose state must be seen at a glance,
    /// e.g. the rail's Do Not Disturb moon while it holds.
    #[must_use]
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// Names the button on hover; icon-only buttons need one.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// What a click does.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// What a right press does, e.g. opening the settings behind a
    /// quick toggle. The press is the button's own.
    #[must_use]
    pub fn on_right_click(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_right_click = Some(Box::new(handler));
        self
    }

    /// What a press does, before the button is let go: for a close
    /// button, whose panel should go the moment it is pressed
    /// rather than when the mouse comes up. Keep the click too,
    /// for the ways a click arrives without a press here; the
    /// handler must stand being called twice.
    #[must_use]
    pub fn on_press(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_press = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        // Background, ink, hover background, border, hover
        // border. A filled button's border is its own colour,
        // so its edge stays crisp against a surface near that
        // colour; Secondary's line border is what separates it
        // from a raised card of the same raised colour, and
        // Ghost's transparent border keeps its geometry the
        // same as the others' until hover draws the line.
        let (background, ink, hover, border, hover_border) = if self.highlighted {
            // Clearly on: the accent itself, not a faint lens.
            (
                Some(theme.accent),
                theme.accent_ink,
                None,
                Some(theme.accent),
                theme.accent,
            )
        } else {
            match self.variant {
                ButtonVariant::Primary => (
                    Some(theme.accent),
                    theme.accent_ink,
                    None,
                    Some(theme.accent),
                    theme.accent,
                ),
                ButtonVariant::Secondary => (
                    Some(theme.raised),
                    theme.text,
                    Some(theme.line),
                    Some(theme.line),
                    theme.muted,
                ),
                ButtonVariant::Ghost => (
                    None,
                    theme.muted,
                    Some(theme.raised),
                    None,
                    theme.line,
                ),
                ButtonVariant::Danger => (
                    Some(theme.alert),
                    theme.text,
                    None,
                    Some(theme.alert),
                    theme.alert,
                ),
            }
        };
        // A chosen ghost button is lit: a lens of glass, its ink bright.
        let lit = (!self.highlighted && self.selected)
            .then_some(hover)
            .flatten();
        let ink = if lit.is_some() { theme.text } else { ink };
        let height = self.size.height();
        let icon_only = self.label.is_none();
        let wide = self.wide;
        div()
            .id(self.id)
            .group(GROUP)
            .h(height)
            .when(!wide, |button| button.flex_none())
            .when(wide, |button| button.flex_1().min_w_0())
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .when(icon_only, |button| button.w(height))
            .when(!icon_only, |button| {
                button.px(height * 0.4).text_size(height * 0.38)
            })
            .map(|button| {
                if self.round {
                    button.rounded_full()
                } else {
                    button.rounded_lg()
                }
            })
            .border_1()
            .map(|button| match border {
                Some(border) => button.border_color(rgb(border)),
                None => button.border_color(gpui::transparent_black()),
            })
            .when_some(background, |button, background| button.bg(rgb(background)))
            .when_some(lit, |button, lit| theme.glass_low(button.bg(rgb(lit))))
            .text_color(rgb(ink))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .map(|button| match hover {
                Some(hover) => button.hover(move |style| {
                    style
                        .bg(rgb(hover))
                        .border_color(rgb(hover_border))
                        .text_color(rgb(theme.text))
                }),
                None => button.hover(|style| style.opacity(0.9)),
            })
            // A press shows at once, so a click never seems ignored while
            // what it started is under way.
            .active(|style| style.opacity(0.7))
            .when_some(self.tooltip, |button, text| {
                button.tooltip(Tooltip::text(text))
            })
            // A button's double click is its own: it does not reach
            // a parent that replies, drags or closes on one. A
            // single press still bubbles as it always has, unless
            // the button acts on the press itself: then the press
            // is its own, so what the press removes cannot hand
            // the release to whatever was underneath.
            .on_mouse_down(gpui::MouseButton::Left, move |event, window, cx| {
                if event.click_count >= 2 {
                    cx.stop_propagation();
                }
                if let Some(handler) = &self.on_press {
                    cx.stop_propagation();
                    handler(event, window, cx);
                }
            })
            .when_some(self.on_click, |button, handler| button.on_click(handler))
            .when_some(self.on_right_click, |button, handler| {
                button.on_mouse_down(gpui::MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx);
                })
            })
            .when_some(self.icon, |button, icon| {
                button.child(
                    svg()
                        .path(icon.path())
                        .size(self.size.icon())
                        .text_color(rgb(ink))
                        // The icon lights up with the button it sits in.
                        .when(hover.is_some(), |icon| {
                            icon.group_hover(GROUP, |icon| icon.text_color(rgb(theme.text)))
                        }),
                )
            })
            .when_some(self.label, |button, label| {
                if wide {
                    button.child(div().min_w_0().truncate().child(label))
                } else {
                    button.child(label)
                }
            })
    }
}
