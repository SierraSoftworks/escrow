//! SQLite storage: one connection that writes, and a few that only read.
//!
//! Every table is `STRICT`, and every time is written through [`Stamp`] so that they all sort
//! correctly as text.

pub mod accounts;
pub mod escrows;
pub mod identities;
pub mod invites;
mod migrations;
mod stamp;
mod vault;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use human_errors::{Error, ResultExt};
use rusqlite::{OpenFlags, Transaction, TransactionBehavior};
use tokio_rusqlite::Connection;

pub use stamp::Stamp;
use vault::Vault;

const READERS: usize = 2;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const ADVICE_DATABASE: &[&str] = &[
    "Check that the database in [server] data_dir can be read and written, and that the disk isn't full.",
    "If it keeps happening, the database may be damaged. Restore it from a backup.",
];

#[derive(Clone)]
pub struct Database {
    writer: Connection,
    readers: Arc<[Connection]>,
    next_reader: Arc<AtomicUsize>,
    vault: Vault,
}

/// Settings for a connection that writes.
fn prepare(c: &rusqlite::Connection) -> rusqlite::Result<()> {
    c.busy_timeout(BUSY_TIMEOUT)?;
    c.pragma_update(None, "foreign_keys", "ON")?;
    // Overwrite what is deleted. It isn't enough by itself: see `vault`.
    c.pragma_update(None, "secure_delete", "ON")?;
    c.pragma_update(None, "temp_store", "MEMORY")?;
    c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    // A seal the server has confirmed must survive a power cut.
    c.pragma_update(None, "synchronous", "FULL")
}

impl Database {
    /// Opens the database and its keys, creating them if needed, and brings its tables up to date.
    pub async fn open(path: &Path, keys: &Path) -> Result<Self, Error> {
        let opened = |result: Result<Connection, rusqlite::Error>| {
            result.wrap_user_err(
                format!("We could not open the database '{}'.", path.display()),
                ADVICE_DATABASE,
            )
        };

        let writer = opened(Connection::open(path).await)?;
        writer
            .call(|c| prepare(c))
            .await
            .wrap_system_err("We could not prepare the database.", ADVICE_DATABASE)?;
        migrations::apply(&writer).await?;

        let mut readers = Vec::with_capacity(READERS);
        for _ in 0..READERS {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
            let reader = opened(Connection::open_with_flags(path, flags).await)?;
            reader
                .call(|c| c.busy_timeout(BUSY_TIMEOUT))
                .await
                .wrap_system_err("We could not prepare the database.", ADVICE_DATABASE)?;
            readers.push(reader);
        }

        Ok(Self {
            writer,
            readers: readers.into(),
            next_reader: Arc::default(),
            vault: Vault::open(keys).await?,
        })
    }

    async fn read<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let next = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        self.readers[next]
            .call(|c| f(c))
            .await
            .wrap_system_err("We could not read from the database.", ADVICE_DATABASE)
    }

    /// Runs `f` in a transaction, which is undone if it fails.
    async fn write<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.writer
            .call(|c| {
                let transaction = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let value = f(&transaction)?;
                transaction.commit()?;
                Ok::<_, rusqlite::Error>(value)
            })
            .await
            .wrap_system_err("We could not write to the database.", ADVICE_DATABASE)
    }

    /// Empties the write-ahead log into the database, so that nothing deleted lingers in it.
    ///
    /// Returns whether it could. A read that is still running can get in the way.
    pub async fn flush(&self) -> Result<bool, Error> {
        self.writer
            .call(|c| {
                c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok(row.get::<_, i64>(0)? == 0)
                })
            })
            .await
            .wrap_system_err("We could not tidy the database.", ADVICE_DATABASE)
    }

    /// Whether the database answers.
    pub async fn ping(&self) -> Result<(), Error> {
        self.read(|c| c.query_row("SELECT 1", [], |_| Ok(()))).await
    }
}
