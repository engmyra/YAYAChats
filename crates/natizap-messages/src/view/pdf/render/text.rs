//! A text document's body in the reader: sections and blocks in
//! reading order, tables scrolling sideways inside themselves.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, SharedString, div, px, rgb};
use natizap_ui::Tr as _;
use natizap_ui::theme::{MONO_FONT, Theme};
use natizap_ui::{Button, ButtonSize, ButtonVariant};

use super::super::super::ConversationView;
use crate::office::Block;
use crate::pdf::{FIT_WIDTH, PdfView};

impl ConversationView {
    /// A text document's body: its sections and blocks in reading
    /// order, the first showing capped with "Show more" for the rest,
    /// zoom scaling the text.
    pub(super) fn text_body(
        &self,
        tab: &PdfView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(document) = &tab.text else {
            return notice(cx.tr("Reading the document…").to_owned(), theme);
        };
        let scale = (tab.width / FIT_WIDTH).clamp(0.6, 2.2);
        let mut column = div().w_full().flex().flex_col().gap_3().px_6().py_4();
        let mut shown = 0_usize;
        let mut more = false;
        for section in &document.sections {
            if shown >= tab.text_shown {
                more = true;
                break;
            }
            if let Some(title) = &section.title {
                column = column.child(
                    div()
                        .text_size(px(17.0 * scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text))
                        .child(title.clone()),
                );
                shown += 1;
            }
            for block in &section.blocks {
                if shown >= tab.text_shown {
                    more = true;
                    break;
                }
                shown += block.weight();
                column = column.child(text_block(block, scale, theme));
            }
        }
        if more {
            column = column.child(
                div().flex().justify_center().child(
                    Button::new("reader-show-more")
                        .label(cx.tr("Show more"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(tab) = this.reader_tab_mut() {
                                tab.text_shown += 400;
                            }
                            cx.notify();
                        })),
                ),
            );
        }
        div()
            .id("reader-text")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&tab.scroll)
            .child(column)
            .into_any_element()
    }
}

/// One block of a text document, drawn at `scale`.
fn text_block(block: &Block, scale: f32, theme: Theme) -> AnyElement {
    match block {
        Block::Heading(level, text) => {
            let size = match level {
                1 => 24.0,
                2 => 20.0,
                3 => 17.0,
                _ => 15.0,
            };
            div()
                .text_size(px(size * scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text))
                .child(text.clone())
                .into_any_element()
        }
        Block::Paragraph(text) => div()
            .text_size(px(14.5 * scale))
            .text_color(rgb(theme.text))
            .child(text.clone())
            .into_any_element(),
        Block::Item(text) => div()
            .flex()
            .gap_2()
            .pl_4()
            .text_size(px(14.5 * scale))
            .text_color(rgb(theme.text))
            .child("•")
            .child(div().flex_1().min_w_0().child(text.clone()))
            .into_any_element(),
        Block::Code(text) => div()
            .rounded_lg()
            .bg(rgb(theme.deep))
            .px_3()
            .py_2()
            .font_family(MONO_FONT)
            .text_size(px(12.5 * scale))
            .text_color(rgb(theme.text))
            .child(text.clone())
            .into_any_element(),
        Block::Table(rows) => {
            let mut table = div()
                .flex()
                .flex_col()
                .rounded_lg()
                .border_1()
                .border_color(rgb(theme.line))
                .overflow_hidden();
            for row in rows {
                let mut line = div().flex().border_b_1().border_color(rgb(theme.line));
                for cell in row {
                    line = line.child(
                        div()
                            .flex_1()
                            .min_w(px(90.0))
                            .px_2()
                            .py_1()
                            .text_size(px(13.0 * scale))
                            .text_color(rgb(theme.text))
                            .child(cell.clone()),
                    );
                }
                table = table.child(line);
            }
            // A wide sheet scrolls sideways inside its table rather
            // than squeezing its cells unreadable.
            div()
                .id(SharedString::from(format!(
                    "reader-table-{:p}",
                    rows.as_ptr()
                )))
                .overflow_x_scroll()
                .child(table)
                .into_any_element()
        }
    }
}

/// A line where the document would be: what is happening, or what went
/// wrong.
pub(super) fn notice(text: String, theme: Theme) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .px_6()
        .text_size(px(13.5))
        .text_color(rgb(theme.muted))
        .child(text)
        .into_any_element()
}
