//! Going to any chat by typing part of its name, from anywhere: the quick
//! switcher Ctrl+K opens.

use std::collections::{HashMap, HashSet};

use gpui::prelude::*;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    ScrollStrategy, SharedString, UniformListScrollHandle, Window, actions, div, px, rgb, svg,
    uniform_list,
};
use natizap_profiles::ProfilePictures;
use natizap_protocol::{ChatId, PersonName, WhatsAppLink, whatsapp_link};
use natizap_ui::text_input::{Down, Submit, Up};
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{BadgeTone, Icon, TextInput, Tr as _, avatar, badge, count_label, dialog, fill};

use crate::crm::CrmBook;
use crate::list::{ChatList, ChatRow};
use crate::picker::PickerDismissed;
use crate::view::ChatSelected;

actions!(
    chats,
    [
        /// Opens the quick switcher, to go to a chat by name.
        SwitchChat,
        /// Opens the quick switcher to start a chat with someone.
        NewChat
    ]
);

/// The user chose someone without a chat yet: a contact, or a number
/// typed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonChosen {
    /// Their address.
    pub address: ChatId,
    /// What to call them until the chat has a name of its own.
    pub title: SharedString,
}

/// The user chose a pasted WhatsApp link (`wa.me/…`,
/// `api.whatsapp.com/send?…`, `chat.whatsapp.com/…`, fix441): the
/// app opens that chat, joins that group, or says why the link
/// cannot be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsAppLinkChosen(pub WhatsAppLink);

/// What the row for a pasted WhatsApp `link` says, in the switcher
/// and over the chat list's search alike.
pub(crate) fn link_title(link: &WhatsAppLink, cx: &gpui::App) -> SharedString {
    match link {
        WhatsAppLink::Chat { address, .. } => fill(
            cx.tr("Chat with {number}"),
            &[(
                "number",
                &address
                    .phone_number()
                    .unwrap_or_else(|| address.as_str().to_owned()),
            )],
        )
        .into(),
        WhatsAppLink::Group { .. } => cx.tr("Join group from invite link").into(),
        WhatsAppLink::Invalid => cx.tr("That WhatsApp link is not valid").into(),
    }
}

/// The user chose to make a new group, from the row over the matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewGroupRequested;

/// How many contacts without a chat show at most: enough to find one by
/// name, few enough to stay quick.
const MOST_PEOPLE: usize = 50;

/// What the switcher offers: a chat, or someone to start one with.
#[derive(Debug, Clone)]
enum Choice {
    Link(WhatsAppLink),
    NewGroup,
    Chat(ChatRow),
    Person(PersonChosen),
}

const ROW_HEIGHT: f32 = 52.0;

