//! The calendar in the window: its place, the plans agreed in a chat
//! offered over that chat's composer, and what is coming up with someone
//! in their profile.

use chrono::Local;
use gpui::prelude::*;
use gpui::{Context, Entity, SharedString, Window};
use natizap_calendar::{Calendar, CalendarChatRequested, CalendarPane, When};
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
                title: SharedString::from(plan.title.clone()),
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
                title: SharedString::from(event.title.clone()),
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

/// When something happens, in one line, as seen today.
fn when_label(when: &When, cx: &gpui::App) -> String {
    when.label(Local::now().date_naive(), cx)
}
