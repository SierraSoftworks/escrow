//! Escrows and the encrypted originals that belong to them.

use escrow_api::{Custody, State};
use escrow_proof::{Proof, Words};
use human_errors::Error;
use jiff::Timestamp;
use rusqlite::types::{FromSqlError, FromSqlResult, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::accounts::UserId;
use super::{Database, Stamp};
use crate::crypto::{KeyId, Sealed};

#[derive(Debug, Clone)]
pub struct StoredEscrow {
    pub proof: Proof,
    pub user_id: Option<UserId>,
    pub label: String,
    pub custody: Custody,
    pub state: State,
    /// The key that everything below is sealed with.
    pub key_id: Option<KeyId>,
    pub salt: Option<Sealed>,
    pub original: Option<StoredOriginal>,
    pub created_at: Timestamp,
    pub released_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
}

/// The sealed key to an original's content, and its sealed description.
#[derive(Debug, Clone)]
pub struct StoredOriginal {
    pub key: Sealed,
    pub details: Sealed,
}

pub struct NewStoredEscrow {
    pub proof: Proof,
    pub user_id: UserId,
    pub label: String,
    pub custody: Custody,
    pub secrets: NewSecrets,
}

/// Secrets to add to an escrow, all of them already encrypted.
#[derive(Default)]
pub struct NewSecrets {
    /// A new key that sealed the rest, unless the escrow has one already.
    pub key: Option<(KeyId, Sealed)>,
    pub salt: Option<Sealed>,
    pub original: Option<(StoredOriginal, Vec<Vec<u8>>)>,
}

pub enum Registered {
    Yes(Box<StoredEscrow>),
    /// The proof belongs to an escrow already.
    AlreadySealed,
    /// A different proof has the same six words.
    WordsTaken,
}

/// How a sealed or released escrow ends.
#[derive(Debug, Clone, Copy)]
pub enum Ending {
    Withdraw,
    Erase,
}

const COLUMNS: &str = "proof, user_id, label, custody, state, sealed_salt, sealed_key, \
                       sealed_original, created_at, released_at, ended_at, key_id";

impl StoredEscrow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let key: Option<SealedColumn> = row.get(6)?;
        let details: Option<SealedColumn> = row.get(7)?;
        Ok(Self {
            proof: Proof::from_bytes(row.get(0)?),
            user_id: row.get::<_, Option<i64>>(1)?.map(UserId::from_row),
            label: row.get(2)?,
            custody: row.get::<_, Name<Custody>>(3)?.0,
            state: row.get::<_, Name<State>>(4)?.0,
            key_id: row.get(11)?,
            salt: row.get::<_, Option<SealedColumn>>(5)?.map(|s| s.0),
            original: key.zip(details).map(|(key, details)| StoredOriginal {
                key: key.0,
                details: details.0,
            }),
            created_at: row.get::<_, Stamp>(8)?.get(),
            released_at: row.get::<_, Option<Stamp>>(9)?.map(Stamp::get),
            ended_at: row.get::<_, Option<Stamp>>(10)?.map(Stamp::get),
        })
    }
}

