//! Accounts at an identity provider that sign in to an account here.

use human_errors::Error;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

use super::accounts::{Added, Method, NewSession, Removed, UserId, insert_session, ways_in};
use super::{Database, Stamp};

/// Somebody at an identity provider. Who they are there is hashed at once, and never kept.
#[derive(Debug, Clone)]
pub struct NewIdentity {
    issuer: String,
    subject_hash: [u8; 32],
}

impl NewIdentity {
    pub fn new(issuer: &str, subject: &str) -> Self {
        let subject_hash = Sha256::new()
            .chain_update(b"escrow/identity/v1")
            .chain_update((issuer.len() as u64).to_be_bytes())
            .chain_update(issuer)
            .chain_update(subject)
            .finalize()
            .into();
        Self {
            issuer: issuer.to_owned(),
            subject_hash,
        }
    }
}

pub struct IdentityRow {
    pub id: i64,
    pub issuer: String,
    pub created_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
}

impl Database {
    /// Starts a session if this identity belongs to an account, and returns whether it does.
    pub async fn sign_in_with_identity(
        &self,
        identity: NewIdentity,
        session: NewSession,
    ) -> Result<bool, Error> {
        self.write(move |tx| {
            let found = tx
                .query_row(
                    "UPDATE identities SET last_used_at = ?3 WHERE issuer = ?1 AND subject_hash = ?2
                     RETURNING id, user_id",
                    (&identity.issuer, identity.subject_hash, Stamp::now()),
                    |row| Ok((row.get(0)?, UserId::from_row(row.get(1)?))),
                )
                .optional()?;
            let Some((id, user)) = found else {
                return Ok(false);
            };
            insert_session(tx, user, Method::Identity(id), &session)?;
            Ok(true)
        })
        .await
    }

    /// Lets an identity sign in to an account. It can belong to only one.
    pub async fn link_identity(&self, user: UserId, identity: NewIdentity) -> Result<Added, Error> {
        self.write(move |tx| match owner(tx, &identity)? {
            Some(owner) if owner == user => Ok(Added::Yes),
            Some(_) => Ok(Added::AlreadyRegistered),
            None => {
                insert(tx, user, &identity)?;
                Ok(Added::Yes)
            }
        })
        .await
    }

    /// An account's identities, oldest first.
    pub async fn identities(&self, user: UserId) -> Result<Vec<IdentityRow>, Error> {
        self.read(move |c| {
            c.prepare(
                "SELECT id, issuer, created_at, last_used_at FROM identities
                 WHERE user_id = ?1 ORDER BY id",
            )?
            .query_map([user.get()], |row| {
                Ok(IdentityRow {
                    id: row.get(0)?,
                    issuer: row.get(1)?,
                    created_at: row.get::<_, Stamp>(2)?.get(),
                    last_used_at: row.get::<_, Option<Stamp>>(3)?.map(Stamp::get),
                })
            })?
            .collect()
        })
        .await
    }

    /// Removes an identity, unless the account could never be opened again without it. `issuer` is
    /// the provider in use now.
    pub async fn remove_identity(
        &self,
        user: UserId,
        id: i64,
        issuer: Option<String>,
    ) -> Result<Removed, Error> {
        self.write(move |tx| {
            let found: Option<String> = tx
                .query_row(
                    "SELECT issuer FROM identities WHERE id = ?1 AND user_id = ?2",
                    (id, user.get()),
                    |row| row.get(0),
                )
                .optional()?;
            if found.is_none() {
                return Ok(Removed::NotFound);
            }
            // One from a provider that isn't in use any more is no way in, so it can always go.
            if found == issuer && ways_in(tx, user, issuer.as_deref())? == 1 {
                return Ok(Removed::LastOne);
            }
            tx.execute("DELETE FROM identities WHERE id = ?1", [id])?;
            Ok(Removed::Yes)
        })
        .await
    }
}

pub(super) fn owner(
    tx: &Transaction<'_>,
    identity: &NewIdentity,
) -> rusqlite::Result<Option<UserId>> {
    tx.query_row(
        "SELECT user_id FROM identities WHERE issuer = ?1 AND subject_hash = ?2",
        (&identity.issuer, identity.subject_hash),
        |row| row.get(0).map(UserId::from_row),
    )
    .optional()
}

pub(super) fn insert(
    tx: &Transaction<'_>,
    user: UserId,
    identity: &NewIdentity,
) -> rusqlite::Result<i64> {
    tx.query_row(
        "INSERT INTO identities (user_id, issuer, subject_hash, created_at)
         VALUES (?1, ?2, ?3, ?4) RETURNING id",
        (
            user.get(),
            &identity.issuer,
            identity.subject_hash,
            Stamp::now(),
        ),
        |row| row.get(0),
    )
}
