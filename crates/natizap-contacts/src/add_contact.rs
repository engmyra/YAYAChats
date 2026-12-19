//! Add to contacts, in a person's profile: name them, save the name
//! on this computer, and ask WhatsApp to put them in the phone's
//! address book too. The panel only shows the form and says how the
//! save went; the app keeps the name and sends the sync (see
//! [`ContactSaveRequested`]).

use gpui::prelude::*;
use gpui::{Context, Div, Entity, EventEmitter, SharedString, Window, div, px, rgb};
use natizap_protocol::ChatId;
use natizap_ui::theme::ActiveTheme as _;
use natizap_ui::{Button, ButtonSize, ButtonVariant, Icon, TextInput, Tr as _};

use crate::panel::ProfilePanel;

/// The user saved this person's contact name; the app keeps it on
/// this computer and syncs it to the phone's address book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactSaveRequested {
    /// Every address the person goes by.
    pub addresses: Vec<ChatId>,
    /// The name to save them under.
    pub name: String,
}

impl EventEmitter<ContactSaveRequested> for ProfilePanel {}

/// The section's state: the form while it is open, and how the last
/// save went.
#[derive(Debug, Default)]
pub(crate) struct AddContactState {
    pub(crate) editing: Option<Entity<TextInput>>,
    pub(crate) saving: bool,
    pub(crate) result: Option<SharedString>,
}

impl ProfilePanel {
    /// Opens the Add to contacts form, as the chat list's menu asks.
    /// A group and yourself are not contacts, so nothing opens.
    pub fn open_add_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.own || self.chat.is_group() {
            return;
        }
        self.start_adding_contact(window, cx);
    }

    /// Says how the save went, and heads the profile with the saved
    /// name at once.
    pub fn set_contact_save_result(
        &mut self,
        name: String,
        result: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.title = name.into();
        self.add_contact.saving = false;
        self.add_contact.result = Some(result);
        cx.notify();
    }

    /// The name already saved for this person, when one is.
    fn saved_contact_name(&self) -> Option<String> {
        [&self.chat, &self.seen_as]
            .into_iter()
            .find_map(|address| self.names.get(address)?.saved.clone())
            .filter(|name| !name.trim().is_empty())
    }

    fn start_adding_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Start from the saved name, else the name they chose, else
        // the title when it is a name and not a number or a raw
        // address: the user edits, not retypes.
        let chosen = [&self.chat, &self.seen_as]
            .into_iter()
            .find_map(|address| self.names.get(address)?.chosen.clone());
        let title = self.title.to_string();
        let raw = title.trim().is_empty()
            || title == "Unknown contact"
            || title == self.chat.as_str()
            || title == self.seen_as.as_str()
            || self.chat.phone_number().as_deref() == Some(title.as_str())
            || self.seen_as.phone_number().as_deref() == Some(title.as_str());
        let start = self
            .saved_contact_name()
            .or(chosen)
            .or_else(|| (!raw).then_some(title))
            .unwrap_or_default();
        let input = cx.new(|cx| TextInput::new("Contact name", cx));
        input.update(cx, |input, cx| input.set_text(&start, window, cx));
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        self.add_contact.editing = Some(input);
        self.add_contact.result = None;
        cx.notify();
    }

    fn save_contact(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.add_contact.editing else {
            return;
        };
        let name = input.read(cx).text().trim().to_owned();
        if name.is_empty() || self.add_contact.saving {
            return;
        }
        self.add_contact.saving = true;
        self.add_contact.editing = None;
        self.add_contact.result = Some(cx.tr("Saving contact…").to_owned().into());
        cx.emit(ContactSaveRequested {
            addresses: vec![self.chat.clone(), self.seen_as.clone()],
            name,
        });
        cx.notify();
    }

    /// Add to contacts, or edit the saved name, with how the last
    /// save went. `None` for a group or for yourself.
    pub(crate) fn add_contact_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.own || self.chat.is_group() {
            return None;
        }
        let theme = *cx.theme();
        let saved = self.saved_contact_name();
        let mut section = div().w_full().flex().flex_col().items_center().gap_2();
        if let Some(input) = &self.add_contact.editing {
            let number = self
                .chat
                .phone_number()
                .or_else(|| self.seen_as.phone_number());
            section = section
                .child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(theme.raised))
                        .child(input.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.muted))
                        .child(match number {
                            Some(number) => number,
                            None => cx
                                .tr("WhatsApp has not shared their phone number yet.")
                                .to_owned(),
                        }),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .w_full()
                        .child(
                            Button::new("cancel-add-contact")
                                .label(cx.tr("Cancel"))
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(|panel, _, _, cx| {
                                    panel.add_contact.editing = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("save-contact")
                                .icon(Icon::Check)
                                .label(cx.tr("Save contact"))
                                .size(ButtonSize::Small)
                                .on_click(cx.listener(|panel, _, _, cx| panel.save_contact(cx))),
                        ),
                );
        } else {
            section = section.child(
                Button::new("add-to-contacts")
                    .icon(if saved.is_some() {
                        Icon::Edit
                    } else {
                        Icon::Plus
                    })
                    .label(cx.tr(if saved.is_some() {
                        "Edit contact name"
                    } else {
                        "Add to contacts"
                    }))
                    .variant(ButtonVariant::Secondary)
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.start_adding_contact(window, cx);
                    })),
            );
        }
        if let Some(result) = &self.add_contact.result {
            section = section.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(theme.muted))
                    .text_center()
                    .child(result.clone()),
            );
        }
        Some(section)
    }
}
