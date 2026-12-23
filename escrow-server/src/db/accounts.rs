//! Accounts, their passkeys and their sessions.

use human_errors::Error;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, Transaction};

use super::identities::{self, NewIdentity};
use super::{Database, Stamp, invites};

/// How a passkey refers to its account. Random, so it says nothing about how many there are.
pub type Handle = [u8; 16];

pub type TokenHash = [u8; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserId(i64);

#[derive(Debug, Clone)]
pub struct User {
    pub id: UserId,
    pub handle: Handle,
    pub admin: bool,
    pub created_at: Timestamp,
}

pub struct NewPasskey {
    pub credential_id: Vec<u8>,
    pub public_key: Vec<u8>,
    pub sign_count: u32,
    pub backup_eligible: bool,
    pub backup_state: bool,
}

#[derive(Debug, Clone)]
pub struct PasskeyRow {
    id: i64,
    pub user_id: UserId,
    pub handle: Handle,
    pub credential_id: Vec<u8>,
    pub public_key: Vec<u8>,
    pub sign_count: u32,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub created_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
}

impl PasskeyRow {
    const SELECT: &str = "SELECT p.id, p.user_id, u.handle, p.credential_id, p.public_key, \
         p.sign_count, p.backup_eligible, p.backup_state, p.created_at, p.last_used_at \
         FROM passkeys p JOIN users u ON u.id = p.user_id";

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            user_id: UserId(row.get(1)?),
            handle: row.get(2)?,
            credential_id: row.get(3)?,
            public_key: row.get(4)?,
            sign_count: row.get(5)?,
            backup_eligible: row.get(6)?,
            backup_state: row.get(7)?,
            created_at: row.get::<_, Stamp>(8)?.get(),
            last_used_at: row.get::<_, Option<Stamp>>(9)?.map(Stamp::get),
        })
    }
}

/// How somebody will sign in to a new account.
pub enum NewMethod {
    Passkey(NewPasskey),
    Identity(NewIdentity),
}

/// What started a session. Removing it ends the session.
#[derive(Clone, Copy)]
pub(super) enum Method {
    Passkey(i64),
    Identity(i64),
}

/// A session about to be started.
pub struct NewSession {
    pub token_hash: TokenHash,
    pub expires_at: Timestamp,
}

