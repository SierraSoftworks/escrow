use crate::{Proof, ProofError, Words, WordsError};

/// Whatever someone pasted to say which seal they mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    /// A proof or a full link, which is enough to check content against.
    Proof(Proof),
    /// Six words or a short link, which can only be used to look a seal up.
    Words(Words),
}

impl Reference {
    /// Reads a proof, a short or full link, or six typed words.
    ///
    /// The host of a link is ignored: only its last one or two path segments
    /// matter, so a link keeps working if a server moves.
    pub fn parse(input: &str) -> Result<Self, ReferenceError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ReferenceError::Empty);
        }

        let path = input.split(['?', '#']).next().unwrap_or_default();
        let mut segments = path.trim_end_matches('/').rsplit('/');
        let last = segments.next().unwrap_or_default().trim();
        let before = segments.next();

        // Six words can have the same length and letters as a proof, so they are tried first.
        let words = last.parse::<Words>();
        if before == Some(STANDALONE) && words.is_ok() {
            // An older link that has lost its proof. Nobody has a record to find it by.
            return Err(ReferenceError::CutShort);
        }
        if let Ok(words) = words {
            return Ok(Self::Words(words));
        }

        match Proof::from_base64url(last).or_else(|_| last.parse()) {
            Ok(proof) => {
                // In some full links the words come first, and must agree.
                if let Some(Ok(words)) = before.map(str::parse::<Words>)
                    && words != proof.words()
                {
                    return Err(ReferenceError::Inconsistent);
                }
                Ok(Self::Proof(proof))
            }
            Err(err @ ProofError::UnsupportedVersion(_)) => Err(err.into()),
            Err(ProofError::Malformed) if before == Some(STANDALONE) => {
                Err(ReferenceError::CutShort)
            }
            Err(ProofError::Malformed) if looks_like_a_proof(last) => {
                Err(ProofError::Malformed.into())
            }
            Err(ProofError::Malformed) => Ok(Self::Words(words?)),
        }
    }

    /// Whether a link is to a seal that no server keeps a record of.
    ///
    /// Anything a server says about the same proof is then about somebody else's seal: two people who
    /// seal the same thing without a salt get the same proof.
    pub fn is_standalone(link: &str) -> bool {
        let path = link.trim().split(['?', '#']).next().unwrap_or_default();
        // Older ones have the words before the proof.
        let mut before = path.trim_end_matches('/').rsplit('/').skip(1).take(2);
        matches!(Self::parse(link), Ok(Self::Proof(_))) && before.any(|part| part == STANDALONE)
    }

    /// The six words this refers to.
    pub fn words(&self) -> Words {
        match self {
            Self::Proof(proof) => proof.words(),
            Self::Words(words) => *words,
        }
    }
}

/// What a link to a seal that has no record starts with. Others have `p`.
const STANDALONE: &str = "s";

/// Whether to complain about a damaged proof rather than about missing words.
fn looks_like_a_proof(s: &str) -> bool {
    let digits = s.strip_prefix("v1-").unwrap_or(s);
    digits.len() >= 16 && !digits.contains(['-', ' '])
}

/// The ways reading a [`Reference`] can fail.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReferenceError {
    #[error("Enter a link, a proof or six words.")]
    Empty,

    #[error(
        "The words in this link don't match the rest of it, so it has been damaged or altered."
    )]
    Inconsistent,

    #[error("Part of this link is missing or has been changed. Ask for it again.")]
    CutShort,

    #[error(transparent)]
    Proof(#[from] ProofError),

    #[error(transparent)]
    Words(#[from] WordsError),
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    const HEX: &str = "361403d0e693c7faf2ad743865e6f1fabf63e2025b2398a5ac2e9ec727d2583c";
    const SHORT: &str = "NhQD0OaTx_ryrXQ4Zebx-r9j4gJbI5ilrC6exyfSWDw";
    const LIKE_A_PROOF: &str = "current-parade-vintage-snake-detect-network";
    const WORDS: &str = "current-parade-vintage-snake-detect-word";

    fn proof() -> Proof {
        HEX.parse().unwrap()
    }

    #[rstest]
    #[case(HEX.to_string())]
    #[case(format!("v1-{HEX}"))]
    #[case(SHORT.to_string())]
    #[case(format!("https://escrow.example.com/s/{SHORT}"))]
    #[case(format!("https://escrow.example.com/p/{WORDS}/{HEX}"))]
    #[case(format!("  https://escrow.example.com/p/{WORDS}/{HEX}/?from=chat#top\n"))]
    #[case(format!("escrow.example.com/p/{WORDS}/v1-{HEX}"))]
    fn full_forms_give_the_proof(#[case] input: String) {
        assert_eq!(Reference::parse(&input), Ok(Reference::Proof(proof())));
    }

    #[rstest]
    #[case(WORDS.to_string())]
    #[case(WORDS.replace('-', " "))]
    #[case(format!("https://escrow.example.com/p/{WORDS}"))]
    #[case(format!("https://escrow.example.com/p/{WORDS}/"))]
    fn short_forms_give_only_words(#[case] input: String) {
        let expected = Reference::Words(proof().words());
        assert_eq!(Reference::parse(&input), Ok(expected));
    }

    #[test]
    fn a_link_whose_words_and_proof_disagree_is_refused() {
        let other = WORDS.replace("word", "zoo");
        assert_eq!(
            Reference::parse(&format!("https://escrow.example.com/p/{other}/{HEX}")),
            Err(ReferenceError::Inconsistent)
        );
    }

    #[rstest]
    #[case(format!("https://escrow.example.com/s/{SHORT}"), true)]
    #[case(format!(" /s/{SHORT}/?from=chat "), true)]
    #[case(SHORT.to_string(), false)]
    #[case(format!("https://escrow.example.com/s/{WORDS}/{HEX}"), true)]
    #[case(format!(" /s/{WORDS}/{HEX}/?from=chat "), true)]
    #[case(format!("https://escrow.example.com/p/{WORDS}/{HEX}"), false)]
    #[case(format!("https://escrow.example.com/s/{WORDS}"), false)]
    #[case(HEX.to_string(), false)]
    #[case(String::new(), false)]
    fn links_say_whether_to_look_for_a_record(#[case] link: String, #[case] expected: bool) {
        assert_eq!(Reference::is_standalone(&link), expected);
        if expected {
            assert_eq!(Reference::parse(&link), Ok(Reference::Proof(proof())));
        }
    }

    #[rstest]
    #[case(&SHORT[..42])]
    #[case(&SHORT[..20])]
    #[case(WORDS)]
    #[case(LIKE_A_PROOF)]
    fn a_standalone_link_needs_its_whole_proof(#[case] rest: &str) {
        let link = format!("https://escrow.example.com/s/{rest}");
        assert_eq!(Reference::parse(&link), Err(ReferenceError::CutShort));
        assert!(!Reference::is_standalone(&link));
    }

    #[test]
    fn words_are_never_read_as_a_proof() {
        assert!(Proof::from_base64url(LIKE_A_PROOF).is_ok());
        let words = LIKE_A_PROOF.parse().unwrap();
        assert_eq!(Reference::parse(LIKE_A_PROOF), Ok(Reference::Words(words)));
    }

    #[test]
    fn a_cut_short_proof_is_reported_as_one() {
        for input in [&HEX[..60], &format!("v1-{}", &HEX[..60])] {
            assert_eq!(
                Reference::parse(input),
                Err(ReferenceError::Proof(ProofError::Malformed))
            );
        }
        assert_eq!(Reference::parse("  "), Err(ReferenceError::Empty));
    }
}
