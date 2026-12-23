//! Encryption of everything secret that the server stores.
//!
//! [`SecretStore`] seals small values. The server's own seals the key to each escrow, and that key
//! makes another, which seals the escrow's salt, content key and file name.
//! Originals are sealed by [`content`] under a random key of their own, so destroying that one
//! small key makes the whole original unreadable.

pub mod content;
mod key;
mod store;

use human_errors::{Error, ResultExt};

pub use key::{SecretKey, create_private};
pub use store::{KeyId, Sealed, SecretContext, SecretStore, missing_key};

/// Random bytes from the operating system.
pub fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).wrap_system_err(
        "The operating system could not provide random numbers.",
        &["Restart the server. If it keeps happening, check the health of the machine."],
    )?;
    Ok(bytes)
}
