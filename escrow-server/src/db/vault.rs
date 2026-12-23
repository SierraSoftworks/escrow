//! The key to each escrow, in a small database of its own.
//!
//! Everything secret about an escrow is encrypted under its key, so destroying the key destroys
//! the rest, wherever copies of it linger. SQLite can leave such copies: moving a row between
//! pages doesn't clear the place it came from, even with `secure_delete`. Only `VACUUM` rebuilds
//! the whole file, and that is quick enough to do every time because this one is so small.
//!
//! One connection does everything, so no reader of ours can hold up clearing the log.

use std::collections::HashSet;
use std::path::Path;

use human_errors::{Error, ResultExt, system};
use rusqlite::{OptionalExtension, params};
use tokio_rusqlite::Connection;

use super::escrows::SealedColumn;
use super::{ADVICE_DATABASE, prepare};
use crate::crypto::{KeyId, Sealed};

#[derive(Clone)]
pub struct Vault(Connection);

impl Vault {
    pub async fn open(path: &Path) -> Result<Self, Error> {
        let connection = Connection::open(path).await.wrap_user_err(
            format!("We could not open the database '{}'.", path.display()),
            ADVICE_DATABASE,
        )?;
        connection
            .call(|c| {
                prepare(c)?;
                c.execute_batch(
                    "CREATE TABLE IF NOT EXISTS escrow_keys (
                       id         BLOB PRIMARY KEY CHECK (length(id) = 16),
                       sealed_key TEXT NOT NULL
                     ) STRICT",
                )
            })
            .await
            .wrap_system_err(
                "We could not prepare the database of keys.",
                ADVICE_DATABASE,
            )?;
        Ok(Self(connection))
    }

    async fn call<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        self.0
            .call(|c| f(c))
            .await
            .wrap_system_err("We could not use the database of keys.", ADVICE_DATABASE)
    }

    pub async fn put(&self, id: KeyId, key: Sealed) -> Result<(), Error> {
        self.call(move |c| {
            c.execute(
                "INSERT INTO escrow_keys (id, sealed_key) VALUES (?1, ?2)",
                params![id, SealedColumn(key)],
            )
            .map(drop)
        })
        .await
    }

    pub async fn get(&self, id: KeyId) -> Result<Option<Sealed>, Error> {
        self.call(move |c| {
            c.query_row(
                "SELECT sealed_key FROM escrow_keys WHERE id = ?1",
                [id],
                |row| row.get::<_, SealedColumn>(0),
            )
            .optional()
        })
        .await
        .map(|key| key.map(|key| key.0))
    }

    /// Removes a key that was never used, so it doesn't matter if a copy lingers.
    pub async fn discard(&self, id: KeyId) -> Result<(), Error> {
        self.call(move |c| {
            c.execute("DELETE FROM escrow_keys WHERE id = ?1", [id])
                .map(drop)
        })
        .await
    }

    /// Destroys keys for good. Succeeds only once no copy is left in the files.
    pub async fn destroy(&self, ids: Vec<KeyId>) -> Result<(), Error> {
        let cleared = self
            .call(move |c| {
                for id in ids {
                    c.execute("DELETE FROM escrow_keys WHERE id = ?1", [id])?;
                }
                c.execute_batch("VACUUM")?;
                c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok(row.get::<_, i64>(0)? == 0)
                })
            })
            .await?;
        if cleared {
            Ok(())
        } else {
            Err(system(
                "Something else is using the database of keys, so a deleted key could still be in its log.",
                &[
                    "Close any other program that has it open. We will try again within ten minutes.",
                ],
            ))
        }
    }

    pub async fn ids(&self) -> Result<HashSet<KeyId>, Error> {
        self.call(|c| {
            c.prepare("SELECT id FROM escrow_keys")?
                .query_map([], |row| row.get(0))?
                .collect()
        })
        .await
    }

    /// The ids of the server's keys that protect these ones.
    pub async fn protected_by(&self) -> Result<Vec<String>, Error> {
        self.call(|c| {
            c.prepare("SELECT DISTINCT sealed_key ->> 'kid' FROM escrow_keys")?
                .query_map([], |row| row.get(0))?
                .collect()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{SecretContext, SecretKey, SecretStore};

    /// Copies are left behind when SQLite moves rows between pages. Real keys are all one size,
    /// which makes that rare, so these aren't.
    #[tokio::test]
    async fn no_copy_of_a_destroyed_key_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.sqlite");
        let vault = Vault::open(&path).await.unwrap();
        let store = SecretStore::new(SecretKey::generate().unwrap(), vec![]);
        // Always the same, so that the result is too.
        let mut seed = 47_515u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };

        let (mut live, mut deleted) = (Vec::new(), Vec::new());
        for _ in 0..6000 {
            if below(10) < 6 || live.is_empty() {
                let mut id = KeyId::default();
                id[..8].copy_from_slice(&below(u64::MAX).to_be_bytes());
                let key = vec![0; 32 + below(400) as usize];
                let key = store.seal(&key, SecretContext::EscrowKey(&id)).unwrap();
                vault.put(id, key.clone()).await.unwrap();
                live.push((id, key));
            } else {
                let (id, key) = live.swap_remove(below(live.len() as u64) as usize);
                vault.discard(id).await.unwrap();
                let key = serde_json::to_value(key).unwrap()["c"].clone();
                deleted.push(key.as_str().unwrap()[..40].to_owned());
            }
        }
        let left = || {
            let mut files = std::fs::read(&path).unwrap();
            files.extend(std::fs::read(dir.path().join("keys.sqlite-wal")).unwrap());
            let files = String::from_utf8_lossy(&files);
            deleted.iter().filter(|key| files.contains(*key)).count()
        };

        vault
            .call(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())))
            .await
            .unwrap();
        assert_ne!(
            left(),
            0,
            "deleting was enough, so this test proves nothing"
        );
        vault.destroy(vec![]).await.unwrap();
        assert_eq!(left(), 0);
        for (id, key) in live {
            assert_eq!(vault.get(id).await.unwrap(), Some(key));
        }
    }
}
