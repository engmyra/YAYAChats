//! The glass over a conversation's top, which its messages scroll under:
//! the header saying who the chat is with, and the bars floating under it.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Div, FontWeight, Pixels, SharedString, Stateful, Window, div, px,
    rgb, svg,
};
use natizap_protocol::ChatId;
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, LABEL_COLORS, Theme};
use natizap_ui::{Button, ButtonVariant, Icon, Menu, avatar, blur_bar, blur_disc, verified_seal};

use super::{CallRequested, ConversationView, ProfileRequested};
use crate::log::{OpenChat, Pinned};

/// Height of the header's capsule.
const HEADER_HEIGHT: f32 = 58.0;
/// Height of the find bar, which floats under the header while open.
pub(super) const FIND_HEIGHT: f32 = 44.0;
/// Height of the pinned message's bar, which floats under the header.
pub(super) const PINNED_HEIGHT: f32 = 40.0;
/// Height of the applied date filter's sign under the header.
pub(super) const DATE_FILTER_HEIGHT: f32 = 36.0;
/// Room above the header, and between the pieces of glass under it.
const GAP: f32 = 6.0;
/// Tag chips the header shows before the rest fold into a `+N` chip.
const HEADER_TAGS: usize = 2;

/// A tag kept on the open chat's contact, as the header chips show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderTag {
    /// What the tag says.
    pub name: String,
    /// A key of `natizap_ui::theme::LABEL_COLORS`.
    pub color: String,
}

/// What is kept about the open chat's contact, as the header shows it:
/// the app hands it over ([`ConversationView::set_header_notes`]); the
/// notes themselves stay in the profile the button asks for. `None`
/// there hides the button altogether, as for a group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderNotes {
    /// The contact's tags, in the order they were kept.
    pub tags: Vec<HeaderTag>,
    /// Something is kept: a note, a tag, a follow-up or the like, so
    /// the button wears its dot.
    pub kept: bool,
}

/// How far down the messages start, so the first clears the glass over
/// them: the header, and the find and pinned bars when they show.
pub(super) fn top_inset(
    finding: bool,
    pinned: bool,
    contact_filter: f32,
    date_filter: bool,
) -> Pixels {
    let mut inset = GAP + HEADER_HEIGHT + GAP + contact_filter;
    if finding {
        inset += FIND_HEIGHT + GAP;
    }
    if date_filter {
        inset += DATE_FILTER_HEIGHT + GAP;
    }
    if pinned {
        inset += PINNED_HEIGHT + GAP;
    }
    px(inset)
}

impl ConversationView {
    /// `messages` scrolling under the glass floating over their top: the
    /// `header`, then the find bar, the `pinned` bar and its list,
    /// and the summary.
    pub(super) fn under_glass(
        &self,
        header: Stateful<Div>,
        messages: impl IntoElement,
        pinned: &[Pinned],
        title: &SharedString,
        cx: &mut Context<Self>,
    ) -> Div {
        let glass = [
            Some(header.into_any_element()),
            self.contact_filter_panel(title, cx)
                .map(IntoElement::into_any_element),
            self.find_bar(cx).map(IntoElement::into_any_element),
            self.date_filter_bar(cx).map(IntoElement::into_any_element),
            self.pinned_bar(pinned, cx)
                .map(IntoElement::into_any_element),
            self.pinned_list_card(pinned, cx)
                .map(IntoElement::into_any_element),
            self.summary_card(cx).map(IntoElement::into_any_element),
        ];
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(messages)
            .child(
                div()
                    .absolute()
                    .top(px(GAP))
                    .left_0()
                    .right_0()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    // Clicks on the glass stop there, not reaching the
                    // message under it; the wheel still scrolls them.
                    .children(
                        glass
                            .into_iter()
                            .flatten()
                            .map(|piece| div().block_mouse_except_scroll().child(piece)),
                    ),
            )
    }
}

/// The header alone over a conversation that shows no messages, such as
/// while a file waits to be sent.
pub(super) fn header_alone(header: impl IntoElement) -> Div {
    div().pt(px(GAP)).pb(px(GAP)).child(header)
}

