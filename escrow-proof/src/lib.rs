//! The cryptographic core of Escrow, shared by the server, the command line and
//! the browser so that the three cannot disagree about what a proof is.
//!
//! A [`Proof`] is `HMAC-SHA-256(key = salt, message = content)`. It gives
//! nothing away while the [`Salt`] is secret, and once the salt and content are
//! revealed anyone can recompute it. [`Words`] and [`SealArt`] are two friendlier
//! views of the same proof; they help people recognise a seal, but only the full
//! proof settles whether two things are the same.
//!
//! ```
//! use escrow_proof::{Salt, prove, verify};
//!
//! let salt = Salt::generate()?;
//! let proof = prove(&salt, b"Northfield will win 2-1.");
//!
//! assert!(verify(&proof, &salt, b"Northfield will win 2-1."));
//! assert!(!verify(&proof, &salt, b"Northfield will win 3-1."));
//! # Ok::<(), escrow_proof::RandomnessError>(())
//! ```
//!
//! This crate performs no I/O and builds for `wasm32-unknown-unknown`.

mod card;
mod key_file;
mod key_phrase;
mod proof;
mod reference;
mod salt;
mod seal;
mod text;
mod wordlist;
mod words;

pub use card::Card;
pub use key_file::{KeyFile, KeyFileError};
pub use key_phrase::KeyPhraseError;
pub use proof::{Proof, ProofError, Prover, prove, verify};
pub use reference::{Reference, ReferenceError};
pub use salt::{RandomnessError, Salt, SaltError};
pub use seal::{Detail, SealArt};
pub use text::{Difference, MAX_COMPARED_TEXT, canonical_text, explain_match};
pub use words::{Words, WordsError};
