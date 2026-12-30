//! How each row of a conversation looks.

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, BoxShadow, Corners, Div, FontWeight, Hsla,
    MouseButton, PathBuilder, SharedString, Stateful, WeakEntity, canvas, div, point, px, relative,
    rgb, svg,
};
use natizap_protocol::{ContentKind, Extra, Forwarding};
use natizap_ui::motion::ease_out;
use natizap_ui::theme::Theme;
use natizap_ui::{Icon, Tr as _, avatar, is_right_to_left};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::authors::Author;
use crate::call_bubble::call_body;
use crate::day::day_pill;
use crate::extra_view::{InviteJoin, render_buttons, render_extra};
use crate::items::{Body, Bubble, Item, MediaView, QuotePreview};
use crate::log::Download;
use crate::log::{Transcript, Translation};
use crate::media_view::{PICTURE_CORNER, render_media};
use crate::message::{Delivery, SystemNote};
use crate::poll_view::Faces;
use crate::quote::{name_and_phone, quoted};
use crate::rich_text::{TextFocus, rich_text};
use crate::selection::selectable;
use crate::view::translation_line;
use crate::view::{ConversationView, ProfileRequested};
use crate::voice::VoiceUi;

mod actions;
mod link;
mod mosaic;
mod pictures;
mod view_once;
mod voice;

use actions::{hover_actions, quick_reactions, reaction_chips};
use pictures::{album_bubble, picture_bubble, sticker_bubble};
use view_once::view_once_body;
use voice::voice_shape;

/// How attachments show in this draw: the voice note playing, and the
/// downloads under way and how far along each is, by message id.
pub(crate) struct Attachments {
    pub(crate) voice: VoiceUi,
    pub(crate) downloads: HashMap<String, Download>,
    /// The attachments whose media is gone, by message id: their
    /// bubbles say so instead of offering a press that fetches nothing.
    pub(crate) gone: HashSet<String>,
    /// The pictures of people who voted on polls.
    pub(crate) faces: Faces,
    /// The theme drawn in.
    pub(crate) theme: Theme,
    /// What voice notes say, by message id.
    pub(crate) transcripts: Arc<HashMap<String, Transcript>>,
    /// The messages with a reminder waiting, by id.
    pub(crate) reminded: Arc<HashSet<String>>,
    /// The messages translated, by id.
    pub(crate) translations: Arc<HashMap<String, Translation>>,
    /// The folder the maps of shared places are kept in.
    pub(crate) maps: Arc<Path>,
    /// How joining from a group invitation went, by message id
    /// (fix445).
    pub(crate) invites: Arc<HashMap<String, InviteJoin>>,
}

impl Attachments {
    fn progress(&self, media: &MediaView) -> Option<f32> {
        self.download(media).map(Download::fraction)
    }

    /// How far along `media`'s download is, while it downloads.
    fn download(&self, media: &MediaView) -> Option<Download> {
        self.downloads.get(&media.fetch.message_id).copied()
    }

    /// Whether `media`'s attachment is gone: WhatsApp's hosts refused it
    /// even after its sender's phone was asked to upload it again, so
    /// its bubble says so and offers no press.
    fn is_gone(&self, media: &MediaView) -> bool {
        self.gone.contains(&media.fetch.message_id)
    }
}

/// Size of a group sender's picture beside their messages.
const SENDER_PICTURE: f32 = 28.0;

/// Quick reactions offered on every bubble, as in WhatsApp.
pub(crate) const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

/// How long a message gone to stays lit up.
pub(crate) const LIT_FOR: Duration = Duration::from_millis(3000);

