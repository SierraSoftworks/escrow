//! Numbered SQL files, each applied once and in order.
//!
//! Never edit one that has been released: databases that already ran it would not get the change.
//! Add another instead.

use human_errors::{Error, ResultExt, user};
use include_dir::{Dir, include_dir};
use rusqlite::TransactionBehavior;
use tokio_rusqlite::Connection;

use super::{ADVICE_DATABASE, Stamp};

static FILES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/migrations");

/// The files in order. `every_migration_is_numbered` checks that their names are right.
fn all() -> Vec<(i64, &'static str, &'static str)> {
    let mut all: Vec<_> = FILES
        .files()
        .filter_map(|file| {
            let name = file.path().to_str()?;
            let id = name.split_once('_')?.0.parse().ok()?;
            Some((id, name, file.contents_utf8()?))
        })
        .collect();
    all.sort_unstable();
    all
}

pub async fn apply(connection: &Connection) -> Result<(), Error> {
    let all = all();
    let newest = all.last().map_or(0, |(id, ..)| *id);

    let found = connection
        .call(move |c| {
            // One transaction, so a failure part way leaves the database as it was.
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                   id         INTEGER PRIMARY KEY,
                   name       TEXT NOT NULL,
                   applied_at TEXT NOT NULL
                 ) STRICT",
            )?;
            let current: i64 = tx.query_row(
                "SELECT COALESCE(MAX(id), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )?;
            for (id, name, sql) in all.into_iter().filter(|(id, ..)| *id > current) {
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (id, name, applied_at) VALUES (?1, ?2, ?3)",
                    (id, name, Stamp::now()),
                )?;
                tracing::info!(migration = name, "Updated the database.");
            }
            tx.commit()?;
            Ok::<_, rusqlite::Error>(current)
        })
        .await
        .wrap_system_err(
            "We could not update the database's tables.",
            ADVICE_DATABASE,
        )?;

    if found > newest {
        return Err(user(
            "The database was last used by a newer version of Escrow.",
            &["Run that version again, or restore a backup made before you upgraded."],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_is_numbered() {
        let all = all();
        assert_eq!(all.len(), FILES.files().count());
        for (index, (id, name, _)) in all.iter().enumerate() {
            assert_eq!(*id, index as i64 + 1, "{name}");
        }
    }

    #[tokio::test]
    async fn they_run_once_and_a_newer_database_is_refused() {
        let connection = Connection::open_in_memory().await.unwrap();
        apply(&connection).await.unwrap();
        apply(&connection).await.unwrap();

        connection
            .call(|c| {
                c.execute(
                    "INSERT INTO schema_migrations VALUES (999, 'later', 'now')",
                    [],
                )
            })
            .await
            .unwrap();
        assert!(apply(&connection).await.is_err());
    }

    #[tokio::test]
    async fn every_table_is_strict() {
        let connection = Connection::open_in_memory().await.unwrap();
        apply(&connection).await.unwrap();
        let loose: Vec<String> = connection
            .call(|c| {
                c.prepare("SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND NOT strict AND name NOT LIKE 'sqlite_%'")?
                    .query_map([], |row| row.get(0))?
                    .collect()
            })
            .await
            .unwrap();
        assert_eq!(loose, Vec::<String>::new());
    }
}
