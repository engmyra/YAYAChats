//! The communities on disk in `communities.db`, so the Communities place
//! opens at once and offline; WhatsApp is asked again on each connection.

use std::collections::HashMap;
use std::path::Path;

use natizap_protocol::{ChatId, Community, CommunityGroup};
use rusqlite::{Connection, params};

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE communities (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL
    );
    CREATE TABLE groups (
        community TEXT NOT NULL,
        id TEXT NOT NULL,
        name TEXT NOT NULL,
        announcements INTEGER NOT NULL,
        members INTEGER,
        place INTEGER NOT NULL,
        PRIMARY KEY (community, id)
    );",
    // The user's own arrangement of the Communities place, kept
    // apart from the listing above so a refresh from WhatsApp
    // (which replaces `communities` and `groups` wholesale) never
    // loses it, and a community left and rejoined finds it again.
    "CREATE TABLE community_prefs (
        id TEXT PRIMARY KEY,
        pinned INTEGER NOT NULL DEFAULT 0,
        collapsed INTEGER NOT NULL DEFAULT 0,
        place INTEGER
    );",
];

/// How the user arranged one community in the Communities place:
/// pinned above the rest, folded shut, and its manual place.
/// Local only; WhatsApp is never told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CommunityPref {
    pub(crate) pinned: bool,
    pub(crate) collapsed: bool,
    /// Manual place, once the user has moved anything; `None`
    /// sorts by name after every placed community in its section,
    /// so a newly joined community lands at the end of its section
    /// instead of breaking the order the user set.
    pub(crate) place: Option<i64>,
}

