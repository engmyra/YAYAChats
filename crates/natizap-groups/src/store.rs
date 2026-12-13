//! The communities on disk in `communities.db`, so the Communities place
//! opens at once and offline; WhatsApp is asked again on each connection.

use std::path::Path;

use natizap_protocol::{ChatId, Community, CommunityGroup};
use rusqlite::{Connection, params};

/// Schema history: `MIGRATIONS[n]` upgrades a store from version `n` to
/// `n + 1`. Stores are migrated, never rebuilt.
const MIGRATIONS: &[&str] = &["CREATE TABLE communities (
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
    );"];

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
}
