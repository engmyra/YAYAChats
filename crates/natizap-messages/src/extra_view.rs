//! Shared contacts, places, polls and a business's buttons inside a
//! bubble.

use chrono::{Local, TimeZone as _};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Div, ElementId, FontWeight, SharedString, WeakEntity, div, px,
    rgb, svg,
};
use natizap_protocol::{
    ButtonAction, Buttons, Card, ChatId, Extra, GroupInvite, Reply, ScheduledCall,
};
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _, avatar, fill, separator};

use crate::bubble::Attachments;
use crate::map::map_card;
use crate::message::Delivery;
use crate::poll::PollState;
use crate::poll_view::poll_view;

use crate::rich_text::open_link;
use crate::view::{ChatRequested, ConversationView};

/// `extra` as the phone shows it above the text, or `None` for buttons,
/// which go under it ([`render_buttons`]). `id` must be unique among the
/// bubbles on screen.
pub(crate) fn render_extra(
    id: &str,
    extra: &Extra,
    poll: Option<&PollState>,
    delivery: Delivery,
    inviter: Option<&ChatId>,
    shown: &Attachments,
    view: &WeakEntity<ConversationView>,
    cx: &App,
) -> Option<AnyElement> {
    let theme = shown.theme;
    Some(match extra {
        Extra::Cards(cards) => div()
            .min_w(px(240.0))
            .flex()
            .flex_col()
            .children(
                cards
                    .iter()
                    .enumerate()
                    .map(|(index, card)| contact(id, index, card, view, theme, cx)),
            )
            .into_any_element(),
        Extra::Place(place) => map_card(id, place, &shown.maps, theme).into_any_element(),
        Extra::Poll(question) => {
            poll_view(id, question, poll, &shown.faces, view, theme, cx).into_any_element()
        }
        Extra::ScheduledCall(call) => {
            scheduled_card(id, call, delivery, view, theme, cx).into_any_element()
        }
        Extra::GroupInvite(invite) => group_invite_card(
            id,
            invite,
            shown.invites.get(id),
            delivery,
            inviter,
            view,
            theme,
            cx,
        )
        .into_any_element(),
        // Buttons sit under the text, and a call's bubble draws it whole.
        Extra::Buttons(_) | Extra::Call(_) => return None,
    })
}

/// A business's footer and buttons, under the text and time, one full
/// row each as the phone draws them. Links, calls, codes and quick
/// replies act when clicked, a quick reply answering `offered`, the
/// message they are under; lists only show.
pub(crate) fn render_buttons(
    id: &str,
    buttons: &Buttons,
    offered: &Reply,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
) -> Div {
    let footer = buttons.footer.clone().map(|footer| {
        div()
            .pb_1()
            .text_size(px(12.5))
            .text_color(rgb(theme.muted))
            .child(footer)
    });
    let rows = buttons.buttons.iter().enumerate().map(|(index, button)| {
        let icon = match &button.action {
            ButtonAction::Url(_) => Some(Icon::Link),
            ButtonAction::Call(_) => Some(Icon::Call),
            ButtonAction::Copy(_) => Some(Icon::Copy),
            ButtonAction::List => Some(Icon::More),
            ButtonAction::Reply(_) => Some(Icon::Reply),
        };
        let action = button.action.clone();
        let acts = !matches!(action, ButtonAction::List);
        let (label, offered, view) = (button.label.clone(), offered.clone(), view.clone());
        div()
            .id((SharedString::from(format!("{id}-button")), index))
            .w_full()
            .py_2()
            .flex()
            .items_center()
            .justify_center()
            .gap_1p5()
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme.link))
            .children(icon.map(|icon| {
                svg()
                    .path(icon.path())
                    .size(px(15.0))
                    .text_color(rgb(theme.link))
            }))
            .child(button.label.clone())
            .when(acts, |row| {
                row.cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                        // A control's own double click is not the row's reply.
                        if event.click_count >= 2 {
                            cx.stop_propagation();
                        }
                    })
                    .on_click(move |_, _, cx| match &action {
                        ButtonAction::Url(url) => {
                            // A WhatsApp link opens here (fix456).
                            open_link(url, &view, cx);
                        }
                        ButtonAction::Call(phone) => cx.open_url(&format!("tel:{phone}")),
                        ButtonAction::Copy(code) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                        }
                        ButtonAction::Reply(answer) => {
                            let (label, answer, offered) =
                                (label.clone(), answer.clone(), offered.clone());
                            let _ = view.update(cx, |view, cx| {
                                view.answer(label, answer, offered, cx);
                            });
                        }
                        ButtonAction::List => {}
                    })
            })
    });
    div()
        .w_full()
        .min_w(px(240.0))
        .flex()
        .flex_col()
        .pt_1()
        .children(footer)
        .children(rows)
}