/// `communities` in the order shown: pinned first, each section in
/// manual place, then by name.
pub(crate) fn sort_communities(
    communities: &mut [Community],
    prefs: &HashMap<ChatId, CommunityPref>,
) {
    communities.sort_by(|a, b| {
        let (pa, pb) = (
            prefs.get(&a.id).copied().unwrap_or_default(),
            prefs.get(&b.id).copied().unwrap_or_default(),
        );
        pb.pinned
            .cmp(&pa.pinned)
            .then_with(|| {
                pa.place
                    .unwrap_or(i64::MAX)
                    .cmp(&pb.place.unwrap_or(i64::MAX))
            })
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
}

/// The prefs after moving `id` one step up or down in the order
/// shown (`ordered`), or `None` at the edge of its pinned or
/// unpinned section: a move never crosses that edge, pinning is
/// what crosses it. Every community shown is given its place, so
/// the order the user sees is the order kept, name order included.
pub(crate) fn moved_prefs(
    ordered: &[Community],
    prefs: &HashMap<ChatId, CommunityPref>,
    id: &ChatId,
    up: bool,
) -> Option<Vec<(ChatId, CommunityPref)>> {
    let at = ordered.iter().position(|community| &community.id == id)?;
    let other = if up { at.checked_sub(1)? } else { at + 1 };
    let neighbour = ordered.get(other)?;
    let pinned = |community: &Community| prefs.get(&community.id).is_some_and(|pref| pref.pinned);
    if pinned(&ordered[at]) != pinned(neighbour) {
        return None;
    }
    let mut places: Vec<i64> = (0..ordered.len())
        .map(|place| i64::try_from(place).unwrap_or(i64::MAX))
        .collect();
    places.swap(at, other);
    Some(
        ordered
            .iter()
            .zip(places)
            .map(|(community, place)| {
                let mut pref = prefs.get(&community.id).copied().unwrap_or_default();
                pref.place = Some(place);
                (community.id.clone(), pref)
            })
            .collect(),
    )
}

pub(crate) struct Store {
    connection: Connection,
}

impl Store {
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub(crate) fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> rusqlite::Result<Self> {
        // Short lock wait: another copy holding the file must fail
        // fast into the in-memory fallback, never freeze startup
        // for SQLite's default wait.
        connection.busy_timeout(std::time::Duration::from_millis(500))?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let applied = usize::try_from(version).unwrap_or(0);
        for (from, migration) in MIGRATIONS.iter().enumerate().skip(applied) {
            connection.execute_batch(&format!(
                "BEGIN; {migration} PRAGMA user_version = {}; COMMIT;",
                from + 1
            ))?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { connection })
    }

    /// Makes `communities` the ones kept.
    pub(crate) fn keep(&mut self, communities: &[Community]) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM communities", [])?;
        tx.execute("DELETE FROM groups", [])?;
        {
            let mut community_row = tx.prepare_cached("INSERT INTO communities VALUES (?1, ?2)")?;
            let mut group_row =
                tx.prepare_cached("INSERT INTO groups VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for community in communities {
                community_row.execute(params![community.id.as_str(), community.name])?;
                for (place, group) in community.groups.iter().enumerate() {
                    group_row.execute(params![
                        community.id.as_str(),
                        group.id.as_str(),
                        group.name,
                        group.announcements,
                        group.members,
                        i64::try_from(place).unwrap_or(i64::MAX),
                    ])?;
                }
            }
        }
        tx.commit()
    }

    /// The communities kept, by name, their groups in the order kept.
    pub(crate) fn communities(&self) -> rusqlite::Result<Vec<Community>> {
        let mut communities: Vec<Community> = self
            .connection
            .prepare("SELECT id, name FROM communities ORDER BY name COLLATE NOCASE")?
            .query_map([], |row| {
                Ok(Community {
                    id: ChatId::new(&row.get::<_, String>(0)?),
                    name: row.get(1)?,
                    groups: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut groups = self.connection.prepare(
            "SELECT id, name, announcements, members FROM groups
                WHERE community = ?1 ORDER BY place",
        )?;
        for community in &mut communities {
            community.groups = groups
                .query_map(params![community.id.as_str()], |row| {
                    Ok(CommunityGroup {
                        id: ChatId::new(&row.get::<_, String>(0)?),
                        name: row.get(1)?,
                        announcements: row.get(2)?,
                        members: row.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(communities)
    }

    /// Every community arrangement kept, by community.
    pub(crate) fn prefs(&self) -> rusqlite::Result<HashMap<ChatId, CommunityPref>> {
        self.connection
            .prepare("SELECT id, pinned, collapsed, place FROM community_prefs")?
            .query_map([], |row| {
                Ok((
                    ChatId::new(&row.get::<_, String>(0)?),
                    CommunityPref {
                        pinned: row.get(1)?,
                        collapsed: row.get(2)?,
                        place: row.get(3)?,
                    },
                ))
            })?
            .collect()
    }

    /// Keeps `prefs`, replacing each community's earlier arrangement.
    pub(crate) fn keep_prefs(&mut self, prefs: &[(ChatId, CommunityPref)]) -> rusqlite::Result<()> {
        let tx = self.connection.transaction()?;
        {
            let mut row = tx.prepare_cached(
                "INSERT INTO community_prefs VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(id) DO UPDATE SET
                        pinned = excluded.pinned,
                        collapsed = excluded.collapsed,
                        place = excluded.place",
            )?;
            for (id, pref) in prefs {
                row.execute(params![
                    id.as_str(),
                    pref.pinned,
                    pref.collapsed,
                    pref.place
                ])?;
            }
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_runs() -> rusqlite::Result<()> {
        // A fresh store applies every migration: a broken one fails
        // here instead of silently dropping the feature to memory.
        let store = Store::in_memory()?;
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, MIGRATIONS.len() as i64);
        Ok(())
    }

    fn community(id: &str, name: &str, groups: &[(&str, bool)]) -> Community {
        Community {
            id: ChatId::new(id),
            name: name.into(),
            groups: groups
                .iter()
                .map(|(group, announcements)| CommunityGroup {
                    id: ChatId::new(&format!("{group}@g.us")),
                    name: (*group).into(),
                    announcements: *announcements,
                    members: Some(12),
                })
                .collect(),
        }
    }

    #[test]
    fn keeps_communities_by_name_with_their_groups_in_order() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        let school = community("1@g.us", "school", &[("notices", true), ("parents", false)]);
        let block = community("2@g.us", "Block", &[("residents", false)]);
        store.keep(&[school.clone(), block.clone()])?;
        assert_eq!(store.communities()?, [block.clone(), school]);
        store.keep(std::slice::from_ref(&block))?;
        assert_eq!(store.communities()?, [block]);
        Ok(())
    }
    #[test]
    fn a_locked_store_fails_fast_instead_of_freezing_startup() {
        // Another copy holding the file: opening must give up in
        // well under SQLite's default wait, so the caller falls
        // back to memory instead of freezing.
        let path = std::env::temp_dir().join(format!(
            "yayachats-locked-{}-{}.db",
            std::process::id(),
            "communities"
        ));
        let _ = std::fs::remove_file(&path);
        let holder = Connection::open(&path).expect("holder opens");
        holder
            .execute_batch("BEGIN EXCLUSIVE; CREATE TABLE held (x);")
            .expect("holder locks");
        let started = std::time::Instant::now();
        let opened = Store::open(&path);
        assert!(opened.is_err(), "a locked store must not open");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "opening a locked store took {:?}",
            started.elapsed()
        );
        drop(holder);
        let _ = std::fs::remove_file(&path);
    }

    fn names(communities: &[Community]) -> Vec<&str> {
        communities.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn pinned_first_then_manual_place_then_name() {
        let mut communities = vec![
            community("1@g.us", "alpha", &[]),
            community("2@g.us", "beta", &[]),
            community("3@g.us", "gamma", &[]),
            community("4@g.us", "delta", &[]),
        ];
        let prefs = HashMap::from([
            (
                ChatId::new("3@g.us"),
                CommunityPref {
                    pinned: true,
                    collapsed: false,
                    place: Some(5),
                },
            ),
            (
                ChatId::new("2@g.us"),
                CommunityPref {
                    pinned: true,
                    collapsed: true,
                    place: Some(2),
                },
            ),
            (
                ChatId::new("4@g.us"),
                CommunityPref {
                    pinned: false,
                    collapsed: false,
                    place: Some(0),
                },
            ),
        ]);
        sort_communities(&mut communities, &prefs);
        // Pinned beta before gamma by place; unpinned delta placed
        // before unplaced alpha, which keeps name order at the end.
        assert_eq!(names(&communities), ["beta", "gamma", "delta", "alpha"]);
    }

    #[test]
    fn moving_swaps_within_a_section_and_stops_at_its_edge() {
        let ordered = vec![
            community("1@g.us", "pinned", &[]),
            community("2@g.us", "alpha", &[]),
            community("3@g.us", "beta", &[]),
        ];
        let prefs = HashMap::from([(
            ChatId::new("1@g.us"),
            CommunityPref {
                pinned: true,
                collapsed: false,
                place: None,
            },
        )]);
        // Alpha cannot move up past the pinned section, the pinned
        // one cannot move down into the rest, beta is already last.
        assert!(moved_prefs(&ordered, &prefs, &ChatId::new("2@g.us"), true).is_none());
        assert!(moved_prefs(&ordered, &prefs, &ChatId::new("1@g.us"), false).is_none());
        assert!(moved_prefs(&ordered, &prefs, &ChatId::new("3@g.us"), false).is_none());
        // Beta up swaps it with alpha and places every community,
        // the pinned one keeping its pin.
        let moved =
            moved_prefs(&ordered, &prefs, &ChatId::new("3@g.us"), true).expect("beta moves up");
        let prefs: HashMap<_, _> = moved.into_iter().collect();
        assert!(prefs[&ChatId::new("1@g.us")].pinned);
        let mut communities = ordered.clone();
        sort_communities(&mut communities, &prefs);
        assert_eq!(names(&communities), ["pinned", "beta", "alpha"]);
    }

    #[test]
    fn arrangement_survives_a_refresh_and_a_restart() -> rusqlite::Result<()> {
        let path = std::env::temp_dir().join(format!(
            "yayachats-prefs-{}-{}.db",
            std::process::id(),
            "communities"
        ));
        let _ = std::fs::remove_file(&path);
        let alpha = community("1@g.us", "alpha", &[("notices", true)]);
        let beta = community("2@g.us", "beta", &[("chat", false)]);
        let pref = CommunityPref {
            pinned: true,
            collapsed: true,
            place: Some(7),
        };
        {
            let mut store = Store::open(&path)?;
            store.keep(&[alpha.clone(), beta.clone()])?;
            store.keep_prefs(&[(beta.id.clone(), pref)])?;
            // A refresh replaces the listing, beta briefly gone:
            // its arrangement is not the listing's to lose.
            store.keep(std::slice::from_ref(&alpha))?;
            assert_eq!(store.prefs()?[&beta.id], pref);
            store.keep(&[alpha, beta.clone()])?;
        }
        // Restart: reopening the file finds the arrangement, and
        // writing it again replaces rather than duplicates it.
        let mut store = Store::open(&path)?;
        assert_eq!(store.prefs()?[&beta.id], pref);
        let unpinned = CommunityPref {
            pinned: false,
            ..pref
        };
        store.keep_prefs(&[(beta.id.clone(), unpinned)])?;
        assert_eq!(store.prefs()?.len(), 1);
        assert_eq!(store.prefs()?[&beta.id], unpinned);
        drop(store);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }
}
