//! Tabs: a row of pills naming what a place holds, one of them shown,
//! each closing from its own button. The shown tab is framed in the
//! theme's accent on the raised fill, the same for every chat, direct
//! or group, kept or passing (fix448): a passing tab, one the next
//! thing looked at takes over, is told apart by its tooltip alone,
//! never by a dimmer fill, frame or text, which read as a darker tab
//! for whichever chat happened to be passing.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Div, FontWeight, Hsla, SharedString, Stateful, Window, div, px,
    rgb, svg,
};

use crate::Icon;
use crate::avatar::avatar;
use crate::components::badge::{BadgeTone, badge};
use crate::theme::Theme;

/// How tall a tab is.
pub const TAB_HEIGHT: f32 = 30.0;

/// How big a picture leading a tab is drawn.
pub const TAB_PICTURE: f32 = 18.0;

/// A row for tabs, scrolling sideways when they do not fit.
#[must_use]
pub fn tab_row(id: impl Into<SharedString>) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .h(px(TAB_HEIGHT))
        .flex()
        .items_center()
        .gap_1()
        .overflow_x_scroll()
}

/// What a tab says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabFace {
    /// Its name.
    pub title: SharedString,
    /// A count beside the name, such as unread messages.
    pub badge: Option<SharedString>,
    /// Whether it is the tab shown.
    pub active: bool,
    /// Whether it is passing: the next thing looked at takes it over.
    /// It never changes how the tab is drawn (fix448); the caller
    /// explains it, as the chat tabs' tooltip does.
    pub passing: bool,
}

/// How a tab is drawn: shown, or waiting to be chosen. Passing is not
/// a tone of its own (fix448), so a shown tab draws the same however
/// it came to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabTone {
    Shown,
    Waiting,
}

impl TabFace {
    fn tone(&self) -> TabTone {
        if self.active {
            TabTone::Shown
        } else {
            TabTone::Waiting
        }
    }
}

/// The tab `id` names, saying `face` after `leading`, such as a picture;
/// its close button calls `on_close`. Choosing it, and dragging it, are
/// its caller's to handle.
#[must_use]
pub fn tab(
    id: impl Into<SharedString>,
    face: TabFace,
    leading: Option<AnyElement>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    theme: Theme,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let group = SharedString::from(format!("tab-{id}"));
    let close = div()
        .id(SharedString::from(format!("{id}-close")))
        .size(px(18.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(|style| style.bg(rgb(theme.line)))
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            on_close(window, cx);
        })
        .child(
            svg()
                .path(Icon::Close.path())
                .size(px(11.0))
                .text_color(rgb(theme.muted)),
        );
    let close = if face.active {
        close
    } else {
        close
            .invisible()
            .group_hover(group.clone(), Styled::visible)
    };
    div()
        .id(id)
        .group(group)
        .h(px(TAB_HEIGHT - 4.0))
        .max_w(px(200.0))
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .pl(px(if leading.is_some() { 5.0 } else { 12.0 }))
        .pr_1()
        .rounded_full()
        .cursor_pointer()
        .text_sm()
        // Every tab carries the frame's width, so the shown one gaining
        // its accent frame does not shift the row; the rest wear it
        // clear.
        .border_2()
        .border_color(Hsla::from(rgb(theme.accent)).opacity(0.0))
        .map(|tab| match face.tone() {
            // The shown tab, direct or group, kept or passing: one
            // raised fill, one accent frame, one text colour and
            // weight (fix448). No opacity over it, so its name, badge
            // and close button read at full strength.
            TabTone::Shown => theme
                .glass_low(tab.bg(rgb(theme.raised)))
                .border_2()
                .border_color(rgb(theme.accent))
                .text_color(rgb(theme.text))
                .font_weight(FontWeight::MEDIUM),
            TabTone::Waiting => tab
                .text_color(rgb(theme.muted))
                .hover(|style| style.bg(rgb(theme.panel)).text_color(rgb(theme.text))),
        })
        .children(leading)
        .child(div().min_w_0().truncate().child(face.title))
        .children(
            face.badge
                .map(|count| badge(count, BadgeTone::Accent, theme)),
        )
        .child(close)
}

/// A row of tabs, for the gallery to show.
pub(crate) fn tabs_demo(theme: Theme) -> Div {
    let shown = [
        ("Design team", None, true, false),
        ("Mom", Some("3"), false, false),
        ("Accounting", None, false, true),
    ];
    let row = shown.into_iter().enumerate().fold(
        tab_row("gallery-tabs"),
        |row, (index, (title, badge, active, passing))| {
            let face = TabFace {
                title: title.into(),
                badge: badge.map(Into::into),
                active,
                passing,
            };
            let picture = avatar(title, title, None, px(TAB_PICTURE)).into_any_element();
            row.child(tab(
                format!("gallery-tab-{index}"),
                face,
                Some(picture),
                |_, _| {},
                theme,
            ))
        },
    );
    div().w(px(460.0)).child(row)
}

#[cfg(test)]
mod tests {
    use super::{TabFace, TabTone};

    fn face(active: bool, passing: bool) -> TabFace {
        TabFace {
            title: "Chat".into(),
            badge: None,
            active,
            passing,
        }
    }

    #[test]
    fn a_shown_tab_draws_the_same_passing_or_kept() {
        // fix448: the passing shown tab was dimmed whole, so a direct
        // chat opened from the list read darker than a kept group tab.
        assert_eq!(face(true, true).tone(), TabTone::Shown);
        assert_eq!(face(true, true).tone(), face(true, false).tone());
    }

    #[test]
    fn a_waiting_tab_draws_the_same_passing_or_kept() {
        assert_eq!(face(false, true).tone(), TabTone::Waiting);
        assert_eq!(face(false, true).tone(), face(false, false).tone());
    }
}