/// A shared contact: its name and number, and a way to message it.
fn contact(
    id: &str,
    index: usize,
    card: &Card,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    let phone = card
        .phone
        .as_ref()
        .map(|digits| ChatId::new(&format!("{digits}@s.whatsapp.net")));
    let number = phone.as_ref().and_then(ChatId::phone_number);
    let seed = phone.as_ref().map_or(card.name.as_str(), ChatId::as_str);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1()
                .child(avatar(seed, &card.name, None, px(40.0)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(card.name.clone()),
                        )
                        .children(number.map(|number| {
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(number)
                        })),
                ),
        )
        .children(phone.map(|phone| {
            let view = view.clone();
            div().pt_1().child(separator(theme)).child(
                div()
                    .id(ElementId::NamedInteger(
                        format!("{id}-card").into(),
                        index as u64,
                    ))
                    .py_2()
                    .flex()
                    .justify_center()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.link))
                    .cursor_pointer()
                    .hover(Styled::underline)
                    .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                        // A control's own double click is not the row's reply.
                        if event.click_count >= 2 {
                            cx.stop_propagation();
                        }
                    })
                    .on_click(move |_, _, cx| {
                        let phone = phone.clone();
                        let _ = view.update(cx, |_, cx| cx.emit(ChatRequested { phone }));
                    })
                    .child(cx.tr("Message")),
            )
        }))
}

/// How joining a group from its invitation went, for the card that
/// offers Join (fix445).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InviteJoin {
    /// Asked for; WhatsApp has not answered yet.
    Joining,
    /// In the group now.
    Joined,
    /// The group asks an admin first, so this account waits.
    Pending,
    /// WhatsApp refused, in its own words.
    Failed(String),
}

