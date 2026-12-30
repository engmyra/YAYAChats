//! The communities the account belongs to, read from `communities.db` at
//! once and asked of WhatsApp again on each connection.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use natizap_protocol::whatsapp_rust::prelude::EventKind;
use natizap_protocol::{ChatId, Community, Protocol};

use crate::store::{CommunityPref, Store, moved_prefs, sort_communities};

/// The communities, and which of their groups the account is in.
pub struct CommunityBook {
    protocol: Entity<Protocol>,
    store: Option<Arc<Mutex<Store>>>,
    notice: Option<SharedString>,
    communities: Vec<Community>,
    /// The user's arrangement of them: pinned, folded, manual place.
    prefs: HashMap<ChatId, CommunityPref>,
    /// Communities arranged before the store landed, whose prefs
    /// the loaded ones must not overwrite.
    arranged_early: HashSet<ChatId>,
    /// Every group chat the account is in, told by the app.
    member_of: HashSet<ChatId>,
    /// Groups being joined.
    joining: HashSet<ChatId>,
    _tasks: Vec<Task<()>>,
}

impl std::fmt::Debug for CommunityBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommunityBook")
            .field("communities", &self.communities.len())
            .finish_non_exhaustive()
    }
}

impl CommunityBook {
    /// Follows the account's communities through `protocol`, keeping them
    /// in the store at `path`.
    pub fn new(protocol: Entity<Protocol>, path: &Path, cx: &mut Context<Self>) -> Self {
        // The store opens in the background, never on the UI thread:
        // a leftover copy holding `communities.db` would otherwise
        // freeze startup for SQLite's whole lock wait, per account.
        // Until it lands the book is empty; the connection's refresh
        // fills it from WhatsApp meanwhile.
        let path = path.to_owned();
        let loading = cx.spawn(async move |this, cx| {
            let opened = cx
                .background_spawn(async move {
                    let mut notice = None;
                    let store = Store::open(&path)
                        .or_else(|error| {
                            tracing::error!(
                                %error,
                                "could not open the communities; keeping them in memory"
                            );
                            notice = Some(SharedString::from(
                                "Communities could not be opened, so they are kept in memory only and will be lost when the app closes.",
                            ));
                            Store::in_memory()
                        })
                        .map_err(|error| tracing::error!(%error, "no community store at all"))
                        .ok()
                        .map(|store| Arc::new(Mutex::new(store)));
                    let (communities, prefs) = lock(store.as_ref())
                        .map(|store| {
                            (
                                store.communities().unwrap_or_default(),
                                store.prefs().unwrap_or_default(),
                            )
                        })
                        .unwrap_or_default();
                    (store, notice, communities, prefs)
                })
                .await;
            let (store, notice, communities, prefs) = opened;
            let _ = this.update(cx, |book, cx| {
                book.store = store;
                book.notice = notice;
                if book.communities.is_empty() {
                    book.communities = communities;
                }
                // Arranged before the store landed (a refresh can
                // show communities first): those prefs win and are
                // written now the store is here.
                let early: Vec<_> = book
                    .arranged_early
                    .iter()
                    .filter_map(|id| book.prefs.get(id).map(|pref| (id.clone(), *pref)))
                    .collect();
                for (id, pref) in prefs {
                    book.prefs.entry(id).or_insert(pref);
                }
                book.arranged_early.clear();
                sort_communities(&mut book.communities, &book.prefs);
                book.keep_prefs(early, cx);
                cx.notify();
            });
        });
        let connected = protocol.read(cx).subscribe(&[EventKind::Connected]);
        let follow = cx.spawn(async move |this, cx| {
            while connected.recv().await.is_ok() {
                if this.update(cx, CommunityBook::refresh).is_err() {
                    break;
                }
            }
        });
        Self {
            protocol,
            store: None,
            notice: None,
            communities: Vec::new(),
            prefs: HashMap::new(),
            arranged_early: HashSet::new(),
            member_of: HashSet::new(),
            joining: HashSet::new(),
            _tasks: vec![follow, loading],
        }
    }

    /// Why communities are not on disk, when they are not.
    #[must_use]
    pub fn store_notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// The communities: pinned first, then in the user's order.
    #[must_use]
    pub fn communities(&self) -> &[Community] {
        &self.communities
    }

    /// Learns which group chats the account is in, to offer joining the
    /// others.
    pub fn set_member_of(&mut self, groups: HashSet<ChatId>, cx: &mut Context<Self>) {
        if self.member_of != groups {
            self.member_of = groups;
            cx.notify();
        }
    }

    pub(crate) fn is_member(&self, group: &ChatId) -> bool {
        self.member_of.contains(group)
    }

