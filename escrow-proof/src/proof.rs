use core::fmt;
use core::str::FromStr;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::Sha256;

use crate::{Salt, Words};

const PREFIX: &str = "v1-";

/// A commitment to some content, safe to share before the content is revealed.
///
/// Rendered as `v1-` and 64 hexadecimal digits. The prefix names the
/// construction, leaving room for another one without breaking existing proofs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Proof([u8; Self::LEN]);

impl Proof {
    /// The length of a proof, in bytes.
    pub const LEN: usize = 32;

    pub const fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    /// The 64 digits without the `v1-` prefix, as they appear in a full link.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// The 43 characters of base64url that stand for this proof in a link that has to be short.
    ///
    /// The last is never `-` or `_`, which some apps leave off the end of a link.
    pub fn to_base64url(&self) -> String {
        BASE64_URL_SAFE_NO_PAD.encode(self.0)
    }

    /// Reads what [`Self::to_base64url`] gives. Unlike the other forms, its case matters.
    pub fn from_base64url(s: &str) -> Result<Self, ProofError> {
        let bytes = BASE64_URL_SAFE_NO_PAD.decode(s).ok();
        let bytes = bytes.and_then(|bytes| bytes.try_into().ok());
        bytes.map(Self).ok_or(ProofError::Malformed)
    }

    /// The six words people use to recognise and look up this proof.
    pub fn words(&self) -> Words {
        Words::from_proof(self)
    }
}

impl fmt::Display for Proof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}", self.to_hex())
    }
}

impl fmt::Debug for Proof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Proof({self})")
    }
}

impl FromStr for Proof {
    type Err = ProofError;

    /// Parses a proof with or without its `v1-` prefix, ignoring case.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().to_ascii_lowercase();
        let digits = match s.split_once('-') {
            Some(("v1", digits)) => digits,
            Some((version, _)) if is_version(version) => {
                return Err(ProofError::UnsupportedVersion(version.to_string()));
            }
            Some(_) => return Err(ProofError::Malformed),
            None => &s,
        };

        let mut bytes = [0; Self::LEN];
        hex::decode_to_slice(digits, &mut bytes).map_err(|_| ProofError::Malformed)?;
        Ok(Self(bytes))
    }
}