/// A bubble just gone to: its rim glows in the accent and fades back,
/// marking where the eye should land without moving anything around it.
fn lit_up(id: &str, shape: Div, theme: Theme) -> AnyElement {
    shape
        .with_animation(
            SharedString::from(format!("lit-{id}")),
            Animation::new(LIT_FOR).with_easing(ease_out),
            move |shape, delta| {
                let mut rim: Hsla = rgb(theme.accent).into();
                rim.a = 1.0 - delta;
                let mut glow = rim;
                glow.a = 0.5 * (1.0 - delta);
                // A wash over the bubble too (fix464): the rim
                // alone was easy to miss on a picture or a long
                // message, which is where a search press lands.
                let mut wash = rim;
                wash.a = 0.22 * (1.0 - delta);
                shape.bg(wash).border_color(rim).shadow(vec![BoxShadow {
                    color: glow,
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(16.0),
                    spread_radius: px(1.0),
                    inset: false,
                }])
            },
        )
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "each is its own input to the row's draw"
)]
pub(crate) fn render_item(
    item: &Item,
    view: &WeakEntity<ConversationView>,
    reacting: Option<&SharedString>,
    shown: &Attachments,
    focus: &TextFocus,
    picture: Option<PathBuf>,
    lit: bool,
    cx: &App,
) -> AnyElement {
    match item {
        Item::Day(day) => div()
            .w_full()
            .flex()
            .justify_center()
            .pt_4()
            .pb_2()
            .child(day_pill(*day, cx))
            .into_any_element(),
        Item::PinnedNotice(notice) => pinned_notice(notice, view, shown.theme, cx),
        Item::Note(note) => group_note(note, view, shown.theme, cx),
        Item::Bubble(bubble) => render_bubble(
            bubble,
            view,
            reacting.is_some_and(|id| *id == bubble.id),
            shown,
            focus,
            picture,
            lit,
            cx,
        ),
    }
}

/// A pin or unpin's system entry: a centered pill naming who did
/// it, as on the phone; clicking it goes to the message it names.
/// What a group change says, in the interface's language: who did what,
/// to whom, and from what to what.
fn note_label(note: &SystemNote, cx: &App) -> SharedString {
    use crate::message::NoteKind;
    // "You" when this account did it; otherwise the name the
    // notification carried, or nothing when it carried none.
    let who = note.actor.clone().unwrap_or_default();
    let me = note.actor_is_me;
    let people = if note.people_are_me && note.people.len() <= 1 {
        cx.tr("you").to_string()
    } else {
        note.people.join(", ")
    };
    let said = match note.kind {
        NoteKind::Subject => {
            let new = note.new.clone().unwrap_or_default();
            match (me, note.old.as_deref()) {
                (true, Some(old)) => natizap_ui::fill(
                    cx.tr("You changed the group name from {old} to {new}"),
                    &[("old", old), ("new", &new)],
                ),
                (true, None) => natizap_ui::fill(
                    cx.tr("You changed the group name to {new}"),
                    &[("new", &new)],
                ),
                (false, Some(old)) => natizap_ui::fill(
                    cx.tr("{actor} changed the group name from {old} to {new}"),
                    &[("actor", &who), ("old", old), ("new", &new)],
                ),
                (false, None) => natizap_ui::fill(
                    cx.tr("{actor} changed the group name to {new}"),
                    &[("actor", &who), ("new", &new)],
                ),
            }
        }
        NoteKind::Description => {
            let done = if note.new.is_some() {
                cx.tr("changed the group description")
            } else {
                cx.tr("cleared the group description")
            };
            let said = if me {
                format!("{} {done}", cx.tr("You"))
            } else if who.is_empty() {
                done.to_owned()
            } else {
                natizap_ui::fill(cx.tr("{actor} {done}"), &[("actor", &who), ("done", done)])
            };
            // As on the phone, the line offers the description
            // itself; pressing it opens the group's profile.
            if note.new.is_some() {
                format!("{said}. {}", cx.tr("View description"))
            } else {
                said
            }
        }
        NoteKind::Settings => {
            let done = match note.setting.as_deref() {
                Some("locked") => cx.tr("allowed only admins to edit the group info"),
                Some("unlocked") => cx.tr("let any member edit the group info"),
                Some("announce") => cx.tr("allowed only admins to send messages"),
                Some("not_announce") => cx.tr("let any member send messages"),
                Some("ephemeral") => cx.tr("turned on disappearing messages"),
                Some("not_ephemeral") => cx.tr("turned off disappearing messages"),
                Some("approval_on") => {
                    cx.tr("turned on admin approval to join this group")
                }
                Some("approval_off") => {
                    cx.tr("turned off admin approval to join this group")
                }
                Some("add_admins") => cx.tr("allowed only admins to add new members"),
                Some("add_everyone") => cx.tr("let any member add new members"),
                Some("history_admins") => cx.tr(
                    "changed the settings to allow only admins to send message history to new members",
                ),
                Some("history_everyone") => cx.tr(
                    "changed the settings to allow all members to send message history to new members",
                ),
                Some("invite_admins") => {
                    cx.tr("allowed only admins to share the group invite link")
                }
                Some("invite_everyone") => {
                    cx.tr("let any member share the group invite link")
                }
                Some("history_unknown") => {
                    cx.tr("changed who may send message history to new members")
                }
                Some("invite_unknown") => {
                    cx.tr("changed who may share the group invite link")
                }
                _ => cx.tr("changed a group setting"),
            };
            if me {
                format!("{} {done}", cx.tr("You"))
            } else if who.is_empty() {
                done.to_owned()
            } else {
                natizap_ui::fill(cx.tr("{actor} {done}"), &[("actor", &who), ("done", done)])
            }
        }
        NoteKind::Add => natizap_ui::fill(
            if me {
                cx.tr("You added {people}")
            } else {
                cx.tr("{actor} added {people}")
            },
            &[("actor", &who), ("people", &people)],
        ),
        NoteKind::Remove => natizap_ui::fill(
            if me {
                cx.tr("You removed {people}")
            } else {
                cx.tr("{actor} removed {people}")
            },
            &[("actor", &who), ("people", &people)],
        ),
        NoteKind::Leave => natizap_ui::fill(
            if me {
                cx.tr("You left the group")
            } else {
                cx.tr("{people} left the group")
            },
            &[("people", &people)],
        ),
        NoteKind::Promote => natizap_ui::fill(
            if me {
                cx.tr("You made {people} an admin")
            } else {
                cx.tr("{actor} made {people} an admin")
            },
            &[("actor", &who), ("people", &people)],
        ),
        NoteKind::Demote => natizap_ui::fill(
            if me {
                cx.tr("You removed {people} as admin")
            } else {
                cx.tr("{actor} removed {people} as admin")
            },
            &[("actor", &who), ("people", &people)],
        ),
        NoteKind::Join => natizap_ui::fill(
            if me {
                cx.tr("You joined using this group's invite link")
            } else {
                cx.tr("{people} joined using this group's invite link")
            },
            &[("people", &people)],
        ),
        NoteKind::Created => {
            if me {
                cx.tr("You created the group").to_string()
            } else {
                natizap_ui::fill(cx.tr("{actor} created the group"), &[("actor", &who)])
            }
        }
        NoteKind::Deleted => {
            if me {
                cx.tr("You deleted the group").to_string()
            } else {
                natizap_ui::fill(cx.tr("{actor} deleted the group"), &[("actor", &who)])
            }
        }
    };
    said.into()
}

