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

        match last.parse::<Proof>() {
            Ok(proof) => {
                // In a full link the words come first, and must agree.
                if let Some(Ok(words)) = segments.next().map(str::parse::<Words>)
                    && words != proof.words()
                {
                    return Err(ReferenceError::Inconsistent);
                }
                Ok(Self::Proof(proof))
            }
            Err(err @ ProofError::UnsupportedVersion(_)) => Err(err.into()),
            Err(ProofError::Malformed) if looks_like_a_proof(last) => {
                Err(ProofError::Malformed.into())
            }
            Err(ProofError::Malformed) => Ok(Self::Words(last.parse()?)),
        }
    }

    /// Whether a link is to a seal that no server keeps a record of.
    ///
    /// Anything a server says about the same proof is then about somebody else's seal: two people who
    /// seal the same thing without a salt get the same proof.
    pub fn is_standalone(link: &str) -> bool {
        let path = link.trim().split(['?', '#']).next().unwrap_or_default();
        let mut segments = path.trim_end_matches('/').rsplit('/');
        segments
            .next()
            .is_some_and(|last| last.parse::<Proof>().is_ok())
            && segments.next().is_some()
            && segments.next() == Some(STANDALONE)
    }

    /// The six words this refers to.
    pub fn words(&self) -> Words {
        match self {
            Self::Proof(proof) => proof.words(),
            Self::Words(words) => *words,
        }
    }
}

/// What comes before the words in a link to a seal that has no record. Others have `p`.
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
    const WORDS: &str = "current-parade-vintage-snake-detect-word";

    fn proof() -> Proof {
        HEX.parse().unwrap()
    }

    #[rstest]
    #[case(HEX.to_string())]
    #[case(format!("v1-{HEX}"))]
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