fn is_version(s: &str) -> bool {
    s.strip_prefix('v')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Serialize for Proof {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Proof {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// The ways reading a [`Proof`] can fail.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    #[error("A proof is 'v1-' followed by exactly 64 characters, using only 0-9 and a-f.")]
    Malformed,

    #[error("This proof uses version '{0}', which this copy of Escrow is too old to check.")]
    UnsupportedVersion(String),
}

/// Computes a proof from content supplied in pieces, so that large files never
/// have to be held in memory.
pub struct Prover(Hmac<Sha256>);

impl Prover {
    pub fn new(salt: &Salt) -> Self {
        Self(Hmac::new_from_slice(salt.expose()).expect("HMAC accepts a key of any length"))
    }

    pub fn update(&mut self, content: &[u8]) {
        self.0.update(content);
    }

    pub fn finish(self) -> Proof {
        Proof(self.0.finalize().into_bytes().into())
    }
}

/// Computes the proof for content which is already in memory.
pub fn prove(salt: &Salt, content: &[u8]) -> Proof {
    let mut prover = Prover::new(salt);
    prover.update(content);
    prover.finish()
}

/// Whether `content` is exactly what `proof` was made from.
pub fn verify(proof: &Proof, salt: &Salt, content: &[u8]) -> bool {
    prove(salt, content) == *proof
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;

    /// RFC 4231 section 4. The construction is exercised directly because these
    /// vectors use key lengths that [`Salt`] exists to forbid. Case 5 is left
    /// out: it covers truncated output, which Escrow never uses.
    #[rstest]
    #[case::one(&[0x0b; 20], b"Hi There", "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7")]
    #[case::two(
        b"Jefe",
        b"what do ya want for nothing?",
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    )]
    #[case::three(&[0xaa; 20], &[0xdd; 50], "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe")]
    #[case::four(
        &(1..=25).collect::<Vec<u8>>(),
        &[0xcd; 50],
        "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b"
    )]
    #[case::six(
        &[0xaa; 131],
        b"Test Using Larger Than Block-Size Key - Hash Key First",
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    )]
    #[case::seven(
        &[0xaa; 131],
        b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.",
        "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2"
    )]
    fn rfc_4231(#[case] key: &[u8], #[case] data: &[u8], #[case] expected: &str) {
        let mut prover = Prover(Hmac::new_from_slice(key).unwrap());
        prover.update(data);
        assert_eq!(prover.finish().to_hex(), expected);
    }

    #[test]
    fn a_published_proof_never_changes() {
        // Computed independently, with Node.
        let salt = Salt::from_bytes([7; 32]);
        assert_eq!(prove(&salt, b"Hello \xc3\xa9").to_string(), PINNED);
    }
    const PINNED: &str = "v1-1fe01ec6a0176b3e0d4ca5a6660e9a85ed15378f39eed65781976dfd729a74b3";

    /// So that any HMAC tool can check one, whether or not it accepts an empty key.
    #[test]
    fn no_salt_is_the_same_as_an_empty_key() {
        let mut keyless = Prover(Hmac::new_from_slice(b"").unwrap());
        keyless.update(b"Hello");
        assert_eq!(keyless.finish(), prove(&Salt::NONE, b"Hello"));
    }

    #[rstest]
    #[case("")]
    #[case("v1-")]
    #[case("v1-abc")]
    #[case("vx-0000000000000000000000000000000000000000000000000000000000000000")]
    #[case("0x000000000000000000000000000000000000000000000000000000000000000")]
    fn nonsense_is_malformed(#[case] input: &str) {
        assert_eq!(input.parse::<Proof>(), Err(ProofError::Malformed));
    }

    #[test]
    fn a_newer_version_is_named_rather_than_misread() {
        let err = format!("v2-{}", "0".repeat(64)).parse::<Proof>();
        assert_eq!(err, Err(ProofError::UnsupportedVersion("v2".into())));
    }

    #[rstest]
    #[case("")]
    #[case("NhQD0OaTx_ryrXQ4Zebx-r9j4gJbI5ilrC6exyfSWDx")]
    #[case("NhQD0OaTx_ryrXQ4Zebx-r9j4gJbI5ilrC6exyfSWD")]
    #[case("NhQD0OaTx/ryrXQ4Zebx+r9j4gJbI5ilrC6exyfSWDw")]
    #[case("NhQD0OaTx_ryrXQ4Zebx-r9j4gJbI5ilrC6exyfSWDw=")]
    fn each_proof_has_only_one_base64url_form(#[case] input: &str) {
        assert_eq!(Proof::from_base64url(input), Err(ProofError::Malformed));
    }

    proptest! {
        #[test]
        fn text_and_json_round_trip(bytes: [u8; 32]) {
            let proof = Proof::from_bytes(bytes);
            prop_assert_eq!(proof.to_string().parse(), Ok(proof));
            prop_assert_eq!(proof.to_hex().to_uppercase().parse(), Ok(proof));
            let short = proof.to_base64url();
            prop_assert!(short.len() == 43 && !short.ends_with(['-', '_']), "{}", short);
            prop_assert_eq!(Proof::from_base64url(&short), Ok(proof));
            let json = serde_json::to_string(&proof).unwrap();
            prop_assert_eq!(serde_json::from_str::<Proof>(&json).unwrap(), proof);
        }

        #[test]
        fn streaming_in_any_pieces_gives_the_same_proof(
            salt: [u8; 32],
            content in prop::collection::vec(any::<u8>(), 0..2048),
            piece in 1usize..300,
        ) {
            let salt = Salt::from_bytes(salt);
            let mut prover = Prover::new(&salt);
            for chunk in content.chunks(piece) {
                prover.update(chunk);
            }
            prop_assert_eq!(prover.finish(), prove(&salt, &content));
        }

        #[test]
        fn any_changed_bit_is_noticed(
            salt: [u8; 32],
            mut content in prop::collection::vec(any::<u8>(), 1..512),
            at: prop::sample::Index,
            bit in 0u8..8,
        ) {
            let salt = Salt::from_bytes(salt);
            let proof = prove(&salt, &content);
            prop_assert!(verify(&proof, &salt, &content));

            let at = at.index(content.len());
            content[at] ^= 1 << bit;
            prop_assert!(!verify(&proof, &salt, &content));
        }

        #[test]
        fn a_different_salt_gives_a_different_proof(a: [u8; 32], b: [u8; 32], content: Vec<u8>) {
            prop_assume!(a != b);
            prop_assert_ne!(
                prove(&Salt::from_bytes(a), &content),
                prove(&Salt::from_bytes(b), &content)
            );
        }
    }
}