/// A group change standing in the timeline: one muted line, centred,
/// where it happened, as WhatsApp shows them.
fn group_note(
    note: &SystemNote,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    // A description change offers View description, as on the
    // phone: pressing the line opens the group's profile, where
    // the description stands.
    let viewable = note.kind == crate::message::NoteKind::Description && note.new.is_some();
    let view = view.clone();
    div()
        .w_full()
        .flex()
        .justify_center()
        .pt_2()
        .pb_1()
        .child(
            div()
                .id(SharedString::from(format!(
                    "group-note-{}-{}",
                    note.chat.as_str(),
                    note.id
                )))
                .max_w(relative(0.8))
                .px_3()
                .py_1()
                .rounded_full()
                .bg(rgb(theme.panel))
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .when(viewable, |pill| {
                    pill.cursor_pointer().on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = view.update(cx, |view, cx| view.request_profile(false, cx));
                    })
                })
                .child(note_label(note, cx)),
        )
        .into_any_element()
}

fn pinned_notice(
    notice: &crate::message::PinNotice,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> AnyElement {
    let label = match (notice.by_me, &notice.actor, notice.pinned) {
        (true, _, true) => cx.tr("You pinned a message").to_owned(),
        (true, _, false) => cx.tr("You unpinned a message").to_owned(),
        (false, Some(actor), true) => {
            natizap_ui::fill(cx.tr("{name} pinned a message"), &[("name", actor)])
        }
        (false, Some(actor), false) => {
            natizap_ui::fill(cx.tr("{name} unpinned a message"), &[("name", actor)])
        }
        (false, None, true) => cx.tr("A message was pinned").to_owned(),
        (false, None, false) => cx.tr("A message was unpinned").to_owned(),
    };
    let (view, id, sent_at) = (
        view.clone(),
        notice.message_id.clone(),
        notice.target_sent_at,
    );
    div()
        .w_full()
        .flex()
        .justify_center()
        .pt_2()
        .pb_1()
        .child(
            div()
                .id(SharedString::from(format!(
                    "pin-notice-{}-{}-{}",
                    notice.at, notice.pinned, notice.message_id
                )))
                .flex()
                .items_center()
                .gap_1p5()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(rgb(theme.panel))
                .text_size(px(12.0))
                .text_color(rgb(theme.muted))
                .cursor_pointer()
                .hover(|pill| pill.bg(rgb(theme.raised)))
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.go_to_pinned(&id, sent_at, cx);
                    });
                })
                .child(
                    svg()
                        .path(Icon::Pin.path())
                        .size(px(12.0))
                        .flex_none()
                        .text_color(rgb(theme.muted)),
                )
                .child(label),
        )
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "each is its own input to the bubble's draw"
)]
fn render_bubble(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    reacting: bool,
    shown: &Attachments,
    focus: &TextFocus,
    picture: Option<PathBuf>,
    lit: bool,
    cx: &App,
) -> AnyElement {
    let theme = shown.theme;
    // In groups, others' messages make room on the left for their sender's
    // picture, shown beside the first of a burst, as on the phone.
    let gutter = bubble
        .sender
        .as_ref()
        .filter(|_| !bubble.from_me)
        .map(|sender| {
            div().w(px(SENDER_PICTURE)).flex_none().self_start().when(
                bubble.author.is_some(),
                |gutter| {
                    gutter.child(
                        div()
                            .id(SharedString::from(format!("sender-{}", bubble.id)))
                            .cursor_pointer()
                            .hover(|picture| picture.opacity(0.8))
                            .on_mouse_down(MouseButton::Left, |event, _, cx| {
                                if event.click_count >= 2 {
                                    cx.stop_propagation();
                                }
                            })
                            .on_click(open_author(sender, view))
                            .child(avatar(
                                sender.id.as_str(),
                                sender.name.trim_start_matches("~ "),
                                picture,
                                px(SENDER_PICTURE),
                            )),
                    )
                },
            )
        });
    let double_click = {
        let (view, bubble) = (view.clone(), bubble.clone());
        move |event: &gpui::MouseDownEvent, window: &mut gpui::Window, cx: &mut App| {
            if event.click_count == 2 {
                let position = event.position;
                let _ = view.update(cx, |view, cx| {
                    view.double_clicked(&bubble, position, window, cx)
                });
            }
        }
    };
    let message = div()
        .max_w(relative(0.72))
        .flex()
        .flex_col()
        .gap_0p5()
        .when(bubble.from_me, Styled::items_end)
        .when(!bubble.from_me, Styled::items_start)
        .child({
            let shape = shape(bubble, view, shown, focus, cx).max_w_full();
            if lit {
                lit_up(&bubble.id, shape, theme)
            } else {
                shape.into_any_element()
            }
        })
        .children(local_note_pill(bubble, view, theme, cx))
        .when(!bubble.reactions.is_empty(), |message| {
            message.child(reaction_chips(bubble, view, theme, cx))
        });
    // The hover and reaction buttons keep their own double clicks:
    // they are not the row's reply.
    let actions = div()
        .on_mouse_down(MouseButton::Left, |event, _, cx| {
            if event.click_count >= 2 {
                cx.stop_propagation();
            }
        })
        .child(if reacting {
            quick_reactions(bubble, view, theme, cx).into_any_element()
        } else if focus.choosing {
            div().into_any_element()
        } else {
            hover_actions(bubble, view, cx).into_any_element()
        });
    let menu = {
        let (view, id) = (view.clone(), bubble.id.clone());
        move |event: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut App| {
            let _ = view.update(cx, |view, cx| {
                view.open_message_menu(id.clone(), event.position, cx);
            });
        }
    };
    // The whole row replies on a double click, the empty space
    // beside the bubble included; controls inside stop the second
    // press reaching here, links keep theirs, and while choosing
    // messages the click marks instead (see `double_clicked`).
    div()
        .id(bubble.id.clone())
        .group("bubble")
        // Keyboard input must not clear the hover Ctrl+C reads:
        // the C keydown itself suppressed it before handling.
        .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
        .on_hover({
            let (view, id) = (view.clone(), bubble.id.clone());
            move |hovered: &bool, _, cx| {
                let _ = view.update(cx, |view, _| {
                    if *hovered {
                        view.hovered_bubble = Some(id.clone());
                    } else if view.hovered_bubble.as_deref() == Some(id.as_ref()) {
                        view.hovered_bubble = None;
                    }
                });
            }
        })
        .on_mouse_down(MouseButton::Left, double_click)
        .on_mouse_down(MouseButton::Right, menu)
        .w_full()
        .flex()
        .items_center()
        .gap_1()
        .pt(px(if bubble.starts_burst { 8.0 } else { 3.0 }))
        .when(bubble.from_me, Styled::justify_end)
        .children(gutter)
        .map(|row| {
            // Actions sit on the open side of the bubble.
            if bubble.from_me {
                row.child(actions).child(message)
            } else {
                row.child(message).child(actions)
            }
        })
        .into_any_element()
}

