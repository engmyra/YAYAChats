//! How many times WhatsApp was already asked for an address's
//! LID/phone pairing and answered without disclosing it, kept in
//! the chat cache (`chats.db`, table `lid_asks`) so the count
//! survives restarts and relinks of the same account.
//!
//! Every pairing ask path shares this count — the chat list, a
//! group's roster, bubble senders, and sender asks behind a
//! history read, search or export — because each of them used to
//! keep its own in-memory pacing (or none), so an undisclosed
//! address was asked again on every start, every group load and
//! every export, without end. Now an address WhatsApp will not
//! disclose is asked at most [`LID_ASK_CAP`] times in total, then
//! left alone until [`LID_ASK_RETRY_SECS`] after its last ask,
//! when it may be asked once more (and once per such horizon
//! after that, while it stays undisclosed). A disclosed pairing
//! clears the count: the pair is learned, and if the address is
//! ever asked again it starts fresh. A refused ask (offline, rate
//! limit) never counts: it never reached WhatsApp.
//!
//! The table is account data like `people`: a different account's
//! pairing, or an explicit log out, clears it with the chats; a
//! relink of the same account keeps it. Nothing here deletes or
//! moves the database file.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use natizap_protocol::ChatId;

/// How many undisclosed pairing asks one address gets in total,
/// across runs and across every ask path, before it is left
/// alone until the retry horizon. Asking once and never again
/// left saved people raw and split whenever the first answer
/// came back empty (the pairing is often disclosed only after
/// the connection settles); asking without a cap spins against
/// the contacts rate limit, run after run.
pub const LID_ASK_CAP: i64 = 5;

/// The shortest wait between two counted asks for one address,
/// so the chat list, a roster load and a bubble ask landing in
/// the same minute ask once between them, not three times.
pub const LID_ASK_MIN_GAP_SECS: i64 = 60;

/// How long an address at the cap is left alone before one more
/// ask: WhatsApp may disclose later what it would not disclose
/// now, but not on every start.
pub const LID_ASK_RETRY_SECS: i64 = 30 * 24 * 60 * 60;

/// Now, in Unix seconds, as `asked_at` is kept.
#[must_use]
pub fn lid_ask_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Whether an address asked `asks` times without disclosure, the
/// last at `asked_at` (Unix seconds), may be asked again at
/// `now`: under the cap after the shortest gap, at or over the
/// cap only after the retry horizon.
#[must_use]
pub fn lid_ask_is_due(asks: i64, asked_at: i64, now: i64) -> bool {
    if asks < LID_ASK_CAP {
        now.saturating_sub(asked_at) >= LID_ASK_MIN_GAP_SECS
    } else {
        now.saturating_sub(asked_at) >= LID_ASK_RETRY_SECS
    }
}

fn open(chats_db: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let connection = rusqlite::Connection::open(chats_db)?;
    connection.busy_timeout(std::time::Duration::from_millis(250))?;
    // The migration creates the table; creating it here too
    // covers an ask landing before the chat store first opened
    // (or a cache whose version ran ahead without it), and never
    // touches chat data.
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS lid_asks (
            address TEXT PRIMARY KEY,
            asks INTEGER NOT NULL,
            asked_at INTEGER NOT NULL
        );",
    )?;
    Ok(connection)
}

/// The addresses in `addresses` that may be asked for their
/// pairing at `now`, in the order given: never asked, under the
/// cap and past the shortest gap, or at the cap and past the
/// retry horizon. Best-effort: a cache that cannot be read
/// leaves every address due, as before this count existed,
/// rather than leaving names raw for good.
#[must_use]
pub fn lid_asks_due(chats_db: &Path, addresses: &[ChatId], now: i64) -> Vec<ChatId> {
    if addresses.is_empty() {
        return Vec::new();
    }
    let counted = open(chats_db).and_then(|connection| {
        let mut statement = connection.prepare("SELECT address, asks, asked_at FROM lid_asks")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    });
    let counted: HashMap<String, (i64, i64)> = match counted {
        Ok(rows) => rows
            .into_iter()
            .map(|(address, asks, asked_at)| (address, (asks, asked_at)))
            .collect(),
        Err(error) => {
            tracing::debug!(%error, "lid pairing ask counts unreadable; asking as before");
            return addresses.to_vec();
        }
    };
    addresses
        .iter()
        .filter(|address| {
            counted
                .get(address.as_str())
                .is_none_or(|(asks, asked_at)| lid_ask_is_due(*asks, *asked_at, now))
        })
        .cloned()
        .collect()
}