impl Database {
    pub async fn register(&self, new: NewStoredEscrow) -> Result<Registered, Error> {
        let key_id = self.keep_key(&new.secrets).await?;
        let registered = self
            .write(move |tx| {
                if find(tx, "proof", new.proof.as_bytes())?.is_some() {
                    return Ok(Registered::AlreadySealed);
                }
                let words = new.proof.words().to_bytes();
                if find(tx, "words", &words)?.is_some() {
                    return Ok(Registered::WordsTaken);
                }

                let (original, segments) = new.secrets.original.unzip();
                tx.execute(
                    "INSERT INTO escrows (proof, user_id, words, label, custody, state, \
                 sealed_salt, sealed_key, sealed_original, created_at, key_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        new.proof.as_bytes(),
                        new.user_id.get(),
                        words,
                        new.label,
                        Name(new.custody),
                        Name(State::Sealed),
                        new.secrets.salt.map(SealedColumn),
                        original.as_ref().map(|o| SealedColumn(o.key.clone())),
                        original.map(|o| SealedColumn(o.details)),
                        Stamp::now(),
                        key_id,
                    ],
                )?;
                insert_segments(tx, &new.proof, segments.unwrap_or_default())?;
                find(tx, "proof", new.proof.as_bytes())?
                    .map(|escrow| Registered::Yes(Box::new(escrow)))
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)
            })
            .await?;
        if let (Some(id), Registered::AlreadySealed | Registered::WordsTaken) =
            (key_id, &registered)
        {
            self.vault.discard(id).await?;
        }
        Ok(registered)
    }

    /// Stores a new key before anything sealed with it, so that a crash in between can leave a
    /// key without an escrow but never an escrow without its key.
    async fn keep_key(&self, secrets: &NewSecrets) -> Result<Option<KeyId>, Error> {
        let Some((id, key)) = &secrets.key else {
            return Ok(None);
        };
        self.vault.put(*id, key.clone()).await?;
        Ok(Some(*id))
    }

    /// The key to an escrow, sealed with the server's own.
    pub async fn escrow_key(&self, id: KeyId) -> Result<Option<Sealed>, Error> {
        self.vault.get(id).await
    }

    /// Destroys the keys to every escrow that has ended.
    ///
    /// An escrow remembers its key until this succeeds, so a failure or a crash only delays it.
    pub async fn destroy_ended_keys(&self) -> Result<(), Error> {
        let ended: Vec<KeyId> = self
            .read(|c| {
                c.prepare(
                    "SELECT key_id FROM escrows
                     WHERE key_id IS NOT NULL AND state IN ('withdrawn', 'erased')",
                )?
                .query_map([], |row| row.get(0))?
                .collect()
            })
            .await?;
        if ended.is_empty() {
            return Ok(());
        }
        self.vault.destroy(ended.clone()).await?;
        self.write(move |tx| {
            for id in ended {
                tx.execute("UPDATE escrows SET key_id = NULL WHERE key_id = ?1", [id])?;
            }
            Ok(())
        })
        .await
    }

    /// How many escrows need a key, and how many of those keys are missing.
    pub async fn missing_keys(&self) -> Result<(usize, usize), Error> {
        let needed: Vec<KeyId> = self
            .read(|c| {
                c.prepare("SELECT key_id FROM escrows WHERE sealed_salt IS NOT NULL")?
                    .query_map([], |row| row.get(0))?
                    .collect()
            })
            .await?;
        let held = self.vault.ids().await?;
        let missing = needed.iter().filter(|id| !held.contains(*id)).count();
        Ok((needed.len(), missing))
    }

    pub async fn escrow(&self, proof: Proof) -> Result<Option<StoredEscrow>, Error> {
        self.read(move |c| find(c, "proof", proof.as_bytes())).await
    }

    pub async fn escrow_by_words(&self, words: Words) -> Result<Option<StoredEscrow>, Error> {
        self.read(move |c| find(c, "words", &words.to_bytes()))
            .await
    }

    /// An account's own escrows, newest first, starting after `before`.
    pub async fn escrows_of(
        &self,
        user: UserId,
        before: Option<Proof>,
        limit: usize,
    ) -> Result<Vec<StoredEscrow>, Error> {
        self.read(move |c| {
            let sql = format!(
                "SELECT {COLUMNS} FROM escrows
                 WHERE user_id = ?1 AND (?2 IS NULL OR (created_at, proof) <
                   (SELECT created_at, proof FROM escrows WHERE proof = ?2 AND user_id = ?1))
                 ORDER BY created_at DESC, proof DESC LIMIT ?3"
            );
            c.prepare(&sql)?
                .query_map(
                    params![user.get(), before.map(|p| *p.as_bytes()), limit as i64],
                    StoredEscrow::read,
                )?
                .collect()
        })
        .await
    }

    /// Releases an escrow, adding anything the server didn't have.
    ///
    /// Returns nothing, having done nothing, unless `user` owns it and it is still sealed.
    pub async fn release(
        &self,
        proof: Proof,
        user: UserId,
        secrets: NewSecrets,
    ) -> Result<Option<StoredEscrow>, Error> {
        let key_id = self.keep_key(&secrets).await?;
        let released = self
            .write(move |tx| {
                let (original, segments) = secrets.original.unzip();
                let updated = tx.execute(
                    "UPDATE escrows SET state = ?3, released_at = ?4, \
                   sealed_salt = COALESCE(sealed_salt, ?5), \
                   sealed_key = COALESCE(sealed_key, ?6), \
                   sealed_original = COALESCE(sealed_original, ?7), \
                   key_id = COALESCE(key_id, ?9) \
                 WHERE proof = ?1 AND user_id = ?2 AND state = ?8",
                    params![
                        proof.as_bytes(),
                        user.get(),
                        Name(State::Released),
                        Stamp::now(),
                        secrets.salt.map(SealedColumn),
                        original.as_ref().map(|o| SealedColumn(o.key.clone())),
                        original.map(|o| SealedColumn(o.details)),
                        Name(State::Sealed),
                        key_id,
                    ],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                insert_segments(tx, &proof, segments.unwrap_or_default())?;
                find(tx, "proof", proof.as_bytes())
            })
            .await?;
        if let (Some(id), None) = (key_id, &released) {
            self.vault.discard(id).await?;
        }
        Ok(released)
    }

    /// Deletes everything secret about an escrow, and records how it ended. Follow it with
    /// [`Database::destroy_ended_keys`], in case any of that lingers in the file.
    ///
    /// Returns nothing, having done nothing, unless `user` owns it and it is in the right state.
    pub async fn end(
        &self,
        proof: Proof,
        user: UserId,
        ending: Ending,
    ) -> Result<Option<StoredEscrow>, Error> {
        let (from, to) = match ending {
            Ending::Withdraw => (State::Sealed, State::Withdrawn),
            Ending::Erase => (State::Released, State::Erased),
        };
        self.write(move |tx| {
            let updated = tx.execute(
                "UPDATE escrows SET state = ?4, ended_at = ?5, \
                   sealed_salt = NULL, sealed_key = NULL, sealed_original = NULL \
                 WHERE proof = ?1 AND user_id = ?2 AND state = ?3",
                params![
                    proof.as_bytes(),
                    user.get(),
                    Name(from),
                    Name(to),
                    Stamp::now()
                ],
            )?;
            if updated == 0 {
                return Ok(None);
            }
            tx.execute(
                "DELETE FROM escrow_segments WHERE proof = ?1",
                [proof.as_bytes()],
            )?;
            find(tx, "proof", proof.as_bytes())
        })
        .await
    }

    pub async fn segment(&self, proof: Proof, seq: u64) -> Result<Option<Vec<u8>>, Error> {
        self.read(move |c| {
            c.query_row(
                "SELECT data FROM escrow_segments WHERE proof = ?1 AND seq = ?2",
                (proof.as_bytes(), seq as i64),
                |row| row.get(0),
            )
            .optional()
        })
        .await
    }

    /// The ids of the server's keys that anything in the database depends on.
    pub async fn keys_in_use(&self) -> Result<Vec<String>, Error> {
        self.vault.protected_by().await
    }
}