/// Whether `bubble`'s text reads right to left: from its first letter
/// with a direction, so a message starting in Arabic reads right to
/// left and one starting in English reads left to right, whatever
/// follows.
pub(crate) fn is_rtl(bubble: &Bubble) -> bool {
    match &bubble.body {
        Body::Content {
            text: Some(text), ..
        } => is_right_to_left(&text.text),
        _ => false,
    }
}

/// The bubble itself: author, attachment, quote, content and time.
/// A business's buttons, which go under the text and time.
fn buttons_under(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
) -> Option<Div> {
    match &bubble.body {
        Body::Content {
            extra: Some(Extra::Buttons(buttons)),
            ..
        } => Some(render_buttons(
            &bubble.id,
            buttons,
            &bubble.reply,
            view,
            theme,
        )),
        _ => None,
    }
}

/// The bubble's time, with its edited mark, star, reminder and ticks.
fn meta(bubble: &Bubble, shown: &Attachments, cx: &App) -> Div {
    let theme = shown.theme;
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap_1p5()
        .text_size(px(11.0))
        .text_color(rgb(theme.muted))
        .when(
            matches!(bubble.body, Body::Content { edited: true, .. }),
            |meta| meta.child(cx.tr("edited")),
        )
        // The pin mark, on a pinned message only.
        .when(bubble.pinned, |meta| {
            meta.child(
                svg()
                    .path(Icon::Pin.path())
                    .size(px(12.0))
                    .text_color(rgb(theme.muted)),
            )
        })
        .when(bubble.starred, |meta| {
            meta.child(
                svg()
                    .path(Icon::Star.path())
                    .size(px(12.0))
                    .text_color(rgb(theme.muted)),
            )
        })
        .when(shown.reminded.contains(bubble.id.as_ref()), |meta| {
            meta.child(
                svg()
                    .path(Icon::Bell.path())
                    .size(px(12.0))
                    .text_color(rgb(theme.muted)),
            )
        })
        .child(bubble.time.clone())
        // A call was not sent: it has no ticks.
        .when(
            bubble.from_me && !matches!(bubble.body, Body::Call { .. }),
            |meta| meta.child(delivery_mark(bubble.delivery, theme, cx)),
        )
}

