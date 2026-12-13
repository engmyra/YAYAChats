//! The startup section of the settings window: whether the chats open
//! last run reopen, or the app starts with no chat open.

use gpui::prelude::*;
use gpui::{Context, Entity, Window, div, px, rgb};
use natizap_ui::Switch;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, Theme};

use super::Layout;

/// The startup section of the settings window.
pub struct StartupSettings {
    layout: Entity<Layout>,
}

impl std::fmt::Debug for StartupSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartupSettings").finish_non_exhaustive()
    }
}

impl StartupSettings {
    /// Shows and changes the choice kept in `layout`.
    pub fn new(layout: Entity<Layout>, cx: &mut Context<Self>) -> Self {
        cx.observe(&layout, |_, _, cx| cx.notify()).detach();
        Self { layout }
    }
}

impl Render for StartupSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = *cx.theme();
        let open = self.layout.read(cx).open_last_chat();
        let layout = self.layout.clone();
        div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_5()
                .py_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(cx.tr("Open last chat on start"))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Reopen the chats and tabs as you left them. \
                                     Off, YAYAChats starts with no chat open, \
                                     showing the chat list.")),
                        ),
                )
                .child(
                    Switch::new("open-last-chat", open).on_toggle(move |on, _, cx| {
                        layout.update(cx, |layout, cx| layout.set_open_last_chat(on, cx));
                    }),
                ),
        )
    }
}
