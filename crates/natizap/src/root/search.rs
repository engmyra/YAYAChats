//! Searching every chat from the chat list: what is typed goes to the
//! messages' search, the chats it found show above the messages, and a
//! result opens its message.

use gpui::{AppContext as _, Context, Entity};
use natizap_chats::{ChatList, ChatListView, HitChatsChanged, QueryChanged, SearchChatOpened};
use natizap_messages::{MessageLog, MessageSearch, NoteChatOpened, SearchHitOpened};

use super::Root;

impl Root {
    /// Hands the chat list the messages' search, keeps it told of what is
    /// typed, what chats are called and which hold a hit, and opens a
    /// result.
    pub(super) fn search_messages(
        chat_list: &Entity<ChatListView>,
        chats: &Entity<ChatList>,
        messages: &Entity<MessageLog>,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|_| MessageSearch::new(messages.clone(), chats.clone()));
        chat_list.update(cx, |list, cx| {
            list.set_message_results(search.clone().into(), cx);
        });

        let typed = search.clone();
        let typed_chats = chats.clone();
        cx.subscribe(chat_list, move |_, _, QueryChanged(query), cx| {
            // Titles refresh once when searching starts, not on
            // every incoming message (fix409).
            if !query.trim().is_empty() {
                let titles = typed_chats.read(cx).titles();
                let names = typed_chats.read(cx).names().clone();
                let hidden = typed_chats.read(cx).locked_addresses();
                typed.update(cx, |search, cx| {
                    search.set_titles(titles, cx);
                    search.set_names(names, cx);
                    search.set_hidden(hidden, cx);
                });
            }
            typed.update(cx, |search, cx| search.set_query(query, cx));
        })
        .detach();

        let naming = search.clone();
        cx.observe(chats, move |_, chats, cx| {
            // No search typed: incoming messages must not rebuild
            // every title for a hidden search view (fix409).
            if !naming.read(cx).has_query() {
                return;
            }
            let titles = chats.read(cx).titles();
            let names = chats.read(cx).names().clone();
            let hidden = chats.read(cx).locked_addresses();
            naming.update(cx, |search, cx| {
                search.set_titles(titles, cx);
                search.set_names(names, cx);
                search.set_hidden(hidden, cx);
            });
        })
        .detach();

        // The chats holding a hit, which the Chats section shows above the
        // messages: the list takes them as the search finds them, never
        // reading the messages itself, so typing never waits on the
        // database.
        let merging = chat_list.clone();
        cx.subscribe(&search, move |_, _, hits: &HitChatsChanged, cx| {
            let (query, chats) = (hits.query.clone(), hits.chats.clone());
            merging.update(cx, |list, cx| list.set_hit_chats(query, chats, cx));
        })
        .detach();

        let rows = chats.clone();
        cx.subscribe(&search, move |root, _, hit: &SearchHitOpened, cx| {
            // Every address the chat goes by, from whichever
            // list it stands in (fix464): archived, snoozed and
            // locked chats were missed here, so their hits
            // opened by the one address the hit carried and the
            // message filed under the other never showed.
            let addresses = rows
                .read(cx)
                .rows()
                .iter()
                .chain(rows.read(cx).archived().iter())
                .chain(rows.read(cx).snoozed().iter())
                .chain(rows.read(cx).locked().iter())
                .find(|row| row.id == hit.chat || row.addresses.contains(&hit.chat))
                .map_or_else(|| vec![hit.chat.clone()], |row| row.addresses.to_vec());
            root.focused_view().update(cx, |conversation, cx| {
                conversation.go_to(hit.id.clone(), hit.sent_at, addresses, cx);
            });
        })
        .detach();

        // A chat/contact note or tag hit (fix463) has no message
        // to go to: its chat opens, a contact with no row yet as
        // a new chat with them.
        let noted = chats.clone();
        cx.subscribe(&search, move |root, _, hit: &NoteChatOpened, cx| {
            let row = noted
                .read(cx)
                .rows()
                .iter()
                .chain(noted.read(cx).archived().iter())
                .chain(noted.read(cx).snoozed().iter())
                .chain(noted.read(cx).locked().iter())
                .find(|row| row.id == hit.chat || row.addresses.contains(&hit.chat))
                .cloned();
            match row {
                Some(row) => {
                    root.history.visit(row.id.clone());
                    root.open_chat(&row, cx);
                }
                None => root.chat_with(&hit.chat, hit.title.clone(), cx),
            }
        })
        .detach();

        // A chat the search merged opens at the message found in it; one
        // with no message to go to opens as any chat does, the row having
        // said so.
        cx.subscribe(chat_list, move |root, _, opened: &SearchChatOpened, cx| {
            if let Some(id) = opened.id.clone() {
                let addresses = opened.row.addresses.to_vec();
                root.focused_view().update(cx, |conversation, cx| {
                    conversation.go_to(id, opened.sent_at, addresses, cx);
                });
            } else {
                root.history.visit(opened.row.id.clone());
                root.open_chat(&opened.row, cx);
            }
        })
        .detach();
    }
}
