use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::wordlist::WORDS;
use crate::words::{recognise, split};
use crate::{Salt, WordsError};

const BITS_PER_WORD: usize = 11;

impl Salt {
    /// How many words a key phrase has.
    pub const PHRASE_WORDS: usize = 24;

    /// The salt as 24 words, for somebody who would rather not look after a file.
    ///
    /// They are the 32 bytes and then the first byte of their SHA-256, 11 bits to a word. This is
    /// how BIP-39 writes 256 bits, so other tools can read it.
    pub fn expose_phrase(&self) -> Zeroizing<String> {
        let bytes = with_check(self);
        let words: [&str; Self::PHRASE_WORDS] = core::array::from_fn(|word| {
            let index = (word * BITS_PER_WORD..(word + 1) * BITS_PER_WORD).fold(0, |value, bit| {
                value << 1 | usize::from(bytes[bit / 8] >> (7 - bit % 8) & 1)
            });
            WORDS[index]
        });
        Zeroizing::new(words.join(" "))
    }

    /// Reads a key phrase the way people type one, putting right any small spelling mistakes.
    pub fn from_phrase(phrase: &str) -> Result<Self, KeyPhraseError> {
        let typed = Zeroizing::new(
            split(phrase)
                // We number them when we show them, so they may have copied that too.
                .filter(|word| !word.bytes().all(|c| c.is_ascii_digit()))
                .collect::<Vec<_>>(),
        );
        if typed.len() != Self::PHRASE_WORDS {
            return Err(KeyPhraseError::WrongCount(typed.len()));
        }
        let mut bytes = Zeroizing::new([0_u8; Self::LEN + 1]);
        for (word, typed) in typed.iter().enumerate() {
            let index = recognise(typed)?;
            for bit in 0..BITS_PER_WORD {
                let set = index >> (BITS_PER_WORD - 1 - bit) & 1;
                let at = word * BITS_PER_WORD + bit;
                bytes[at / 8] |= (set as u8) << (7 - at % 8);
            }
        }
        let mut salt = Zeroizing::new([0; Self::LEN]);
        salt.copy_from_slice(&bytes[..Self::LEN]);
        let salt = Self::from_bytes(*salt);
        if *with_check(&salt) != *bytes {
            return Err(KeyPhraseError::Mistaken);
        }
        Ok(salt)
    }
}

/// The salt, and a byte that shows up most mistakes in copying it.
fn with_check(salt: &Salt) -> Zeroizing<[u8; Salt::LEN + 1]> {
    let mut bytes = Zeroizing::new([0; Salt::LEN + 1]);
    bytes[..Salt::LEN].copy_from_slice(salt.expose());
    bytes[Salt::LEN] = Sha256::digest(salt.expose())[0];
    bytes
}

/// The ways reading a key phrase can fail. At most they repeat one word of it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyPhraseError {
    #[error("A key phrase has 24 words, but {0} were given.")]
    WrongCount(usize),

    #[error(transparent)]
    Word(#[from] WordsError),

    #[error(
        "One of these words is wrong, or they're in the wrong order. Copy the whole phrase again."
    )]
    Mistaken,
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn it_matches_the_published_examples() {
        // From the test vectors that BIP-39 links to.
        for (byte, last) in [
            (0x00, "art"),
            (0x7f, "title"),
            (0x80, "bless"),
            (0xff, "vote"),
        ] {
            let phrase = Salt::from_bytes([byte; 32]).expose_phrase();
            assert_eq!(phrase.split(' ').count(), 24);
            assert_eq!(phrase.rsplit(' ').next(), Some(last), "{byte:x}");
        }
    }

    #[test]
    fn mistakes_are_put_right_or_reported() {
        let salt = Salt::from_bytes(core::array::from_fn(|i| i as u8 * 7));
        let phrase = salt.expose_phrase();
        let shouted = phrase.to_uppercase().replace(' ', ",\n ");
        assert_eq!(Salt::from_phrase(&shouted).unwrap().expose(), salt.expose());

        let words: Vec<_> = phrase.split(' ').collect();
        let numbered: String = (1..)
            .zip(&words)
            .map(|(number, word)| format!("{number}. {word}\n"))
            .collect();
        assert_eq!(
            Salt::from_phrase(&numbered).unwrap().expose(),
            salt.expose()
        );
        let short = words[1..].join(" ");
        assert_eq!(
            Salt::from_phrase(&short).unwrap_err(),
            KeyPhraseError::WrongCount(23)
        );
        let mut swapped = words.clone();
        swapped.swap(0, 1);
        assert_eq!(
            Salt::from_phrase(&swapped.join(" ")).unwrap_err(),
            KeyPhraseError::Mistaken
        );
        let mut unknown = words;
        unknown[3] = "xyzzy";
        assert_eq!(
            Salt::from_phrase(&unknown.join(" ")).unwrap_err(),
            KeyPhraseError::Word(WordsError::Unknown("xyzzy".into()))
        );
    }

    proptest! {
        #[test]
        fn it_round_trips(bytes: [u8; 32]) {
            let phrase = Salt::from_bytes(bytes).expose_phrase();
            let salt = Salt::from_phrase(&phrase).unwrap();
            prop_assert_eq!(salt.expose(), &bytes);
        }

        #[test]
        fn arbitrary_typing_never_panics(typed: String) {
            let _ = Salt::from_phrase(&typed);
        }
    }
}
