//! The stores keep where their files are as full paths; a backup restored
//! into another data folder, on another computer or for another user,
//! points them at the new one.

use std::path::Path;

use rusqlite::Connection;

use crate::BackupError;

/// Rewrites every text in the database at `database` that starts with the
/// folder `from` to start with `to`. Every ordinary table is read, so no
/// store's layout is assumed; full-text indexes follow their tables.
pub(crate) fn moved(database: &Path, from: &Path, to: &Path) -> Result<(), BackupError> {
    if from == to {
        return Ok(());
    }
    let started = std::time::Instant::now();
    let (from, to) = (folder(from), folder(to));
    let fail = |error| BackupError::database(database, error);
    let connection = Connection::open(database).map_err(fail)?;
    // fix584: messages.db is SQLCipher-encrypted (fix555); opening
    // it keyless failed "file is not a database", finish_into
    // errored before clearing restore.pending, and the restore
    // progress window repeated every startup.
    if database.file_name().is_some_and(|n| n == "messages.db") {
        crate::archive::apply_key(&connection, database).map_err(fail)?;
    }
    let tables: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%'",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()
        })
        .map_err(fail)?;
    // A full-text index's own tables are written through it alone.
    let virtuals: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_master WHERE sql LIKE 'CREATE VIRTUAL%'")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()
        })
        .map_err(fail)?;
    connection.execute_batch("BEGIN").map_err(fail)?;
    for table in tables.iter().filter(|table| {
        !virtuals
            .iter()
            .any(|index| table.starts_with(&format!("{index}_")))
    }) {
        let columns: Vec<(String, String)> = connection
            .prepare(&format!("PRAGMA table_info({})", quoted(table)))
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| Ok((row.get(1)?, row.get(2)?)))?
                    .collect::<Result<_, _>>()
            })
            .map_err(fail)?;
        for (column, kind) in columns {
            if !kind.eq_ignore_ascii_case("TEXT") && !kind.is_empty() {
                continue;
            }
            if !matches!(column.as_str(), "media_file" | "media_poster" | "file") {
                continue;
            }
            let column = quoted(&column);
            // fix597: stored paths may carry either separator
            // (Windows writes `\`, imports and older stores `/`);
            // rewrite both spellings of the old folder, each to
            // the same spelling of the new one.
            for (from, to) in [
                (from.clone(), to.clone()),
                (from.replace('\\', "/"), to.replace('\\', "/")),
                (from.replace('/', "\\"), to.replace('/', "\\")),
            ] {
                connection
                    .execute(
                        &format!(
                            "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1) \
                             WHERE typeof({column}) = 'text' AND substr({column}, 1, length(?1)) = ?1",
                            table = quoted(table),
                        ),
                        [&from, &to],
                    )
                    .map_err(fail)?;
            }
        }
    }
    connection.execute_batch("COMMIT").map_err(fail)?;
    tracing::info!(database = %database.display(), elapsed_ms = started.elapsed().as_millis(), "stored paths updated");
    Ok(())
}

/// `dir` as paths inside it start.
fn folder(dir: &Path) -> String {
    let mut text = dir.to_string_lossy().into_owned();
    if !text.ends_with(std::path::MAIN_SEPARATOR) {
        text.push(std::path::MAIN_SEPARATOR);
    }
    text
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_paths_into_the_old_folder_at_the_new_one() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("natizap-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("messages.db");
        let connection = Connection::open(&path)?;
        connection.execute_batch(
            "CREATE TABLE messages (id TEXT, file TEXT, text TEXT, size INTEGER);
             INSERT INTO messages VALUES ('1', '/home/a/natizap/media/x.jpg', '/home/a/natizap/ is mine', 3);
             INSERT INTO messages VALUES ('2', NULL, 'hello', NULL);
             INSERT INTO messages VALUES ('3', '/home/ab/natizap/media/y.jpg', NULL, 1);",
        )?;
        drop(connection);
        moved(
            &path,
            Path::new("/home/a/natizap"),
            Path::new("/home/b/data/natizap"),
        )?;
        let connection = Connection::open(&path)?;
        let rows: Vec<(Option<String>, Option<String>)> = connection
            .prepare("SELECT file, text FROM messages ORDER BY id")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            rows,
            [
                (
                    Some("/home/b/data/natizap/media/x.jpg".into()),
                    Some("/home/a/natizap/ is mine".into())
                ),
                (None, Some("hello".into())),
                (Some("/home/ab/natizap/media/y.jpg".into()), None),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