/// A private group invitation as the phone draws it (fix445): the
/// group's picture and name, what the inviter wrote, and a full-width
/// Join row. While WhatsApp is asked the card reads Joining, then
/// Joined, or that an admin must let this account in, or what
/// WhatsApp refused with -- and a refusal offers Join again, as a
/// refusal may be the network, not the invitation. An invitation
/// past its expiry, this account's own, and one whose inviter is not
/// known (WhatsApp's V4 join joins with the admin who sent it)
/// offer no Join.
fn group_invite_card(
    id: &str,
    invite: &GroupInvite,
    join: Option<&InviteJoin>,
    delivery: Delivery,
    inviter: Option<&ChatId>,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    let name = if invite.name.is_empty() {
        cx.tr("Group invite").to_owned()
    } else {
        invite.name.clone()
    };
    let mut card = div().min_w(px(240.0)).flex().flex_col().gap_1().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(avatar(
                invite.group.as_ref().map_or(id, ChatId::as_str),
                &name,
                None,
                px(40.0),
            ))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.clone()),
                    )
                    .when(invite.community, |details| {
                        details.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(theme.muted))
                                .child(cx.tr("Community")),
                        )
                    }),
            ),
    );
    if let Some(caption) = &invite.caption {
        card = card.child(div().text_size(px(13.0)).child(caption.clone()));
    }
    if matches!(join, Some(InviteJoin::Joining)) {
        return card.child(
            div()
                .pt_1()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Joining…")),
        );
    }
    let status = |icon: Icon, colour: u32, said: String| {
        div()
            .pt_1()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(px(13.0))
            .text_color(rgb(colour))
            .child(
                svg()
                    .path(icon.path())
                    .size(px(15.0))
                    .flex_none()
                    .text_color(rgb(colour)),
            )
            .child(said)
    };
    match join {
        Some(InviteJoin::Joined) => {
            return card.child(status(
                Icon::Check,
                theme.muted,
                cx.tr("You are in this group").to_owned(),
            ));
        }
        Some(InviteJoin::Pending) => {
            return card.child(status(
                Icon::Check,
                theme.muted,
                cx.tr("Waiting for an admin to let you in").to_owned(),
            ));
        }
        _ => {}
    }
    // Past its expiry the code joins nothing, however often it is
    // pressed: say so instead of asking WhatsApp and showing its
    // refusal in its own words.
    if invite
        .expiration
        .is_some_and(|when| when <= Local::now().timestamp())
    {
        return card.child(status(
            Icon::Alert,
            theme.alert,
            cx.tr("This invite has expired").to_owned(),
        ));
    }
    if let Some(InviteJoin::Failed(problem)) = join {
        card = card.child(status(
            Icon::Alert,
            theme.alert,
            fill(cx.tr("Could not join: {error}"), &[("error", problem)]),
        ));
    }
    // An invitation WhatsApp has not taken (fix394's rule for the
    // scheduled card): joining from it would join a group the invited
    // phone never heard of. The same for one with no inviter to join
    // with: this account's own, or a group message whose sender is
    // not known, or a channel post.
    let Some(inviter) = inviter.filter(|inviter| inviter.is_conversation() && !inviter.is_group())
    else {
        return card;
    };
    if delivery == Delivery::Failed || delivery == Delivery::Sending {
        return card;
    }
    let (view, invite, message_id, inviter) =
        (view.clone(), invite.clone(), id.to_owned(), inviter.clone());
    card.child(
        div()
            .id(SharedString::from(format!("{id}-join-group")))
            .w_full()
            .py_2()
            .flex()
            .items_center()
            .justify_center()
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme.link))
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .on_click(move |_, _, cx| {
                let invite = invite.clone();
                let _ = view.update(cx, |view, cx| {
                    view.join_invite(&message_id, &invite, &inviter, cx);
                });
            })
            .child(cx.tr("Join")),
    )
}

