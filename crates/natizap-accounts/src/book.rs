//! The accounts as the window shows them, and what the user asks of them.

use std::path::PathBuf;

use gpui::{Context, EventEmitter, SharedString};

use crate::AccountId;

/// One account, as the rail and the settings show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCard {
    /// The account.
    pub id: AccountId,
    /// The name people see, once linked and set.
    pub name: Option<SharedString>,
    /// Its number, written as its country does, once linked.
    pub phone: Option<SharedString>,
    /// Its profile picture, once fetched.
    pub picture: Option<PathBuf>,
    /// Chats with unread messages, muted ones left out.
    pub unread: u32,
    /// Whether it waits to be linked to a phone.
    pub unlinked: bool,
}

impl AccountCard {
    /// What the account is called: its name, else its number, else
    /// `Account` (in the interface's language) and its place among the
    /// accounts.
    #[must_use]
    pub fn title(&self, account: &str) -> SharedString {
        self.name
            .clone()
            .or_else(|| self.phone.clone())
            .unwrap_or_else(|| format!("{account} {}", self.id.number()).into())
    }
}

/// What the user asked of the accounts; the binary answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountAsked {
    /// Show this account in the window.
    Chosen(AccountId),
    /// Add an account, to link to another phone.
    Added,
    /// Unlink this account and delete its data.
    Removed(AccountId),
    /// Log this account out at the user's explicit choice: unlink
    /// this device and delete its data here at the next start,
    /// unless it links again in the same run. Its downloaded
    /// files go too only when `delete_downloads` holds; keeping
    /// them is the default the user was offered.
    LoggedOut {
        /// The account.
        id: AccountId,
        /// Delete its downloaded files too.
        delete_downloads: bool,
        /// Make a full backup first, into a folder the user
        /// picks, and log out only once it finished. Off means
        /// no backup is made at all.
        make_backup: bool,
    },
}

/// Every account natizap runs, the one the window shows, and what the user
/// asks of them; emits [`AccountAsked`].
#[derive(Debug)]
pub struct AccountBook {
    cards: Vec<AccountCard>,
    active: AccountId,
}

impl EventEmitter<AccountAsked> for AccountBook {}

impl AccountBook {
    /// The book of `cards`, `active` shown.
    #[must_use]
    pub fn new(cards: Vec<AccountCard>, active: AccountId) -> Self {
        Self { cards, active }
    }

    /// Every account, the first one first.
    #[must_use]
    pub fn cards(&self) -> &[AccountCard] {
        &self.cards
    }

    /// The account the window shows.
    #[must_use]
    pub fn active(&self) -> AccountId {
        self.active
    }

    /// The accounts the window does not show.
    pub fn others(&self) -> impl Iterator<Item = &AccountCard> {
        self.cards.iter().filter(|card| card.id != self.active)
    }

    /// Updates what is known of the accounts.
    pub fn set_cards(&mut self, cards: Vec<AccountCard>, cx: &mut Context<Self>) {
        if cards != self.cards {
            self.cards = cards;
            cx.notify();
        }
    }

    /// Records that the window now shows `active`.
    pub fn set_active(&mut self, active: AccountId, cx: &mut Context<Self>) {
        self.active = active;
        cx.notify();
    }

    /// Asks to show `id`.
    pub fn choose(&mut self, id: AccountId, cx: &mut Context<Self>) {
        if id != self.active {
            cx.emit(AccountAsked::Chosen(id));
        }
    }

    /// Asks for a new account.
    pub fn add(&mut self, cx: &mut Context<Self>) {
        cx.emit(AccountAsked::Added);
    }

    /// Asks to log `id` out, deleting its downloaded files too
    /// only when `delete_downloads` holds.
    pub fn log_out(
        &mut self,
        id: AccountId,
        delete_downloads: bool,
        make_backup: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(AccountAsked::LoggedOut {
            id,
            delete_downloads,
            make_backup,
        });
    }

    /// Asks to remove `id`; the first account stays.
    pub fn remove(&mut self, id: AccountId, cx: &mut Context<Self>) {
        if id != AccountId::FIRST {
            cx.emit(AccountAsked::Removed(id));
        }
    }
}
