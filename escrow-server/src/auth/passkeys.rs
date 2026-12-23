//! Making and checking passkeys.
//!
//! `webauthn_rp` does the checking. What is decided here is which site we are, that every
//! passkey can sign in without a user name, and that the person is always verified by their
//! device, because the passkey is the whole of the sign-in.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{PasskeyChallenge, PasskeyResponse, ProblemCode};
use human_errors::{Error, ResultExt, system, user};
use jiff::Timestamp;
use serde::Serialize;
use webauthn_rp::bin::{Decode, Encode};
use webauthn_rp::request::auth::{
    AuthenticationVerificationOptions, AuthenticatorAttachmentEnforcement,
    DiscoverableAuthenticationServerState, DiscoverableCredentialRequestOptions,
};
use webauthn_rp::request::register::{
    CoseAlgorithmIdentifier, CoseAlgorithmIdentifiers, CredProtect,
    PublicKeyCredentialCreationOptions, PublicKeyCredentialUserEntity, RegistrationServerState,
    RegistrationVerificationOptions, UserHandle16, Username,
};
use webauthn_rp::request::{
    AsciiDomain, DomainOrigin, Port, PublicKeyCredentialDescriptor, RpId, Scheme,
};
use webauthn_rp::response::auth::ser_relaxed::DiscoverableAuthenticationRelaxed;
use webauthn_rp::response::register::ser_relaxed::RegistrationRelaxed;
use webauthn_rp::response::register::{CompressedPubKey, DynamicState, StaticState};
use webauthn_rp::response::{AuthTransports, AuthenticatorAttachment, Backup, CredentialId};
use webauthn_rp::{AuthenticatedCredential, RegisteredCredential};

use super::ceremonies::Ceremonies;
use crate::config::Server;
use crate::crypto;
use crate::db::Database;
use crate::db::accounts::{
    Added, Grant, Handle, Joined, NewMethod, NewPasskey, NewSession, PasskeyRow, User, UserId,
};
use crate::web::error::Failure;

type PublicKey = CompressedPubKey<[u8; 32], [u8; 32], [u8; 48], Vec<u8>>;

type NewAccount = (Grant, Handle, RegistrationServerState<16>);

pub struct Passkeys {
    rp_id: RpId,
    scheme: String,
    host: String,
    port: Port,
    /// These needed a setup token or an invite, so a flood of the others can't push them out.
    invited: Ceremonies<NewAccount>,
    uninvited: Ceremonies<NewAccount>,
    additions: Ceremonies<(UserId, RegistrationServerState<16>)>,
    sign_ins: Ceremonies<DiscoverableAuthenticationServerState>,
}

impl Passkeys {
    pub fn new(server: &Server) -> Result<Self, Error> {
        let url = &server.base_url;
        let host = url.domain().unwrap_or_default().to_owned();
        let rp_id = AsciiDomain::try_from(host.clone())
            .map(RpId::Domain)
            .map_err(|err| {
                user(
                    format!("Passkeys can't be used at '{url}': {err}."),
                    &["Set [server] base_url to an ordinary host name."],
                )
            })?;
        Ok(Self {
            rp_id,
            scheme: url.scheme().to_owned(),
            host,
            // During development the page is served from a different port to the API.
            port: if server.is_loopback() {
                Port::Any
            } else {
                url.port().map_or(Port::None, Port::Val)
            },
            invited: Ceremonies::default(),
            uninvited: Ceremonies::default(),
            additions: Ceremonies::default(),
            sign_ins: Ceremonies::default(),
        })
    }

    pub fn prune(&self) {
        self.invited.prune();
        self.uninvited.prune();
        self.additions.prune();
        self.sign_ins.prune();
    }

    /// Asks for the passkey that will be a new account.
    pub fn start_account(&self, grant: Grant) -> Result<PasskeyChallenge, Failure> {
        let handle = crypto::random()?;
        let (state, options) = self.creation(handle, Timestamp::now(), &[])?;
        let waiting = match grant {
            Grant::First | Grant::Invite(_) => &self.invited,
            Grant::Open => &self.uninvited,
        };
        challenge(waiting, (grant, handle, state), options)
    }

    /// Asks for another passkey for an account that is already signed in.
    pub async fn start_adding(
        &self,
        db: &Database,
        user: &User,
    ) -> Result<PasskeyChallenge, Failure> {
        let held = db.passkeys(user.id).await?;
        let (state, options) = self.creation(user.handle, user.created_at, &held)?;
        challenge(&self.additions, (user.id, state), options)
    }

