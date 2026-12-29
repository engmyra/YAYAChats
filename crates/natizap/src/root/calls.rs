//! Calls: the Calls place, the call history in place of the chat list, a
//! call opening its chat; and the call under way, placed from the open
//! chat, in its bar or a window of its own.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Window, div, px, rgb, size};
use natizap_calls::{
    CallBackRequested, CallBar, CallChatRequested, CallDesk, CallLog, CallPoppedOut, CallStage,
    CallWindow, CallsPane, RingCard, ScheduleWritten, ScheduledJoinRequested, SharePicker,
    VideoPanel,
};
use natizap_chats::{ChatList, ChatPicker, ChatsPicked, PickerDismissed};
use natizap_profiles::ProfilePictures;
use natizap_protocol::{CallOutcome, CallRecord, ChatId, Extra};
use natizap_ui::Tr as _;
use natizap_ui::theme::{ActiveTheme as _, base_font};

use super::{Place, Root};

/// The call under way and ringing, as the main window shows them.
pub(super) struct CallViews {
    /// The call across the top of the window.
    pub(super) bar: Entity<CallBar>,
    /// A call ringing, over the window's corner.
    pub(super) card: Entity<RingCard>,
    /// The call floating as a small picture, while arranged so.
    pub(super) panel: Entity<VideoPanel>,
    /// The call shown large over the chat, while arranged so.
    pub(super) stage: Entity<CallStage>,
    /// What to share in the call, while natizap asks.
    pub(super) picker: Entity<SharePicker>,
}

impl Root {
    /// The call's bar, ringing card, floating picture and stage over
    /// `desk`. Opens the chat of the call in the bar when it is clicked,
    /// and moves the call to its own window when the bar asks.
    pub(super) fn follow_desk(
        desk: &Entity<CallDesk>,
        pictures: &Entity<ProfilePictures>,
        cx: &mut Context<Self>,
    ) -> CallViews {
        let bar = cx.new(|cx| CallBar::new(desk.clone(), pictures.clone(), cx));
        let card = cx.new(|cx| RingCard::new(desk.clone(), pictures.clone(), cx));
        let panel = cx.new(|cx| VideoPanel::new(desk.clone(), pictures.clone(), cx));
        let stage = cx.new(|cx| CallStage::new(desk.clone(), pictures.clone(), cx));
        let picker = cx.new(|cx| SharePicker::new(desk.clone(), cx));
        // The chats column moves down clear of the call bar while a
        // call is under way, so the root redraws as calls come and go.
        cx.observe(desk, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&stage, |root, _, _: &CallPoppedOut, cx| {
            root.pop_out_call(cx);
        })
        .detach();
        cx.subscribe(&panel, |root, _, _: &CallPoppedOut, cx| {
            root.pop_out_call(cx);
        })
        .detach();
        cx.subscribe(&bar, |root, _, CallChatRequested(chat), cx| {
            let title = root.calls.read(cx).title(chat);
            root.place = Place::Chats;
            root.chat_with(chat, title, cx);
        })
        .detach();
        cx.subscribe(&bar, |root, _, _: &CallPoppedOut, cx| {
            root.pop_out_call(cx);
        })
        .detach();
        // Escape leaves the full screen, as everywhere else.
        cx.observe_keystrokes(|root, event, _, cx| {
            if event.keystroke.key == "escape" && root.desk.read(cx).full_screen() {
                root.desk
                    .update(cx, |desk, cx| desk.set_full_screen(false, cx));
            }
        })
        .detach();
        CallViews {
            bar,
            card,
            panel,
            stage,
            picker,
        }
    }

    /// The call alone, without the window's frame, while it fills the
    /// screen; the window is made to fill it, or to give it back, as the
    /// desk asks.
    pub(super) fn full_screen_call(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let full = self.desk.read(cx).full_screen();
        if full != self.full_screen {
            self.full_screen = full;
            if window.is_fullscreen() != full {
                window.toggle_fullscreen();
            }
        }
        full.then(|| {
            div()
                .size_full()
                .font(base_font())
                .text_color(rgb(cx.theme().text))
                .child(self.call_views.stage.clone())
                .child(self.call_views.card.clone())
                .child(self.call_views.picker.clone())
                .into_any_element()
        })
    }

