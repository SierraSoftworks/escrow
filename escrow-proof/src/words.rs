use core::fmt;
use core::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::Proof;
use crate::wordlist::WORDS;

const BITS_PER_WORD: usize = 11;

/// The first 66 bits of a proof, as six everyday words.
///
/// Words are for reading aloud, typing in and looking a seal up. They are *not*
/// evidence on their own: an author who tries around 2^33 salts can find two
/// different contents that share the same six.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Words([u16; Self::COUNT]);

impl Words {
    /// How many words a proof is known by.
    pub const COUNT: usize = 6;

    /// The size of the packed form: 66 bits, then six zero bits.
    pub const PACKED_LEN: usize = 9;

    pub(crate) fn from_proof(proof: &Proof) -> Self {
        Self::unpack(proof.as_bytes())
    }

    fn unpack(bytes: &[u8]) -> Self {
        Self(core::array::from_fn(|word| {
            (word * BITS_PER_WORD..(word + 1) * BITS_PER_WORD).fold(0, |value, bit| {
                value << 1 | u16::from(bytes[bit / 8] >> (7 - bit % 8) & 1)
            })
        }))
    }

    /// The packed form, for use as a database key.
    pub fn to_bytes(self) -> [u8; Self::PACKED_LEN] {
        let mut bytes = [0; Self::PACKED_LEN];
        for bit in 0..Self::COUNT * BITS_PER_WORD {
            let word = self.0[bit / BITS_PER_WORD];
            let set = word >> (BITS_PER_WORD - 1 - bit % BITS_PER_WORD) & 1;
            bytes[bit / 8] |= (set as u8) << (7 - bit % 8);
        }
        bytes
    }

    /// Reads the packed form, returning `None` if its unused bits are set.
    pub fn from_bytes(bytes: [u8; Self::PACKED_LEN]) -> Option<Self> {
        let words = Self::unpack(&bytes);
        (words.to_bytes() == bytes).then_some(words)
    }

    /// The words themselves, in order.
    pub fn as_words(&self) -> [&'static str; Self::COUNT] {
        self.0.map(|index| WORDS[usize::from(index)])
    }

    /// The words separated by spaces, for showing to people. [`Display`] uses
    /// hyphens, which suit links.
    ///
    /// [`Display`]: fmt::Display
    pub fn spaced(&self) -> String {
        self.as_words().join(" ")
    }
}

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_words().join("-"))
    }
}

impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Words({self})")
    }
}

impl FromStr for Words {
    type Err = WordsError;

    /// Reads words the way people type them: in any case, with any common
    /// separator, and with small spelling mistakes put right where only one
    /// word could have been meant.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let typed: Vec<String> = split(s).collect();

        if typed.len() != Self::COUNT {
            return Err(WordsError::WrongCount(typed.len()));
        }

        let mut words = [0; Self::COUNT];
        for (slot, word) in words.iter_mut().zip(typed) {
            *slot = recognise(&word)? as u16;
        }
        Ok(Self(words))
    }
}

