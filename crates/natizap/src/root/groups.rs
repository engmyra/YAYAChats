//! Making groups and adding people to them: the chats' picker chooses the
//! people, the groups' form names a new group, and the profile adds them.

use gpui::prelude::*;
use gpui::{Context, Entity, Window};
use natizap_chats::{ChatPicker, ChatsPicked, PickerDismissed};
use natizap_contacts::{MembersAddRequested, ProfilePanel};
use natizap_groups::{GroupCreated, NewGroupDismissed, NewGroupForm};
use natizap_protocol::ChatId;
use natizap_ui::Tr as _;

use super::Root;

impl Root {
    /// Asks who to put in a new group, then its name, and opens its chat
    /// once it is made.
    pub(super) fn start_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (chats, pictures) = (self.chats.clone(), self.pictures.clone());
        let picker = cx.new(|cx| {
            ChatPicker::people(
                cx.tr("New group"),
                cx.tr("Next"),
                chats,
                pictures,
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &picker,
            window,
            |root, _, picked: &ChatsPicked, window, cx| {
                let people = &picked.chats;
                root.picker = None;
                root.name_group(people.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
            root.picker = None;
            cx.notify();
        })
        .detach();
        self.picker = Some(picker);
        cx.notify();
    }

    fn name_group(&mut self, people: Vec<ChatId>, window: &mut Window, cx: &mut Context<Self>) {
        let protocol = self.protocol.clone();
        let form = cx.new(|cx| NewGroupForm::new(protocol, people, window, cx));
        cx.subscribe(&form, |root, _, created: &GroupCreated, cx| {
            root.new_group = None;
            let created = created.clone();
            // A group just made has no history sync to name it, and
            // its creation stub may already have made an unnamed
            // row: seed the subject into the list now, and fetch
            // its picture afresh (a look before the picture was set,
            // or before the group existed, is cached as missing).
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
            root.chats.read(cx).note_group_subject(
                created.group.clone(),
                created.name.to_string(),
                now,
            );
            root.pictures
                .update(cx, |pictures, cx| pictures.refresh(&created.group, cx));
            root.chat_with(&created.group, created.name.clone(), cx);
            root.messages.update(cx, |log, cx| {
                log.seed_new_group(&created.group, &created.name, &created.members, cx);
            });
        })
        .detach();
        cx.subscribe(&form, |root, _, _: &NewGroupDismissed, cx| {
            root.new_group = None;
            cx.notify();
        })
        .detach();
        self.new_group = Some(form);
        cx.notify();
    }

    /// Answers the profile's request to add people to its group with the
    /// chats' picker, handing the people chosen back to it.
    pub(super) fn add_members_through_picker(
        panel: &Entity<ProfilePanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            panel,
            window,
            |root, panel, _: &MembersAddRequested, window, cx| {
                let (chats, pictures) = (root.chats.clone(), root.pictures.clone());
                let picker = cx.new(|cx| {
                    ChatPicker::people(
                        cx.tr("Add members"),
                        cx.tr("Add"),
                        chats,
                        pictures,
                        window,
                        cx,
                    )
                });
                let panel = panel.clone();
                cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                    let people = &picked.chats;
                    root.picker = None;
                    panel.update(cx, |panel, cx| panel.add_members(people, cx));
                    cx.notify();
                })
                .detach();
                cx.subscribe(&picker, |root, _, _: &PickerDismissed, cx| {
                    root.picker = None;
                    cx.notify();
                })
                .detach();
                root.picker = Some(picker);
                cx.notify();
            },
        )
        .detach();
    }
}
