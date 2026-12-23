use core::fmt;

use unicode_normalization::UnicodeNormalization;

use crate::{Proof, Salt, verify};

/// Text longer than this is compared exactly and nothing else, because trying
/// each variation means hashing it again.
pub const MAX_COMPARED_TEXT: usize = 1024 * 1024;

/// Typed text as it is sealed: UTF-8 with `\n` line endings, otherwise untouched.
///
/// Browsers disagree about line endings in text areas, so this is applied once
/// before sealing. Files are never passed through it.
pub fn canonical_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// An invisible change made to text on its way to the person checking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Difference {
    /// The copy has a line break at the end which was not sealed.
    ExtraFinalNewline,
    /// The copy has lost the line break at the end.
    MissingFinalNewline,
    /// The copy has extra spaces or line breaks around it.
    SurroundingSpace,
    /// The copy uses a different style of line ending.
    LineEndings,
    /// Accented letters are stored differently, though they look the same.
    Accents,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ExtraFinalNewline => "it has an extra line break at the end",
            Self::MissingFinalNewline => "the line break at the end is missing",
            Self::SurroundingSpace => "it has extra spaces or line breaks around it",
            Self::LineEndings => "its line breaks are stored differently",
            Self::Accents => "its accented letters are stored differently",
        })
    }
}

/// Works out whether `text` is what was sealed, allowing for invisible changes.
///
/// Returns an empty list for an exact match, the changes that separate the two
/// for a near one, and `None` when the text is different. A near match still
/// shows what was sealed, because the corrected text reproduces the full proof.
pub fn explain_match(proof: &Proof, salt: &Salt, text: &str) -> Option<Vec<Difference>> {
    if verify(proof, salt, text.as_bytes()) {
        return Some(Vec::new());
    }
    if text.len() > MAX_COMPARED_TEXT {
        return None;
    }

    let mut candidates = Vec::new();
    for (ending, trimmed) in endings(text) {
        for (accents, composed) in accents(&trimmed) {
            for (lines, converted) in line_endings(&composed) {
                let differences: Vec<_> = [ending, accents, lines].into_iter().flatten().collect();
                candidates.push((differences, converted));
            }
        }
    }

    // Prefer the simplest explanation.
    candidates.sort_by_key(|(differences, _)| differences.len());
    candidates
        .into_iter()
        .find(|(_, candidate)| verify(proof, salt, candidate.as_bytes()))
        .map(|(differences, _)| differences)
}

type Variation = (Option<Difference>, String);

fn endings(text: &str) -> Vec<Variation> {
    let mut variations = vec![
        (None, text.to_string()),
        (Some(Difference::MissingFinalNewline), format!("{text}\n")),
    ];
    if let Some(shorter) = text.strip_suffix('\n') {
        let shorter = shorter.strip_suffix('\r').unwrap_or(shorter);
        variations.push((Some(Difference::ExtraFinalNewline), shorter.to_string()));
    }
    variations.push((Some(Difference::SurroundingSpace), text.trim().to_string()));
    variations
}

fn accents(text: &str) -> Vec<Variation> {
    vec![
        (None, text.to_string()),
        (Some(Difference::Accents), text.nfc().collect()),
        (Some(Difference::Accents), text.nfd().collect()),
    ]
}

fn line_endings(text: &str) -> Vec<Variation> {
    let unix = canonical_text(text);
    let windows = unix.replace('\n', "\r\n");
    vec![
        (None, text.to_string()),
        (Some(Difference::LineEndings), unix),
        (Some(Difference::LineEndings), windows),
    ]
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;
    use crate::prove;

    #[rstest]
    #[case::exact("a\nb", "a\nb", &[])]
    #[case::extra_newline("a\nb", "a\nb\n", &[Difference::ExtraFinalNewline])]
    #[case::missing_newline("a\nb\n", "a\nb", &[Difference::MissingFinalNewline])]
    #[case::spaces("a\nb", "  a\nb \n\n", &[Difference::SurroundingSpace])]
    #[case::from_windows("a\nb", "a\r\nb", &[Difference::LineEndings])]
    #[case::from_unix("a\r\nb\r\n", "a\nb\n", &[Difference::LineEndings])]
    #[case::decomposed("caf\u{e9}", "cafe\u{301}", &[Difference::Accents])]
    #[case::composed("cafe\u{301}", "caf\u{e9}", &[Difference::Accents])]
    #[case::pasted_on_windows("a\nb", "a\r\nb\r\n", &[Difference::ExtraFinalNewline, Difference::LineEndings])]
    fn invisible_changes_are_explained(
        #[case] sealed: &str,
        #[case] received: &str,
        #[case] expected: &[Difference],
    ) {
        let salt = Salt::from_bytes([1; 32]);
        let proof = prove(&salt, sealed.as_bytes());
        assert_eq!(
            explain_match(&proof, &salt, received).as_deref(),
            Some(expected)
        );
    }

    #[rstest]
    #[case("Northfield will win 2-1.", "Northfield will win 3-1.")]
    #[case("Yes", "yes")]
    #[case("a b", "a  b")]
    #[case("", "x")]
    fn visible_changes_are_never_excused(#[case] sealed: &str, #[case] received: &str) {
        let salt = Salt::from_bytes([1; 32]);
        let proof = prove(&salt, sealed.as_bytes());
        assert_eq!(explain_match(&proof, &salt, received), None);
    }

    #[test]
    fn long_text_is_only_compared_exactly() {
        let salt = Salt::from_bytes([1; 32]);
        let text = "a".repeat(MAX_COMPARED_TEXT);
        let proof = prove(&salt, text.as_bytes());
        assert_eq!(explain_match(&proof, &salt, &text), Some(vec![]));
        assert_eq!(explain_match(&proof, &salt, &format!("{text}\n")), None);
    }

    #[test]
    fn typed_text_uses_one_kind_of_line_ending() {
        assert_eq!(canonical_text(" a\r\nb\rc\n "), " a\nb\nc\n ");
    }
}