/// What a text bubble holds above its time: a deleted note, a call, or its shared contacts or poll, attachment name and text.
fn body(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    shown: &Attachments,
    focus: &TextFocus,
    cx: &App,
) -> Div {
    let theme = shown.theme;
    match &bubble.body {
        Body::Deleted => div()
            .italic()
            .text_color(rgb(theme.muted))
            .child(cx.tr("This message was deleted")),
        Body::Call { video, details } => call_body(&bubble.id, *video, *details, view, theme, cx),
        Body::ViewOnce { kind, state } => view_once_body(bubble, *kind, *state, view, theme, cx),
        Body::Content {
            media, text, extra, ..
        } => div()
            .flex()
            .flex_col()
            .gap_0p5()
            .children(extra.as_ref().and_then(|extra| {
                render_extra(
                    &bubble.id,
                    extra,
                    bubble.poll.as_ref(),
                    bubble.delivery,
                    bubble.reply.sender.as_ref(),
                    shown,
                    view,
                    cx,
                )
            }))
            .children(media.map(|media| {
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(media))
            }))
            .map(|body| {
                let (shown, hits) = match text {
                    Some(text) => {
                        let (shown, hits) = rich_text(&bubble.id, text, view, focus, theme);
                        (Some(shown), hits)
                    }
                    None => (None, Vec::new()),
                };
                if focus.choosing {
                    body.children(shown)
                } else {
                    selectable(body.children(shown), hits, view)
                }
            }),
    }
}

