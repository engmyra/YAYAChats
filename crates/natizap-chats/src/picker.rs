//! Picking chats to send something to, e.g. a forwarded message, or
//! people to put in a group.

use gpui::Focusable as _;
use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FontWeight, SharedString, Window, div, px, rgb, svg,
    uniform_list,
};
use natizap_profiles::ProfilePictures;
use natizap_protocol::ChatId;
use natizap_ui::theme::{ActiveTheme as _, Theme};
use natizap_ui::{Button, ButtonSize, Icon, TextInput, Tr as _, avatar, dialog, fill};

use crate::list::{ChatList, ChatRow};

/// How many chats one forward may go to, as on the phone.
const MOST_CHOSEN: usize = 5;
const ROW_HEIGHT: f32 = 56.0;

/// The user chose these chats and pressed send: for people, by their
/// phone-number address when the list knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatsPicked {
    /// The chats chosen.
    pub chats: Vec<ChatId>,
    /// The caption as edited in the picker, when it offered one: empty
    /// removes the caption.
    pub caption: Option<String>,
    /// Text the user added to go with what is forwarded, when the
    /// picker offered it: empty or absent sends none.
    pub note: Option<String>,
}

/// What the picker chooses.
#[derive(Debug, Clone)]
enum Choosing {
    /// Up to [`MOST_CHOSEN`] chats of any kind, sent to.
    Chats,
    /// Any number of people, not groups, confirmed with a button saying
    /// `confirm`.
    People { confirm: SharedString },
}

/// The user backed out without choosing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickerDismissed;

/// A searchable list of chats to choose up to five of, or of people to
/// choose any number of, over the dimmed window. Emits [`ChatsPicked`] or
/// [`PickerDismissed`].
#[derive(Debug)]
pub struct ChatPicker {
    title: SharedString,
    choosing: Choosing,
    list: Entity<ChatList>,
    pictures: Entity<ProfilePictures>,
    search: Entity<TextInput>,
    /// The caption being edited, when forwarding media.
    caption: Option<Entity<TextInput>>,
    /// Text to send with a forward, when forwarding.
    note: Option<Entity<TextInput>>,
    chosen: Vec<ChatId>,
}

impl EventEmitter<ChatsPicked> for ChatPicker {}
impl EventEmitter<PickerDismissed> for ChatPicker {}

impl ChatPicker {
    /// A picker headed `title` over `list`'s chats.
    pub fn new(
        title: impl Into<SharedString>,
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(
            title.into(),
            Choosing::Chats,
            list,
            pictures,
            None,
            false,
            window,
            cx,
        )
    }

    /// A picker for forwarding, with the message's caption under the
    /// list to edit, remove or add before sending (`None` offers no
    /// caption), and a field for text to send with the forward.
    pub fn with_caption(
        title: impl Into<SharedString>,
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        caption: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(
            title.into(),
            Choosing::Chats,
            list,
            pictures,
            caption,
            true,
            window,
            cx,
        )
    }

    /// A picker headed `title` over the people among `list`'s chats, as
    /// many as wanted, confirmed with a button saying `confirm`.
    pub fn people(
        title: impl Into<SharedString>,
        confirm: impl Into<SharedString>,
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let choosing = Choosing::People {
            confirm: confirm.into(),
        };
        Self::build(
            title.into(),
            choosing,
            list,
            pictures,
            None,
            false,
            window,
            cx,
        )
    }

    fn build(
        title: SharedString,
        choosing: Choosing,
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        caption: Option<String>,
        with_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search", cx));
        let caption = caption.map(|text| {
            let input = cx.new(|cx| TextInput::new("Add a caption", cx).wrapping());
            if !text.is_empty() {
                input.update(cx, |input, cx| input.insert(&text, window, cx));
            }
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        });
        let note = with_note.then(|| {
            let input = cx.new(|cx| TextInput::new("Add a message", cx).wrapping());
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        });
        // Typing narrows the list.
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        window.focus(&search.focus_handle(cx), cx);
        Self {
            title,
            choosing,
            list,
            pictures,
            search,
            caption,
            note,
            chosen: Vec::new(),
        }
    }

    /// The chats that answer what was typed.
    fn matching(&self, cx: &Context<Self>) -> Vec<ChatRow> {
        let query = self.search.read(cx).text();
        self.list
            .read(cx)
            .rows()
            .iter()
            .filter(|row| row.matches(query))
            .filter(|row| match self.choosing {
                Choosing::Chats => true,
                Choosing::People { .. } => {
                    !row.id.is_group()
                        && row.id.is_conversation()
                        && row
                            .addresses
                            .iter()
                            .any(|address| address.phone_number().is_some())
                }
            })
            .cloned()
            .collect()
    }

    /// The most that may be chosen at once.
    fn most(&self) -> Option<usize> {
        match self.choosing {
            Choosing::Chats => Some(MOST_CHOSEN),
            Choosing::People { .. } => None,
        }
    }

