//! The one-time token that makes the first account.
//!
//! It is written to a file, because being able to read the server's own files is the one thing
//! that sets its operator apart from everyone else on the internet. The log says where the file
//! is, but never what is in it.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use human_errors::Error;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::crypto::{self, create_private};

pub struct Setup {
    path: PathBuf,
    /// Missing once there is an account.
    digest: Mutex<Option<[u8; 32]>>,
}

impl Setup {
    /// Writes a new token if there are no accounts yet, replacing one from an earlier start.
    pub fn prepare(path: &Path, has_users: bool) -> Result<Self, Error> {
        remove(path);
        let digest = if has_users {
            None
        } else {
            let token = URL_SAFE_NO_PAD.encode(crypto::random::<32>()?);
            create_private(path, &token)?;
            tracing::warn!(
                path = %path.display(),
                "Nobody has an account yet. Use the setup token in this file to make the first one."
            );
            Some(Sha256::digest(token).into())
        };
        Ok(Self {
            path: path.to_owned(),
            digest: Mutex::new(digest),
        })
    }

    pub fn required(&self) -> bool {
        self.digest().is_some()
    }

    pub fn accepts(&self, token: &str) -> bool {
        let presented: [u8; 32] = Sha256::digest(token.trim()).into();
        self.digest()
            .is_some_and(|digest| digest.ct_eq(&presented).into())
    }

    /// Spends the token, now that there is an account.
    pub fn finish(&self) {
        *self.digest() = None;
        remove(&self.path);
    }

    fn digest(&self) -> std::sync::MutexGuard<'_, Option<[u8; 32]>> {
        self.digest.lock().unwrap_or_else(|err| err.into_inner())
    }
}

fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => tracing::warn!(
            path = %path.display(), error = %err,
            "Could not delete an old setup token. It no longer works, so this is only untidy."
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_works_until_there_is_an_account() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup-token");

        let old = Setup::prepare(&path, false).unwrap();
        let old_token = std::fs::read_to_string(&path).unwrap();
        assert!(old.accepts(&format!("{old_token}\n")));
        assert!(!old.accepts(""));

        let setup = Setup::prepare(&path, false).unwrap();
        let token = std::fs::read_to_string(&path).unwrap();
        assert!(!setup.accepts(&old_token));
        assert!(setup.accepts(&token));

        setup.finish();
        assert!(!setup.accepts(&token) && !setup.required());
        assert!(!path.exists());

        assert!(!Setup::prepare(&path, true).unwrap().required());
        assert!(!path.exists());
    }
}
