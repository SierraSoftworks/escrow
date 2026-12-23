use core::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Proof, Salt};

const FORMAT: &str = "escrow-key";
const VERSION: u32 = 1;
const ABOUT: &str = "Keep this file secret and safe until you want to open your seal. \
    Together with the original it shows exactly what you sealed.";

/// What an author needs, besides the original, to open a seal without a server.
///
/// It holds the salt, so whoever has it can test guesses about the content.
#[derive(Debug, Clone)]
pub struct KeyFile {
    pub proof: Proof,
    pub salt: Salt,
    /// The original's file name, as a reminder. The proof does not cover it.
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Json {
    format: String,
    version: u32,
    #[serde(default)]
    about: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    proof: Proof,
    salt: Zeroizing<String>,
}

impl KeyFile {
    /// Renders the file, wiping the text from memory when it is dropped.
    pub fn to_json(&self) -> Zeroizing<String> {
        let json = Json {
            format: FORMAT.into(),
            version: VERSION,
            about: ABOUT.into(),
            name: self.name.clone(),
            proof: self.proof,
            salt: self.salt.expose_hex(),
        };
        let mut text = Zeroizing::new(
            serde_json::to_string_pretty(&json).expect("a key file always serialises"),
        );
        text.push('\n');
        text
    }

    pub fn from_json(text: &str) -> Result<Self, KeyFileError> {
        // Read the header first, so a newer file is reported as such rather
        // than as damaged.
        #[derive(Deserialize)]
        struct Header {
            format: String,
            version: u32,
        }

        let header: Header = serde_json::from_str(text).map_err(|_| KeyFileError::NotAKeyFile)?;
        if header.format != FORMAT {
            return Err(KeyFileError::NotAKeyFile);
        }
        if header.version != VERSION {
            return Err(KeyFileError::UnsupportedVersion(header.version));
        }

        let json: Json = serde_json::from_str(text).map_err(|_| KeyFileError::Damaged)?;
        Ok(Self {
            proof: json.proof,
            salt: json.salt.parse().map_err(|_| KeyFileError::Damaged)?,
            name: json.name,
        })
    }
}

/// The ways reading a [`KeyFile`] can fail. None of them repeat its contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFileError {
    NotAKeyFile,
    UnsupportedVersion(u32),
    Damaged,
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAKeyFile => f.write_str("This isn't an Escrow key file."),
            Self::UnsupportedVersion(version) => write!(
                f,
                "This key file uses version {version}, which this copy of Escrow is too old to read."
            ),
            Self::Damaged => f.write_str("This key file is damaged, so it can't be used."),
        }
    }
}

impl std::error::Error for KeyFileError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prove;

    fn sample() -> KeyFile {
        let salt = Salt::from_bytes([0xab; 32]);
        KeyFile {
            proof: prove(&salt, b"hello"),
            salt,
            name: Some("hello.txt".into()),
        }
    }

    #[test]
    fn it_round_trips() {
        let read = KeyFile::from_json(&sample().to_json()).unwrap();
        assert_eq!(read.proof, sample().proof);
        assert_eq!(read.salt.expose(), sample().salt.expose());
        assert_eq!(read.name.as_deref(), Some("hello.txt"));
    }

    #[test]
    fn problems_are_told_apart() {
        let json = sample().to_json();
        for (text, expected) in [
            ("not json".to_string(), KeyFileError::NotAKeyFile),
            (
                r#"{"format":"other","version":1}"#.into(),
                KeyFileError::NotAKeyFile,
            ),
            (
                json.replace("\"version\": 1", "\"version\": 9"),
                KeyFileError::UnsupportedVersion(9),
            ),
            (json.replace("abab", "ab"), KeyFileError::Damaged),
            (json.replace("v1-", "v1-0"), KeyFileError::Damaged),
        ] {
            assert_eq!(KeyFile::from_json(&text).unwrap_err(), expected, "{text}");
        }
    }

    #[test]
    fn debug_output_hides_the_salt() {
        assert!(!format!("{:?}", sample()).contains("abab"));
    }
}