fn shape(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    shown: &Attachments,
    focus: &TextFocus,
    cx: &App,
) -> Div {
    let theme = shown.theme;
    let meta = meta(bubble, shown, cx);
    let meta = match voice_shape(bubble, view, shown, focus, meta, cx) {
        Ok(voice) => return voice,
        Err(meta) => meta,
    };
    // Stickers and video notes go without a bubble, as on the phone.
    if let Some(sticker) = bubble.media.as_ref().filter(|media| {
        media.fetch.kind == ContentKind::Sticker
            || (media.fetch.kind == ContentKind::Video && media.fetch.media.round)
    }) {
        return sticker_bubble(
            bubble,
            sticker,
            meta,
            view,
            shown.download(sticker),
            shown.is_gone(sticker),
            shown
                .voice
                .playing
                .as_ref()
                .filter(|playing| playing.message_id == bubble.id),
            theme,
            cx,
        );
    }
    let picture = bubble
        .media
        .as_ref()
        .filter(|media| matches!(media.fetch.kind, ContentKind::Photo | ContentKind::Video));
    if let Some(media) = picture.filter(|_| !bubble.album.is_empty()) {
        return album_bubble(bubble, media, meta, view, focus, shown, cx);
    }
    if let Some(media) = picture {
        return picture_bubble(
            bubble,
            media,
            meta,
            view,
            focus,
            shown.download(media),
            shown.is_gone(media),
            cx,
        );
    }

    let body = body(bubble, view, shown, focus, cx);

    padded(bubble, view, theme, cx)
        .children(bubble.media.as_ref().map(|media| {
            let corners = Corners::all(px(PICTURE_CORNER));
            render_media(
                media,
                view,
                shown.download(media),
                shown.is_gone(media),
                corners,
                theme,
                cx,
            )
        }))
        .children(
            bubble
                .quote
                .as_ref()
                .map(|quote| jump_to_quoted(quote, view, theme, cx)),
        )
        .children(
            bubble
                .link
                .as_ref()
                .filter(|_| bubble.media.is_none())
                .map(|link| {
                    if link.youtube.is_some() {
                        link::youtube_card(&bubble.id, link, &shown.maps, theme)
                            .into_any_element()
                    } else {
                        link::link_card(&bubble.id, link, view, theme).into_any_element()
                    }
                }),
        )
        // Time sits beside short text and drops below text that fills the
        // bubble, as in WhatsApp. For right-to-left text the row runs
        // right to left, so the time sits on the left of the last line
        // instead; the bubble itself stays on the sender's side, set in
        // `render_bubble`, whatever the text's direction.
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap_x_2()
                .when(is_rtl(bubble), Styled::flex_row_reverse)
                // Without a max width the text keeps its unwrapped width and
                // overflows the bubble.
                .child(body.min_w_0().max_w_full())
                .child(
                    if is_rtl(bubble) {
                        meta.mr_auto()
                    } else {
                        meta.ml_auto()
                    }
                    .pb(px(1.0)),
                ),
        )
        .children(translation_line(
            &bubble.id,
            shown.translations.get(&*bubble.id),
            view,
            theme,
            cx,
        ))
        .children(buttons_under(bubble, view, theme))
}

