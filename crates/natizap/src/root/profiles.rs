//! Profiles beside the conversation, and the chats they lead to.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, Entity, SharedString, Window};
use natizap_chats::{ChatPicker, ChatsPicked, CrmEntry, CrmTag, PickerDismissed};
use natizap_contacts::{
    BubbleToggled, BusinessNamed, ChatSettings, ChatSummary, ChatWanted, ContactNotes,
    ContactNotesChanged, ContactNotesExportRequested, ContactSaveRequested, ContactTag,
    DisappearingChosen, FavouriteToggled, GroupLinkForwardRequested, GroupRenamed,
    HistoryShareRequested, InviteLinkSendRequested, MediaRequested, MuteToggled, PersonOpened,
    ProfileClosed, ProfilePanel, StarredRequested, Tile, TileOpened,
};
use natizap_messages::{ConversationView, HeaderNotes, HeaderTag, OpenChat, ProfileRequested};
use natizap_protocol::{ActionError, ChatId};
use natizap_ui::Tr as _;

use super::Root;

impl Root {
    /// Shows a profile beside the conversation when the conversation asks:
    /// the chat's from its header, or a group member's from their message.
    pub(super) fn open_profiles(
        conversation: &Entity<ConversationView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            conversation,
            window,
            |root, _, request: &ProfileRequested, window, cx| {
                let request = request.clone();
                root.show_profile(
                    &request.chat,
                    &request.seen_as,
                    request.title,
                    request.verified,
                    request.notes,
                    window,
                    cx,
                );
            },
        )
        .detach();
    }

    /// Shows `chat`'s profile beside the conversation, named `title` until
    /// it loads, opened on its notes and tags when `notes` asks.
    #[expect(
        clippy::too_many_arguments,
        reason = "the profile's whole face, handed over in one place"
    )]
    pub(super) fn show_profile(
        &mut self,
        chat: &ChatId,
        seen_as: &ChatId,
        title: SharedString,
        verified: bool,
        notes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (protocol, pictures) = (self.protocol.clone(), self.pictures.clone());
        let panel = cx.new(|cx| {
            ProfilePanel::new(
                &protocol,
                &pictures,
                chat.clone(),
                seen_as.clone(),
                title.clone(),
                verified,
                cx,
            )
        });
        cx.subscribe_in(&panel, window, |root, _, _: &ProfileClosed, window, cx| {
            root.close_profile(cx);
            window.refresh();
        })
        .detach();
        cx.subscribe_in(
            &panel,
            window,
            |root, _, opened: &PersonOpened, window, cx| {
                let opened = opened.clone();
                root.show_profile(
                    &opened.chat,
                    &opened.seen_as,
                    opened.title,
                    false,
                    false,
                    window,
                    cx,
                );
            },
        )
        .detach();
        Self::add_members_through_picker(&panel, window, cx);
        // A rename made here shows at once: the list, the header and
        // the tab say the new name without the chat being reopened.
        cx.subscribe(&panel, |root, _, renamed: &GroupRenamed, cx| {
            let (chat, name) = (renamed.chat.clone(), renamed.name.clone());
            let before = root
                .chats
                .read(cx)
                .titles()
                .get(&chat)
                .map(|title| title.to_string());
            root.chats.update(cx, |chats, cx| {
                chats.note_group_renamed(chat.clone(), name.clone())
            });
            root.messages
                .update(cx, |messages, cx| messages.renamed(&chat, &name, cx));
            let Some(me) = root.protocol.read(cx).me().map(|me| me.phone) else {
                return;
            };
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
            let notice = natizap_protocol::GroupNotice {
                chat: chat.clone(),
                id: format!("renamed-{at}"),
                at,
                kind: natizap_protocol::NoticeKind::Subject,
                actor: Some(me),
                actor_name: None,
                people: Vec::new(),
                old: None,
                new: Some(name),
                setting: None,
            };
            root.messages
                .update(cx, |messages, cx| messages.note(notice, before, cx));
        })
        .detach();
        cx.subscribe(&panel, |root, _, wanted: &ChatWanted, cx| {
            root.chat_with(&wanted.chat, wanted.title.clone(), cx);
        })
        .detach();
        // A verified business name the profile fetch learned is
        // filed under both addresses, so the person's group
        // bubbles, exports and agent reads name them too, not
        // only this panel.
        cx.subscribe(&panel, |root, _, named: &BusinessNamed, cx| {
            let (addresses, name, verified) =
                (named.addresses.clone(), named.name.clone(), named.verified);
            root.chats.update(cx, |chats, _cx| {
                chats.note_business_name(&addresses, name, verified)
            });
        })
        .detach();
        let names = Arc::clone(self.chats.read(cx).names());
        panel.update(cx, |panel, cx| panel.set_names(names, cx));
        // The groups shared with this person, by every address they go
        // by; locked groups stay hidden.
        let (addresses, hidden) = {
            let chats = self.chats.read(cx);
            let mut wanted = std::collections::HashSet::from([chat.clone(), seen_as.clone()]);
            wanted = chats.addresses_of(&wanted);
            (wanted, chats.locked_addresses())
        };
        let groups = self.groups_in_common.clone();
        panel.update(cx, |panel, cx| {
            panel.list_groups_in_common(&groups, addresses, hidden, cx)
        });
        self.fill_profile(&panel, chat, seen_as, title, window, cx);
        if notes {
            panel.update(cx, |panel, cx| panel.open_notes(window, cx));
        }
        self.profile = Some(panel);
        self.show_upcoming(cx);
        cx.notify();
    }

    /// Tells every pane's conversation what its header shows of the
    /// contact's notes: their tags and whether anything is kept, read
    /// from the chat list's book. Told on every draw, as the blur is:
    /// a chat opening or notes saved in the profile land here without
    /// another wire. A group, a channel and your own chat keep no
    /// notes, so their headers show no tag button.
    pub(super) fn tell_header_notes(&self, cx: &mut Context<Self>) {
        for (pane, view) in self.numbered_pane_views() {
            let notes = self
                .messages
                .read(cx)
                .open_chat(pane)
                .filter(|chat| {
                    (chat.id.is_conversation() || chat.id.is_group())
                        && !self.protocol.read(cx).is_own(&chat.id)
                })
                .map(|chat| {
                    let entry = self.chats.read(cx).crm_entry(&chat.addresses);
                    HeaderNotes {
                        kept: entry.as_ref().is_some_and(|entry| !entry.is_empty()),
                        tags: entry
                            .map(|entry| {
                                entry
                                    .tags
                                    .into_iter()
                                    .map(|tag| HeaderTag {
                                        name: tag.name,
                                        color: tag.color,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    }
                });
            view.update(cx, |view, cx| view.set_header_notes(notes, cx));
        }
    }

    /// Keeps the open profile's star in step with the status
    /// saver's favourites, told on every draw as the header notes
    /// are: starring the person in Status lands here without
    /// another wire.
    pub(super) fn tell_profile_favourite(&self, cx: &mut Context<Self>) {
        let Some(panel) = self.profile.clone() else {
            return;
        };
        let favourite = panel
            .read(cx)
            .addresses()
            .iter()
            .any(|address| self.status.read(cx).is_favourite(address));
        panel.update(cx, |panel, cx| panel.set_favourite(favourite, cx));
    }

    /// Keeps the open profile's bubble switch in step with the
    /// notifier's kept choice, told on every draw as the star
    /// is: the settings file may land after the profile opens.
    pub(super) fn tell_profile_bubble(&self, cx: &mut Context<Self>) {
        let Some(panel) = self.profile.clone() else {
            return;
        };
        let bubble = self.notifier.read(cx).bubbles(&panel.read(cx).addresses());
        panel.update(cx, |panel, cx| panel.set_bubble(bubble, cx));
    }

    /// Opens the chat with `address`, even one not in the list yet, named
    /// `title` until it has messages.
    pub(super) fn chat_with(
        &mut self,
        address: &ChatId,
        title: SharedString,
        cx: &mut Context<Self>,
    ) {
        // Every shelf, not only the list and the archive: a saved
        // person whose chat sits snoozed or locked was missed
        // here and opened as a stranger with no row, no tab and
        // nothing lit in the left panel.
        let (row, saved_title) = {
            let chats = self.chats.read(cx);
            let row = chats
                .rows()
                .iter()
                .chain(chats.archived().iter())
                .chain(chats.snoozed().iter())
                .chain(chats.locked().iter())
                .find(|row| row.id == *address || row.addresses.contains(address))
                .cloned();
            // The saved name, wherever it arrived: titles carry it
            // even for a person with no chat row yet.
            let saved_title = chats.titles().get(address).cloned();
            (row, saved_title)
        };
        // A raw address handed over as the title (a LID, a bare
        // number, unknown) never beats the saved name.
        let raw = |name: &str| {
            name.trim().is_empty()
                || name == "Unknown contact"
                || name == address.as_str()
                || address.phone_number().as_deref() == Some(name)
        };
        let title = match saved_title {
            Some(saved) if raw(&title) && !raw(&saved) => saved,
            _ => title,
        };
        if let Some(mut row) = row {
            if row.locked {
                if self.chat_only.as_ref().is_some_and(|only| *only != row.id) {
                    return;
                }
                // Through the list's own pick, so a locked chat
                // still shut asks for the password instead of
                // opening here; unlocked, it is selected and
                // opens as any picked row does, tab and all.
                self.drop_profile(cx);
                self.chat_list.update(cx, |list, cx| list.pick(row, cx));
                cx.notify();
                return;
            }
            self.history.visit(address.clone());
            // A group just made may already have a row, made by its
            // creation stub before its subject was seeded: the name
            // handed over is the subject, the row's is not yet. A
            // person row still raw under its LID likewise takes
            // the saved name the caller or titles handed over.
            if (address.is_group() && matches!(row.title.as_ref(), "Unknown contact" | "Group")
                || raw(&row.title))
                && !title.trim().is_empty()
                && !raw(&title)
            {
                row.title = title;
            }
            self.open_chat(&row, cx);
        } else {
            // No row yet (a saved contact whose pairing has not
            // met their chat, or none exists): still through
            // `show_chat`, as a row's chat goes, so a tab appears
            // in the pane, the book marks it open, and the list
            // lights it once its row lands. Opening the messages
            // directly left no tab at all.
            if self
                .chat_only
                .as_ref()
                .is_some_and(|only| *only != *address)
            {
                return;
            }
            self.history.visit(address.clone());
            self.drop_profile(cx);
            self.arrangement.drawer = false;
            self.place = super::Place::Chats;
            // A raw title reaching here has no saved name behind
            // it (one would have replaced it above): never head
            // the chat, or its tab, with the bare address. Name it
            // as the list would: a group "Group", a person with
            // only a LID "Unknown contact"; a person with a number
            // keeps the number the caller handed over.
            let title = if raw(&title) {
                if address.is_group() {
                    "Group".into()
                } else if let Some(number) = address.phone_number() {
                    if title.trim().is_empty() || title.as_ref() == address.as_str() {
                        number.into()
                    } else {
                        title
                    }
                } else {
                    "Unknown contact".into()
                }
            } else {
                title
            };
            let chat = OpenChat {
                id: address.clone(),
                verified: false,
                addresses: vec![address.clone()],
                title,
                unread: 0,
                muted: false,
                locked: false,
                last_at: None,
                last_id: None,
                last_from_me: false,
                last_kind: None,
                last_text: None,
                last_author: None,
                last_author_id: None,
                last_deleted: false,
            };
            self.show_chat(chat, cx);
        }
        cx.notify();
    }

    /// Gives the profile of `chat` what the other features know of it: its
    /// media and starred messages, which open in the conversation, and its
    /// notifications and disappearing messages, which it can change.
    fn fill_profile(
        &self,
        panel: &Entity<ProfilePanel>,
        chat: &ChatId,
        seen_as: &ChatId,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Notes and follow-ups kept on this computer, even for someone
        // with no chat in the list yet, such as a group member.
        {
            let notes = self
                .chats
                .read(cx)
                .crm_entry(&[chat.clone(), seen_as.clone()])
                .map(contact_notes);
            panel.update(cx, |panel, cx| panel.set_contact_notes(notes, cx));
            let kept_under = chat.clone();
            cx.subscribe(panel, move |root, _, changed: &ContactNotesChanged, cx| {
                let entry = crm_entry(&changed.0);
                root.chats.update(cx, |chats, cx| {
                    chats.save_crm(&kept_under, entry);
                    cx.notify();
                });
                root.chat_list.update(cx, |_, cx| cx.notify());
            })
            .detach();
            cx.subscribe(panel, |root, _, _: &ContactNotesExportRequested, cx| {
                root.chats.update(cx, |chats, cx| chats.export_crm_csv(cx));
            })
            .detach();
        }
        // Add to contacts: the name is kept here at once, then
        // WhatsApp is asked to put them in the phone's address
        // book. How the sync went is said in the profile plainly;
        // the log carries no name or number.
        {
            let shown = panel.clone();
            cx.subscribe(panel, move |root, _, request: &ContactSaveRequested, cx| {
                let (addresses, name) = (request.addresses.clone(), request.name.clone());
                root.chats
                    .read(cx)
                    .save_contact_name(&addresses, name.clone());
                let syncing = root.protocol.read(cx).save_contact(&addresses, name.clone(), cx);
                let shown = shown.clone();
                cx.spawn(async move |_, cx| {
                    let result = match syncing.await {
                        Ok(()) => {
                            natizap_ui::log_note(
                                "contact save: local=true phone_sync=ok",
                            );
                            cx.update(|cx| {
                                cx.tr("Saved to contacts and synced to your phone.")
                                    .to_owned()
                            })
                        }
                        Err(error) => {
                            natizap_ui::log_note(
                                "contact save: local=true phone_sync=failed",
                            );
                            let text = match &error {
                                ActionError::Rejected(said)
                                    if said.contains("has not shared") =>
                                {
                                    "Saved here. WhatsApp has not shared their phone number, so it could not be synced to your phone yet."
                                }
                                _ => {
                                    "Saved here, but not synced to your phone: check the connection and save again."
                                }
                            };
                            cx.update(|cx| cx.tr(text).to_owned())
                        }
                    };
                    let _ = shown.update(cx, |panel, cx| {
                        panel.set_contact_save_result(name, result.into(), cx);
                    });
                })
                .detach();
            })
            .detach();
        }
        // The star in contact info is the status saver's
        // favourite: shown from that store, and written back to
        // it, under either address the person goes by. This is
        // not the phone's Favorites list, which stays the
        // phone's to change.
        {
            let addresses = [chat.clone(), seen_as.clone()];
            let favourite = addresses
                .iter()
                .any(|address| self.status.read(cx).is_favourite(address));
            panel.update(cx, |panel, cx| panel.set_favourite(favourite, cx));
            cx.subscribe(panel, move |root, _, FavouriteToggled(on), cx| {
                let on = *on;
                root.status.update(cx, |book, cx| {
                    book.set_favourite(&addresses[0], on, cx);
                    if !on {
                        // Un-starring takes them out under the
                        // other address too, whichever they were
                        // added by.
                        book.set_favourite(&addresses[1], false, cx);
                    }
                });
            })
            .detach();
        }
        // Bubble new messages: shown from the notifier's kept
        // choice, and written back to it under either address
        // the chat goes by, for a group as for a person and
        // whether or not the chat has a row in the list yet.
        {
            let addresses = [chat.clone(), seen_as.clone()];
            let bubble = self.notifier.read(cx).bubbles(&addresses);
            panel.update(cx, |panel, cx| panel.set_bubble(bubble, cx));
            let kept_under = chat.clone();
            cx.subscribe(panel, move |root, _, BubbleToggled(on), cx| {
                let on = *on;
                root.notifier.update(cx, |notifier, cx| {
                    notifier.set_bubble(&kept_under, &addresses, on, cx);
                });
            })
            .detach();
        }
        let Some(row) = self
            .chats
            .read(cx)
            .rows()
            .iter()
            .find(|row| row.addresses.contains(chat))
            .cloned()
        else {
            return;
        };
        if chat.is_group() {
            // Who last wrote, from the history on this computer, for
            // the group tools' inactive members.
            let reading = self
                .messages
                .read(cx)
                .last_active(row.addresses.to_vec(), cx);
            let shown = panel.clone();
            cx.spawn(async move |_, cx| {
                let last_active = reading.await;
                shown.update(cx, |panel, cx| panel.set_last_active(last_active, cx));
            })
            .detach();
            // Sharing recent messages with a member who joined
            // lately: the panel asks, the history here supplies the
            // words, WhatsApp decides who may receive them.
            let (addresses, group) = (row.addresses.to_vec(), chat.clone());
            cx.subscribe(
                panel,
                move |root, panel, request: &HistoryShareRequested, cx| {
                    let request = request.clone();
                    let reading = root.messages.read(cx).recent_text_history(
                        addresses.clone(),
                        request.count,
                        cx,
                    );
                    let (protocol, group, shown) =
                        (root.protocol.clone(), group.clone(), panel.clone());
                    cx.spawn(async move |_, cx| {
                        let messages = reading.await;
                        let sharing = cx.update(|cx| {
                            protocol.read(cx).share_recent_history(
                                &group,
                                &request.member,
                                messages,
                                cx,
                            )
                        });
                        let result = sharing.await;
                        let _ = shown.update(cx, |panel, cx| panel.history_share_done(result, cx));
                    })
                    .detach();
                },
            )
            .detach();
            // Invite link to privacy-refused people: sent through
            // the message log, so it is filed and shown in each
            // person's chat like any sent message.
            cx.subscribe(
                panel,
                move |root, panel, request: &InviteLinkSendRequested, cx| {
                    let request = request.clone();
                    let (messages, shown) = (root.messages.clone(), panel.clone());
                    cx.spawn(async move |_, cx| {
                        let (mut sent, mut failed) = (Vec::new(), Vec::new());
                        for person in request.people {
                            let sending = cx.update(|cx| {
                                messages.update(cx, |log, cx| {
                                    log.send_to(person.clone(), request.text.clone(), cx)
                                })
                            });
                            match sending.await {
                                Ok(_) => sent.push(person),
                                Err(_) => failed.push(person),
                            }
                        }
                        let _ =
                            shown.update(cx, |panel, cx| panel.invite_link_done(sent, failed, cx));
                    })
                    .detach();
                },
            )
            .detach();
            // Forward link via WhatsApp, from the Group link drop
            // list: the chat picker chooses, the message log sends.
            cx.subscribe_in(
                panel,
                window,
                move |root, panel, request: &GroupLinkForwardRequested, window, cx| {
                    let text = request.text.clone();
                    let (chats, pictures) = (root.chats.clone(), root.pictures.clone());
                    let picker = cx.new(|cx| {
                        ChatPicker::new(cx.tr("Forward to"), chats, pictures, window, cx)
                    });
                    let (messages, shown) = (root.messages.clone(), panel.clone());
                    cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                        root.picker = None;
                        let (messages, shown, text) =
                            (messages.clone(), shown.clone(), text.clone());
                        let picked_chats = picked.chats.clone();
                        cx.spawn(async move |_, cx| {
                            let (mut sent, mut failed) = (0_usize, 0_usize);
                            for chat in picked_chats {
                                let sending = cx.update(|cx| {
                                    messages.update(cx, |log, cx| {
                                        log.send_to(chat.clone(), text.clone(), cx)
                                    })
                                });
                                match sending.await {
                                    Ok(_) => sent += 1,
                                    Err(_) => failed += 1,
                                }
                            }
                            let _ = shown.update(cx, |panel, cx| {
                                panel.group_link_forward_done(sent, failed, cx)
                            });
                        })
                        .detach();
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
        let settings = ChatSettings {
            muted: row.muted,
            disappearing: row.disappearing,
        };
        panel.update(cx, |panel, cx| panel.set_settings(settings, cx));

        let (addresses, shown) = (row.addresses.to_vec(), title.clone());
        cx.subscribe(panel, move |root, _, _: &MediaRequested, cx| {
            let (addresses, title) = (addresses.clone(), shown.clone());
            root.focused_view().update(cx, |conversation, cx| {
                conversation.browse_media(addresses, title, cx);
            });
        })
        .detach();
        let addresses = row.addresses.to_vec();
        cx.subscribe(panel, move |root, _, _: &StarredRequested, cx| {
            let (addresses, title) = (addresses.clone(), title.clone());
            root.focused_view().update(cx, |conversation, cx| {
                conversation.browse_starred(addresses, title, cx);
            });
        })
        .detach();

        let reading = self.messages.read(cx).overview(row.addresses.to_vec(), cx);
        let summarized = panel.clone();
        cx.spawn(async move |this, cx| {
            let overview = reading.await;
            let summary = ChatSummary {
                media: overview.media,
                tiles: overview
                    .recent
                    .iter()
                    .map(|tile| Tile {
                        image: tile.image.clone().map(Into::into),
                        length: tile.length.clone(),
                    })
                    .collect(),
                starred: overview.starred,
            };
            summarized.update(cx, |panel, cx| panel.set_summary(summary, cx));
            let tiles = overview.recent;
            let _ = this.update(cx, |_, cx| {
                cx.subscribe(&summarized, move |root, _, TileOpened(index), cx| {
                    if let Some(tile) = tiles.get(*index) {
                        root.focused_view()
                            .update(cx, |conversation, cx| conversation.show_tile(tile, cx));
                    }
                })
                .detach();
            });
        })
        .detach();

        let (chats, id) = (self.chats.clone(), row.id.clone());
        cx.subscribe(panel, move |_, _, MuteToggled(muted), cx| {
            chats.read(cx).set_muted(&id, *muted, cx);
        })
        .detach();
        let (chats, id) = (self.chats.clone(), row.id.clone());
        cx.subscribe(panel, move |_, _, DisappearingChosen(timer), cx| {
            chats.read(cx).set_disappearing(&id, *timer, cx);
        })
        .detach();
    }

    /// Closes the open profile at once: nothing loads, saves or
    /// writes a log line on the way out, and teardown drops a
    /// beat later off the click. The redraw without the panel
    /// logs how long closing took (see `Root::render`).
    pub(super) fn close_profile(&mut self, cx: &mut Context<Self>) -> bool {
        if self.profile.is_none() {
            return false;
        }
        self.panel_closed_at = Some(std::time::Instant::now());
        self.drop_profile(cx);
        cx.notify();
        true
    }

    /// Takes the open profile off the window, dropping it a beat
    /// later: freeing its members, pictures and subscriptions on
    /// the click that dismisses it — closing it, or leaving its
    /// chat for another — is a hitch in that click. Every path
    /// that dismisses the panel goes through here.
    pub(super) fn drop_profile(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.profile.take() else {
            return;
        };
        // A panel closed a beat ago and not yet dropped goes now:
        // two closed panels never pile up.
        self.closed_profile = Some(panel);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(50))
                .await;
            let _ = this.update(cx, |root, _| root.closed_profile = None);
        })
        .detach();
    }
}

/// The chat list's entry as the profile panel shows it.
fn contact_notes(entry: CrmEntry) -> ContactNotes {
    ContactNotes {
        notes: entry.notes,
        tags: entry
            .tags
            .into_iter()
            .map(|tag| ContactTag {
                name: tag.name,
                color: tag.color,
            })
            .collect(),
        company: entry.company,
        role: entry.role,
        site: entry.site,
        follow_up_at: entry.follow_up_at,
        no_reply_days: entry.no_reply_days,
        last_outgoing_at: entry.last_outgoing_at,
    }
}

/// The profile panel's notes as the chat list keeps them.
fn crm_entry(notes: &ContactNotes) -> CrmEntry {
    CrmEntry {
        notes: notes.notes.clone(),
        tags: notes
            .tags
            .iter()
            .map(|tag| CrmTag {
                name: tag.name.clone(),
                color: tag.color.clone(),
            })
            .collect(),
        company: notes.company.clone(),
        role: notes.role.clone(),
        site: notes.site.clone(),
        follow_up_at: notes.follow_up_at,
        no_reply_days: notes.no_reply_days,
        last_outgoing_at: notes.last_outgoing_at,
    }
}