/// Finds an escrow by one of its two unique columns.
fn find(
    c: &rusqlite::Connection,
    column: &'static str,
    value: &[u8],
) -> rusqlite::Result<Option<StoredEscrow>> {
    let sql = format!("SELECT {COLUMNS} FROM escrows WHERE {column} = ?1");
    c.query_row(&sql, [value], StoredEscrow::read).optional()
}

fn insert_segments(
    tx: &Transaction<'_>,
    proof: &Proof,
    segments: Vec<Vec<u8>>,
) -> rusqlite::Result<()> {
    let mut insert =
        tx.prepare("INSERT INTO escrow_segments (proof, seq, data) VALUES (?1, ?2, ?3)")?;
    for (seq, segment) in segments.into_iter().enumerate() {
        insert.execute((proof.as_bytes(), seq as i64, segment))?;
    }
    Ok(())
}

/// A [`Sealed`] value as JSON text.
pub(super) struct SealedColumn(pub(super) Sealed);

impl rusqlite::ToSql for SealedColumn {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        serde_json::to_string(&self.0)
            .map(Into::into)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(err.into()))
    }
}

impl rusqlite::types::FromSql for SealedColumn {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(FromSqlError::other)
    }
}

/// An enum stored by the same name it has in the API.
struct Name<T>(T);

impl<T: serde::Serialize> rusqlite::ToSql for Name<T> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        match serde_json::to_value(&self.0) {
            Ok(serde_json::Value::String(name)) => Ok(name.into()),
            Ok(_) => Err(rusqlite::Error::InvalidQuery),
            Err(err) => Err(rusqlite::Error::ToSqlConversionFailure(err.into())),
        }
    }
}

impl<T: serde::de::DeserializeOwned> rusqlite::types::FromSql for Name<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_value(value.as_str()?.into())
            .map(Self)
            .map_err(FromSqlError::other)
    }
}
