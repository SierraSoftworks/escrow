//! Who is asking, and how they prove it.
//!
//! An account is a passkey and nothing else. Until open sign-ups are built, the only account is
//! the one made with the setup token.

mod ceremonies;
pub mod limiter;
mod passkeys;
pub mod session;
mod setup;

pub use passkeys::Passkeys;
pub use setup::Setup;
