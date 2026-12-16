//! What shows beside and under a bubble: the reply and react buttons
//! under the pointer, the quick reactions, and the reactions it got.

use gpui::prelude::*;
use gpui::{App, ClipboardItem, Div, SharedString, Stateful, WeakEntity, Window, div, px, rgb};
use natizap_ui::theme::Theme;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, Tooltip, Tr as _};

use super::QUICK_REACTIONS;
use crate::items::Bubble;
use crate::view::ConversationView;

/// React, info, copy, reply and forward buttons, shown while the
/// pointer is over the bubble; copy only for a message with text or
/// a caption, forward only for what the message menu would forward.
pub(super) fn hover_actions(bubble: &Bubble, view: &WeakEntity<ConversationView>, cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        // Opacity, not invisible: hidden paint registers no
        // hitboxes, so the first click after a keypress was lost.
        .opacity(0.0)
        .group_hover("bubble", |style| style.opacity(1.0))
        .child(
            hover_button(format!("react-{}", bubble.id), Icon::Emoji, cx.tr("React")).on_click({
                let (view, id) = (view.clone(), bubble.id.clone());
                move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.toggle_reactions(&id, cx));
                }
            }),
        )
        .child(
            hover_button(
                format!("info-{}", bubble.id),
                Icon::Info,
                cx.tr("Message info"),
            )
            .on_click({
                let (view, bubble) = (view.clone(), bubble.clone());
                move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.show_info(&bubble, cx));
                }
            }),
        )
        .when_some(bubble.copyable_text(), |actions, text| {
            actions.child(
                hover_button(format!("copy-{}", bubble.id), Icon::Copy, cx.tr("Copy")).on_click({
                    let view = view.clone();
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        let _ = view.update(cx, ConversationView::show_copied);
                    }
                }),
            )
        })
        .child(
            hover_button(format!("reply-{}", bubble.id), Icon::Reply, cx.tr("Reply")).on_click({
                let (view, bubble) = (view.clone(), bubble.clone());
                move |_, window, cx| reply_to(&view, &bubble, window, cx)
            }),
        )
        .when(bubble.forwardable(), |actions| {
            actions.child(
                hover_button(
                    format!("forward-{}", bubble.id),
                    Icon::Forward,
                    cx.tr("Forward"),
                ).on_click({
                    let (view, bubble) = (view.clone(), bubble.clone());
                    move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| view.forward(&bubble, cx));
                    }
                }),
            )
        })
}

fn hover_button(id: String, icon: Icon, name: &'static str) -> Button {
    Button::new(SharedString::from(id))
        .icon(icon)
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::Small)
        .round()
        .tooltip(name)
}

/// The quick reaction strip; this account's current reaction is
/// highlighted and picking it again takes it back.
pub(super) fn quick_reactions(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id("quick-reactions")
        .on_mouse_down_out({
            let view = view.clone();
            move |_, _, cx| {
                let _ = view.update(cx, ConversationView::close_popups);
            }
        })
        .flex()
        .gap_0p5()
        .p_0p5()
        .rounded_full()
        .bg(rgb(theme.panel))
        .map(|surface| theme.glass(surface))
        .children(QUICK_REACTIONS.iter().map(|&emoji| {
            let mine = bubble.my_reaction.as_deref() == Some(emoji);
            div()
                .id(emoji)
                .size(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .when(mine, |button| button.bg(rgb(theme.raised)))
                .hover(|style| style.bg(rgb(theme.raised)))
                .on_click({
                    let (view, bubble) = (view.clone(), bubble.clone());
                    move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| view.react(&bubble, emoji, cx));
                    }
                })
                .text_size(px(20.0))
                .child(emoji)
        }))
        // Any other emoji, from the full picker, as on the phone.
        .child(
            Button::new("more-reactions")
                .icon(Icon::Plus)
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Small)
                .round()
                .tooltip(cx.tr("More reactions"))
                .on_click({
                    let (view, id) = (view.clone(), bubble.id.clone());
                    move |event, _, cx| {
                        let position = event.position();
                        let _ = view.update(cx, |view, cx| {
                            view.open_reaction_picker(id.clone(), position, cx);
                        });
                    }
                }),
        )
}

/// Reaction chips under a bubble; pressing the chip holding this
/// account's own reaction takes that reaction back, other people's
/// chips do nothing.
pub(super) fn reaction_chips(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    div()
        .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
            if event.click_count >= 2 {
                cx.stop_propagation();
            }
        })
        .flex()
        .gap_1()
        .children(bubble.reactions.iter().map(|chip| {
            let mine = bubble.my_reaction.as_deref() == Some(chip.emoji.as_ref());
            let emoji = chip.emoji.clone();
            div()
                .id(format!("reaction-{}-{}", bubble.id, chip.emoji))
                .when(mine, |chip_view| {
                    chip_view
                        .cursor_pointer()
                        .bg(rgb(theme.raised))
                        .tooltip(Tooltip::text(cx.tr("Remove reaction")))
                        .on_click({
                            let (view, bubble) = (view.clone(), bubble.clone());
                            move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.react(&bubble, &emoji, cx);
                                });
                            }
                        })
                })
                .flex()
                .items_center()
                .gap_1()
                .px_1p5()
                .rounded_full()
                .when(!mine, |chip_view| chip_view.bg(rgb(theme.panel)))
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(px(13.0))
                .child(chip.emoji.clone())
                .when(chip.count > 1, |chip_view| {
                    chip_view.child(
                        div()
                            .text_color(rgb(theme.muted))
                            .child(chip.count.to_string()),
                    )
                })
        }))
}

fn reply_to(
    view: &WeakEntity<ConversationView>,
    bubble: &Bubble,
    window: &mut Window,
    cx: &mut App,
) {
    // The view is gone only while the window closes.
    let _ = view.update(cx, |view, cx| view.reply_to(bubble, window, cx));
}
