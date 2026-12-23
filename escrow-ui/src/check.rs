//! Deciding whether something is what was sealed.

use escrow_proof::{Difference, Proof, Salt, explain_match};

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Same,
    /// The text is the same apart from invisible changes, which were put right to check it.
    Near(Vec<Difference>),
    Different,
}

/// Compares the proof that `text` or a file made with the one that was sealed. `text` is given
/// only for text, because in a file even an invisible change matters.
pub fn judge(sealed: &Proof, salt: &Salt, made: &Proof, text: Option<&str>) -> Verdict {
    if made == sealed {
        return Verdict::Same;
    }
    match text.and_then(|text| explain_match(sealed, salt, text)) {
        Some(differences) if differences.is_empty() => Verdict::Same,
        Some(differences) => Verdict::Near(differences),
        None => Verdict::Different,
    }
}

/// The type of a picture that is safe to show, going by its first few bytes and not its name.
/// SVG is left out, because it can contain a whole web page.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use escrow_proof::prove;

    use super::*;

    #[test]
    fn only_text_is_forgiven_for_invisible_changes() {
        let salt = Salt::from_bytes([7; 32]);
        let sealed = prove(&salt, b"hello");
        let judge = |copy: &str, text| {
            let made = prove(&salt, copy.as_bytes());
            judge(&sealed, &salt, &made, text)
        };

        assert_eq!(judge("hello", None), Verdict::Same);
        let near = Verdict::Near(vec![Difference::ExtraFinalNewline]);
        assert_eq!(judge("hello\n", Some("hello\n")), near);
        assert_eq!(judge("hello\n", None), Verdict::Different);
        assert_eq!(judge("Hello", Some("Hello")), Verdict::Different);
    }

    #[test]
    fn a_web_page_is_not_a_picture() {
        assert_eq!(picture_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(picture_type(b"<svg onload=alert(1)>"), None);
        assert_eq!(picture_type(b""), None);
    }
}