    /// What the chosen chats are handed over as: people by their number.
    fn picked(&mut self, cx: &Context<Self>) -> ChatsPicked {
        let chosen = std::mem::take(&mut self.chosen);
        let caption = self
            .caption
            .as_ref()
            .map(|input| input.read(cx).text().to_owned());
        let note = self
            .note
            .as_ref()
            .map(|input| input.read(cx).text().trim().to_owned())
            .filter(|text| !text.is_empty());
        if matches!(self.choosing, Choosing::Chats) {
            return ChatsPicked {
                chats: chosen,
                caption,
                note,
            };
        }
        let rows = self.list.read(cx).rows();
        ChatsPicked {
            caption,
            note,
            chats: chosen
                .into_iter()
                .map(|chat| {
                    rows.iter()
                        .find(|row| row.id == chat)
                        .and_then(|row| {
                            row.addresses
                                .iter()
                                .find(|address| address.phone_number().is_some())
                                .cloned()
                        })
                        .unwrap_or(chat)
                })
                .collect(),
        }
    }

    fn toggle(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        if let Some(index) = self.chosen.iter().position(|chosen| chosen == chat) {
            self.chosen.remove(index);
        } else if self.most().is_none_or(|most| self.chosen.len() < most) {
            self.chosen.push(chat.clone());
        }
        cx.notify();
    }
}

impl Render for ChatPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let rows = self.matching(cx);
        let count = rows.len();
        let list = uniform_list(
            "picker-chats",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| {
                        let picture = this
                            .pictures
                            .update(cx, |pictures, cx| pictures.picture(&row.id, cx));
                        let checked = this.chosen.contains(&row.id);
                        let id = row.id.clone();
                        div()
                            .id(SharedString::from(row.id.as_str().to_owned()))
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|row| row.bg(rgb(theme.raised)))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx)))
                            .child(avatar(row.id.as_str(), &row.title, picture, px(40.0)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(rgb(theme.text))
                                    .child(row.title.clone()),
                            )
                            .child(check(checked, theme))
                    })
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();

        let panel = div()
            .id("chat-picker")
            .w(px(420.0))
            .h(px(560.0))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .on_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PickerDismissed);
                }
            }))
            .child(
                div()
                    .px_5()
                    .pt_5()
                    .pb_3()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .mx_4()
                    .mb_2()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(rgb(theme.raised))
                    .text_color(rgb(theme.text))
                    .child(self.search.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px_2()
                    .child(list),
            )
            .children(self.caption.as_ref().map(|caption| {
                div()
                    .mx_4()
                    .mb_2()
                    .px_4()
                    .py_2()
                    .rounded_xl()
                    .bg(rgb(theme.raised))
                    .text_color(rgb(theme.text))
                    .child(caption.clone())
            }))
            .children(self.note.as_ref().map(|note| {
                div()
                    .mx_4()
                    .mb_2()
                    .px_4()
                    .py_2()
                    .rounded_xl()
                    .bg(rgb(theme.raised))
                    .text_color(rgb(theme.text))
                    .child(note.clone())
            }))
            .child(self.footer(cx));
        let picker = cx.weak_entity();
        dialog(
            window,
            panel,
            move |_, cx| {
                let _ = picker.update(cx, |_, cx| cx.emit(PickerDismissed));
            },
            theme,
        )
    }
}

impl ChatPicker {
    /// How many are chosen, and send once there is one.
    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let chosen = self.chosen.len();
        let counted = match (self.most(), chosen) {
            (Some(most), 0) => fill(
                cx.tr("Choose up to {most} chats"),
                &[("most", &most.to_string())],
            ),
            (Some(most), _) => fill(
                cx.tr("{count} of {most} chosen"),
                &[("count", &chosen.to_string()), ("most", &most.to_string())],
            ),
            (None, 0) => cx.tr("Choose people").to_owned(),
            (None, _) => fill(cx.tr("{count} chosen"), &[("count", &chosen.to_string())]),
        };
        let confirm = match &self.choosing {
            Choosing::Chats => Button::new("picker-send")
                .icon(Icon::Send)
                .size(ButtonSize::Large)
                .round()
                .tooltip(cx.tr("Send")),
            Choosing::People { confirm } => Button::new("picker-confirm")
                .icon(Icon::Check)
                .label(confirm.clone()),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.muted))
                    .child(counted),
            )
            .when(chosen > 0, |footer| {
                footer.child(confirm.on_click(cx.listener(|this, _, _, cx| {
                    let picked = this.picked(cx);
                    cx.emit(picked);
                })))
            })
    }
}

/// A round check: filled in the accent when chosen.
fn check(checked: bool, theme: Theme) -> impl IntoElement {
    div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_2()
        .border_color(rgb(if checked { theme.accent } else { theme.muted }))
        .when(checked, |check| check.bg(rgb(theme.accent)))
        .when(checked, |check| {
            check.child(
                svg()
                    .path(Icon::Check.path())
                    .size(px(14.0))
                    .text_color(rgb(theme.accent_ink)),
            )
        })
}
