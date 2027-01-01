//! What the Escrow server and its clients say to each other.
//!
//! The browser UI and the server both use these types, so neither can drift from the other.
//! A salt is only ever a [`Salt`], which hides itself from `{:?}`, and never a bare string.

use escrow_proof::{Proof, Salt};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// The header that must carry [`Me::csrf_token`] on every request that changes something.
pub const CSRF_HEADER: &str = "x-csrf-token";

/// The multipart part holding the JSON half of a request that also carries the original.
pub const DETAILS_PART: &str = "details";

/// The multipart part holding the exact bytes of the original. It must come after
/// [`DETAILS_PART`].
pub const ORIGINAL_PART: &str = "original";

/// The longest title an escrow may have, in characters.
pub const MAX_LABEL_CHARS: usize = 200;

/// The longest file name an escrow may keep, in characters.
pub const MAX_NAME_CHARS: usize = 255;

/// How long an escrow is kept if its author doesn't say, in days, unless the server allows less.
pub const DEFAULT_KEEP_DAYS: u32 = 90;

/// The soonest that an escrow may expire, in days from when that is chosen.
pub const MIN_KEEP_DAYS: u32 = 1;

/// What anyone may know about this server before signing in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Nobody has an account yet, so the setup token is needed to make the first one.
    pub setup_required: bool,
    /// Who may make an account with a passkey.
    pub sign_ups: SignUps,
    /// Another way to sign in, if the operator has set one up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_sign_on: Option<SingleSignOn>,
    /// The largest original this server will keep, in bytes.
    pub max_content: u64,
    /// The latest that an escrow may expire, in days from when that is chosen.
    pub max_keep_days: u32,
}

impl ServerInfo {
    /// How long an escrow is kept if its author doesn't say, in days.
    pub fn default_keep_days(&self) -> u32 {
        DEFAULT_KEEP_DAYS.min(self.max_keep_days)
    }

    /// Who may make an account with single sign-on.
    pub fn single_sign_on_sign_ups(&self) -> SignUps {
        self.single_sign_on
            .as_ref()
            .map_or(SignUps::Closed, |sso| sso.sign_ups)
    }

    /// Whether an invite would let anybody make an account, by any means.
    pub fn accepts_invites(&self) -> bool {
        self.sign_ups != SignUps::Closed || self.single_sign_on_sign_ups() != SignUps::Closed
    }

    /// Whether strangers can make an account, by any means.
    pub fn is_open(&self) -> bool {
        self.sign_ups == SignUps::Open || self.single_sign_on_sign_ups() == SignUps::Open
    }
}

/// An identity provider that people can sign in with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleSignOn {
    /// What people call it, such as `Google`.
    pub name: String,
    pub sign_ups: SignUps,
}

/// Who may make an account, once there is a first one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignUps {
    Closed,
    /// Anyone with an invite from an administrator.
    #[default]
    Invite,
    Open,
}

/// The signed-in account. There is no name to show, because accounts don't have one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub created_at: Timestamp,
    pub admin: bool,
    /// Send this back in [`CSRF_HEADER`].
    pub csrf_token: String,
}

/// What the server keeps for the author until release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Custody {
    /// The original and the salt.
    Held,
    /// Only the salt.
    Salt,
    /// Neither.
    None,
}

/// Where an escrow is in its life. It never goes back to `Sealed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Sealed,
    /// The author opened it.
    Released,
    /// The author gave up on it before opening it. Everything secret was destroyed.
    Withdrawn,
    /// It was opened, and its contents were destroyed afterwards.
    Erased,
}

/// Whether an original was typed as a message or chosen as a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginalKind {
    Text,
    File,
}

/// Describes the bytes in the [`ORIGINAL_PART`] of the same request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOriginal {
    pub kind: OriginalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `POST /api/v1/escrows`
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEscrow {
    pub proof: Proof,
    /// Public from the start.
    pub label: String,
    pub custody: Custody,
    /// Sealed with [`Salt::NONE`], so that nobody ever needs a key file. In return, anyone who
    /// guesses the original can tell that they are right. `custody` can't be `salt`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guessable: bool,
    /// When to forget it. See [`Escrow::expires_at`]. If this is missing it is kept for
    /// [`ServerInfo::default_keep_days`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// Required unless `custody` is `none` or it is `guessable`, when it must be left out.
    #[serde(default, with = "salt", skip_serializing_if = "Option::is_none")]
    pub salt: Option<Salt>,
    /// Required if `custody` is `held`, and must be left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<NewOriginal>,
}

/// `POST /api/v1/escrows/{proof}/release`
///
/// Carries only what the server doesn't already have.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(default, with = "salt", skip_serializing_if = "Option::is_none")]
    pub salt: Option<Salt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<NewOriginal>,
}

/// `POST /api/v1/escrows/{proof}/expiry`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expiry {
    pub expires_at: Timestamp,
}

/// An escrow as anyone with its link sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Escrow {
    pub proof: Proof,
    pub label: String,
    pub custody: Custody,
    /// Made without a salt, so the original alone is enough to check it, even before release.
    #[serde(default)]
    pub guessable: bool,
    /// Belongs to no account, so it will never be released here. Whoever sealed it has to send
    /// people the original, and the salt if there is one. Only old ones are like this: now a seal
    /// without an account has no record at all.
    #[serde(default)]
    pub anonymous: bool,
    pub state: State,
    /// When the server registered the proof.
    pub created_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<Timestamp>,
    /// When it was withdrawn or erased.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    /// When the server forgets everything about it, including that it existed. A link that carries
    /// the whole proof goes on working, as one to a seal without a record. Missing if it was made
    /// before there were expiry dates, and then it is kept until its author chooses one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// Present only while the escrow is released.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<Opening>,
    /// Whether the account asking is the one that sealed it.
    #[serde(default)]
    pub mine: bool,
}