/// The local note beside a file bubble (fix263): a small pill
/// under the bubble on its own side, wrapping to more lines
/// when long. Only this computer shows it; a click edits it.
fn local_note_pill(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Option<Stateful<Div>> {
    let note = bubble.local_note.clone()?;
    let (view, bubble) = (view.clone(), bubble.clone());
    Some(
        div()
            .id(SharedString::from(format!("local-note-{}", bubble.id)))
            .max_w(px(280.0))
            .flex()
            .items_start()
            .gap_1()
            .rounded(px(10.0))
            .bg(rgb(theme.raised))
            .border_1()
            .border_color(rgb(theme.line))
            .px(px(8.0))
            .py(px(3.0))
            .text_size(px(12.5))
            .text_color(rgb(theme.text))
            .cursor_pointer()
            .child(
                svg()
                    .path(Icon::Edit.path())
                    .size(px(13.0))
                    .flex_none()
                    .text_color(rgb(theme.accent)),
            )
            .child(div().min_w_0().line_clamp(2).child(note))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |view, cx| view.ask_to_note(&bubble, cx));
            }),
    )
}

/// [`frame`] with the room text needs around it.
fn padded(bubble: &Bubble, view: &WeakEntity<ConversationView>, theme: Theme, cx: &App) -> Div {
    frame(bubble, theme)
        .gap_1()
        .px(px(10.0))
        .pt(px(6.0))
        .pb(px(5.0))
        .children(author(bubble, view, theme, cx))
        .children(forwarded(bubble, theme, cx))
}

/// "Forwarded", or "Forwarded many times", as the phone marks them.
fn forwarded(bubble: &Bubble, theme: Theme, cx: &App) -> Option<Div> {
    let label = match bubble.forwarding? {
        Forwarding::Once => "Forwarded",
        Forwarding::Often => "Forwarded many times",
    };
    // A clear sign over the message, in its own line above the
    // content: a small pill, so it never merges with the sender's
    // name, a caption, or the time, and still reads on a sticker
    // with no bubble behind it.
    Some(
        div().flex().child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .rounded_full()
                .bg(rgb(theme.raised))
                .px(px(8.0))
                .py(px(2.0))
                .text_size(px(12.0))
                .italic()
                .text_color(rgb(theme.muted))
                .child(
                    svg()
                        .path(Icon::Forward.path())
                        .size(px(14.0))
                        .text_color(rgb(theme.muted)),
                )
                .child(cx.tr(label)),
        ),
    )
}

/// How round a bubble's corners are, as Zeus (the ZapFast fork) draws
/// its WhatsApp-style bubbles: a 10px radius, the tail corner square.
const BUBBLE_CORNER: f32 = 10.0;
/// How round the corner pointing at the sender is on a burst's first
/// bubble: square, where the tail leaves it.
const SHARP_CORNER: f32 = 0.0;
/// How far a burst's first bubble's tail reaches out from its side,
/// and down from its top, as Zeus draws it.
const TAIL_WIDTH: f32 = 8.0;
const TAIL_HEIGHT: f32 = 11.0;

/// The tail on a burst's first bubble: a wedge at its top corner
/// pointing at the sender, filled with the bubble's own colour so the
/// two read as one shape. It stands outside the bubble's box, in the
/// row's side room, and takes no layout space of its own.
fn tail(from_me: bool, fill: u32) -> Div {
    div()
        .absolute()
        .top(px(0.0))
        .when(from_me, |tail| tail.right(px(-TAIL_WIDTH)))
        .when(!from_me, |tail| tail.left(px(-TAIL_WIDTH)))
        .w(px(TAIL_WIDTH))
        .h(px(TAIL_HEIGHT))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let (x, y) = (bounds.origin.x, bounds.origin.y);
                    let inner = if from_me { x } else { x + px(TAIL_WIDTH) };
                    let tip = if from_me { x + px(TAIL_WIDTH) } else { x };
                    let mut wedge = PathBuilder::fill();
                    wedge.move_to(point(inner, y));
                    wedge.line_to(point(tip, y));
                    wedge.line_to(point(inner, y + px(TAIL_HEIGHT)));
                    wedge.close();
                    if let Ok(path) = wedge.build() {
                        window.paint_path(path, rgb(fill));
                    }
                },
            )
            .size_full(),
        )
}