    pub fn start_sign_in(&self) -> Result<PasskeyChallenge, Failure> {
        let (state, client) = DiscoverableCredentialRequestOptions::passkey(&self.rp_id)
            .start_ceremony()
            .map_err(refused)?;
        challenge(&self.sign_ins, state, to_json(&client)?)
    }

    /// Makes the account, and says why it was allowed.
    pub async fn finish_account(
        &self,
        db: &Database,
        response: &PasskeyResponse,
        session: NewSession,
    ) -> Result<Grant, Failure> {
        let id = &response.challenge_id;
        let claimed = self.invited.claim(id).or_else(|| self.uninvited.claim(id));
        let Some((grant, handle, state)) = claimed else {
            return Err(expired());
        };
        let passkey = self.registered(state, response)?;
        let method = NewMethod::Passkey(passkey);
        match db.create_user(grant, handle, method, session).await? {
            Joined::Yes => Ok(grant),
            Joined::AlreadyRegistered => Err(in_use()),
            Joined::TooLate => Err(too_late(grant)),
        }
    }

    pub async fn finish_adding(
        &self,
        db: &Database,
        user: &User,
        response: &PasskeyResponse,
    ) -> Result<(), Failure> {
        let state = match self.additions.claim(&response.challenge_id) {
            Some((id, state)) if id == user.id => state,
            _ => return Err(expired()),
        };
        let passkey = self.registered(state, response)?;
        match db.add_passkey(user.id, passkey).await? {
            Added::Yes => Ok(()),
            Added::AlreadyRegistered => Err(in_use()),
        }
    }

    pub async fn finish_sign_in(
        &self,
        db: &Database,
        response: &PasskeyResponse,
        session: NewSession,
    ) -> Result<(), Failure> {
        let Some(state) = self.sign_ins.claim(&response.challenge_id) else {
            return Err(expired());
        };
        let id = response.credential["rawId"]
            .as_str()
            .and_then(|id| URL_SAFE_NO_PAD.decode(id).ok())
            .ok_or_else(|| refused("it has no id"))?;
        let row = db
            .passkey(id)
            .await?
            .ok_or_else(|| refused("nobody has registered it"))?;

        let dynamic = {
            let handle = UserHandle16::from(row.handle);
            let mut held = AuthenticatedCredential::new(
                CredentialId::try_from(row.credential_id.as_slice()).map_err(refused)?,
                &handle,
                StaticState::<PublicKey>::decode(row.public_key.as_slice())
                    .map_err(|_| unreadable())?,
                DynamicState {
                    // Every ceremony insists on it, so no other kind is ever stored.
                    user_verified: true,
                    backup: match (row.backup_eligible, row.backup_state) {
                        (false, _) => Backup::NotEligible,
                        (true, false) => Backup::Eligible,
                        (true, true) => Backup::Exists,
                    },
                    sign_count: row.sign_count,
                    authenticator_attachment: AuthenticatorAttachment::None,
                },
            )
            .map_err(refused)?;
            let answer: DiscoverableAuthenticationRelaxed<16> =
                serde_json::from_value(response.credential.clone()).map_err(refused)?;
            let origins = self.origins();
            state
                .verify(
                    &self.rp_id,
                    &answer.0,
                    &mut held,
                    &AuthenticationVerificationOptions::<
                        DomainOrigin<'_, '_>,
                        DomainOrigin<'_, '_>,
                    > {
                        allowed_origins: &origins,
                        // Browsers add some of their own, and nothing here reads them.
                        error_on_unsolicited_extensions: false,
                        // We don't record how a passkey was reached, so can't compare it.
                        auth_attachment_enforcement: AuthenticatorAttachmentEnforcement::Ignore(
                            false,
                        ),
                        ..Default::default()
                    },
                )
                .map_err(refused)?;
            held.dynamic_state()
        };

        let backed_up = matches!(dynamic.backup, Backup::Exists);
        if !db
            .sign_in(&row, dynamic.sign_count, backed_up, session)
            .await?
        {
            tracing::warn!("Refused a passkey whose use counter went backwards.");
            return Err(refused("its counter did not move on"));
        }
        Ok(())
    }

