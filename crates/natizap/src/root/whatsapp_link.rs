//! A WhatsApp link pasted into search or the new-chat switcher
//! (fix441): `wa.me/<number>?text=…` and
//! `api.whatsapp.com/send?phone=…` open that chat with the text
//! ready in the composer, `chat.whatsapp.com/<code>` joins or
//! opens that group, and a broken link says so plainly instead of
//! searching for its own words.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, SharedString, Window};
use natizap_chats::{ChatListView, WhatsAppLinkChosen};
use natizap_protocol::WhatsAppLink;
use natizap_ui::{AlertDialog, ButtonVariant, Tr as _, fill};

use super::{Place, Root};

impl Root {
    /// Opens what a pasted WhatsApp link names, from the chat
    /// list's own search; the switcher hands its link here too.
    pub(super) fn follow_whatsapp_links(
        chat_list: &Entity<ChatListView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            chat_list,
            window,
            |root, _, chosen: &WhatsAppLinkChosen, window, cx| {
                root.open_whatsapp_link(chosen.0.clone(), window, cx);
            },
        )
        .detach();
    }

    /// Opens `link`: a person's chat (its text ready in the
    /// composer, never sent by itself), a group joined or already
    /// joined, or the plain word that the link is not valid.
    pub(super) fn open_whatsapp_link(
        &mut self,
        link: WhatsAppLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match link {
            WhatsAppLink::Chat { address, text } => {
                self.close_own_profile(cx);
                self.place = Place::Chats;
                // The text waits in the conversation before the
                // chat opens, so the draft swap on opening cannot
                // wipe it (fix441).
                if let Some(text) = text {
                    self.focused_view().update(cx, |conversation, cx| {
                        conversation.prefill(&address, text, window, cx);
                    });
                }
                let title = address
                    .phone_number()
                    .unwrap_or_else(|| address.as_str().to_owned());
                self.chat_with(&address, title.into(), cx);
                self.restore_focus(window, cx);
                cx.notify();
            }
            WhatsAppLink::Group { code } => self.join_group_link(code, cx),
            WhatsAppLink::Invalid => {
                self.link_notice = Some((
                    cx.tr("That WhatsApp link is not valid").into(),
                    cx.tr("Paste a whole link: wa.me/<number>, api.whatsapp.com/send?phone=<number>, or chat.whatsapp.com/<code> for a group. A wa.me/message/… business link cannot be opened here, because the number is not in the link.")
                        .into(),
                ));
                cx.notify();
            }
        }
    }

    /// Joins the group an invite link names, then opens it; a group
    /// wanting an admin's approval, or a refusal, is said plainly.
    /// The invite code itself is never logged.
    fn join_group_link(&mut self, code: String, cx: &mut Context<Self>) {
        if self.joining_group {
            return;
        }
        self.joining_group = true;
        self.link_notice = Some((
            cx.tr("Joining group…").into(),
            cx.tr("Asking WhatsApp to join the group this invite link names.")
                .into(),
        ));
        cx.notify();
        let joining = self.protocol.read(cx).join_group_by_invite(code, cx);
        cx.spawn(async move |root, cx| {
            let joined = joining.await;
            let _ = root.update(cx, |root, cx| {
                root.joining_group = false;
                match joined {
                    Ok(joined) if joined.pending_approval => {
                        tracing::info!("group invite link: approval requested");
                        root.link_notice = Some((
                            cx.tr("Request sent").into(),
                            cx.tr("This group needs an admin's approval. You will be in it once an admin approves the request.")
                                .into(),
                        ));
                    }
                    Ok(joined) => {
                        tracing::info!("group invite link: joined, opening the group");
                        root.link_notice = None;
                        root.close_own_profile(cx);
                        root.place = Place::Chats;
                        // The name WhatsApp told before the join
                        // seeds the list, as a group just made is
                        // seeded: its row may land unnamed first.
                        if let Some(name) = &joined.name {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
                            root.chats.read(cx).note_group_subject(
                                joined.group.clone(),
                                name.clone(),
                                now,
                            );
                        }
                        root.pictures
                            .update(cx, |pictures, cx| pictures.refresh(&joined.group, cx));
                        let title: SharedString = joined
                            .name
                            .map(Into::into)
                            .unwrap_or_else(|| cx.tr("Group").into());
                        root.chat_with(&joined.group, title, cx);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "group invite link: join refused");
                        root.link_notice = Some((
                            cx.tr("Could not join that group").into(),
                            fill(
                                cx.tr("WhatsApp would not join it: {error}. The invite link may have been reset or may no longer work."),
                                &[("error", &error.to_string())],
                            )
                            .into(),
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What a pasted WhatsApp link has to say, while it stands:
    /// joining, a request sent, a refusal, or a broken link.
    pub(super) fn whatsapp_link_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, description) = self.link_notice.clone()?;
        let view = cx.weak_entity();
        let dismissing = view.clone();
        Some(
            AlertDialog::new(title, move |_, cx| {
                let _ = dismissing.update(cx, |root, cx| {
                    root.link_notice = None;
                    cx.notify();
                });
            })
            .over()
            .description(description)
            .action(cx.tr("OK"), ButtonVariant::Primary, move |_, cx| {
                let _ = view.update(cx, |root, cx| {
                    root.link_notice = None;
                    cx.notify();
                });
            })
            .into_any_element(),
        )
    }
}