/// The chat's picture, name and, for a person, their number, which ask
/// for the chat's profile when clicked, and the chat's buttons; with
/// other panes beside, it drags its pane and maximizes or closes it.
#[expect(
    clippy::too_many_arguments,
    reason = "the header's whole face, handed over in one place"
)]
pub(super) fn header(
    chat: &OpenChat,
    picture: Option<PathBuf>,
    members: Option<String>,
    presence: Option<String>,
    agent: Option<SharedString>,
    notes: Option<&HeaderNotes>,
    pane_buttons: Option<Div>,
    blurred: bool,
    filtering: bool,
    cx: &mut Context<ConversationView>,
) -> Stateful<Div> {
    let theme = *cx.theme();
    let notes = notes.map(|notes| notes_cluster(notes, blurred, theme, cx));
    let subtitle = if chat.id.is_group() {
        Some(members.unwrap_or_else(|| cx.tr("Group").to_owned()))
    } else {
        presence.or_else(|| {
            chat.id
                .phone_number()
                .filter(|phone| *phone != chat.title.as_ref())
        })
    };
    div()
        .id("chat-header")
        .h(px(HEADER_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .mx_3()
        .px_1p5()
        .rounded_full()
        .bg(theme.glass_fill())
        .map(|header| theme.glass(header))
        .child(who(chat, picture, subtitle, agent, blurred, cx))
        .child(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap_1()
                .children(notes)
                // Channels and broadcast lists cannot be called.
                .when(chat.id.is_conversation(), |buttons| {
                    buttons.children(call_buttons(&chat.id, cx))
                })
                .child({
                    let (addresses, title) = (chat.addresses.clone(), chat.title.clone());
                    Button::new("chat-starred")
                        .icon(Icon::Star)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Starred messages"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.browse_starred(addresses.clone(), title.clone(), cx);
                        }))
                })
                .child(
                    Button::new("chat-contact-filter")
                        .icon(Icon::Sliders)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .selected(filtering)
                        .tooltip(cx.tr("Filter by contact"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_contact_filter(window, cx);
                        })),
                )
                .child(
                    Button::new("chat-search")
                        .icon(Icon::Search)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Search (Ctrl+F)"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_find(window, cx);
                        })),
                )
                .child(
                    Button::new("chat-menu")
                        .icon(Icon::More)
                        .variant(ButtonVariant::Ghost)
                        .round()
                        .tooltip(cx.tr("Menu"))
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            this.chat_menu = Some(event.position());
                            cx.notify();
                        })),
                )
                .children(pane_buttons),
        )
}

/// Who the chat is with: their picture, name and the line under it,
/// which opens their profile and lights up so; the buttons beside it
/// light up on their own.
fn who(
    chat: &OpenChat,
    picture: Option<PathBuf>,
    subtitle: Option<String>,
    agent: Option<SharedString>,
    blurred: bool,
    cx: &mut Context<ConversationView>,
) -> Stateful<Div> {
    let theme = *cx.theme();
    div()
        .id("chat-header-who")
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .my_1()
        .rounded_full()
        .cursor_pointer()
        .hover(|who| who.bg(rgb(theme.raised)))
        // Resting here reveals a blurred name, as resting on the
        // messages does.
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.blur_hovered(*hovered, cx);
        }))
        .on_click(cx.listener(|this, _, _, cx| this.request_profile(false, cx)))
        .child(if blurred {
            blur_disc(38.0, theme).into_any_element()
        } else {
            avatar(chat.id.as_str(), &chat.title, picture, px(38.0)).into_any_element()
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(16.0))
                        // Medium on purpose: at semibold, symbols such as ♥
                        // render monochrome even with the emoji font as
                        // fallback.
                        .font_weight(FontWeight::MEDIUM)
                        .child(if blurred {
                            blur_bar(&chat.title, 170.0, 13.0, theme).into_any_element()
                        } else {
                            div()
                                .min_w_0()
                                .truncate()
                                .child(chat.title.clone())
                                .into_any_element()
                        })
                        .when(chat.verified && !blurred, |title| {
                            title.child(verified_seal(16.0, theme))
                        }),
                )
                .children(if blurred {
                    // The line under the name names members, or gives
                    // the number: it hides with the name.
                    subtitle
                        .map(|line| div().pt(px(3.0)).child(blur_bar(&line, 200.0, 10.0, theme)))
                } else {
                    subtitle_line(subtitle, agent, theme)
                }),
        )
}

