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

    /// Seals made before accounts had limits must count towards them.
    #[tokio::test]
    async fn existing_originals_are_measured() {
        let connection = Connection::open_in_memory().await.unwrap();
        let stored: i64 = connection
            .call(|c| {
                let all = all();
                c.execute_batch(all[0].2)?;
                c.execute_batch(
                    "INSERT INTO users (id, handle, admin, created_at) VALUES (1, zeroblob(16), 1, 'now');
                     INSERT INTO escrows (proof, user_id, words, label, custody, state, created_at,
                       sealed_salt, sealed_key, sealed_original, key_id)
                       VALUES (zeroblob(32), 1, zeroblob(9), 'x', 'held', 'sealed', 'now',
                         '{}', '{}', '{}', zeroblob(16));
                     INSERT INTO escrow_segments VALUES (zeroblob(32), 0, zeroblob(70)),
                       (zeroblob(32), 1, zeroblob(5));",
                )?;
                c.execute_batch(all[1].2)?;
                c.query_row("SELECT stored_bytes FROM escrows", [], |row| row.get(0))
            })
            .await
            .unwrap();
        assert_eq!(stored, 75);
    }

    /// Nobody should have to sign in again because the server was upgraded.
    #[tokio::test]
    async fn existing_sessions_carry_on() {
        let connection = Connection::open_in_memory().await.unwrap();
        let kept: i64 = connection
            .call(|c| {
                c.pragma_update(None, "foreign_keys", "ON")?;
                let all = all();
                for (_, _, sql) in &all[..3] {
                    c.execute_batch(sql)?;
                }
                c.execute_batch(
                    "INSERT INTO users (id, handle, admin, created_at) VALUES (1, zeroblob(16), 1, 'now');
                     INSERT INTO passkeys (id, user_id, credential_id, public_key, sign_count,
                       backup_eligible, backup_state, created_at)
                       VALUES (7, 1, zeroblob(1), zeroblob(1), 0, 0, 0, 'now');
                     INSERT INTO sessions VALUES (zeroblob(32), 1, 7, 'now', 'later');",
                )?;
                c.execute_batch(all[3].2)?;
                c.query_row(
                    "SELECT COUNT(*) FROM sessions
                     WHERE passkey_id = 7 AND identity_id IS NULL AND expires_at = 'later'",
                    [],
                    |row| row.get(0),
                )
            })
            .await
            .unwrap();
        assert_eq!(kept, 1);
    }

    /// Nobody was asked about forgetting these, so they mustn't be given a date or lose anything.
    #[tokio::test]
    async fn existing_seals_are_kept_without_a_date() {
        let connection = Connection::open_in_memory().await.unwrap();
        let (kept, plan): (i64, String) = connection
            .call(|c| {
                c.pragma_update(None, "foreign_keys", "ON")?;
                let all = all();
                for (_, _, sql) in &all[..4] {
                    c.execute_batch(sql)?;
                }
                c.execute_batch(
                    "INSERT INTO users (id, handle, admin, created_at) VALUES (1, zeroblob(16), 1, 'now');
                     INSERT INTO escrows (proof, user_id, words, label, custody, state, created_at,
                       sealed_salt, sealed_key, sealed_original, key_id)
                       VALUES (zeroblob(32), 1, zeroblob(9), 'x', 'held', 'sealed', 'now',
                         '{}', '{}', '{}', zeroblob(16));
                     INSERT INTO escrow_segments VALUES (zeroblob(32), 0, zeroblob(70));",
                )?;
                c.execute_batch(all[4].2)?;
                let kept = c.query_row(
                    "SELECT COUNT(*) FROM escrows JOIN escrow_segments USING (proof)
                     WHERE expires_at IS NULL AND label = 'x' AND length(data) = 70",
                    [],
                    |row| row.get(0),
                )?;
                let plan = c.query_row(
                    "EXPLAIN QUERY PLAN SELECT proof, key_id FROM escrows WHERE expires_at <= ?1",
                    ["now"],
                    |row| row.get("detail"),
                )?;
                Ok::<_, rusqlite::Error>((kept, plan))
            })
            .await
            .unwrap();
        assert_eq!(kept, 1);
        assert!(plan.contains("escrows_by_expiry"), "{plan}");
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
