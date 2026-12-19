//! Group changes as they land, per account: a group renamed on the
//! phone is renamed in the list, the header and every tab holding it,
//! and each change WhatsApp reports is written into the chat's
//! timeline as the line that stands where it happened.

use gpui::{AppContext as _, Context, Entity};
use natizap_chats::ChatList;
use natizap_messages::MessageLog;
use natizap_protocol::{GroupNotice, Protocol, Who};

/// Follows one account's group notifications.
pub(crate) struct GroupNotices {
    protocol: Entity<Protocol>,
    chats: Entity<ChatList>,
    messages: Entity<MessageLog>,
}

impl GroupNotices {
    /// Starts following `protocol`'s group changes. The entity has to be
    /// kept: following stops when it is dropped.
    pub(crate) fn new(
        protocol: &Entity<Protocol>,
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        cx: &mut Context<Self>,
    ) -> Self {
        let changes = protocol
            .read(cx)
            .subscribe(natizap_protocol::group_notice::EVENTS);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = changes.recv().await {
                let Some(notice) = natizap_protocol::group_notice::notice(&event) else {
                    continue;
                };
                let _ = this.update(cx, |this, cx| this.hear(notice, cx));
            }
        })
        .detach();
        Self {
            protocol: protocol.clone(),
            chats: chats.clone(),
            messages: messages.clone(),
        }
    }

    /// One change: the name where it shows, and the line in the
    /// timeline.
    fn hear(&mut self, notice: GroupNotice, cx: &mut Context<Self>) {
        // The history-share and invite-share changes arrive as a tag
        // whose direction the parser drops: settle it from the
        // group's live settings before the line is written, so it
        // says admins or everyone as the phone does. A fetch that
        // fails still writes the line, direction unsaid.
        if matches!(notice.setting, Some("history_unknown" | "invite_unknown")) {
            let asked = self.protocol.read(cx).group_info(&notice.chat, cx);
            cx.spawn(async move |this, cx| {
                let mut notice = notice;
                if let Ok(info) = asked.await {
                    notice.setting = Some(
                        match (notice.setting, info.share_history, info.share_invite) {
                            (Some("history_unknown"), Some(Who::Admins), _) => {
                                "history_admins"
                            }
                            (Some("history_unknown"), Some(Who::Everyone), _) => {
                                "history_everyone"
                            }
                            (Some("invite_unknown"), _, Some(Who::Admins)) => "invite_admins",
                            (Some("invite_unknown"), _, Some(Who::Everyone)) => {
                                "invite_everyone"
                            }
                            (setting, _, _) => setting.unwrap_or("history_unknown"),
                        },
                    );
                }
                let _ = this.update(cx, |this, cx| this.write(notice, cx));
            })
            .detach();
            return;
        }
        self.write(notice, cx);
    }

    /// One change, direction settled: the name where it shows, and
    /// the line in the timeline.
    fn write(&mut self, notice: GroupNotice, cx: &mut Context<Self>) {
        let renamed = notice.renames().map(str::to_owned);
        // A notification carries only the new name; what the group was
        // called before is read here, before the list is told the new
        // one.
        let before = renamed.as_ref().and_then(|_| {
            self.chats
                .read(cx)
                .titles()
                .get(&notice.chat)
                .map(|title| title.to_string())
        });
        if let Some(name) = renamed {
            let chat = notice.chat.clone();
            self.chats.update(cx, |chats, cx| {
                chats.note_group_renamed(chat.clone(), name.clone())
            });
            self.messages
                .update(cx, |messages, cx| messages.renamed(&chat, &name, cx));
        }
        self.messages
            .update(cx, |messages, cx| messages.note(notice, before, cx));
    }
}