/// The bubble's background and corners.
fn frame(bubble: &Bubble, theme: Theme) -> Div {
    let fill = if bubble.from_me {
        theme.outgoing
    } else {
        theme.incoming
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .rounded(px(BUBBLE_CORNER))
        .bg(rgb(fill))
        .when(bubble.starts_burst, |shape| {
            shape.child(tail(bubble.from_me, fill))
        })
        .map(|surface| theme.glass_low(surface))
        .text_size(px(14.5))
        .line_height(relative(1.4))
        .map(|shape| match (bubble.starts_burst, bubble.from_me) {
            // The corner nearest the sender stays sharp on a burst's first
            // bubble, pointing at who said it.
            (true, true) => shape.rounded_tr(px(SHARP_CORNER)),
            (true, false) => shape.rounded_tl(px(SHARP_CORNER)),
            _ => shape,
        })
}

/// Asks for `author`'s profile.
fn open_author(
    author: &Author,
    view: &WeakEntity<ConversationView>,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let request = ProfileRequested {
        chat: author.profile.clone(),
        seen_as: author.id.clone(),
        title: author.name.trim_start_matches("~ ").to_owned().into(),
        verified: false,
        notes: false,
    };
    let view = view.clone();
    move |_, _, cx| {
        cx.stop_propagation();
        let request = request.clone();
        let _ = view.update(cx, |_, cx| cx.emit(request));
    }
}

/// The quoted message's block; clicking it goes to the quoted message.
fn jump_to_quoted(
    quote: &QuotePreview,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Stateful<Div> {
    let (id, view) = (quote.id.clone(), view.clone());
    quoted(quote, theme, cx)
        .id(SharedString::from(format!("quote-{id}")))
        .cursor_pointer()
        .hover(|quote| quote.opacity(0.85))
        .active(|quote| quote.opacity(0.7))
        .on_mouse_down(MouseButton::Left, |event, _, cx| {
            if event.click_count >= 2 {
                cx.stop_propagation();
            }
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = view.update(cx, |view, cx| view.go_to_message(&id, cx));
        })
}

/// Who wrote a group message: their name in their color, and their
/// number on the right beside a chosen name. Their name opens their
/// profile.
fn author(
    bubble: &Bubble,
    view: &WeakEntity<ConversationView>,
    theme: Theme,
    cx: &App,
) -> Option<Div> {
    bubble.author.as_ref().map(|author| {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("author-{}", bubble.id)))
                    .cursor_pointer()
                    .hover(Styled::underline)
                    .on_mouse_down(MouseButton::Left, |event, _, cx| {
                        if event.click_count >= 2 {
                            cx.stop_propagation();
                        }
                    })
                    .on_click(open_author(author, view))
                    .child(name_and_phone(
                        author.name.clone(),
                        author.color.of(theme),
                        author.phone.clone(),
                        theme,
                    )),
            )
            .children(author.role.map(|role| {
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.muted))
                    .child(cx.tr(role))
            }))
    })
}

/// Where a sent message stands, as WhatsApp shows it: a clock while
/// sending, one check when sent, two when delivered, tinted once read.
fn delivery_mark(delivery: Delivery, theme: Theme, cx: &App) -> AnyElement {
    let (icon, color) = match delivery {
        Delivery::Failed => {
            return div()
                .flex()
                .items_center()
                .gap_1()
                .text_color(rgb(theme.alert))
                .child(
                    svg()
                        .path(Icon::Alert.path())
                        .size(px(13.0))
                        .text_color(rgb(theme.alert)),
                )
                .child(cx.tr("Not sent"))
                .into_any_element();
        }
        Delivery::Sending => (Icon::Clock, theme.muted),
        Delivery::Sent => (Icon::Check, theme.muted),
        Delivery::Delivered => (Icon::Checks, theme.muted),
        Delivery::Read => (Icon::Checks, theme.mint),
    };
    svg()
        .path(icon.path())
        .size(px(15.0))
        .text_color(rgb(color))
        .into_any_element()
}
