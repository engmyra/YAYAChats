//! The channels page in the settings: whether channel media downloads
//! on its own. It does not by default.

use gpui::prelude::*;
use gpui::{Context, Entity, Window, div, px, rgb};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Tr as _};

use crate::book::ChannelBook;

/// The channels settings.
pub struct ChannelSettings {
    book: Entity<ChannelBook>,
}

impl std::fmt::Debug for ChannelSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelSettings").finish_non_exhaustive()
    }
}

impl ChannelSettings {
    /// Shows the settings of `book`.
    pub fn new(book: Entity<ChannelBook>, cx: &mut Context<Self>) -> Self {
        cx.observe(&book, |_, _, cx| cx.notify()).detach();
        Self { book }
    }
}

impl Render for ChannelSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let on = self.book.read(cx).auto_download();
        div()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .text_color(rgb(theme.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.5))
                            .child(cx.tr("Download channel media automatically")),
                    )
                    .child(
                        Button::new("channel-autodownload")
                            .label(cx.tr(if on { "On" } else { "Off" }))
                            .size(ButtonSize::Small)
                            .variant(if on {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .selected(on)
                            .on_click(cx.listener(move |settings, _, _, cx| {
                                settings
                                    .book
                                    .update(cx, |book, cx| book.set_auto_download(!on, cx));
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr("Off: download on press only")),
            )
    }
}