/// The line under the chat's name: what an AI agent does here, which
/// outranks the usual line as someone typing does on the phone, else the
/// group's members or the person's presence or number.
fn subtitle_line(
    subtitle: Option<String>,
    agent: Option<SharedString>,
    theme: Theme,
) -> Option<Div> {
    let line = div().text_size(px(12.5));
    match agent {
        Some(agent) => Some(
            line.flex()
                .items_center()
                .gap_1()
                .text_color(rgb(theme.accent))
                .child(
                    svg()
                        .path(Icon::Agent.path())
                        .size(px(12.0))
                        .flex_none()
                        .text_color(rgb(theme.accent)),
                )
                .child(div().truncate().child(agent)),
        ),
        None => {
            subtitle.map(|subtitle| line.truncate().text_color(rgb(theme.muted)).child(subtitle))
        }
    }
}

/// The contact's tags and the button to their notes, beside the call
/// buttons: the first tags as chips, the rest folded into `+N`, and a
/// dot on the button while anything is kept. The chips and the dot hide
/// with a blurred name, as what is kept is private; the button stays.
fn notes_cluster(
    notes: &HeaderNotes,
    blurred: bool,
    theme: Theme,
    cx: &mut Context<ConversationView>,
) -> Div {
    // The chips shrink before the buttons do, so a narrow pane
    // folds them to their dots rather than pushing calls out.
    // Assigned tags must show: the cluster never shrinks away.
    let mut cluster = div().flex_none().flex().items_center().gap_1();
    if !blurred {
        for (index, tag) in notes.tags.iter().take(HEADER_TAGS).enumerate() {
            cluster = cluster.child(tag_chip(index, tag, theme, cx));
        }
        if notes.tags.len() > HEADER_TAGS {
            cluster = cluster.child(
                div()
                    .id("header-tags-more")
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_size(px(11.5))
                    .text_color(rgb(theme.muted))
                    .cursor_pointer()
                    .hover(|chip| chip.bg(rgb(theme.line)))
                    .on_click(cx.listener(|this, _, _, cx| this.request_profile(true, cx)))
                    .child(format!("+{}", notes.tags.len() - HEADER_TAGS)),
            );
        }
    }
    cluster.child(
        div()
            .relative()
            .flex_none()
            .child(
                Button::new("chat-notes")
                    .icon(Icon::Tag)
                    .variant(ButtonVariant::Ghost)
                    .round()
                    .tooltip(cx.tr("Notes & tags"))
                    .on_click(cx.listener(|this, _, _, cx| this.request_profile(true, cx))),
            )
            .when(notes.kept && !blurred, |button| {
                button.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .right(px(3.0))
                        .size(px(7.0))
                        .rounded_full()
                        .bg(rgb(theme.accent))
                        .border_1()
                        .border_color(rgb(theme.pane)),
                )
            }),
    )
}

/// One tag as the header wears it: its color's dot and its name, cut
/// short so a long tag cannot crowd the call buttons out.
fn tag_chip(
    index: usize,
    tag: &HeaderTag,
    theme: Theme,
    cx: &mut Context<ConversationView>,
) -> Stateful<Div> {
    let color = LABEL_COLORS
        .iter()
        .find(|(key, _)| *key == tag.color)
        .map_or(LABEL_COLORS[0].1, |(_, color)| *color);
    div()
        .id(("header-tag", index))
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .max_w(px(88.0))
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(rgb(theme.raised))
        .text_size(px(11.5))
        .cursor_pointer()
        .hover(|chip| chip.bg(rgb(theme.line)))
        .on_click(cx.listener(|this, _, _, cx| this.request_profile(true, cx)))
        .child(
            div()
                .size(px(7.0))
                .flex_none()
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(div().min_w_0().truncate().child(tag.name.clone()))
}

/// The buttons that call `peer`, with the camera on and without.
fn call_buttons(peer: &ChatId, cx: &mut Context<ConversationView>) -> [Button; 2] {
    [true, false].map(|video| {
        let peer = peer.clone();
        Button::new(if video {
            "chat-video-call"
        } else {
            "chat-call"
        })
        .icon(if video { Icon::Video } else { Icon::Call })
        .variant(ButtonVariant::Ghost)
        .round()
        .tooltip(cx.tr(if video { "Video call" } else { "Voice call" }))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(CallRequested {
                peer: peer.clone(),
                video,
            });
        }))
    })
}

/// The user chose to close the open chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatClosed;

/// The user chose to silence the open chat's notifications (`true`) or let
/// them through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuteRequested(pub bool);

