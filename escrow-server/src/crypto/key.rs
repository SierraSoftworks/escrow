use std::fmt;
use std::io::Write;
use std::path::Path;

use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use human_errors::{Error, ResultExt, user};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const LEN: usize = 32;

/// The key that protects everything else. Never printed.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretKey([u8; LEN]);

impl SecretKey {
    pub fn generate() -> Result<Self, Error> {
        super::random().map(Self)
    }

    /// Accepts base64 (either alphabet) or hexadecimal.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        let decoded = if text.len() == LEN * 2 {
            hex::decode(text).ok()
        } else {
            let text = text.trim_end_matches('=');
            URL_SAFE_NO_PAD
                .decode(text)
                .or_else(|_| STANDARD_NO_PAD.decode(text))
                .ok()
        };
        let decoded = Zeroizing::new(decoded.unwrap_or_default());
        let bytes = decoded.as_slice().try_into().map_err(|_| {
            user(
                "An encryption key is not 32 bytes written as base64 or hexadecimal.",
                &["Make a new one with: openssl rand -base64 32"],
            )
        })?;
        Ok(Self(bytes))
    }

    /// Reads the key kept beside the database, or makes one if this is a new installation.
    pub fn load_or_create(path: &Path, database: &Path) -> Result<Self, Error> {
        match std::fs::read_to_string(path).map(Zeroizing::new) {
            Ok(text) => return Self::parse(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).wrap_user_err(
                    format!("We could not read the encryption key '{}'.", path.display()),
                    &["Check that the file can be read by the user running the server."],
                );
            }
        }

        // A new key could never open what is already there, so a missing file is a problem to
        // report and not one to paper over.
        if database.exists() {
            return Err(user(
                format!("The encryption key '{}' is missing.", path.display()),
                &[
                    "Restore it from your backup. Nothing the server holds can be read without it.",
                    "If you moved the key into your config, set [server] secret_key.",
                ],
            ));
        }

        let key = Self::generate()?;
        create_private(path, &key.encode())?;
        tracing::warn!(
            path = %path.display(),
            "Made a new encryption key. Back it up separately from the database: without it, nothing the server holds can be read."
        );
        Ok(key)
    }

    pub(super) fn from_bytes(bytes: [u8; LEN]) -> Self {
        Self(bytes)
    }

    pub(super) fn expose(&self) -> &[u8] {
        &self.0
    }

    fn encode(&self) -> Zeroizing<String> {
        Zeroizing::new(URL_SAFE_NO_PAD.encode(self.0))
    }

    /// Says which key sealed a value without revealing anything about the key.
    pub fn id(&self) -> String {
        let digest = Sha256::new()
            .chain_update(b"escrow/secret-key-id/v1")
            .chain_update(self.0)
            .finalize();
        hex::encode(&digest[..4])
    }

    pub(super) fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&self.0.into())
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretKey({})", self.id())
    }
}

/// Creates a file that only this user can read, and refuses to replace one.
pub fn create_private(path: &Path, contents: &str) -> Result<(), Error> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    options
        .open(path)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .wrap_user_err(
            format!("We could not create '{}'.", path.display()),
            &["Check that the folder in [server] data_dir can be written to, and has free space."],
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_however_they_are_likely_to_be_pasted() {
        let key = SecretKey::generate().unwrap();
        let padded = base64::engine::general_purpose::STANDARD.encode(key.0);
        for text in [&*key.encode(), &padded, &hex::encode(key.0)] {
            assert_eq!(SecretKey::parse(&format!("{text}\n")).unwrap().0, key.0);
        }
        for text in ["", "short", &"g".repeat(64), &"a".repeat(42)] {
            assert!(SecretKey::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_key_file_is_made_once_and_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (path, database) = (dir.path().join("key"), dir.path().join("db"));

        let first = SecretKey::load_or_create(&path, &database).unwrap();
        std::fs::write(&database, "").unwrap();
        let second = SecretKey::load_or_create(&path, &database).unwrap();
        assert_eq!(first.0, second.0);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::remove_file(&path).unwrap();
        assert!(SecretKey::load_or_create(&path, &database).is_err());
        assert!(!path.exists());
    }
}
