//! Links that let somebody make an account.

use human_errors::Error;
use jiff::Timestamp;
use rusqlite::Transaction;

use super::accounts::TokenHash;
use super::{Database, Stamp};

/// More than anybody would hand out in a week, so more than this is probably a mistake.
const MAX_INVITES: i64 = 500;

pub struct InviteRow {
    pub id: i64,
    pub used: bool,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

impl Database {
    /// Adds an invite, or returns nothing if there are too many already.
    pub async fn create_invite(
        &self,
        token_hash: TokenHash,
        expires_at: Timestamp,
    ) -> Result<Option<InviteRow>, Error> {
        self.write(move |tx| {
            let count: i64 = tx.query_row("SELECT COUNT(*) FROM invites", [], |row| row.get(0))?;
            if count >= MAX_INVITES {
                return Ok(None);
            }
            tx.query_row(
                "INSERT INTO invites (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)
                 RETURNING id, used, created_at, expires_at",
                (token_hash, Stamp::now(), Stamp::from(expires_at)),
                InviteRow::read,
            )
            .map(Some)
        })
        .await
    }

    /// Those that haven't expired, newest first.
    pub async fn invites(&self) -> Result<Vec<InviteRow>, Error> {
        self.read(|c| {
            c.prepare(
                "SELECT id, used, created_at, expires_at FROM invites
                 WHERE expires_at > ?1 ORDER BY id DESC",
            )?
            .query_map([Stamp::now()], InviteRow::read)?
            .collect()
        })
        .await
    }

    pub async fn can_join(&self, token_hash: TokenHash) -> Result<bool, Error> {
        self.read(move |c| {
            c.prepare(
                "SELECT 1 FROM invites WHERE token_hash = ?1 AND NOT used AND expires_at > ?2",
            )?
            .exists((token_hash, Stamp::now()))
        })
        .await
    }

    pub async fn remove_invite(&self, id: i64) -> Result<bool, Error> {
        self.write(move |tx| Ok(tx.execute("DELETE FROM invites WHERE id = ?1", [id])? > 0))
            .await
    }

    pub async fn remove_expired_invites(&self) -> Result<usize, Error> {
        self.write(|tx| tx.execute("DELETE FROM invites WHERE expires_at <= ?1", [Stamp::now()]))
            .await
    }
}

/// Uses an invite up. Returns `false` if it has gone, expired or been used.
pub(super) fn spend(tx: &Transaction<'_>, token_hash: &TokenHash) -> rusqlite::Result<bool> {
    let spent = tx.execute(
        "UPDATE invites SET used = 1 WHERE token_hash = ?1 AND NOT used AND expires_at > ?2",
        (token_hash, Stamp::now()),
    )?;
    Ok(spent > 0)
}

impl InviteRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            used: row.get(1)?,
            created_at: row.get::<_, Stamp>(2)?.get(),
            expires_at: row.get::<_, Stamp>(3)?.get(),
        })
    }
}
