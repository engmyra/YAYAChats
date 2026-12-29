//! The calendar in the window: its place, the plans agreed in a chat
//! offered over that chat's composer, and what is coming up with someone
//! in their profile.

use chrono::Local;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, SharedString, Window};
use natizap_ui::{AlertDialog, ButtonVariant, Tr as _, fill};
use natizap_calendar::{Calendar, CalendarChatRequested, CalendarPane, ScheduledCallDue, When};
use natizap_chats::ChatList;
use natizap_contacts::Upcoming;
use natizap_messages::PlanOffer;

use super::{Place, Root};

impl Root {
    /// Keeps the calendar told what people and chats are called, and the
    /// conversations and the profile told what it holds for them.
    pub(super) fn follow_calendar(
        calendar: &Entity<Calendar>,
        chats: &Entity<ChatList>,
        cx: &mut Context<Self>,
    ) {
        let naming = calendar.clone();
        cx.observe(chats, move |_, chats, cx| {
            let (titles, repaired) = {
                let chats = chats.read(cx);
                (chats.titles(), chats.take_repaired())
            };
            naming.update(cx, |calendar, cx| calendar.set_names(titles, cx));
            // The chats the startup repair moved off a LID address: an
            // event that named one names its phone number now. Empty on
            // every later run, so this is a no-op then. The entity comes
            // from `naming`, the clone this observer owns: a borrow of
            // the caller's `calendar` would have to outlive this
            // function, which the observer does not.
            naming.read(cx).move_chats(repaired);
        })
        .detach();
        cx.subscribe(calendar, |root, _, due: &ScheduledCallDue, cx| {
            if root.chat_only.is_none() && root.scheduled_prompt.is_none() {
                root.scheduled_prompt = Some(due.clone());
                cx.notify();
            }
        })
        .detach();
        cx.observe(calendar, |root, _, cx| {
            root.offer_plans(cx);
            root.show_upcoming(cx);
            // The rail says when plans wait to be added.
            cx.notify();
        })
        .detach();
    }

    /// Hands each conversation the plans waiting to be added.
    pub(super) fn offer_plans(&self, cx: &mut Context<Self>) {
        let plans: Vec<PlanOffer> = self
            .calendar
            .read(cx)
            .suggestions()
            .iter()
            .map(|plan| PlanOffer {
                key: SharedString::from(plan.proposal.clone()),
                chat: plan.chat.clone(),
                title: SharedString::from(self.calendar.read(cx).named_title(&plan.title)),
                when: when_label(&plan.when, cx).into(),
            })
            .collect();
        for conversation in self.pane_views() {
            let plans = plans.clone();
            conversation.update(cx, |conversation, cx| conversation.set_plans(plans, cx));
        }
    }

    /// Tells the profile showing what is coming up with them.
    pub(super) fn show_upcoming(&self, cx: &mut Context<Self>) {
        let Some(panel) = self.profile.clone() else {
            return;
        };
        let addresses = panel.read(cx).addresses();
        let upcoming: Vec<Upcoming> = self
            .calendar
            .read(cx)
            .with(&addresses)
            .map(|event| Upcoming {
                title: SharedString::from(self.calendar.read(cx).named_title(&event.title)),
                when: when_label(&event.when, cx).into(),
            })
            .collect();
        panel.update(cx, |panel, cx| panel.set_upcoming(upcoming, cx));
    }

    /// Shows the Calendar place in place of the chat list.
    pub(super) fn show_calendar_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.places.calendar.is_none() {
            let calendar = self.calendar.clone();
            let pane = cx.new(|cx| CalendarPane::new(calendar, window, cx));
            cx.subscribe(&pane, |root, _, CalendarChatRequested(chat), cx| {
                let title = root.calendar.read(cx).name(chat);
                root.place = Place::Chats;
                root.chat_with(chat, title, cx);
            })
            .detach();
            self.places.calendar = Some(pane);
        }
        self.own_shown = false;
        self.place = Place::Calendar;
        cx.notify();
    }
}

impl Root {
    /// The Join prompt at a scheduled call's start (fix403):
    /// title, organiser and time, Join call / Snooze 5 min /
    /// Dismiss. Joining or dismissing answers it for good;
    /// snoozing rings it again in five minutes, still inside
    /// the call window. Hidden while the app is locked.
    pub(super) fn scheduled_prompt_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.shared.lock.read(cx).is_locked() {
            return None;
        }
        let due = self.scheduled_prompt.clone()?;
        let organiser = due
            .chat
            .as_ref()
            .map(|chat| self.calendar.read(cx).name(chat).to_string())
            .unwrap_or_default();
        let when = chrono::DateTime::from_timestamp(due.start, 0)
            .map(|at| {
                at.with_timezone(&Local)
                    .format("%H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let title = fill(
            cx.tr("Scheduled call: {title}"),
            &[("title", &due.title)],
        );
        let description = if organiser.is_empty() {
            when
        } else {
            format!("{organiser} · {when}")
        };
        let view = cx.weak_entity();
        let dismissing = view.clone();
        let snoozing = view.clone();
        let joining = view.clone();
        Some(
            AlertDialog::new(title, move |_, cx| {
                let _ = dismissing.update(cx, |root, cx| root.answer_scheduled_prompt(cx));
            })
            .over()
            .description(description)
            .action(cx.tr("Dismiss"), ButtonVariant::Ghost, move |_, cx| {
                let _ = view.update(cx, |root, cx| root.answer_scheduled_prompt(cx));
            })
            .action(cx.tr("Snooze 5 min"), ButtonVariant::Secondary, move |_, cx| {
                let _ = snoozing.update(cx, |root, cx| {
                    if let Some(due) = root.scheduled_prompt.take() {
                        root.calendar
                            .update(cx, |calendar, _| calendar.snooze_prompt(due.event_id));
                    }
                    cx.notify();
                });
            })
            .action(cx.tr("Join call"), ButtonVariant::Primary, move |_, cx| {
                let _ = joining.update(cx, |root, cx| {
                    if let Some(due) = root.scheduled_prompt.take() {
                        root.calendar.read(cx).prompt_done(due.event_id);
                        if let Some(peer) = due.chat.clone() {
                            root.desk.update(cx, |desk, cx| {
                                desk.join_link(
                                    peer,
                                    due.link.clone(),
                                    due.video,
                                    due.approval_required,
                                    cx,
                                );
                            });
                        }
                    }
                    cx.notify();
                });
            })
            .into_any_element(),
        )
    }

    fn answer_scheduled_prompt(&mut self, cx: &mut Context<Self>) {
        if let Some(due) = self.scheduled_prompt.take() {
            self.calendar.read(cx).prompt_done(due.event_id);
        }
        cx.notify();
    }
}

/// When something happens, in one line, as seen today.
fn when_label(when: &When, cx: &gpui::App) -> String {
    when.label(Local::now().date_naive(), cx)
}
