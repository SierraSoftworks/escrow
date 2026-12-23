//! Encryption of originals, a segment at a time.
//!
//! Each original has a random key that is used once, so the nonce prefix can be fixed. STREAM
//! numbers the segments and marks the last one, so they can't be reordered, dropped or cut short
//! without being noticed.

use aead_stream::{DecryptorBE32, EncryptorBE32};
use aes_gcm::{Aes256Gcm, KeyInit};
use human_errors::{Error, system};
use zeroize::Zeroizing;

/// How much of the original goes in each database row.
pub const SEGMENT: usize = 256 * 1024;

const NONCE: [u8; 7] = [0; 7];

pub type ContentKey = Zeroizing<[u8; 32]>;

/// How many segments an original of this size takes. An empty one still takes one, to hold the
/// proof that it is meant to be empty.
pub fn segments_for(size: u64) -> u64 {
    size.div_ceil(SEGMENT as u64).max(1)
}

pub struct ContentSealer {
    encryptor: EncryptorBE32<Aes256Gcm>,
    pending: Zeroizing<Vec<u8>>,
    segments: Vec<Vec<u8>>,
}

impl ContentSealer {
    /// Makes a new key, which only this content will ever use.
    pub fn new() -> Result<(Self, ContentKey), Error> {
        let key = Zeroizing::new(super::random()?);
        let sealer = Self {
            encryptor: EncryptorBE32::from_aead(Aes256Gcm::new(&(*key).into()), &NONCE.into()),
            pending: Zeroizing::new(Vec::with_capacity(SEGMENT)),
            segments: Vec::new(),
        };
        Ok((sealer, key))
    }

    pub fn push(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        while !bytes.is_empty() {
            // A full segment waits here until there is more, because the last is sealed
            // differently.
            if self.pending.len() == SEGMENT {
                let segment = self
                    .encryptor
                    .encrypt_next(self.pending.as_slice())
                    .map_err(|_| failed())?;
                self.segments.push(segment);
                self.pending.clear();
            }
            let take = bytes.len().min(SEGMENT - self.pending.len());
            self.pending.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<Vec<u8>>, Error> {
        let last = self
            .encryptor
            .encrypt_last(self.pending.as_slice())
            .map_err(|_| failed())?;
        self.segments.push(last);
        Ok(self.segments)
    }
}

pub struct ContentOpener {
    /// Taken by the last segment.
    decryptor: Option<DecryptorBE32<Aes256Gcm>>,
    remaining: u64,
}

impl ContentOpener {
    pub fn new(key: &ContentKey, size: u64) -> Self {
        let cipher = Aes256Gcm::new(&(**key).into());
        Self {
            decryptor: Some(DecryptorBE32::from_aead(cipher, &NONCE.into())),
            remaining: segments_for(size),
        }
    }

    /// Opens the next segment. They must be given in order.
    pub fn open(&mut self, segment: &[u8]) -> Result<Vec<u8>, Error> {
        self.remaining = self.remaining.checked_sub(1).ok_or_else(failed)?;
        if self.remaining == 0 {
            let decryptor = self.decryptor.take().ok_or_else(failed)?;
            decryptor.decrypt_last(segment)
        } else {
            let decryptor = self.decryptor.as_mut().ok_or_else(failed)?;
            decryptor.decrypt_next(segment)
        }
        .map_err(|_| failed())
    }
}

fn failed() -> Error {
    system(
        "A stored original could not be encrypted or decrypted.",
        &["The database may have been damaged or altered. Restore it from a backup."],
    )
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    fn seal(content: &[u8], piece: usize) -> (Vec<Vec<u8>>, ContentKey) {
        let (mut sealer, key) = ContentSealer::new().unwrap();
        for piece in content.chunks(piece) {
            sealer.push(piece).unwrap();
        }
        (sealer.finish().unwrap(), key)
    }

    fn open(segments: &[Vec<u8>], key: &ContentKey, size: usize) -> Result<Vec<u8>, Error> {
        let mut opener = ContentOpener::new(key, size as u64);
        let mut out = Vec::new();
        for segment in segments {
            out.extend(opener.open(segment)?);
        }
        Ok(out)
    }

    #[rstest]
    #[case::empty(0, 1)]
    #[case::small(5, 1)]
    #[case::exactly_one(SEGMENT, 1)]
    #[case::one_more(SEGMENT + 1, 2)]
    #[case::exactly_two(2 * SEGMENT, 2)]
    fn any_size_comes_back(#[case] size: usize, #[case] count: usize) {
        let content: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        for piece in [1000, SEGMENT, 3 * SEGMENT] {
            let (segments, key) = seal(&content, piece);
            assert_eq!(segments.len(), count);
            assert_eq!(segments_for(size as u64), count as u64);
            assert!(open(&segments, &key, size).unwrap() == content);
        }
    }

    #[test]
    fn rearranged_or_shortened_content_is_refused() {
        let size = 3 * SEGMENT;
        let (segments, key) = seal(&vec![7; size], SEGMENT);

        let mut swapped = segments.clone();
        swapped.swap(0, 1);
        assert!(open(&swapped, &key, size).is_err());

        // Even if the recorded size were changed to agree.
        assert!(open(&segments[..2], &key, 2 * SEGMENT).is_err());
        assert!(open(&segments[1..], &key, 2 * SEGMENT).is_err());
    }
}