    pub(crate) fn is_joining(&self, group: &ChatId) -> bool {
        self.joining.contains(group)
    }

    /// Asks WhatsApp again which communities the account belongs to.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let listing = self.protocol.read(cx).communities(cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let communities = match listing.await {
                Ok(communities) => communities,
                Err(error) => {
                    tracing::warn!(%error, "could not list the communities");
                    return;
                }
            };
            let kept = communities.clone();
            cx.background_spawn(async move {
                if let Some(mut store) = lock(store.as_ref())
                    && let Err(error) = store.keep(&kept)
                {
                    tracing::error!(%error, "could not keep the communities");
                }
            })
            .await;
            let _ = this.update(cx, |book, cx| {
                book.communities = communities;
                sort_communities(&mut book.communities, &book.prefs);
                cx.notify();
            });
        })
        .detach();
    }

    /// How `community` is arranged.
    pub(crate) fn pref(&self, community: &ChatId) -> CommunityPref {
        self.prefs.get(community).copied().unwrap_or_default()
    }

    /// Pins `community` above the rest, or unpins it.
    pub(crate) fn toggle_pinned(&mut self, community: &ChatId, cx: &mut Context<Self>) {
        let mut pref = self.pref(community);
        pref.pinned = !pref.pinned;
        self.arrange(vec![(community.clone(), pref)], cx);
    }

    /// Folds `community`'s groups away, or shows them again.
    pub(crate) fn toggle_collapsed(&mut self, community: &ChatId, cx: &mut Context<Self>) {
        let mut pref = self.pref(community);
        pref.collapsed = !pref.collapsed;
        self.arrange(vec![(community.clone(), pref)], cx);
    }

    /// Moves `community` one step up or down among its pinned or
    /// unpinned neighbours; at a section's edge nothing happens.
    pub(crate) fn move_community(&mut self, community: &ChatId, up: bool, cx: &mut Context<Self>) {
        if let Some(prefs) = moved_prefs(&self.communities, &self.prefs, community, up) {
            self.arrange(prefs, cx);
        }
    }

    /// Whether `community` can move up or down from where it sits.
    pub(crate) fn can_move(&self, community: &ChatId, up: bool) -> bool {
        // Asked for every community on every draw, so no allocation:
        // a neighbour in the same pinned or unpinned section.
        let Some(at) = self.communities.iter().position(|one| &one.id == community) else {
            return false;
        };
        let neighbour = if up { at.checked_sub(1) } else { Some(at + 1) };
        neighbour
            .and_then(|at| self.communities.get(at))
            .is_some_and(|one| self.pref(&one.id).pinned == self.pref(community).pinned)
    }

    /// Takes `prefs` as the arrangement, shows it at once and keeps
    /// it in the store in the background.
    fn arrange(&mut self, prefs: Vec<(ChatId, CommunityPref)>, cx: &mut Context<Self>) {
        if self.store.is_none() {
            self.arranged_early
                .extend(prefs.iter().map(|(id, _)| id.clone()));
        }
        for (id, pref) in &prefs {
            self.prefs.insert(id.clone(), *pref);
        }
        sort_communities(&mut self.communities, &self.prefs);
        self.keep_prefs(prefs, cx);
        cx.notify();
    }

    /// Writes `prefs` to the store off the UI thread.
    fn keep_prefs(&self, prefs: Vec<(ChatId, CommunityPref)>, cx: &mut Context<Self>) {
        if prefs.is_empty() {
            return;
        }
        let store = self.store.clone();
        cx.background_spawn(async move {
            if let Some(mut store) = lock(store.as_ref())
                && let Err(error) = store.keep_prefs(&prefs)
            {
                tracing::error!(%error, "could not keep the community arrangement");
            }
        })
        .detach();
    }

    /// Joins `group` of `community`.
    pub(crate) fn join(&mut self, community: &ChatId, group: &ChatId, cx: &mut Context<Self>) {
        if !self.joining.insert(group.clone()) {
            return;
        }
        cx.notify();
        let joining = self
            .protocol
            .read(cx)
            .join_community_group(community, group, cx);
        let group = group.clone();
        cx.spawn(async move |this, cx| {
            let joined = joining.await;
            let _ = this.update(cx, |book, cx| {
                book.joining.remove(&group);
                match joined {
                    Ok(()) => {
                        book.member_of.insert(group);
                    }
                    Err(error) => tracing::warn!(%error, "could not join a community's group"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The store, unless a panic while it was held left it unusable.
fn lock(store: Option<&Arc<Mutex<Store>>>) -> Option<std::sync::MutexGuard<'_, Store>> {
    store?
        .lock()
        .map_err(|_| tracing::error!("the community store was left unusable"))
        .ok()
}