impl ConversationView {
    /// The header's menu, when open: the chat's info, its notifications,
    /// and closing it.
    pub(super) fn chat_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let position = self.chat_menu?;
        let chat = self.log.read(cx).open_chat(self.pane)?;
        let (muted, group) = (chat.muted, chat.id.is_group());
        let chat_id = chat.id.clone();
        let (auto_translate, smart_replies) = {
            let log = self.log.read(cx);
            (
                log.auto_translates(&chat_id),
                !log.smart_replies_hidden_in(&chat_id),
            )
        };
        let view = cx.weak_entity();
        let act = |action: fn(&mut ConversationView, &mut Context<ConversationView>)| {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    this.chat_menu = None;
                    action(this, cx);
                    cx.notify();
                });
            }
        };
        Some(
            Menu::new()
                .action(
                    Icon::Contact,
                    cx.tr(if group { "Group info" } else { "Contact info" }),
                    act(|this, cx| this.request_profile(false, cx)),
                )
                .action(
                    Icon::Muted,
                    cx.tr(if muted {
                        "Unmute notifications"
                    } else {
                        "Mute notifications"
                    }),
                    act(if muted {
                        |_, cx| cx.emit(MuteRequested(false))
                    } else {
                        |_, cx| cx.emit(MuteRequested(true))
                    }),
                )
                .action(
                    Icon::Summary,
                    cx.tr("Sum up what I missed"),
                    act(ConversationView::sum_up),
                )
                .action(
                    Icon::Translate,
                    cx.tr(if auto_translate {
                        "Stop auto-translating"
                    } else {
                        "Auto-translate this chat"
                    }),
                    {
                        let (view, chat_id) = (view.clone(), chat_id.clone());
                        move |_: &mut Window, cx: &mut App| {
                            let _ = view.update(cx, |this, cx| {
                                this.chat_menu = None;
                                this.log.update(cx, |log, cx| {
                                    log.set_auto_translate(&chat_id, !auto_translate, cx);
                                });
                                if !auto_translate {
                                    this.auto_translate_open(cx);
                                }
                                cx.notify();
                            });
                        }
                    },
                )
                .action(
                    Icon::Compose,
                    cx.tr(if smart_replies {
                        "Hide smart replies here"
                    } else {
                        "Show smart replies here"
                    }),
                    {
                        let (view, chat_id) = (view.clone(), chat_id.clone());
                        move |_: &mut Window, cx: &mut App| {
                            let _ = view.update(cx, |this, cx| {
                                this.chat_menu = None;
                                this.log.update(cx, |log, cx| {
                                    log.set_smart_replies_in(&chat_id, !smart_replies, cx);
                                });
                                cx.notify();
                            });
                        }
                    },
                )
                .action(
                    Icon::Check,
                    cx.tr("Select messages"),
                    act(ConversationView::start_marking_none),
                )
                .action(
                    Icon::Download,
                    cx.tr("Export chat"),
                    act(ConversationView::export_chat),
                )
                .separator()
                .action(
                    Icon::Close,
                    cx.tr("Close chat"),
                    act(|_, cx| cx.emit(ChatClosed)),
                )
                .on_dismiss(act(|_, _| {}))
                .at(position),
        )
    }

    /// Shows `notes` in the header, as the app hands them over on every
    /// draw; kept only while they change, as the blur is.
    pub fn set_header_notes(&mut self, notes: Option<HeaderNotes>, cx: &mut Context<Self>) {
        if self.header_notes != notes {
            self.header_notes = notes;
            cx.notify();
        }
    }

    /// Asks for the open chat's profile, by its phone-number address when it
    /// has one: WhatsApp answers profile questions about a LID with less,
    /// and a LID shows no number. With `notes`, the profile opens on the
    /// notes and tags kept about them.
    pub(crate) fn request_profile(&mut self, notes: bool, cx: &mut Context<Self>) {
        let Some(chat) = self.log.read(cx).open_chat(self.pane) else {
            return;
        };
        let request = ProfileRequested {
            chat: chat
                .addresses
                .iter()
                .find(|address| address.phone_number().is_some())
                .unwrap_or(&chat.id)
                .clone(),
            seen_as: chat.id.clone(),
            title: chat.title.clone(),
            verified: chat.verified,
            notes,
        };
        cx.emit(request);
    }
}
