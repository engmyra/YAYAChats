//! What every pane's conversation asks of the window, wired the same for
//! each: videos, profiles, numbers, calls, plans, drafts, contacts,
//! stickers, and its menu's close and mute.

use gpui::prelude::*;
use gpui::{Context, Entity, Window};
use natizap_calendar::{CallInvite, NewEvent, When};
use natizap_chats::{ChatList, ChatListView, ChatPicker, ChatRow, ChatsPicked, PickerDismissed};
use natizap_messages::{
    CallRequested, ChatClosed, ChatRequested, ContactsRequested, ConversationView,
    DocumentTabClosed, DocumentTabRequested, GroupInviteJoinRequested, MaximizeToggled,
    MediaBrowserChanged, MessageLog, MuteRequested, OpenChat, Pane, PlanDismissed, PlanTaken,
    PlayRequested, RecordingReturnRequested, ScheduledCallCalendarRequested,
    ScheduledCallJoinRequested, TopicBook, WhatsAppLinkRequested,
};
use natizap_player::PlayerView;
use natizap_profiles::ProfilePictures;
use natizap_protocol::{Card, Extra, JoinOutcome};
use natizap_stickers::StickerShelf;
use natizap_ui::Tr as _;

use crate::root::Root;

/// The chat `row` shows, as the conversation opens it.
pub(in crate::root) fn open_chat(row: &ChatRow) -> OpenChat {
    OpenChat {
        id: row.id.clone(),
        verified: row.verified,
        addresses: row.addresses.to_vec(),
        title: row.title.clone(),
        unread: row.unread,
        muted: row.muted,
        locked: row.locked,
        last_at: row.sent_at,
        last_id: row.preview_id.clone(),
        last_from_me: row.preview_from_me,
        last_kind: row.preview_id.as_ref().map(|_| {
            row.preview_kind
                .unwrap_or(natizap_protocol::ContentKind::Text)
        }),
        last_text: row.preview_text.clone(),
        last_author: row.preview_author.clone(),
        last_author_id: row.preview_author_id.clone(),
        last_deleted: row.preview_deleted,
    }
}

/// What a pane's conversation is wired to.
#[derive(Clone)]
pub(in crate::root) struct Wiring {
    pub(in crate::root) chat_list: Entity<ChatListView>,
    pub(in crate::root) chats: Entity<ChatList>,
    pub(in crate::root) messages: Entity<MessageLog>,
    pub(in crate::root) pictures: Entity<ProfilePictures>,
    pub(in crate::root) stickers: Entity<StickerShelf>,
    pub(in crate::root) topics: Entity<TopicBook>,
}

impl Root {
    /// What a new pane's conversation is wired to.
    pub(in crate::root) fn wiring(&self) -> Wiring {
        Wiring {
            chat_list: self.chat_list.clone(),
            chats: self.chats.clone(),
            messages: self.messages.clone(),
            pictures: self.pictures.clone(),
            stickers: self.stickers.clone(),
            topics: self.topics.clone(),
        }
    }