/// A scheduled-call invitation as the phone draws it (fix382):
/// calendar mark, title, when, WhatsApp video/voice call, and
/// full-width Join call and Add to calendar rows. Join shows only
/// with a link to join by; without one the card says so plainly
/// instead of offering a button that does nothing.
fn scheduled_card(
    id: &str,
    call: &ScheduledCall,
    delivery: Delivery,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Div {
    let title = if call.title.is_empty() {
        cx.tr("Scheduled call").to_owned()
    } else {
        call.title.clone()
    };
    let kind = cx.tr(if call.video {
        "WhatsApp video call"
    } else {
        "WhatsApp voice call"
    });
    let mut card = div()
        .min_w(px(260.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    svg()
                        .path(Icon::Calendar.path())
                        .size(px(20.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(
                    div()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(scheduled_when(call, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(
                    svg()
                        .path(if call.video {
                            Icon::Video.path()
                        } else {
                            Icon::Call.path()
                        })
                        .size(px(15.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(kind),
        );
    if let Some(description) = &call.description {
        card = card.child(div().text_size(px(13.0)).child(description.clone()));
    }
    // Only the organiser's own copy knows this (fix400): the
    // invitation WhatsApp carries has no approval field, so an
    // invitee's card never says it -- they learn it in the
    // waiting room itself.
    if call.approval_required {
        card = card.child(
            div()
                .text_size(px(13.0))
                .text_color(rgb(theme.muted))
                .child(cx.tr("Need approval to join")),
        );
    }
    if call.canceled {
        return card.child(
            div()
                .pt_1()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.alert))
                .child(cx.tr("Canceled")),
        );
    }
    // The card reads its own send state (fix394): a rejected
    // invitation used to keep its Join and Add to calendar
    // rows and look sent, with only the bubble's small
    // "Not sent" in the corner saying otherwise -- while the
    // invited phone had nothing. Failed says so on the card
    // and offers Send again there; sending says so too,
    // instead of offering Join on an invitation WhatsApp has
    // not accepted yet.
    // Unsent (fix549): failed, or sending hung on a dead
    // connection — the card offers Resend for both.
    if matches!(delivery, Delivery::Failed | Delivery::Sending) {
        let (view, message_id, again) = (
            view.clone(),
            id.to_owned(),
            Extra::ScheduledCall(call.clone()),
        );
        return card
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.alert))
                    .child(
                        svg()
                            .path(Icon::Alert.path())
                            .size(px(15.0))
                            .flex_none()
                            .text_color(rgb(theme.alert)),
                    )
                    .child(cx.tr(if delivery == Delivery::Failed {
                        "Not sent"
                    } else {
                        "Sending"
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{id}-send-again")))
                    .w_full()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.link))
                    .cursor_pointer()
                    .hover(|row| row.bg(theme.hover))
                    .on_click(move |_, _, cx| {
                        let again = again.clone();
                        let _ = view.update(cx, |view, cx| {
                            view.send_scheduled_again(&message_id, again, cx);
                        });
                    })
                    .child(cx.tr("Resend")),
            );
    }
    let row = |label: &'static str, theme: Theme| {
        div()
            .w_full()
            .py_2()
            .flex()
            .items_center()
            .justify_center()
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme.link))
            .cursor_pointer()
            .hover(|row| row.bg(theme.hover))
            .on_mouse_down(gpui::MouseButton::Left, |event, _, cx| {
                if event.click_count >= 2 {
                    cx.stop_propagation();
                }
            })
            .child(label)
    };
    if call.join_link.is_some() {
        let (view, joined) = (view.clone(), call.clone());
        card = card.child(
            row(cx.tr("Join call"), theme)
                .id(SharedString::from(format!("{id}-join-call")))
                .on_click(move |_, _, cx| {
                    let joined = joined.clone();
                    let _ = view.update(cx, |view, cx| view.join_scheduled(&joined, cx));
                }),
        );
    } else {
        card = card.child(
            div()
                .pt_1()
                .text_size(px(12.5))
                .text_color(rgb(theme.muted))
                .child(cx.tr(
                    "This invitation carries no join link, so it can only be joined from the phone.",
                )),
        );
    }
    let (view, message_id, added) = (view.clone(), id.to_owned(), call.clone());
    card.child(
        row(cx.tr("Add to calendar"), theme)
            .id(SharedString::from(format!("{id}-add-calendar")))
            .on_click(move |_, _, cx| {
                let added = added.clone();
                let _ = view.update(cx, |view, cx| {
                    view.calendar_scheduled(&message_id, &added, cx);
                });
            }),
    )
}

/// When a scheduled call is, as the phone writes it: "Today, Dec 28
/// \u{b7} 8:30 - 9:00 PM", the day named when it is not today.
fn scheduled_when(call: &ScheduledCall, cx: &App) -> String {
    if call.start <= 0 {
        return String::new();
    }
    let Some(start) = Local.timestamp_opt(call.start, 0).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let day = if start.date_naive() == today {
        format!("{}, {}", cx.tr("Today"), start.format("%b %-d"))
    } else if start.date_naive() == today + chrono::Duration::days(1) {
        format!("{}, {}", cx.tr("Tomorrow"), start.format("%b %-d"))
    } else {
        start.format("%a, %b %-d").to_string()
    };
    let from = start.format("%-I:%M %p").to_string();
    match call
        .end
        .and_then(|end| Local.timestamp_opt(end, 0).single())
    {
        Some(end) if end.date_naive() == start.date_naive() => {
            // One meridiem for the range, as the phone writes it.
            let from = start.format("%-I:%M").to_string();
            format!("{day} \u{b7} {from} - {}", end.format("%-I:%M %p"))
        }
        Some(end) => format!("{day} \u{b7} {from} - {}", end.format("%b %-d, %-I:%M %p")),
        None => format!("{day} \u{b7} {from}"),
    }
}
