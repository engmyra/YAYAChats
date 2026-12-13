//! Copying a contact's name and number from their profile panel.

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, Div, div, px, rgb};

use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonVariant, Icon, Tr as _};

use super::ProfilePanel;

impl ProfilePanel {
    /// Copy name, Copy number and Copy both, under the identity they
    /// copy from. A group has no number of its own and its member
    /// numbers live in the group tools, so it gets none of these;
    /// without a number showing, only the name is offered. The number
    /// copies as it shows, and both as the name over the number, ready
    /// to paste into a message or a sheet.
    pub(super) fn copy_actions(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.chat.is_group() {
            return None;
        }
        let name = self.shown_name();
        let number = self.chat.phone_number();
        let button = |id: &'static str, label: &'static str, text: String, said: &'static str| {
            Button::new(id)
                .icon(Icon::Copy)
                .label(cx.tr(label).to_owned())
                .variant(ButtonVariant::Ghost)
                .on_click(cx.listener(move |panel, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    panel.copied = Some(cx.tr(said).into());
                    cx.notify();
                }))
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_1()
                        .child(button(
                            "copy-name",
                            "Copy name",
                            name.clone(),
                            "Name copied",
                        ))
                        .children(number.clone().map(|number| {
                            button("copy-number", "Copy number", number, "Number copied")
                        }))
                        .children(number.map(|number| {
                            button(
                                "copy-name-number",
                                "Copy both",
                                format!("{name}\n{number}"),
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