/// A search field over every chat, archived ones too, best match first:
/// the arrows move through the matches, Enter opens one. Emits
/// [`ChatSelected`] or [`PickerDismissed`].
#[derive(Debug)]
pub struct ChatSwitcher {
    list: Entity<ChatList>,
    pictures: Entity<ProfilePictures>,
    search: Entity<TextInput>,
    /// The match Enter opens.
    lit: usize,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<ChatSelected> for ChatSwitcher {}
impl EventEmitter<PersonChosen> for ChatSwitcher {}
impl EventEmitter<NewGroupRequested> for ChatSwitcher {}
impl EventEmitter<WhatsAppLinkChosen> for ChatSwitcher {}
impl EventEmitter<PickerDismissed> for ChatSwitcher {}

impl Focusable for ChatSwitcher {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl ChatSwitcher {
    /// A switcher over `list`'s chats, taking the keyboard.
    pub fn new(
        list: Entity<ChatList>,
        pictures: Entity<ProfilePictures>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| TextInput::new("Search chats, contacts, a number or a WhatsApp link", cx));
        // Typing narrows the matches and lights the best one again.
        cx.observe(&search, |this, _, cx| {
            this.lit = 0;
            this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        window.focus(&search.focus_handle(cx), cx);
        Self {
            list,
            pictures,
            search,
            lit: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The chats matching what is typed, then the contacts without a
    /// chat, then the number typed, when it is one no chat has.
    fn matches(&self, cx: &gpui::App) -> Vec<Choice> {
        let list = self.list.read(cx);
        let query = self.search.read(cx).text();
        let chats = || {
            list.rows()
                .iter()
                .chain(list.archived().iter())
                .chain(list.snoozed().iter())
                .chain(list.locked().iter())
        };
        let known: HashSet<&ChatId> = chats().flat_map(|row| row.addresses.iter()).collect();
        // Making a group stands over the matches, as on the phone: with
        // nothing typed, and while what is typed still names it.
        let typed = query.trim().to_lowercase();
        let mut choices: Vec<Choice> = Vec::new();
        // A pasted WhatsApp link stands first, so Enter opens it
        // (fix441): a wa.me chat, a group invite, or the plain
        // word that the link is not valid.
        if let Some(link) = whatsapp_link(query) {
            choices.push(Choice::Link(link));
        }
        if typed.is_empty() || "new group".contains(&typed) {
            choices.push(Choice::NewGroup);
        }
        choices.extend(
            ranked(chats(), query, &list.crm.borrow())
                .into_iter()
                .map(Choice::Chat),
        );
        choices.extend(
            people(list.names(), &known, query, &list.crm.borrow())
                .into_iter()
                .map(Choice::Person),
        );
        if let Some(address) = typed_number(query).filter(|address| !known.contains(address)) {
            choices.push(Choice::Person(PersonChosen {
                title: format!(
                    "+{}",
                    address.as_str().split('@').next().unwrap_or_default()
                )
                .into(),
                address,
            }));
        }
        choices
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.matches(cx).len();
        if count == 0 {
            return;
        }
        self.lit = match down {
            true if self.lit + 1 < count => self.lit + 1,
            true => 0,
            false => self.lit.checked_sub(1).unwrap_or(count - 1),
        };
        self.scroll
            .scroll_to_item(self.lit, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.matches(cx).into_iter().nth(index) {
            Some(Choice::Link(link)) => cx.emit(WhatsAppLinkChosen(link)),
            Some(Choice::NewGroup) => cx.emit(NewGroupRequested),
            Some(Choice::Chat(row)) => cx.emit(ChatSelected(row)),
            Some(Choice::Person(person)) => cx.emit(person),
            None => {}
        }
    }
}

/// How to move through the switcher, under its matches.
fn hints(theme: natizap_ui::theme::Theme, cx: &gpui::App) -> gpui::Div {
    let hint = |keys: &'static str, what: &'static str| {
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .px_1p5()
                    .rounded_md()
                    .bg(rgb(theme.raised))
                    .text_color(rgb(theme.text))
                    .child(keys),
            )
            .child(cx.tr(what))
    };
    div()
        .flex_none()
        .flex()
        .gap_4()
        .px_4()
        .py_2p5()
        .border_t_1()
        .border_color(rgb(theme.line))
        .text_size(px(12.0))
        .text_color(rgb(theme.muted))
        .child(hint("↑↓", "to move"))
        .child(hint("Enter", "to open"))
        .child(hint("Esc", "to close"))
}

impl ChatSwitcher {
    /// The row offering `choice`, the `index`th match, lit when Enter
    /// would open it.
    fn choice_row(
        &mut self,
        choice: &Choice,
        index: usize,
        lit: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = *cx.theme();
        if let Choice::Link(link) = choice {
            return div()
                .id("switch-whatsapp-link")
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .cursor_pointer()
                .when(lit, |row| row.bg(rgb(theme.raised)))
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
                .child(
                    div()
                        .size(px(36.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(theme.accent))
                        .child(
                            svg()
                                .path(Icon::Link.path())
                                .size(px(20.0))
                                .text_color(rgb(theme.accent_ink)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.text))
                        .child(link_title(link, cx)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("WhatsApp link")),
                );
        }
        if matches!(choice, Choice::NewGroup) {
            return div()
                .id("switch-new-group")
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .cursor_pointer()
                .when(lit, |row| row.bg(rgb(theme.raised)))
                .hover(|row| row.bg(theme.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
                .child(
                    div()
                        .size(px(36.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(theme.accent))
                        .child(
                            svg()
                                .path(Icon::Community.path())
                                .size(px(20.0))
                                .text_color(rgb(theme.accent_ink)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.text))
                        .child(cx.tr("New group")),
                );
        }
        let (id, title, unread, new) = match choice {
            Choice::Link(_) => unreachable!("the link row is drawn above"),
            Choice::NewGroup => unreachable!("the new group row is drawn above"),
            Choice::Chat(row) => (row.id.clone(), row.title.clone(), row.unread, false),
            Choice::Person(person) => (person.address.clone(), person.title.clone(), 0, true),
        };
        // Found by the notes kept about them: the row says so
        // (fix458), with the field that answered.
        let note_label = {
            let query = self.search.read(cx).text().to_owned();
            let addresses: Vec<ChatId> = match choice {
                Choice::Chat(row) => row.addresses.to_vec(),
                Choice::Person(person) => vec![person.address.clone()],
                Choice::Link(_) | Choice::NewGroup => Vec::new(),
            };
            self.list
                .read(cx)
                .crm_search_hit(&addresses, &query)
                .map(|hit| hit.label)
        };
        let picture = self
            .pictures
            .update(cx, |pictures, cx| pictures.picture(&id, cx));
        div()
            .id(SharedString::from(format!("switch-{}", id.as_str())))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .cursor_pointer()
            .when(lit, |row| row.bg(rgb(theme.raised)))
            .hover(|row| row.bg(theme.hover))
            .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
            .child(avatar(id.as_str(), &title, picture, px(36.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.text))
                    .when(unread > 0, |title| title.font_weight(FontWeight::SEMIBOLD))
                    .child(title),
            )
            .when(unread > 0, |line| {
                line.child(badge(count_label(unread), BadgeTone::Accent, theme))
            })
            .children(note_label.map(|label| {
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.accent))
                    .child(cx.tr(label).to_owned())
            }))
            .when(new, |line| {
                line.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.muted))
                        .child(cx.tr("New chat")),
                )
            })
    }
}

/// The people in the address book whose saved name holds `query`, and who
/// have no chat yet (none of `known`'s addresses): names starting with it
/// first, then by name.
fn people(
    names: &HashMap<ChatId, PersonName>,
    known: &HashSet<&ChatId>,
    query: &str,
    notes: &CrmBook,
) -> Vec<PersonChosen> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    // A saved name may sit under the LID alone (its phone
    // pairing not learned yet): offer it rather than hide the
    // contact, but never twice when both addresses are known.
    let phone_named: HashSet<String> = names
        .iter()
        .filter(|(address, _)| address.phone_number().is_some())
        .filter_map(|(_, name)| name.saved.as_ref().map(|saved| saved.to_lowercase()))
        .collect();
    let mut people: Vec<(bool, PersonChosen)> = names
        .iter()
        .filter(|(address, name)| {
            !known.contains(address)
                && (address.phone_number().is_some()
                    || !name
                        .saved
                        .as_ref()
                        .is_some_and(|saved| phone_named.contains(&saved.to_lowercase())))
        })
        .filter_map(|(address, name)| {
            let saved = name.saved.as_deref()?;
            let lower = saved.to_lowercase();
            // The notes kept about them find them too (fix458).
            (lower.contains(&query)
                || notes.matches(std::slice::from_ref(address), &query))
            .then(|| {
                (
                    !lower.starts_with(&query),
                    PersonChosen {
                        address: address.clone(),
                        title: saved.to_owned().into(),
                    },
                )
            })
        })
        .collect();
    people.sort_by(|(later, a), (later_too, b)| (later, &a.title).cmp(&(later_too, &b.title)));
    people
        .into_iter()
        .take(MOST_PEOPLE)
        .map(|(_, person)| person)
        .collect()
}

/// The address of the number `query` spells, with its country code, as
/// `+55 11 98765-4321`: digits and the signs numbers are written with
/// only, 8 to 15 digits as phone numbers have.
fn typed_number(query: &str) -> Option<ChatId> {
    let query = query.trim();
    if !query
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        return None;
    }
    let digits: String = query.chars().filter(char::is_ascii_digit).collect();
    (8..=15)
        .contains(&digits.len())
        .then(|| ChatId::new(&format!("{digits}@s.whatsapp.net")))
}

/// The chats in `rows` matching `query`, those whose name starts with it
/// first, each part in the list's order.
fn ranked<'a>(
    rows: impl Iterator<Item = &'a ChatRow>,
    query: &str,
    notes: &CrmBook,
) -> Vec<ChatRow> {
    let query = query.trim().to_lowercase();
    let (mut starting, rest): (Vec<ChatRow>, Vec<ChatRow>) = rows
        // Name, number, or the notes kept about the chat (fix458).
        .filter(|row| row.matches(&query) || notes.matches(&row.addresses, &query))
        .cloned()
        .partition(|row| !query.is_empty() && row.title.to_lowercase().starts_with(&query));
    starting.extend(rest);
    starting
}

impl Render for ChatSwitcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let rows = self.matches(cx);
        let count = rows.len();
        let current = self.lit.min(count.saturating_sub(1));
        let list = uniform_list(
            "switcher-chats",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| this.choice_row(&rows[index], index, index == current, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();

        let panel = div()
            .id("chat-switcher")
            .w(px(480.0))
            .h(px(420.0))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgb(theme.panel))
            .map(|surface| theme.glass(surface))
            .occlude()
            .capture_action(cx.listener(|this, _: &Up, _, cx| this.step(false, cx)))
            .capture_action(cx.listener(|this, _: &Down, _, cx| this.step(true, cx)))
            .capture_action(cx.listener(move |this, _: &Submit, _, cx| this.open(current, cx)))
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PickerDismissed);
                }
            }))
            .child(
                div()
                    .m_3()
                    .px_4()
                    .py_2p5()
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
                    .pb_2()
                    .child(list),
            )
            .child(hints(theme, cx));
        let switcher = cx.weak_entity();
        dialog(
            window,
            panel,
            move |_, cx| {
                let _ = switcher.update(cx, |_, cx| cx.emit(PickerDismissed));
            },
            theme,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn row(title: &str) -> ChatRow {
        ChatRow {
            id: ChatId::new(&format!("{title}@g.us")),
            addresses: Arc::from([ChatId::new(&format!("{title}@g.us"))]),
            title: title.to_owned().into(),
            preview: None,
            said: None,
            preview_kind: None,
            looked_up: false,
            sent_at: None,
            preview_id: None,
            preview_from_me: false,
            preview_text: None,
            preview_author: None,
            preview_author_id: None,
            preview_deleted: false,
            preview_delivery: None,
            unread: 0,
            marked_unread: false,
            pinned: false,
            favorite: false,
            muted: false,
            mute: None,
            verified: false,
            business: false,
            disappearing: None,
            auto_download: None,
            snoozed_until: None,
            blurred: false,
            locked: false,
            archived: false,
        }
    }

    fn titles(rows: &[ChatRow], query: &str) -> Vec<String> {
        ranked(rows.iter(), query, &CrmBook::default())
            .iter()
            .map(|row| row.title.to_string())
            .collect()
    }

    #[test]
    fn names_starting_with_the_query_come_first() {
        let rows = [row("Família Silva"), row("Ana"), row("Silvana")];
        assert_eq!(titles(&rows, "silva"), ["Silvana", "Família Silva"]);
    }

    #[test]
    fn offers_contacts_without_a_chat_by_saved_name() {
        let person = |saved: Option<&str>| PersonName {
            saved: saved.map(str::to_owned),
            chosen: None,
            business: None,
            username: None,
        };
        let ana = ChatId::new("5511900000001@s.whatsapp.net");
        let anabel = ChatId::new("5511900000002@s.whatsapp.net");
        let names = HashMap::from([
            (ana.clone(), person(Some("Ana Souza"))),
            (anabel.clone(), person(Some("Mariana"))),
            (ChatId::new("5511900000003@s.whatsapp.net"), person(None)),
            (ChatId::new("123@lid"), person(Some("Ana Lid"))),
        ]);
        let titles = |known: &HashSet<&ChatId>| -> Vec<String> {
            people(&names, known, "ana", &CrmBook::default())
                .iter()
                .map(|person| person.title.to_string())
                .collect()
        };
        assert_eq!(titles(&HashSet::new()), ["Ana Lid", "Ana Souza", "Mariana"]);
        // Ana's phone chat is known, so she goes; the LID-only
        // Ana Lid is a different saved contact and stays.
        assert_eq!(titles(&HashSet::from([&ana])), ["Ana Lid", "Mariana"]);
    }

    #[test]
    fn a_typed_number_becomes_an_address() {
        assert_eq!(
            typed_number("+55 11 98765-4321"),
            Some(ChatId::new("5511987654321@s.whatsapp.net"))
        );
        assert_eq!(typed_number("1234"), None);
        assert_eq!(typed_number("Ana 1234567890"), None);
    }

    #[test]
    fn with_nothing_typed_keeps_the_list_order() {
        let rows = [row("Bruno"), row("Ana")];
        assert_eq!(titles(&rows, ""), ["Bruno", "Ana"]);
    }
}