/// What is needed to check a proof.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Opening {
    #[serde(with = "salt::required")]
    pub salt: Salt,
    /// Missing if the server never had the original. If it is present, the server checked it
    /// against the proof when it arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
}

/// An original the server holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub kind: OriginalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub size: u64,
}

/// `GET /api/v1/escrows`: the caller's own, newest first. Add `sealed=true` for only those that are
/// still sealed, or `sealed=false` for the rest, with the ones that changed last first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EscrowPage {
    pub escrows: Vec<Escrow>,
    /// Pass this as `before` to get the next page. Missing on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Proof>,
}

/// Asks to make an account. The first one needs the setup token. After that it depends on
/// [`ServerInfo::sign_ups`].
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRegistration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_token: Option<String>,
    /// The token from an invite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
}

/// A passkey prompt for the browser to show.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyChallenge {
    pub challenge_id: String,
    /// The `publicKey` options for `navigator.credentials`, with binary values as base64url.
    pub options: serde_json::Value,
}

/// The browser's answer to a [`PasskeyChallenge`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyResponse {
    pub challenge_id: String,
    pub credential: serde_json::Value,
}

/// Asks to go to the identity provider.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartSingleSignOn {
    /// Makes an account if they don't have one. Without this, they are only signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<StartRegistration>,
}

/// Where to send the browser next.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleSignOnRedirect {
    pub url: String,
}

/// What the identity provider put in the address when it sent the browser back.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SingleSignOnResponse {
    pub state: String,
    pub code: String,
}

/// A link that lets one person make an account. It doesn't say who used it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub id: i64,
    pub used: bool,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

/// An invite that was just made. This is the only time that its token can be seen.
#[derive(Clone, Serialize, Deserialize)]
pub struct NewInvite {
    pub invite: Invite,
    pub token: String,
}

/// One of the caller's passkeys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passkey {
    /// The credential id, as base64url.
    pub id: String,
    pub created_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
    /// Whether a password manager or cloud account keeps a copy, so that losing the device
    /// doesn't lose the passkey.
    pub synced: bool,
}

/// The caller's account at an identity provider. It doesn't say which account, because the server
/// doesn't keep that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: i64,
    pub created_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
    /// Whether it can still be used. It can't if the server has moved to a different provider.
    pub usable: bool,
}

/// The body of every unsuccessful response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub code: ProblemCode,
    /// A sentence fit to show to the person using the page.
    pub message: String,
}

/// What went wrong, for code that needs to react to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    BadRequest,
    SignInRequired,
    /// The [`CSRF_HEADER`] was missing or stale. Fetch [`Me`] again and retry.
    CsrfFailed,
    Forbidden,
    NotFound,
    /// The escrow has moved on, so this can no longer be done to it.
    WrongState,
    /// The proof was already registered.
    AlreadySealed,
    /// Another escrow has the same six words. Seal again with a new salt.
    WordsTaken,
    /// An account or the whole server has reached a limit that its operator set.
    OverLimit,
    /// The original and salt do not make this proof.
    DoesNotMatch,
    TooLarge,
    TooManyRequests,
    Internal,
    /// A code this version doesn't know.
    #[serde(other)]
    Unknown,
}

/// Salts travel as 64 hexadecimal digits.
mod salt {
    use super::*;
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(salt: &Option<Salt>, s: S) -> Result<S::Ok, S::Error> {
        match salt {
            Some(salt) => required::serialize(salt, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Salt>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|text| text.parse().map_err(de::Error::custom))
            .transpose()
    }

    pub mod required {
        use super::*;

        pub fn serialize<S: Serializer>(salt: &Salt, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_str(&salt.expose_hex())
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Salt, D::Error> {
            String::deserialize(d)?.parse().map_err(de::Error::custom)
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_new_escrow_reads_as_documented() {
        let salt = Salt::from_bytes([0xab; 32]);
        let proof = escrow_proof::prove(&salt, b"hello");
        let body = json!({
            "proof": proof.to_string(),
            "label": "A prediction",
            "custody": "held",
            "salt": "ab".repeat(32),
            "original": { "kind": "file", "name": "hello.txt" },
        });

        let parsed: NewEscrow = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(parsed.proof, proof);
        assert_eq!(parsed.salt.as_ref().unwrap().expose(), salt.expose());
        assert_eq!(serde_json::to_value(&parsed).unwrap(), body);
        assert!(!format!("{parsed:?}").contains("abab"));
    }

    #[test]
    fn a_misspelled_field_is_refused_rather_than_ignored() {
        // Silently dropping `sault` would register a proof whose salt the author thinks is safe.
        assert!(serde_json::from_value::<Release>(json!({ "sault": "ab" })).is_err());
        assert!(serde_json::from_value::<Release>(json!({ "salt": "ab" })).is_err());
        assert!(serde_json::from_value::<Release>(json!({})).is_ok());
    }

    #[test]
    fn an_older_client_survives_a_newer_problem_code() {
        let code: ProblemCode = serde_json::from_value(json!("invented_later")).unwrap();
        assert_eq!(code, ProblemCode::Unknown);
    }
}
