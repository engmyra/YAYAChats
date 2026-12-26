//! The reader's tab strip, header and search row.

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, Window, div, px, rgb, svg};
use natizap_ui::Tr as _;
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon};

use super::super::super::{ConversationView, DocumentTabClosed};
use crate::pdf::{FIT_WIDTH, PdfView};

impl ConversationView {
    /// The tab strip: every open document, the showing one lit, each
    /// closable, and "Open in new tab" picking more from disk.
    pub(super) fn tab_strip(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(reader) = self.pdf.as_ref() else {
            return div().into_any_element();
        };
        let mut strip = div()
            .id("reader-tabs")
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .pt_2()
            .overflow_x_scroll();
        for (index, tab) in reader.tabs.iter().enumerate() {
            let active = index == reader.active;
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("reader-tab-{index}")))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(200.0))
                    .px_2()
                    .py_1()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(active, |tab| tab.bg(rgb(theme.raised)))
                    .hover(|tab| tab.bg(theme.hover))
                    .child(
                        svg()
                            .path(Icon::File.path())
                            .size(px(13.0))
                            .flex_none()
                            .text_color(rgb(theme.muted)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(rgb(if active { theme.text } else { theme.muted }))
                            .child(tab.name.clone()),
                    )
                    .child(
                        Button::new(SharedString::from(format!("reader-tab-close-{index}")))
                            .icon(Icon::Close)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .tooltip(cx.tr("Close tab"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(index, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_tab(index, cx))),
            );
        }
        strip
            .child(
                Button::new("reader-open-tab")
                    .icon(Icon::Plus)
                    .label(cx.tr("Open file\u{2026}"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_in_new_tab(window, cx);
                    })),
            )
            .into_any_element()
    }

    /// The showing document's header: its name, Reply, Forward and Go
    /// to message for the message it came in, search, zoom, page
    /// turning and jumping, copying, opening external, and closing
    /// the reader. A text document keeps the controls that mean
    /// something for it.
    pub(super) fn reader_header(
        &self,
        tab: &PdfView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pdf = tab.kind.is_pdf();
        let label = SharedString::from(format!("{} / {}", tab.page + 1, tab.pages.max(1)));
        let zoom = SharedString::from(format!(
            "{}%",
            (tab.width / FIT_WIDTH * 100.0).round().max(1.0)
        ));
        // Reply, Forward and Go to message act on the message the
        // document came in, as in the photo and video viewer: from
        // the all-chats Docs tab that message is in another chat, so
        // Reply and Go to message open that chat first. No known
        // message, no buttons.
        let bubble = tab.media.as_ref().and_then(|media| {
            let mut media = media.clone();
            if media.file.is_none() {
                media.file = Some(tab.path.clone());
            }
            self.media_bubble(&media, cx)
        });
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.0))
                    .text_color(rgb(theme.text))
                    .child(tab.name.clone()),
            )
            .children(bubble.clone().map(|bubble| {
                Button::new("pdf-reply")
                    .icon(Icon::Reply)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Reply"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_reader(cx);
                        this.reply_from_viewer(&bubble, window, cx);
                    }))
            }))
            .children(
                bubble
                    .clone()
                    .filter(|bubble| bubble.forwardable())
                    .map(|bubble| {
                        Button::new("pdf-forward")
                            .icon(Icon::Forward)
                            .size(ButtonSize::Small)
                            .variant(ButtonVariant::Ghost)
                            .tooltip(cx.tr("Forward"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_reader(cx);
                                this.forward(&bubble, cx);
                            }))
                    }),
            )
            .children(bubble.map(|bubble| {
                Button::new("pdf-go")
                    .icon(Icon::Chats)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Go to message"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to(
                            bubble.id.clone(),
                            bubble.sent_at,
                            vec![bubble.chat.clone()],
                            cx,
                        );
                    }))
            }))
            .when(pdf, |header| {
                header.child(
                    Button::new("pdf-search")
                        .icon(Icon::Search)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .selected(tab.search.is_some())
                        .tooltip(cx.tr("Search in document"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_pdf_search(window, cx);
                        })),
                )
            })
            .child(
                Button::new("pdf-out")
                    .icon(Icon::Minus)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_pdf(0.8, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .child(zoom),
            )
            .child(
                Button::new("pdf-in")
                    .icon(Icon::Plus)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_pdf(1.25, cx))),
            )
            .child(
                Button::new("pdf-fit")
                    .label(cx.tr("Fit width"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.fit_pdf_width(cx))),
            );
        if pdf {
            header = header
                .child(
                    Button::new("pdf-prev")
                        .icon(Icon::ChevronLeft)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Previous page"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_page(-1, cx))),
                )
                .child(
                    Button::new("pdf-next")
                        .icon(Icon::ChevronRight)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Next page"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_page(1, cx))),
                )
                .child(
                    Button::new("pdf-page")
                        .label(label)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| this.ask_pdf_page(cx))),
                );
            if let Some(input) = tab.jump.clone() {
                header = header.child(div().w(px(64.0)).flex_none().child(input));
            }
        }
        header
            .when(tab.selection.is_some(), |header| {
                header.child(
                    Button::new("pdf-copy-selection")
                        .label(cx.tr("Copy selection"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_selection(cx))),
                )
            })
            .when(pdf, |header| {
                header.child(
                    Button::new("pdf-copy-page")
                        .label(cx.tr("Copy page text"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_text(false, cx))),
                )
            })
            .child(
                Button::new("pdf-copy-all")
                    .label(cx.tr("Copy all text"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_pdf_text(true, cx))),
            )
            .child(
                Button::new("pdf-external")
                    .label(cx.tr("Open external"))
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.open_pdf_external(cx))),
            )
            .when(!self.reader_in_tab, |header| {
                header.child(
                    Button::new("pdf-open-tab")
                        .label(cx.tr("Open in new tab"))
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Secondary)
                        .tooltip(cx.tr("Open in a main tab, like a chat"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_document_tab(cx);
                        })),
                )
            })
            .child(
                Button::new("pdf-close")
                    .icon(Icon::Close)
                    .size(ButtonSize::Small)
                    .variant(ButtonVariant::Ghost)
                    .tooltip(cx.tr("Close reader"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.reader_in_tab {
                            cx.emit(DocumentTabClosed);
                        }
                        this.close_reader(cx);
                    })),
            )
            .into_any_element()
    }

    /// The search row, while search shows: the field, how many hits
    /// and which one stands, and stepping through them.
    pub(super) fn search_row(
        &self,
        tab: &PdfView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let input = tab.search.clone()?;
        let count = if tab.searching {
            cx.tr("Searching…").to_owned()
        } else if tab.search_query.is_empty() {
            String::new()
        } else if tab.search_hits.is_empty() && tab.searched {
            cx.tr("No results").to_owned()
        } else {
            format!(
                "{} / {}",
                tab.search_at.map_or(0, |at| at + 1),
                tab.search_hits.len()
            )
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_3()
                .child(div().w(px(280.0)).flex_none().child(input))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(count),
                )
                .child(
                    Button::new("pdf-search-prev")
                        .icon(Icon::ChevronUp)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Previous result"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_search(-1, cx))),
                )
                .child(
                    Button::new("pdf-search-next")
                        .icon(Icon::ChevronDown)
                        .size(ButtonSize::Small)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(cx.tr("Next result"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_pdf_search(1, cx))),
                )
                .when(
                    tab.searched && tab.search_hits.is_empty() && !tab.search_query.is_empty(),
                    |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(
                                    cx.tr("Nothing found in the written text; a scanned page's \
                                     words are a picture."),
                                ),
                        )
                    },
                )
                .into_any_element(),
        )
    }
}
