use core::fmt;
use core::str::FromStr;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// The secret that keeps a proof from giving its content away.
///
/// A salt is always exactly 32 random bytes. HMAC pads short keys with zeros and
/// hashes long ones, so accepting other lengths would let two different salts
/// produce the same proof and break the promise that content cannot be swapped.
/// For the same reason there is no way to build one from a passphrase that somebody made up. A key
/// phrase is only another way to write the same 32 bytes.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Salt([u8; Self::LEN]);

impl Salt {
    /// The length of every salt, in bytes.
    pub const LEN: usize = 32;

    /// Stands in for a salt when the author doesn't mind people guessing.
    ///
    /// The proof then depends on the content alone, so anyone with the content can check it, and
    /// anyone who guesses the content can tell that they are right. HMAC pads its key with zeros,
    /// so this is the same as using no key at all.
    pub const NONE: Self = Self([0; Self::LEN]);

    /// Whether this is [`Salt::NONE`], and so protects nothing.
    pub fn is_none(&self) -> bool {
        self.0 == Self::NONE.0
    }

    /// Draws a new salt from the operating system, or Web Crypto in a browser.
    pub fn generate() -> Result<Self, RandomnessError> {
        let mut salt = Self([0; Self::LEN]);
        getrandom::fill(&mut salt.0).map_err(RandomnessError)?;
        Ok(salt)
    }

    /// Wraps a salt which was generated earlier.
    pub const fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

    /// The raw salt. Anyone who has this can test guesses against the proof.
    pub const fn expose(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    /// The salt as 64 hexadecimal digits, wiped from memory when dropped.
    pub fn expose_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex::encode(self.0))
    }
}

impl fmt::Debug for Salt {
    /// Never prints the salt, so that it cannot reach a log by accident.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Salt(<secret>)")
    }
}

impl FromStr for Salt {
    type Err = SaltError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut salt = Self([0; Self::LEN]);
        hex::decode_to_slice(s.trim(), &mut salt.0).map_err(|_| SaltError)?;
        Ok(salt)
    }
}

/// The input was not a salt. It is deliberately not repeated in the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("A salt is exactly 64 characters long, using only the digits 0-9 and the letters a-f.")]
pub struct SaltError;

/// The platform could not supply random bytes.
#[derive(Debug, thiserror::Error)]
#[error("This device could not provide the random numbers needed to make a seal: {0}")]
pub struct RandomnessError(getrandom::Error);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_salts_differ() {
        let (a, b) = (Salt::generate().unwrap(), Salt::generate().unwrap());
        assert_ne!(a.expose(), b.expose());
        assert_ne!(a.expose(), &[0; 32]);
    }

    #[test]
    fn only_a_missing_salt_protects_nothing() {
        assert!(Salt::NONE.is_none());
        assert!(!Salt::generate().unwrap().is_none());
    }

    #[test]
    fn hex_round_trips() {
        let salt = Salt::generate().unwrap();
        let parsed: Salt = salt.expose_hex().parse().unwrap();
        assert_eq!(parsed.expose(), salt.expose());
    }

    #[test]
    fn every_other_length_is_rejected() {
        for bytes in (0..=65).filter(|n| *n != Salt::LEN) {
            assert!("aa".repeat(bytes).parse::<Salt>().is_err(), "{bytes} bytes");
        }
        assert!("a".repeat(63).parse::<Salt>().is_err());
        assert!("g".repeat(64).parse::<Salt>().is_err());
    }

    #[test]
    fn debug_output_hides_the_salt() {
        let salt = Salt::from_bytes([0xab; 32]);
        assert_eq!(format!("{salt:?}"), "Salt(<secret>)");
    }
}