/// Splits what someone typed at any common separator.
pub(crate) fn split(s: &str) -> impl Iterator<Item = String> {
    s.split(|c: char| matches!(c, '-' | '_' | '.' | ',') || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// Finds the listed word someone meant.
pub(crate) fn recognise(typed: &str) -> Result<usize, WordsError> {
    if let Ok(index) = WORDS.binary_search(&typed) {
        return Ok(index);
    }

    // The first four letters are unique to each word on the list.
    let letters: Vec<char> = typed.chars().collect();
    if let Some(start) = letters.get(..4) {
        let start: String = start.iter().collect();
        if let Some(index) = WORDS.iter().position(|word| word.starts_with(&start)) {
            return Ok(index);
        }
    }

    let mut close = WORDS
        .iter()
        .enumerate()
        .filter(|(_, word)| one_slip_apart(&letters, &word.chars().collect::<Vec<_>>()));

    match (close.next(), close.next()) {
        (Some((index, _)), None) => Ok(index),
        (Some((_, first)), Some((_, second))) => Err(WordsError::Ambiguous {
            word: typed.to_string(),
            first,
            second,
        }),
        _ => Err(WordsError::Unknown(typed.to_string())),
    }
}

/// Whether one missing, extra, wrong or swapped letter separates two words.
fn one_slip_apart(a: &[char], b: &[char]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let start = short.iter().zip(long).take_while(|(x, y)| x == y).count();
    let (short, long) = (&short[start..], &long[start..]);

    match long.len() - short.len() {
        0 if short.is_empty() => true,
        0 => {
            short[1..] == long[1..]
                || (short.len() >= 2
                    && short[0] == long[1]
                    && short[1] == long[0]
                    && short[2..] == long[2..])
        }
        1 => *short == long[1..],
        _ => false,
    }
}

impl Serialize for Words {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Words {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// The ways reading [`Words`] can fail.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WordsError {
    #[error("A seal has six words, but {0} were given.")]
    WrongCount(usize),

    #[error("'{0}' isn't one of the words Escrow uses. Check its spelling.")]
    Unknown(String),

    #[error("'{word}' isn't one of the words Escrow uses. Did you mean '{first}' or '{second}'?")]
    Ambiguous {
        word: String,
        first: &'static str,
        second: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rstest::rstest;
    use sha2::{Digest, Sha256};

    use super::*;

    const SAMPLE: &str = "v1-361403d0e693c7faf2ad743865e6f1fabf63e2025b2398a5ac2e9ec727d2583c";
    const SAMPLE_WORDS: &str = "current-parade-vintage-snake-detect-word";

    fn sample() -> Words {
        SAMPLE.parse::<Proof>().unwrap().words()
    }

    #[test]
    fn the_list_is_the_published_one() {
        // The digest of `english.txt` in the BIP-39 repository.
        let file: String = WORDS.iter().map(|word| format!("{word}\n")).collect();
        assert_eq!(
            hex::encode(Sha256::digest(file)),
            "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
        );
        assert!(WORDS.is_sorted());
    }

    #[test]
    fn the_design_sample_keeps_its_words() {
        assert_eq!(sample().to_string(), SAMPLE_WORDS);
        assert_eq!(sample().spaced(), SAMPLE_WORDS.replace('-', " "));
    }

    #[rstest]
    #[case::as_shown("current parade vintage snake detect word")]
    #[case::shouted("  CURRENT Parade\nvintage, snake. detect_word ")]
    #[case::wrong_ending("currant paradx vintidge snakes detects word")]
    #[case::missing_letter("current parade vintage snke detect word")]
    #[case::swapped_letters("current aprade vintage sanke detect word")]
    #[case::extra_letter("current pparade vintage snake detect word")]
    fn typed_words_are_understood(#[case] typed: &str) {
        assert_eq!(typed.parse(), Ok(sample()));
    }

    #[test]
    fn unclear_words_are_asked_about_rather_than_guessed() {
        let err = "current parade vintage snake detect worx".parse::<Words>();
        assert!(matches!(err, Err(WordsError::Ambiguous { .. })), "{err:?}");

        let err = "current parade vintage snake detect xyzzy".parse::<Words>();
        assert_eq!(err, Err(WordsError::Unknown("xyzzy".into())));

        assert_eq!("one two".parse::<Words>(), Err(WordsError::WrongCount(2)));
        assert_eq!("".parse::<Words>(), Err(WordsError::WrongCount(0)));
    }

    #[test]
    fn typing_in_another_alphabet_is_an_error_and_not_a_panic() {
        assert!(
            "é ééééé 日本語日本 ß 🎉🎉🎉🎉🎉 a"
                .parse::<Words>()
                .is_err()
        );
    }

    #[test]
    fn unused_bits_are_rejected() {
        assert!(Words::from_bytes([0xff; 9]).is_none());
        assert!(Words::from_bytes([0; 9]).is_some());
    }

    proptest! {
        #[test]
        fn every_form_round_trips(bytes: [u8; 32]) {
            let words = Proof::from_bytes(bytes).words();
            prop_assert_eq!(words.to_string().parse(), Ok(words));
            prop_assert_eq!(words.spaced().parse(), Ok(words));
            prop_assert_eq!(Words::from_bytes(words.to_bytes()), Some(words));
            prop_assert_eq!(&words.to_bytes()[..8], &bytes[..8]);
        }

        #[test]
        fn arbitrary_typing_never_panics(typed: String) {
            let _ = typed.parse::<Words>();
        }
    }
}
