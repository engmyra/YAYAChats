//! The questions a chat menu's lasting actions ask first, and the
//! notices saying why an action cannot go ahead yet.

use gpui::{App, Context, Window};
use natizap_ui::{AlertDialog, ButtonVariant, Tr as _, fill};

use super::{ChatListView, LockPasswordRequested, Question};
use crate::actions::MAX_PINNED;
use crate::list::ChatRow;

/// The question `question` asks about `row`, with the answer that goes on.
pub(super) fn ask(question: Question, row: ChatRow, cx: &mut Context<ChatListView>) -> AlertDialog {
    let view = cx.weak_entity();
    let close = {
        let view = view.clone();
        move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, ChatListView::close_popup);
        }
    };
    let (title, description, answer) = match question {
        Question::Block => (
            fill(cx.tr("Block {name}?"), &[("name", &row.title)]),
            "Blocked contacts cannot call you or send you messages. They are not told.",
            "Block",
        ),
        Question::Clear => (
            cx.tr("Clear this chat?").to_owned(),
            "Its messages are removed from this computer and your phone. Starred messages \
             stay.",
            "Clear chat",
        ),
        Question::Delete => (
            fill(
                cx.tr("Delete the chat with {name}?"),
                &[("name", &row.title)],
            ),
            "The chat and its messages are removed from this computer and your phone.",
            "Delete chat",
        ),
    };
    AlertDialog::new(title, close.clone())
        .description(cx.tr(description))
        .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
        .action(cx.tr(answer), ButtonVariant::Danger, move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.close_popup(cx);
                this.answer(question, &row, cx);
            });
        })
}

/// Why one more chat cannot be pinned.
pub(super) fn pin_limit(cx: &mut Context<ChatListView>) -> AlertDialog {
    let view = cx.weak_entity();
    let close = move |_: &mut Window, cx: &mut App| {
        let _ = view.update(cx, ChatListView::close_popup);
    };
    AlertDialog::new(
        fill(
            cx.tr("You can only pin up to {count} chats"),
            &[("count", &MAX_PINNED.to_string())],
        ),
        close.clone(),
    )
    .description(cx.tr("Unpin another chat to pin this one."))
    .action(cx.tr("OK"), ButtonVariant::Primary, close)
}

/// Why a chat cannot be locked yet, and where the password is set.
pub(super) fn lock_password(cx: &mut Context<ChatListView>) -> AlertDialog {
    let view = cx.weak_entity();
    let close = {
        let view = view.clone();
        move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, ChatListView::close_popup);
        }
    };
    AlertDialog::new(cx.tr("Set a password first"), close.clone())
        .description(cx.tr(
            "Locked chats are guarded by YAYAChats's password. Set one in Settings, under Privacy, then lock this chat.",
        ))
        .action(cx.tr("Cancel"), ButtonVariant::Ghost, close)
        .action(cx.tr("Open Settings"), ButtonVariant::Primary, move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.close_popup(cx);
                cx.emit(LockPasswordRequested);
            });
        })
}
