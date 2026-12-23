//! Asking the browser for a passkey.
//!
//! The server speaks JSON with binary values as base64url, and the browser wants buffers, so this
//! converts between the two. Newer browsers can do that themselves, but not yet all of them.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{Me, PasskeyChallenge, PasskeyResponse, StartRegistration};
use js_sys::{Array, ArrayBuffer, JSON, Object, Promise, Reflect, Uint8Array};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AuthenticatorAssertionResponse, AuthenticatorAttestationResponse, CredentialCreationOptions,
    CredentialRequestOptions, CredentialsContainer, PublicKeyCredential,
};

use crate::api::{self, Result, problem};
use crate::browser::window;

pub async fn sign_in() -> Result<Me> {
    let challenge = api::start_sign_in().await?;
    api::finish_sign_in(&get(challenge).await?).await
}

pub async fn create_account(start: &StartRegistration) -> Result<Me> {
    let challenge = api::start_registration(start).await?;
    api::finish_registration(&create(challenge).await?).await
}

pub async fn add() -> Result<()> {
    let challenge = api::start_adding_passkey().await?;
    api::finish_adding_passkey(&create(challenge).await?).await
}

async fn create(challenge: PasskeyChallenge) -> Result<PasskeyResponse> {
    let options = parse(&challenge.options)?;
    to_buffer(&options, "challenge")?;
    let user = Reflect::get(&options, &"user".into()).map_err(|_| unreadable())?;
    to_buffer(&user, "id")?;
    ids_to_buffers(&options, "excludeCredentials")?;

    let request = CredentialCreationOptions::new();
    request.set_public_key(options.unchecked_ref());
    let credential = answer(container()?.create_with_options(&request)).await?;

    let response: AuthenticatorAttestationResponse = credential.response().unchecked_into();
    // Only a hint for later sign-ins, and older browsers don't have it.
    let transports: Vec<String> = if Reflect::has(&response, &"getTransports".into()) == Ok(true) {
        Array::from(&response.get_transports())
            .iter()
            .filter_map(|transport| transport.as_string())
            .collect()
    } else {
        Vec::new()
    };
    Ok(respond(
        challenge.challenge_id,
        &credential,
        json!({
            "clientDataJSON": encode(&response.client_data_json()),
            "attestationObject": encode(&response.attestation_object()),
            "transports": transports,
        }),
    ))
}

async fn get(challenge: PasskeyChallenge) -> Result<PasskeyResponse> {
    let options = parse(&challenge.options)?;
    to_buffer(&options, "challenge")?;
    ids_to_buffers(&options, "allowCredentials")?;

    let request = CredentialRequestOptions::new();
    request.set_public_key(options.unchecked_ref());
    let credential = answer(container()?.get_with_options(&request)).await?;

    let response: AuthenticatorAssertionResponse = credential.response().unchecked_into();
    Ok(respond(
        challenge.challenge_id,
        &credential,
        json!({
            "clientDataJSON": encode(&response.client_data_json()),
            "authenticatorData": encode(&response.authenticator_data()),
            "signature": encode(&response.signature()),
            "userHandle": response.user_handle().as_ref().map(encode),
        }),
    ))
}

fn container() -> Result<CredentialsContainer> {
    let container = window().navigator().credentials();
    if container.is_undefined() {
        return Err(problem(
            "This browser can't use passkeys. Try a newer one, or a different device.",
        ));
    }
    Ok(container)
}

/// What to say when the browser's question went unanswered, which is often on purpose.
pub const DECLINED: &str =
    "That didn't finish. You may have closed it, or have no passkey for this site here.";

/// Browsers give the same error whether somebody cancelled or had no passkey, so as not to tell a
/// website which it was. This covers both.
async fn answer(prompt: std::result::Result<Promise, JsValue>) -> Result<PublicKeyCredential> {
    let declined = |_| problem(DECLINED);
    JsFuture::from(prompt.map_err(declined)?)
        .await
        .map_err(|err| {
            let name = Reflect::get(&err, &"name".into()).ok();
            if name.and_then(|name| name.as_string()).as_deref() == Some("InvalidStateError") {
                problem("This device already has a passkey for your account.")
            } else {
                declined(err)
            }
        })?
        .dyn_into()
        .map_err(declined)
}

fn respond(
    challenge_id: String,
    credential: &PublicKeyCredential,
    response: Value,
) -> PasskeyResponse {
    PasskeyResponse {
        challenge_id,
        credential: json!({
            "id": credential.id(),
            "rawId": encode(&credential.raw_id()),
            "type": credential.type_(),
            "response": response,
            "clientExtensionResults": {},
        }),
    }
}

fn parse(options: &Value) -> Result<Object> {
    JSON::parse(&options.to_string())
        .ok()
        .and_then(|options| options.dyn_into().ok())
        .ok_or_else(unreadable)
}

fn to_buffer(parent: &JsValue, key: &str) -> Result<()> {
    let bytes = Reflect::get(parent, &key.into())
        .ok()
        .and_then(|value| value.as_string())
        .and_then(|value| URL_SAFE_NO_PAD.decode(value).ok())
        .ok_or_else(unreadable)?;
    Reflect::set(parent, &key.into(), &Uint8Array::from(bytes.as_slice()))
        .map(drop)
        .map_err(|_| unreadable())
}

fn ids_to_buffers(options: &Object, key: &str) -> Result<()> {
    let list = Reflect::get(options, &key.into()).map_err(|_| unreadable())?;
    if Array::is_array(&list) {
        for entry in Array::from(&list).iter() {
            to_buffer(&entry, "id")?;
        }
    }
    Ok(())
}

fn encode(buffer: &ArrayBuffer) -> String {
    URL_SAFE_NO_PAD.encode(Uint8Array::new(buffer).to_vec())
}

fn unreadable() -> escrow_api::Problem {
    problem("We didn't understand the server's passkey request. Reload the page and try again.")
}