/// Records one answered pairing ask at `now`: every address in
/// `answered` that `disclosed` does not pair counts one more
/// undisclosed ask, and every disclosed pair clears the count
/// under both its addresses. Refused asks are not recorded —
/// the caller passes only addresses WhatsApp answered for.
/// Best-effort: a cache that cannot be written simply keeps the
/// old count, and the cap is reached one ask later.
pub fn lid_asks_record(
    chats_db: &Path,
    answered: &[ChatId],
    disclosed: &[(ChatId, ChatId)],
    now: i64,
) {
    if answered.is_empty() && disclosed.is_empty() {
        return;
    }
    let recorded = open(chats_db).and_then(|mut connection| {
        let tx = connection.transaction()?;
        {
            let mut clear = tx.prepare_cached("DELETE FROM lid_asks WHERE address = ?1")?;
            for (lid, phone) in disclosed {
                clear.execute([lid.as_str()])?;
                clear.execute([phone.as_str()])?;
            }
            let mut count = tx.prepare_cached(
                "INSERT INTO lid_asks (address, asks, asked_at) VALUES (?1, 1, ?2)
                 ON CONFLICT(address) DO UPDATE SET asks = asks + 1, asked_at = ?2",
            )?;
            for address in answered {
                let paired = disclosed
                    .iter()
                    .any(|(lid, phone)| address == lid || address == phone);
                if !paired {
                    count.execute(rusqlite::params![address.as_str(), now])?;
                }
            }
        }
        tx.commit()
    });
    if let Err(error) = recorded {
        tracing::debug!(%error, "lid pairing ask count not recorded");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_under_the_cap_after_the_gap_and_at_the_cap_after_the_horizon() {
        let asked_at = 1_000_000;
        // Under the cap: the shortest gap paces, then due again.
        assert!(!lid_ask_is_due(1, asked_at, asked_at));
        assert!(!lid_ask_is_due(
            1,
            asked_at,
            asked_at + LID_ASK_MIN_GAP_SECS - 1
        ));
        assert!(lid_ask_is_due(1, asked_at, asked_at + LID_ASK_MIN_GAP_SECS));
        assert!(lid_ask_is_due(
            LID_ASK_CAP - 1,
            asked_at,
            asked_at + LID_ASK_MIN_GAP_SECS
        ));
        // At the cap: no ask until the retry horizon, then one.
        assert!(!lid_ask_is_due(
            LID_ASK_CAP,
            asked_at,
            asked_at + LID_ASK_RETRY_SECS - 1
        ));
        assert!(lid_ask_is_due(
            LID_ASK_CAP,
            asked_at,
            asked_at + LID_ASK_RETRY_SECS
        ));
        // Past the cap (the horizon ask also went undisclosed):
        // one ask per horizon, not a fresh run of asks.
        assert!(!lid_ask_is_due(
            LID_ASK_CAP + 1,
            asked_at,
            asked_at + LID_ASK_MIN_GAP_SECS
        ));
        assert!(lid_ask_is_due(
            LID_ASK_CAP + 1,
            asked_at,
            asked_at + LID_ASK_RETRY_SECS
        ));
    }

    #[test]
    fn counts_survive_and_a_disclosed_pair_clears_both_addresses() {
        let path =
            std::env::temp_dir().join(format!("yayachats-lid-asks-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let lid = ChatId::new("270450215149696@lid");
        let phone = ChatId::new("260777000000@s.whatsapp.net");
        let now = 1_000_000;
        // Never asked: due.
        assert_eq!(
            lid_asks_due(&path, std::slice::from_ref(&lid), now),
            [lid.clone()]
        );
        // Asked and undisclosed up to the cap: no longer due,
        // however the asks were spread over runs and paths.
        for round in 0..LID_ASK_CAP {
            let at = now + round * LID_ASK_MIN_GAP_SECS;
            assert_eq!(
                lid_asks_due(&path, std::slice::from_ref(&lid), at),
                [lid.clone()],
                "round {round}"
            );
            lid_asks_record(&path, std::slice::from_ref(&lid), &[], at);
        }
        let capped_at = now + (LID_ASK_CAP - 1) * LID_ASK_MIN_GAP_SECS;
        assert!(lid_asks_due(&path, std::slice::from_ref(&lid), capped_at + 3600).is_empty());
        // Due again only after the horizon.
        assert_eq!(
            lid_asks_due(
                &path,
                std::slice::from_ref(&lid),
                capped_at + LID_ASK_RETRY_SECS
            ),
            [lid.clone()]
        );
        // A disclosed pair clears the count under both addresses.
        lid_asks_record(
            &path,
            std::slice::from_ref(&phone),
            &[(lid.clone(), phone.clone())],
            capped_at + LID_ASK_RETRY_SECS,
        );
        assert_eq!(
            lid_asks_due(&path, &[lid, phone.clone()], capped_at),
            [ChatId::new("270450215149696@lid"), phone]
        );
        let _ = std::fs::remove_file(&path);
    }
}
