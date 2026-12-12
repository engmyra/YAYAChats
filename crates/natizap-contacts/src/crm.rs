//! Notes and follow-ups on a contact, in their profile: free-text
//! notes, colored tags, company/role/site, a follow-up date and a
//! "remind me if they do not reply in X days" timer. The panel only
//! shows and edits them; the app keeps them on this computer (the chat
//! list's book) and hands them over with
//! [`ProfilePanel::set_contact_notes`]. Nothing here syncs anywhere.

mod view;

use gpui::{AppContext as _, Context, Entity, EventEmitter, Window};
use natizap_ui::{DateTimePicker, TextInput};

use crate::panel::ProfilePanel;

/// A colored tag on a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactTag {
    /// What the tag says.
    pub name: String,
    /// A key of `natizap_ui::theme::LABEL_COLORS`.
    pub color: String,
}

/// Everything kept about one contact, as the app hands it over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactNotes {
    /// Free-text notes.
    pub notes: String,
    /// Colored tags.
    pub tags: Vec<ContactTag>,
    /// Where they work.
    pub company: String,
    /// What they do there.
    pub role: String,
    /// Their site, office or place.
    pub site: String,
    /// When to follow up, in Unix seconds, when a date was picked.
    pub follow_up_at: Option<i64>,
    /// Remind me when they have not replied this many days after my
    /// last outgoing message, when armed.
    pub no_reply_days: Option<u32>,
    /// My last outgoing message to them that natizap saw, in Unix
    /// seconds.
    pub last_outgoing_at: Option<i64>,
}

impl ContactNotes {
    /// Whether nothing at all is kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.trim().is_empty()
            && self.tags.is_empty()
            && self.company.trim().is_empty()
            && self.role.trim().is_empty()
            && self.site.trim().is_empty()
            && self.follow_up_at.is_none()
            && self.no_reply_days.is_none()
    }
}

/// The user saved this contact's notes and follow-up; the panel already
/// shows them, the app keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactNotesChanged(pub ContactNotes);

/// The user asked to export every contact's notes as CSV.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactNotesExportRequested;

impl EventEmitter<ContactNotesChanged> for ProfilePanel {}
impl EventEmitter<ContactNotesExportRequested> for ProfilePanel {}

/// The section's state: what is kept, and the form while it is edited.
#[derive(Debug, Default)]
pub(crate) struct CrmState {
    pub(crate) notes: Option<ContactNotes>,
    pub(crate) editing: Option<Editing>,
    /// The section shows at the top of the profile, as the chat
    /// header's tag button opened it, not under the other sections.
    pub(crate) at_top: bool,
}

/// The form being edited, with a field per line.
#[derive(Debug)]
pub(crate) struct Editing {
    pub(crate) notes: Entity<TextInput>,
    pub(crate) company: Entity<TextInput>,
    pub(crate) role: Entity<TextInput>,
    pub(crate) site: Entity<TextInput>,
    pub(crate) tag_name: Entity<TextInput>,
    pub(crate) tag_color: &'static str,
    pub(crate) tags: Vec<ContactTag>,
    pub(crate) follow_up_at: Option<i64>,
    pub(crate) picker: Option<Entity<DateTimePicker>>,
    /// The no-reply choice: days, or `None` for off. Custom days are
    /// read from `custom_days` on save when `custom` holds.
    pub(crate) no_reply: Option<u32>,
    pub(crate) custom: bool,
    pub(crate) custom_days: Entity<TextInput>,
}

impl ProfilePanel {
    /// Shows the notes and follow-up kept about this contact, on this
    /// computer only.
    pub fn set_contact_notes(&mut self, notes: Option<ContactNotes>, cx: &mut Context<Self>) {
        self.crm.notes = notes;
        cx.notify();
    }

    /// Opens on the notes and tags, ready to edit and at the top of
    /// the profile, as the chat header's tag button asks. A group
    /// keeps its own, under its JID, as a contact does; yourself
    /// keeps none, so nothing opens for your own chat.
    pub fn open_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.own {
            return;
        }
        self.crm.at_top = true;
        self.start_editing_notes(window, cx);
    }

    /// Opens the form on what is kept now.
    pub(crate) fn start_editing_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.crm.notes.clone().unwrap_or_default();
        let mut field =
            |placeholder: &'static str, text: &str, wrapping: bool, cx: &mut Context<Self>| {
                let input = cx.new(|cx| {
                    let input = TextInput::new(placeholder, cx);
                    if wrapping { input.wrapping() } else { input }
                });
                input.update(cx, |input, cx| input.set_text(text, window, cx));
                cx.observe(&input, |_, _, cx| cx.notify()).detach();
                input
            };
        let custom = kept
            .no_reply_days
            .is_some_and(|days| ![1, 3, 7].contains(&days));
        self.crm.editing = Some(Editing {
            notes: field("Notes", &kept.notes, true, cx),
            company: field("Company", &kept.company, false, cx),
            role: field("Role", &kept.role, false, cx),
            site: field("Site", &kept.site, false, cx),
            tag_name: field("New tag", "", false, cx),
            tag_color: natizap_ui::theme::LABEL_COLORS[0].0,
            tags: kept.tags,
            follow_up_at: kept.follow_up_at,
            picker: None,
            no_reply: kept.no_reply_days,
            custom,
            custom_days: field(
                "Days",
                &kept
                    .no_reply_days
                    .filter(|_| custom)
                    .map_or_else(String::new, |days| days.to_string()),
                false,
                cx,
            ),
        });
        cx.notify();
    }

    /// Saves the form as this contact's notes and tells the app.
    pub(crate) fn save_notes(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.crm.editing.take() else {
            return;
        };
        let text = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
        let no_reply_days = if editing.custom {
            text(&editing.custom_days)
                .parse::<u32>()
                .ok()
                .map(|days| days.clamp(1, 365))
        } else {
            editing.no_reply
        };
        let follow_up_at = editing
            .picker
            .as_ref()
            .and_then(|picker| picker.read(cx).timestamp())
            .or(editing.follow_up_at);
        let notes = ContactNotes {
            notes: text(&editing.notes),
            tags: editing.tags,
            company: text(&editing.company),
            role: text(&editing.role),
            site: text(&editing.site),
            follow_up_at,
            no_reply_days,
            last_outgoing_at: self
                .crm
                .notes
                .as_ref()
                .and_then(|kept| kept.last_outgoing_at),
        };
        self.crm.notes = (!notes.is_empty()).then(|| notes.clone());
        cx.emit(ContactNotesChanged(notes));
        cx.notify();
    }

    /// Adds the tag being written, in the color chosen.
    pub(crate) fn add_tag(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.crm.editing else {
            return;
        };
        let name = editing.tag_name.read(cx).text().trim().to_owned();
        if name.is_empty()
            || editing
                .tags
                .iter()
                .any(|tag| tag.name.eq_ignore_ascii_case(&name))
        {
            return;
        }
        let color = editing.tag_color.to_owned();
        editing.tags.push(ContactTag { name, color });
        // A fresh field for the next tag: clearing the old one would
        // need the window, which a button's click does not hand over
        // here.
        let input = cx.new(|cx| TextInput::new("New tag", cx));
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        if let Some(editing) = &mut self.crm.editing {
            editing.tag_name = input;
        }
        cx.notify();
    }
}