/// Why somebody may make an account.
#[derive(Debug, Clone, Copy)]
pub enum Grant {
    /// They had the setup token. This account is the administrator's.
    First,
    /// They had the invite with this hash.
    Invite(TokenHash),
    /// Anyone may.
    Open,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Joined {
    Yes,
    /// Their reason no longer holds: somebody else was first, or the invite has been used.
    TooLate,
    AlreadyRegistered,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    Yes,
    AlreadyRegistered,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removed {
    Yes,
    NotFound,
    /// Removing it would lock the account for good.
    LastOne,
}

impl Database {
    pub async fn has_users(&self) -> Result<bool, Error> {
        self.read(any_users).await
    }

    /// Makes an account and signs it in, if `grant` still allows it. Otherwise it does nothing.
    pub async fn create_user(
        &self,
        grant: Grant,
        handle: Handle,
        method: NewMethod,
        session: NewSession,
    ) -> Result<Joined, Error> {
        self.write(move |tx| {
            let registered = match &method {
                NewMethod::Passkey(passkey) => registered(tx, &passkey.credential_id)?,
                NewMethod::Identity(identity) => identities::owner(tx, identity)?.is_some(),
            };
            if registered {
                return Ok(Joined::AlreadyRegistered);
            }
            let allowed = match grant {
                Grant::First => !any_users(tx)?,
                Grant::Invite(token_hash) => invites::spend(tx, &token_hash)?,
                Grant::Open => true,
            };
            if !allowed {
                return Ok(Joined::TooLate);
            }
            let user = insert_user(tx, handle, matches!(grant, Grant::First))?;
            let method = match &method {
                NewMethod::Passkey(passkey) => Method::Passkey(insert_passkey(tx, user, passkey)?),
                NewMethod::Identity(identity) => {
                    Method::Identity(identities::insert(tx, user, identity)?)
                }
            };
            insert_session(tx, user, method, &session)?;
            Ok(Joined::Yes)
        })
        .await
    }

    pub async fn passkey(&self, credential_id: Vec<u8>) -> Result<Option<PasskeyRow>, Error> {
        self.read(move |c| {
            let sql = format!("{} WHERE p.credential_id = ?1", PasskeyRow::SELECT);
            c.query_row(&sql, [credential_id], PasskeyRow::read)
                .optional()
        })
        .await
    }

    /// An account's passkeys, oldest first.
    pub async fn passkeys(&self, user: UserId) -> Result<Vec<PasskeyRow>, Error> {
        self.read(move |c| {
            let sql = format!("{} WHERE p.user_id = ?1 ORDER BY p.id", PasskeyRow::SELECT);
            c.prepare(&sql)?
                .query_map([user.0], PasskeyRow::read)?
                .collect()
        })
        .await
    }

    pub async fn add_passkey(&self, user: UserId, passkey: NewPasskey) -> Result<Added, Error> {
        self.write(move |tx| {
            if registered(tx, &passkey.credential_id)? {
                return Ok(Added::AlreadyRegistered);
            }
            insert_passkey(tx, user, &passkey)?;
            Ok(Added::Yes)
        })
        .await
    }

    /// Removes a passkey, unless the account could never be opened again without it. `issuer` is
    /// the identity provider in use now.
    pub async fn remove_passkey(
        &self,
        user: UserId,
        credential_id: Vec<u8>,
        issuer: Option<String>,
    ) -> Result<Removed, Error> {
        self.write(move |tx| {
            let found = tx
                .prepare("SELECT 1 FROM passkeys WHERE user_id = ?1 AND credential_id = ?2")?
                .exists((user.0, &credential_id))?;
            if !found {
                return Ok(Removed::NotFound);
            }
            if ways_in(tx, user, issuer.as_deref())? == 1 {
                return Ok(Removed::LastOne);
            }
            tx.execute(
                "DELETE FROM passkeys WHERE credential_id = ?1",
                [&credential_id],
            )?;
            Ok(Removed::Yes)
        })
        .await
    }

    /// Records that a passkey was used, and starts a session with it.
    ///
    /// Returns `false`, having done nothing, if the passkey has been removed or its counter
    /// hasn't moved on since it was read, which is how a copied passkey gives itself away.
    pub async fn sign_in(
        &self,
        passkey: &PasskeyRow,
        sign_count: u32,
        backup_state: bool,
        session: NewSession,
    ) -> Result<bool, Error> {
        let (id, user) = (passkey.id, passkey.user_id);
        self.write(move |tx| {
            let updated = tx.execute(
                "UPDATE passkeys SET sign_count = ?2, backup_state = ?3, last_used_at = ?4
                 WHERE id = ?1 AND (?2 > sign_count OR (?2 = 0 AND sign_count = 0))",
                (id, sign_count, backup_state, Stamp::now()),
            )?;
            if updated == 0 {
                return Ok(false);
            }
            insert_session(tx, user, Method::Passkey(id), &session)?;
            Ok(true)
        })
        .await
    }

    pub async fn session_user(&self, token_hash: TokenHash) -> Result<Option<User>, Error> {
        self.read(move |c| {
            c.query_row(
                "SELECT u.id, u.handle, u.admin, u.created_at
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.token_hash = ?1 AND s.expires_at > ?2",
                (token_hash, Stamp::now()),
                |row| {
                    Ok(User {
                        id: UserId(row.get(0)?),
                        handle: row.get(1)?,
                        admin: row.get(2)?,
                        created_at: row.get::<_, Stamp>(3)?.get(),
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn end_session(&self, token_hash: TokenHash) -> Result<(), Error> {
        self.write(move |tx| {
            tx.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])
        })
        .await?;
        Ok(())
    }

    pub async fn remove_expired_sessions(&self) -> Result<usize, Error> {
        self.write(|tx| {
            tx.execute(
                "DELETE FROM sessions WHERE expires_at <= ?1",
                [Stamp::now()],
            )
        })
        .await
    }

    /// Makes another account that is already signed in, without a passkey that works.
    #[cfg(test)]
    pub async fn create_test_user(&self, session: NewSession) {
        let handle: Handle = crate::crypto::random().unwrap();
        let passkey = NewPasskey {
            credential_id: handle.to_vec(),
            public_key: vec![],
            sign_count: 0,
            backup_eligible: false,
            backup_state: false,
        };
        let joined = self
            .create_user(Grant::Open, handle, NewMethod::Passkey(passkey), session)
            .await;
        assert_eq!(joined.unwrap(), Joined::Yes);
    }
}

impl UserId {
    pub(super) fn get(self) -> i64 {
        self.0
    }

    pub(super) fn from_row(id: i64) -> Self {
        Self(id)
    }
}

fn any_users(c: &rusqlite::Connection) -> rusqlite::Result<bool> {
    c.prepare("SELECT 1 FROM users")?.exists([])
}

fn registered(c: &rusqlite::Connection, credential_id: &[u8]) -> rusqlite::Result<bool> {
    c.prepare("SELECT 1 FROM passkeys WHERE credential_id = ?1")?
        .exists([credential_id])
}

fn insert_user(tx: &Transaction<'_>, handle: Handle, admin: bool) -> rusqlite::Result<UserId> {
    tx.query_row(
        "INSERT INTO users (handle, admin, created_at) VALUES (?1, ?2, ?3) RETURNING id",
        (handle, admin, Stamp::now()),
        |row| row.get(0).map(UserId),
    )
}

fn insert_passkey(
    tx: &Transaction<'_>,
    user: UserId,
    passkey: &NewPasskey,
) -> rusqlite::Result<i64> {
    tx.query_row(
        "INSERT INTO passkeys (user_id, credential_id, public_key, sign_count, backup_eligible, \
         backup_state, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
        (
            user.0,
            &passkey.credential_id,
            &passkey.public_key,
            passkey.sign_count,
            passkey.backup_eligible,
            passkey.backup_state,
            Stamp::now(),
        ),
        |row| row.get(0),
    )
}

/// How many different things can sign in to an account.
pub(super) fn ways_in(
    tx: &Transaction<'_>,
    user: UserId,
    issuer: Option<&str>,
) -> rusqlite::Result<i64> {
    tx.query_row(
        "SELECT (SELECT COUNT(*) FROM passkeys WHERE user_id = ?1)
              + (SELECT COUNT(*) FROM identities WHERE user_id = ?1 AND issuer = ?2)",
        (user.0, issuer),
        |row| row.get(0),
    )
}

pub(super) fn insert_session(
    tx: &Transaction<'_>,
    user: UserId,
    method: Method,
    session: &NewSession,
) -> rusqlite::Result<()> {
    let (passkey, identity) = match method {
        Method::Passkey(id) => (Some(id), None),
        Method::Identity(id) => (None, Some(id)),
    };
    tx.execute(
        "INSERT INTO sessions (token_hash, user_id, passkey_id, identity_id, created_at, \
         expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            session.token_hash,
            user.0,
            passkey,
            identity,
            Stamp::now(),
            Stamp::from(session.expires_at),
        ),
    )?;
    Ok(())
}
