//! Who is asking, and how they prove it.
//!
//! An account is a passkey and nothing else. The first is made with the setup token. After that,
//! the configuration says whether others need an invite.

mod ceremonies;
pub mod limiter;
mod passkeys;
pub mod session;
mod setup;

pub use passkeys::{Passkeys, bad_invite, sign_ups_closed};
pub use setup::Setup;
