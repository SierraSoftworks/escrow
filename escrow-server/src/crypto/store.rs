use std::fmt;

use aes_gcm::Nonce;
use aes_gcm::aead::{Aead, Payload};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_proof::Proof;
use human_errors::{Error, system, user};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::SecretKey;

const VERSION: u8 = 1;

const ADVICE_DAMAGED: &[&str] = &[
    "Check that [server] secret_key hasn't changed. A key you replaced belongs in previous_secret_keys.",
    "If the key is right, the database has been damaged or altered. Restore it from a backup.",
];

/// Names the key to one escrow. Random, so that it says nothing about the escrow.
pub type KeyId = [u8; 16];

/// Where a sealed value belongs. It is authenticated along with the value, so a value copied to
/// another escrow, or into another column, can't be opened there.
#[derive(Debug, Clone, Copy)]
pub enum SecretContext<'a> {
    EscrowKey(&'a KeyId),
    Salt(&'a Proof),
    ContentKey(&'a Proof),
    Original(&'a Proof),
}

impl fmt::Display for SecretContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EscrowKey(id) => write!(f, "escrow/v1/escrow-key/{}", hex::encode(id)),
            Self::Salt(proof) => write!(f, "escrow/v1/salt/{proof}"),
            Self::ContentKey(proof) => write!(f, "escrow/v1/content-key/{proof}"),
            Self::Original(proof) => write!(f, "escrow/v1/original/{proof}"),
        }
    }
}

/// An encrypted value, stored as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    v: u8,
    /// Which key sealed it.
    kid: String,
    n: String,
    c: String,
}

/// Seals with one key, and opens with that key or any it replaced.
#[derive(Debug)]
pub struct SecretStore {
    active: SecretKey,
    previous: Vec<SecretKey>,
}

impl SecretStore {
    pub fn new(active: SecretKey, previous: Vec<SecretKey>) -> Self {
        Self { active, previous }
    }

    /// Makes the key to a new escrow: a store that seals with it, and the key itself, sealed.
    pub fn new_escrow_key(&self, id: &KeyId) -> Result<(Self, Sealed), Error> {
        let key = SecretKey::generate()?;
        let sealed = self.seal(key.expose(), SecretContext::EscrowKey(id))?;
        Ok((Self::new(key, Vec::new()), sealed))
    }

    pub fn open_escrow_key(&self, id: &KeyId, sealed: &Sealed) -> Result<Self, Error> {
        let key = self.open(sealed, SecretContext::EscrowKey(id))?;
        let key = key
            .as_slice()
            .try_into()
            .map_err(|_| system("The key to a seal is the wrong length.", ADVICE_DAMAGED))?;
        Ok(Self::new(SecretKey::from_bytes(key), Vec::new()))
    }

    pub fn has_key(&self, kid: &str) -> bool {
        self.key(kid).is_some()
    }

    fn key(&self, kid: &str) -> Option<&SecretKey> {
        std::iter::once(&self.active)
            .chain(&self.previous)
            .find(|key| key.id() == kid)
    }

    pub fn seal(&self, plaintext: &[u8], context: SecretContext<'_>) -> Result<Sealed, Error> {
        let nonce = super::random::<12>()?;
        let aad = context.to_string();
        let ciphertext = self
            .active
            .cipher()
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| system("A secret could not be encrypted.", &[]))?;
        Ok(Sealed {
            v: VERSION,
            kid: self.active.id(),
            n: URL_SAFE_NO_PAD.encode(nonce),
            c: URL_SAFE_NO_PAD.encode(ciphertext),
        })
    }

    pub fn open(
        &self,
        sealed: &Sealed,
        context: SecretContext<'_>,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        if sealed.v != VERSION {
            return Err(system(
                "A stored secret was written by a newer version of Escrow.",
                &["Run the newer version again."],
            ));
        }
        let key = self
            .key(&sealed.kid)
            .ok_or_else(|| missing_key(&sealed.kid))?;
        let damaged = || system("A stored secret could not be decrypted.", ADVICE_DAMAGED);

        let nonce: [u8; 12] = URL_SAFE_NO_PAD
            .decode(&sealed.n)
            .ok()
            .and_then(|nonce| nonce.try_into().ok())
            .ok_or_else(damaged)?;
        let ciphertext = URL_SAFE_NO_PAD.decode(&sealed.c).map_err(|_| damaged())?;
        let aad = context.to_string();
        key.cipher()
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &ciphertext,
                    aad: aad.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| damaged())
    }
}

pub fn missing_key(kid: &str) -> Error {
    user(
        format!("The database was encrypted with the key '{kid}', which isn't available."),
        &[
            "If you replaced [server] secret_key, add the old key to previous_secret_keys.",
            "If the key file was lost, restore it from a backup.",
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Proof = Proof::from_bytes([1; 32]);
    const B: Proof = Proof::from_bytes([2; 32]);

    #[test]
    fn a_value_opens_only_where_it_was_sealed() {
        let store = SecretStore::new(SecretKey::generate().unwrap(), vec![]);
        let sealed = store.seal(b"secret", SecretContext::Salt(&A)).unwrap();

        assert_eq!(
            store
                .open(&sealed, SecretContext::Salt(&A))
                .unwrap()
                .as_slice(),
            b"secret"
        );
        assert!(store.open(&sealed, SecretContext::Salt(&B)).is_err());
        assert!(store.open(&sealed, SecretContext::ContentKey(&A)).is_err());
    }

    #[test]
    fn a_changed_value_does_not_open() {
        let store = SecretStore::new(SecretKey::generate().unwrap(), vec![]);
        let sealed = store.seal(b"secret", SecretContext::Salt(&A)).unwrap();
        let mut bytes = URL_SAFE_NO_PAD.decode(&sealed.c).unwrap();
        bytes[0] ^= 1;
        let changed = Sealed {
            c: URL_SAFE_NO_PAD.encode(bytes),
            ..sealed
        };
        assert!(store.open(&changed, SecretContext::Salt(&A)).is_err());
    }

    #[test]
    fn replacing_the_key_keeps_old_values_readable_only_while_it_is_listed() {
        let (old, new) = (
            SecretKey::generate().unwrap(),
            SecretKey::generate().unwrap(),
        );
        let sealed = SecretStore::new(old.clone(), vec![])
            .seal(b"secret", SecretContext::Salt(&A))
            .unwrap();

        let rotated = SecretStore::new(new.clone(), vec![old]);
        assert!(rotated.open(&sealed, SecretContext::Salt(&A)).is_ok());
        let resealed = rotated.seal(b"secret", SecretContext::Salt(&A)).unwrap();
        assert_eq!(resealed.kid, new.id());

        let forgotten = SecretStore::new(new, vec![]);
        assert!(forgotten.open(&sealed, SecretContext::Salt(&A)).is_err());
    }
}