    /// Shows the call in its own window, opening it if it is not open.
    fn pop_out_call(&mut self, cx: &mut Context<Self>) {
        let shown = self.call_window.is_some_and(|window| {
            window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        });
        if shown {
            return;
        }
        let options = crate::window_options(
            "YAYAChats call",
            size(px(360.0), px(520.0)),
            size(px(280.0), px(380.0)),
            cx,
        );
        let (desk, pictures) = (self.desk.clone(), self.pictures.clone());
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| CallWindow::new(desk, pictures, window, cx))
        }) {
            Ok(window) => self.call_window = Some(window),
            Err(error) => tracing::error!(?error, "could not open the call's window"),
        }
    }

    /// Keeps the call history told what chats are called.
    pub(super) fn follow_calls(
        calls: &Entity<CallLog>,
        chats: &Entity<ChatList>,
        cx: &mut Context<Self>,
    ) {
        let log = calls.clone();
        cx.observe(chats, move |_, chats, cx| {
            let titles = chats.read(cx).titles();
            log.update(cx, |log, cx| log.set_titles(titles, cx));
        })
        .detach();
    }

    /// Shows the Calls place in place of the chat list.
    pub(super) fn show_calls_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.calls.is_none() {
            let (log, pictures) = (self.calls.clone(), self.pictures.clone());
            let pane = cx.new(|cx| CallsPane::new(log, pictures, cx));
            cx.subscribe_in(&pane, window, |root, _, CallChatRequested(chat), _, cx| {
                let title = root.calls.read(cx).title(chat);
                root.place = Place::Chats;
                root.chat_with(chat, title, cx);
            })
            .detach();
            cx.subscribe(&pane, |root, _, CallBackRequested { peer, video }, cx| {
                root.desk
                    .update(cx, |desk, cx| desk.place(peer.clone(), *video, cx));
            })
            .detach();
            // Join on an Upcoming scheduled call (fix382).
            cx.subscribe(
                &pane,
                |root,
                 _,
                 ScheduledJoinRequested {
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
            // A scheduled call written in the Calls place: pick who
            // is invited, make one call link for all of them, and
            // send each picked chat the invitation card (fix382).
            cx.subscribe_in(
                &pane,
                window,
                |root, _, ScheduleWritten(call), window, cx| {
                    let call = call.clone();
                    let picker = cx.new(|cx| {
                        ChatPicker::new(
                            cx.tr("Invite to scheduled call"),
                            root.chats.clone(),
                            root.pictures.clone(),
                            window,
                            cx,
                        )
                    });
                    cx.subscribe(&picker, move |root, _, picked: &ChatsPicked, cx| {
                        // Who can actually be invited (fix399):
                        // never the account itself, a channel, a
                        // broadcast list or a bot, and an
                        // individual by their phone-number
                        // address when the row knows it -- an
                        // event addressed to a bare @lid acked
                        // here and never showed on their phone.
                        // Groups stay groups.
                        let rows = root.chats.read(cx).rows().clone();
                        let protocol = root.protocol.read(cx);
                        let mut chats: Vec<ChatId> = Vec::new();
                        for chat in &picked.chats {
                            if !chat.is_conversation() || chat.is_bot() {
                                continue;
                            }
                            let row = rows.iter().find(|row| &row.id == chat);
                            let addresses: &[ChatId] =
                                row.map_or(&[], |row| row.addresses.as_ref());
                            if protocol.is_own(chat)
                                || addresses.iter().any(|address| protocol.is_own(address))
                            {
                                continue;
                            }
                            let chat = if chat.is_group() {
                                chat.clone()
                            } else {
                                addresses
                                    .iter()
                                    .find(|address| address.phone_number().is_some())
                                    .cloned()
                                    .unwrap_or_else(|| chat.clone())
                            };
                            if !chats.contains(&chat) {
                                chats.push(chat);
                            }
                        }
                        root.picker = None;
                        cx.notify();
                        if chats.is_empty() {
                            natizap_ui::log_note(
                                "scheduled invite: nobody invitable was picked; nothing sent",
                            );
                            return;
                        }
                        let call = call.clone();
                        let made = root.protocol.read(cx).create_call_link(call.video, cx);
                        let (messages, calls) = (root.messages.clone(), root.calls.clone());
                        cx.spawn(async move |_, cx| {
                            // Failing to make the join link here
                            // must not eat the invitations
                            // (fix394: it used to return here,
                            // silently -- picker closed, nothing
                            // sent, no bubble, no error anywhere
                            // Boss could see). The send makes its
                            // own link when the invitation carries
                            // none, and if that fails too the
                            // card itself shows Not sent with
                            // Send again.
                            let mut call = call;
                            match made.await {
                                Ok(link) => call.join_link = Some(link),
                                Err(error) => tracing::warn!(
                                    %error,
                                    "no call link for the scheduled call; inviting without one"
                                ),
                            }
                            let link = call.join_link.clone().unwrap_or_default();
                            // Every invitee's send, waited on:
                            // WhatsApp's ack and id per invitee
                            // are the delivery proof, and the
                            // Upcoming row below is only filed
                            // once an invitation was actually
                            // accepted -- never on the local echo
                            // alone, which is how this looked sent
                            // while the invited phone got nothing.
                            // One invitee at a time (fix399), each
                            // answer named in yayachats.log --
                            // tracing goes to a console Windows
                            // drops, so a rejected invitee was
                            // invisible. The Upcoming peer is the
                            // first invitee WhatsApp accepted,
                            // never a rejected chats[0] Join then
                            // rings although they got nothing.
                            let mut accepted: Option<ChatId> = None;
                            for chat in &chats {
                                let sent = messages.update(cx, |log, cx| {
                                    log.send_extra_to(
                                        chat.clone(),
                                        Extra::ScheduledCall(call.clone()),
                                        cx,
                                    )
                                });
                                let kind = if chat.is_group() { "group" } else { "direct" };
                                let lid = chat.as_str().ends_with("@lid");
                                match sent.await {
                                    Ok(id) => {
                                        natizap_ui::log_note(&format!(
                                            "scheduled invite: stage=accepted chat_kind={kind} lid={lid} id={id}"
                                        ));
                                        if accepted.is_none() {
                                            accepted = Some(chat.clone());
                                        }
                                    }
                                    Err(error) => natizap_ui::log_note(&format!(
                                        "scheduled invite: stage=rejected chat_kind={kind} lid={lid} error={error}"
                                    )),
                                }
                            }
                            let Some(peer) = accepted else {
                                natizap_ui::log_note(
                                    "scheduled invite: none accepted; no Upcoming row filed",
                                );
                                return;
                            };
                            // Its own Upcoming row, once WhatsApp
                            // has an invitation; the phone's
                            // record, when it syncs, is the same
                            // call and the list shows it once.
                            let _ = calls.update(cx, |log, _| {
                                log.import(vec![CallRecord {
                                    id: format!("scheduled-{}-{link}", call.start),
                                    peer: peer.clone(),
                                    group: peer.is_group().then(|| peer.clone()),
                                    incoming: false,
                                    video: call.video,
                                    outcome: CallOutcome::Upcoming,
                                    at: call.start,
                                    seconds: call
                                        .end
                                        .and_then(|end| u32::try_from(end - call.start).ok()),
                                    scheduled: Some(call),
                                }]);
                            });
                        })
                        .detach();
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
            self.places.calls = Some(pane);
        }
        self.own_shown = false;
        self.place = Place::Calls;
        cx.notify();
    }
}
