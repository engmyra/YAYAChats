//! Copying a contact's name and number from their profile panel.

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, Div, div, px, rgb, svg};

use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _};

use super::ProfilePanel;

impl ProfilePanel {
    /// Copy name, Copy number and Copy both, as outline pills under
    /// the Message button. A group has no number of its own and its
    /// member numbers live in the group tools, so it gets none of
    /// these; without a number or username showing, only the name
    /// is offered. Copy both is the name over the identity line as
    /// shown (`@username · +number`), ready to paste into a message
    /// or a sheet.
    pub(super) fn copy_actions(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.chat.is_group() {
            return None;
        }
        let name = self.shown_name();
        let line = self.identity_line();
        let button = |id: &'static str, label: &'static str, text: String, said: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1p5()
                .px(px(14.0))
                .h(px(36.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(px(13.5))
                .text_color(rgb(theme.text))
                .cursor_pointer()
                .hover(|pill| pill.bg(rgb(theme.raised)))
                .active(|pill| pill.opacity(0.75))
                .on_click(cx.listener(move |panel, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    panel.copied = Some(cx.tr(said).into());
                    cx.notify();
                }))
                .child(
                    svg()
                        .path(Icon::Copy.path())
                        .size(px(14.0))
                        .text_color(rgb(theme.muted)),
                )
                .child(cx.tr(label).to_owned())
        };
        Some(
            div()
                .w_full()
                .mt(px(6.0))
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .child(button(
                            "copy-name",
                            "Copy name",
                            name.clone(),
                            "Name copied",
                        ))
                        .children(line.clone().map(|line| {
                            button("copy-number", "Copy number", line, "Number copied")
                        }))
                        .children(line.map(|line| {
                            button(
                                "copy-name-number",
                                "Copy both",
                                format!("{name}\n{line}"),
                                "Name and number copied",
                            )
                        })),
                )
                .children(self.copied.clone().map(|copied| {
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.mint))
                        .child(copied)
                })),
        )
    }
}