    /// Options for making a passkey that signs in to the account with this handle.
    fn creation(
        &self,
        handle: Handle,
        made: Timestamp,
        held: &[PasskeyRow],
    ) -> Result<(RegistrationServerState<16>, serde_json::Value), Failure> {
        let handle = UserHandle16::from(handle);
        let exclude = held
            .iter()
            .map(|row| {
                Ok(PublicKeyCredentialDescriptor {
                    id: CredentialId::try_from(row.credential_id.clone())
                        .map_err(|_| unreadable())?,
                    transports: AuthTransports::NONE,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut options = PublicKeyCredentialCreationOptions::passkey(
            &self.rp_id,
            PublicKeyCredentialUserEntity {
                name: Username::try_from("escrow").map_err(refused)?,
                id: &handle,
                display_name: None,
            },
            exclude,
        );
        options.pub_key_cred_params =
            CoseAlgorithmIdentifiers::ALL.remove(CoseAlgorithmIdentifier::Es384);
        // This makes browsers turn away devices that verify people perfectly well.
        options.extensions.cred_protect = CredProtect::None;

        let (state, client) = options.start_ceremony().map_err(refused)?;
        let mut options = to_json(&client)?;
        // Accounts have no name, so the date is how people tell two of them apart. The library
        // allows only a plain user name here; the prompt can show anything.
        let name = format!("Escrow, {}", made.strftime("%-d %B %Y"));
        options["rp"]["name"] = "Escrow".into();
        options["user"]["name"] = name.as_str().into();
        options["user"]["displayName"] = name.into();
        Ok((state, options))
    }

    fn registered(
        &self,
        state: RegistrationServerState<16>,
        response: &PasskeyResponse,
    ) -> Result<NewPasskey, Failure> {
        let answer: RegistrationRelaxed =
            serde_json::from_value(response.credential.clone()).map_err(refused)?;
        let origins = self.origins();
        let credential: RegisteredCredential<'_, 16> = state
            .verify(
                &self.rp_id,
                &answer.0,
                &RegistrationVerificationOptions::<DomainOrigin<'_, '_>, DomainOrigin<'_, '_>> {
                    allowed_origins: &origins,
                    error_on_unsolicited_extensions: false,
                    ..Default::default()
                },
            )
            .map_err(refused)?;
        let (id, _, _, public_key, state, _) = credential.as_parts();
        Ok(NewPasskey {
            credential_id: id.as_ref().to_vec(),
            public_key: public_key.encode().map_err(|_| unreadable())?,
            sign_count: state.sign_count,
            backup_eligible: !matches!(state.backup, Backup::NotEligible),
            backup_state: matches!(state.backup, Backup::Exists),
        })
    }

    fn origins(&self) -> [DomainOrigin<'_, '_>; 1] {
        [DomainOrigin {
            scheme: Scheme::Other(&self.scheme),
            host: &self.host,
            port: self.port,
        }]
    }
}

fn challenge<T>(
    waiting: &Ceremonies<T>,
    ceremony: T,
    options: serde_json::Value,
) -> Result<PasskeyChallenge, Failure> {
    Ok(PasskeyChallenge {
        challenge_id: waiting.begin(ceremony)?,
        options,
    })
}

fn to_json(value: &impl Serialize) -> Result<serde_json::Value, Error> {
    serde_json::to_value(value).wrap_system_err("A passkey prompt could not be written.", &[])
}

/// Says the same thing whatever was wrong, because an attacker would like to know.
fn refused(why: impl std::fmt::Display) -> Failure {
    tracing::debug!(%why, "Refused a passkey.");
    Failure::bad_request("That passkey didn't work. Try again, or use a different one.")
}

fn in_use() -> Failure {
    Failure::bad_request(
        "That passkey is already in use. Choose a different device or password manager.",
    )
}

/// Why an account can't be made after all.
pub fn too_late(grant: Grant) -> Failure {
    match grant {
        Grant::Invite(_) => bad_invite(),
        Grant::First | Grant::Open => sign_ups_closed(),
    }
}

pub fn bad_invite() -> Failure {
    Failure::forbidden(
        ProblemCode::Forbidden,
        "This invite has expired, been cancelled or been used already. Ask for a new one.",
    )
}

pub fn sign_ups_closed() -> Failure {
    Failure::forbidden(
        ProblemCode::Forbidden,
        "This server isn't accepting new accounts.",
    )
}

fn expired() -> Failure {
    Failure::bad_request("That took too long, so the request expired. Please try again.")
}

fn unreadable() -> Error {
    system(
        "A stored passkey could not be read.",
        &["The database may be damaged. Restore it from a backup."],
    )
}
