//! Who is asking, and how they prove it.
//!
//! An account is a passkey, or somebody at an identity provider, and nothing else. It can have
//! several of either. The first is made with the setup token. After that, the configuration says
//! whether others need an invite.

mod ceremonies;
pub mod limiter;
pub mod oidc;
mod passkeys;
pub mod session;
mod setup;

pub use oidc::Oidc;
pub use passkeys::{Passkeys, bad_invite, sign_ups_closed, too_late};
pub use setup::Setup;