    /// A conversation for `pane`, wired to the window.
    pub(in crate::root) fn pane_view(
        pane: Pane,
        wiring: &Wiring,
        spelling: Entity<natizap_spelling::Spelling>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ConversationView> {
        let view = cx.new(|cx| {
            ConversationView::new(
                wiring.messages.clone(),
                pane,
                wiring.pictures.clone(),
                spelling,
                window,
                cx,
            )
        });
        view.update(cx, |view, cx| view.set_topics(wiring.topics.clone(), cx));
        cx.subscribe(&view, |_, _, _: &MediaBrowserChanged, cx| cx.notify())
            .detach();
        // The voice player bar above the tabs lives here, so the
        // root redraws as the note plays — throttled to a few
        // steps a second, and only while a note is playing.
        let voice_step = std::rc::Rc::new(std::cell::Cell::new(-1_i64));
        cx.observe(&view, move |_, view, cx| {
            let step = view.read(cx).voice_bar().map_or(-1, |bar| {
                #[expect(clippy::cast_possible_wrap, reason = "a note's seconds are small")]
                let quarters = (bar.position.as_millis() / 250) as i64;
                quarters * 4 + i64::from(bar.playing) * 2 + i64::from(bar.has_next)
            });
            if voice_step.replace(step) != step {
                cx.notify();
            }
        })
        .detach();
        Self::play_videos(&view, window, cx);
        Self::open_profiles(&view, window, cx);
        Self::open_numbers(&view, cx);
        Self::open_whatsapp_links(&view, window, cx);
        Self::follow_chat_menu(&view, pane, cx);
        // A document asked into a main tab like a chat's, and its
        // reader's close closing that tab.
        cx.subscribe(&view, move |root, _, request: &DocumentTabRequested, cx| {
            if let Some(id) = root.own_pane(pane) {
                root.open_document_tab(id, request.clone(), cx);
            }
        })
        .detach();
        cx.subscribe(&view, move |root, _, _: &DocumentTabClosed, cx| {
            if let Some(id) = root.own_pane(pane) {
                root.close_document_tab(id, cx);
            }
        })
        .detach();
        // Backing out of leaving a recording behind returns to
        // its chat in this pane (fix419).
        cx.subscribe(
            &view,
            move |root, _, request: &RecordingReturnRequested, cx| {
                if let Some(id) = root.own_pane(pane) {
                    root.place = crate::root::Place::Chats;
                    root.show_chat_in(id, request.chat.clone(), cx);
                    root.light_focused(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        Self::place_calls(&view, window, cx);
        Self::take_plans(&view, cx);
        Self::share_drafts(&view, &wiring.chat_list, cx);
        Self::share_contacts(&view, pane, wiring, window, cx);
        Self::share_stickers(&wiring.stickers, &view, pane, &wiring.messages, cx);
        view
    }

    /// Plays the videos `conversation` asks for on a player of their own.
    fn play_videos(
        conversation: &Entity<ConversationView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            conversation,
            window,
            |_, conversation, play: &PlayRequested, window, cx| {
                let player = cx.new(|cx| PlayerView::new(&play.file, window, cx));
                conversation.update(cx, |conversation, cx| {
                    conversation.show_player(&play.message_id, player.into(), cx);
                });
            },
        )
        .detach();
    }

    /// Opens the chat with a number clicked in a message.
    fn open_numbers(conversation: &Entity<ConversationView>, cx: &mut Context<Self>) {
        cx.subscribe(conversation, |root, _, ChatRequested { phone }, cx| {
            let title = phone
                .phone_number()
                .unwrap_or_else(|| phone.as_str().to_owned());
            root.chat_with(phone, title.into(), cx);
        })
        .detach();
    }

    /// Opens a WhatsApp link clicked in a message here in the
    /// app (fix456), not in the browser.
    fn open_whatsapp_links(
        conversation: &Entity<ConversationView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            conversation,
            window,
            |root, _, request: &WhatsAppLinkRequested, window, cx| {
                root.open_whatsapp_link(request.0.clone(), window, cx);
            },
        )
        .detach();
    }

    /// Closes `pane`'s chat, mutes it or maximizes its pane, when its
    /// header says so.
    fn follow_chat_menu(
        conversation: &Entity<ConversationView>,
        pane: Pane,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(conversation, move |root, _, _: &ChatClosed, cx| {
            root.close_in(pane, cx);
        })
        .detach();
        cx.subscribe(conversation, move |root, _, _: &MaximizeToggled, cx| {
            root.toggle_maximized(pane, cx);
        })
        .detach();
        cx.subscribe(conversation, move |root, _, MuteRequested(muted), cx| {
            let Some(chat) = root
                .messages
                .read(cx)
                .open_chat(pane)
                .map(|chat| chat.id.clone())
            else {
                return;
            };
            root.chats.read(cx).set_muted(&chat, *muted, cx);
            root.messages
                .update(cx, |log, cx| log.set_muted(pane, *muted, cx));
        })
        .detach();
    }

    /// Calls the chat whose header asks.
    fn place_calls(
        conversation: &Entity<ConversationView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(
            conversation,
            |root, _, CallRequested { peer, video }, cx| {
                root.desk
                    .update(cx, |desk, cx| desk.place(peer.clone(), *video, cx));
            },
        )
        .detach();
        // Join call on a scheduled-call invitation card (fix382).
        cx.subscribe(
            conversation,
            |root,
             _,
             ScheduledCallJoinRequested {
                 peer,
                 link,
                 video,
                 approval_required,
             },
             cx| {
                root.desk.update(cx, |desk, cx| {
                    desk.join_link(peer.clone(), link.clone(), *video, *approval_required, cx);
                });
            },
        )
        .detach();
        // Join on a private group invitation (fix445): the card reads
        // Joining while WhatsApp is asked, then the group opens as
        // the phone opens it (the card, back in its chat, says
        // Joined), or it says an admin must let this account in, or
        // what WhatsApp refused with; yayachats.log keeps the same
        // account of it.
        cx.subscribe(
            conversation,
            |root,
             view,
             GroupInviteJoinRequested {
                 message_id,
                 inviter,
                 group,
                 code,
                 expiration,
                 name,
             },
             cx| {
                let joining = root.protocol.read(cx).join_group_by_private_invite(
                    group.as_ref(),
                    code.clone(),
                    *expiration,
                    inviter,
                    cx,
                );
                natizap_ui::log_note(&format!(
                    "group invite: stage=join chat={} group={}",
                    inviter.as_str(),
                    group.as_ref().map_or("-", |group| group.as_str()),
                ));
                let (view, message_id, inviter, name) = (
                    view.clone(),
                    message_id.clone(),
                    inviter.clone(),
                    name.clone(),
                );
                cx.spawn(async move |root, cx| {
                    let joined = joining.await;
                    let opened = match &joined {
                        Ok(JoinOutcome::Joined(group)) => {
                            natizap_ui::log_note(&format!(
                                "group invite: stage=joined group={}",
                                group.as_str()
                            ));
                            Some(group.clone())
                        }
                        Ok(JoinOutcome::Pending(group)) => {
                            natizap_ui::log_note(&format!(
                                "group invite: stage=pending_approval group={}",
                                group.as_str()
                            ));
                            None
                        }
                        Err(error) => {
                            natizap_ui::log_note(&format!(
                                "group invite: stage=join_failed chat={} error={error}",
                                inviter.as_str()
                            ));
                            None
                        }
                    };
                    view.update(cx, |view, cx| view.invite_joined(&message_id, joined, cx));
                    // Joined: open the group, as fix441's link join
                    // opens it and the phone does -- a card saying
                    // "You are in this group" in another chat is
                    // where a join that worked reads as one that
                    // did nothing. The invitation's name seeds the
                    // row, which may land unnamed first.
                    if let Some(group) = opened {
                        let _ = root.update(cx, |root, cx| {
                            root.close_own_profile(cx);
                            root.place = crate::root::Place::Chats;
                            if !name.trim().is_empty() {
                                let now = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
                                root.chats.read(cx).note_group_subject(
                                    group.clone(),
                                    name.clone(),
                                    now,
                                );
                            }
                            root.pictures
                                .update(cx, |pictures, cx| pictures.refresh(&group, cx));
                            let title = if name.trim().is_empty() {
                                cx.tr("Group").into()
                            } else {
                                name.into()
                            };
                            root.chat_with(&group, title, cx);
                            cx.notify();
                        });
                    }
                })
                .detach();
            },
        )
        .detach();
        // Add to calendar on the same card: the app's own calendar,
        // once per invitation however often it is pressed, and the
        // calendar shown either way (fix391) — added in silence
        // behind the chat, the button read as doing nothing, and
        // pressed again it could add the call a second time.
        cx.subscribe_in(
            conversation,
            window,
            |root,
             _,
             ScheduledCallCalendarRequested {
                 chat,
                 message_id,
                 call,
             },
             window,
             cx| {
                use chrono::{Local, TimeZone as _, Timelike as _};
                let Some(start) = Local.timestamp_opt(call.start, 0).single() else {
                    return;
                };
                // The store keeps a time to the minute, so the
                // guard compares to the minute too: with seconds
                // kept here it never matched what was stored, and
                // every press added the call again. The title
                // compared is the one stored, fallback included.
                let when = When {
                    date: start.date_naive(),
                    time: start
                        .time()
                        .with_second(0)
                        .and_then(|time| time.with_nanosecond(0)),
                };
                let title = if call.title.is_empty() {
                    "Scheduled call".to_owned()
                } else {
                    call.title.clone()
                };
                let calendar = root.calendar.read(cx);
                let already = calendar.events().iter().any(|event| {
                    event.title == title && event.when == when && event.chat.as_ref() == Some(chat)
                });
                if already {
                    natizap_ui::log_note(&format!(
                        "scheduled call already on the calendar: {title}"
                    ));
                } else {
                    calendar.add(NewEvent {
                        title: title.clone(),
                        when,
                        chat: Some(chat.clone()),
                        people: vec![chat.clone()],
                        proposal: Some(message_id.clone()),
                        // fix403: the link and window ride along,
                        // so the calendar can ring its Join prompt.
                        call: call.join_link.clone().map(|link| CallInvite {
                            link,
                            end: call.end,
                            video: call.video,
                            approval_required: call.approval_required,
                        }),
                    });
                    natizap_ui::log_note(&format!("scheduled call added to the calendar: {title}"));
                }
                // The visible answer, added or already there: the
                // calendar itself, with the call on it.
                root.show_calendar_place(window, cx);
            },
        )
        .detach();
    }

    /// Adds to the calendar the plans the conversation takes, and drops
    /// the ones it dismisses.
    fn take_plans(conversation: &Entity<ConversationView>, cx: &mut Context<Self>) {
        cx.subscribe(conversation, |root, _, PlanTaken(key), cx| {
            let calendar = root.calendar.read(cx);
            if let Some(plan) = calendar
                .suggestions()
                .iter()
                .find(|plan| plan.proposal == key.as_ref())
            {
                calendar.accept(plan, plan.title.clone());
            }
        })
        .detach();
        cx.subscribe(conversation, |root, _, PlanDismissed(key), cx| {
            let calendar = root.calendar.read(cx);
            if let Some(plan) = calendar
                .suggestions()
                .iter()
                .find(|plan| plan.proposal == key.as_ref())
            {
                calendar.dismiss(plan);
            }
        })
        .detach();
    }

    /// Answers the conversation's request to share contacts with the chat
    /// picker, sending the people chosen as contact cards in `pane`.
    fn share_contacts(
        conversation: &Entity<ConversationView>,
        pane: Pane,
        wiring: &Wiring,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (chats, pictures, messages) = (
            wiring.chats.clone(),
            wiring.pictures.clone(),
            wiring.messages.clone(),
        );
        cx.subscribe_in(
            conversation,
            window,
            move |root, _, _: &ContactsRequested, window, cx| {
                let picker = cx.new(|cx| {
                    ChatPicker::new(
                        cx.tr("Share contacts"),
                        chats.clone(),
                        pictures.clone(),
                        window,
                        cx,
                    )
                });
                let (chats, messages) = (chats.clone(), messages.clone());
                cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                    let picked = &picked.chats;
                    let cards: Vec<Card> = chats
                        .read(cx)
                        .rows()
                        .iter()
                        .filter(|row| picked.contains(&row.id))
                        .filter_map(|row| {
                            // Groups have no number to share.
                            let phone = row
                                .addresses
                                .iter()
                                .find(|address| address.phone_number().is_some())?;
                            Some(Card {
                                name: row.title.to_string(),
                                phone: phone.as_str().split('@').next().map(str::to_owned),
                            })
                        })
                        .collect();
                    if !cards.is_empty() {
                        messages
                            .update(cx, |log, cx| log.send_extra(pane, Extra::Cards(cards), cx));
                    }
                    root.picker = None;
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
