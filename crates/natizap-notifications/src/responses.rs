//! Clicks on system notifications, handed to the notifier that posted
//! them. GPUI takes one handler for every notification the app posts, and
//! natizap runs one [`Notifier`] per account: each notification's tag
//! starts with its notifier's number, and the one handler reads it.

use gpui::{App, Global, SharedString, SystemNotification, WeakEntity};
use natizap_protocol::ChatId;

use crate::popup::{AWAY_TAG, HIDDEN_TAG, MARK_READ, REPLY};
use crate::{JoinedNoticeAction, NotificationMarkedRead, NotificationOpened, Notifier};

/// Every notifier, by its number.
#[derive(Default)]
struct Responders(Vec<WeakEntity<Notifier>>);

impl Global for Responders {}

/// Hands clicks on the notifications `notifier` posts back to it; returns
/// its number, to post them with ([`tagged`]).
pub(crate) fn register(notifier: WeakEntity<Notifier>, cx: &mut App) -> usize {
    if !cx.has_global::<Responders>() {
        cx.set_global(Responders::default());
        cx.on_system_notification_response(|response, cx| {
            // fix435: joined-meeting notices are posted by a
            // call desk with a bare `joined:<user>` tag; offer
            // the press to every account, only the desk
            // holding that notice acts on it.
            if let Some(user) = response.tag.strip_prefix("joined:") {
                let action = JoinedNoticeAction {
                    user: ChatId::new(user),
                    action: response.action_id.as_ref().map(|id| id.to_string()),
                };
                for notifier in cx.global::<Responders>().0.clone() {
                    let action = action.clone();
                    let _ = notifier.update(cx, |_, cx| cx.emit(action));
                }
                return;
            }
            let Some((number, tag)) = untagged(&response.tag) else {
                return;
            };
            let Some(notifier) = cx.global::<Responders>().0.get(number).cloned() else {
                return;
            };
            let chat = (![AWAY_TAG, HIDDEN_TAG, ""].contains(&tag)).then(|| ChatId::new(tag));
            let _ = notifier.update(cx, |notifier, cx| {
                match (response.action_id.as_deref(), chat) {
                    (Some(MARK_READ), Some(chat)) => cx.emit(NotificationMarkedRead { chat }),
                    (Some(REPLY), Some(chat)) => notifier.ask_reply(chat, cx),
                    (_, chat) => cx.emit(NotificationOpened { chat }),
                }
            });
        });
    }
    let responders = cx.global_mut::<Responders>();
    responders.0.push(notifier);
    responders.0.len() - 1
}

/// `popup`, its tag naming notifier `number` as the one to tell of a click.
pub(crate) fn tagged(number: usize, mut popup: SystemNotification) -> SystemNotification {
    popup.tag = SharedString::from(format!("{number}/{}", popup.tag));
    popup
}

/// The notifier's number and the tag it posted, from a tag [`tagged`] wrote.
fn untagged(tag: &str) -> Option<(usize, &str)> {
    let (number, tag) = tag.split_once('/')?;
    Some((number.parse().ok()?, tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_its_notifier_and_keeps_the_chat() {
        let popup = SystemNotification {
            tag: "5511@s.whatsapp.net".into(),
            title: SharedString::default(),
            body: SharedString::default(),
            actions: Vec::new(),
        };
        let tag = tagged(2, popup).tag;
        assert_eq!(untagged(&tag), Some((2, "5511@s.whatsapp.net")));
        assert_eq!(untagged("5511@s.whatsapp.net"), None);
    }
}
