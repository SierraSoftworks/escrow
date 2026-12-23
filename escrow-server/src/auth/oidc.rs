//! Signing in with an OpenID Connect provider.
//!
//! The browser goes there and comes back to one of our own pages, which hands what it was given to
//! the server. All that is asked of the provider is who somebody is, never their name or email, and
//! even that is hashed before it goes any further.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use escrow_api::SingleSignOnResponse;
use human_errors::{Error, ResultExt, system};
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use url::form_urlencoded::{Serializer, byte_serialize};

use super::ceremonies::Ceremonies;
use crate::config::{self, Server, is_private};
use crate::crypto;
use crate::db::accounts::{Grant, UserId};
use crate::db::identities::NewIdentity;

/// How long somebody may take at the provider, which could ask for much more than a passkey does.
pub const PATIENCE: Duration = Duration::from_secs(15 * 60);

const DISCOVERY_LIFETIME: Duration = Duration::from_secs(60 * 60);

const TIMEOUT: Duration = Duration::from_secs(15);

/// Everything a provider sends is small.
const MAX_ANSWER: usize = 1024 * 1024;

/// None of these can be checked with a secret that somebody could know, such as the public key.
const ALGORITHMS: [Algorithm; 9] = [
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

const ADVICE_PROVIDER: &[&str] = &[
    "Check that [oidc] endpoint is your identity provider's issuer, and that this server can reach it.",
];

const ADVICE_CLIENT: &[&str] = &[
    "Check [oidc] client_id and client_secret, and that the provider allows the redirect address <base_url>/sign-in/return.",
];

/// What somebody went to the provider for.
#[derive(Debug, Clone, Copy)]
pub enum Purpose {
    SignIn,
    /// Make an account, or sign in if they have one.
    Create(Grant),
    /// Add it to the account they are signed in to.
    Link(UserId),
}

struct Visit {
    purpose: Purpose,
    /// Of the cookie given to the browser that asked, so that nobody else's can answer.
    binding: [u8; 32],
    nonce: String,
    verifier: String,
}

/// Where to send the browser, and the cookie it has to bring back.
pub struct Departure {
    pub url: String,
    pub binding: String,
}

pub struct Oidc {
    config: config::Oidc,
    redirect: String,
    http: reqwest::Client,
    discovery: Mutex<Option<(Instant, Discovery)>>,
    /// These had a setup token, an invite or an account, so a flood of others can't push them out.
    known: Ceremonies<Visit>,
    strangers: Ceremonies<Visit>,
}

#[derive(Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

#[derive(Deserialize)]
struct Tokens {
    id_token: String,
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
}

/// Read one at a time, because a provider can publish kinds that we don't know.
#[derive(Deserialize)]
struct Keys {
    keys: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    aud: serde_json::Value,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
}

impl Oidc {
    pub fn new(config: &config::Oidc, server: &Server) -> Result<Self, Error> {
        let redirect = server
            .base_url
            .join("sign-in/return")
            .wrap_user_err("[server] base_url can't be used.", &["Correct it."])?;
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            // Nothing here should redirect, and following one could take our secret elsewhere.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .wrap_system_err(
                "We could not prepare to talk to the identity provider.",
                &["Check that this machine's certificates are installed."],
            )?;
        Ok(Self {
            config: config.clone(),
            redirect: redirect.into(),
            http,
            discovery: Mutex::default(),
            known: Ceremonies::lasting(PATIENCE),
            strangers: Ceremonies::lasting(PATIENCE),
        })
    }

    pub fn name(&self) -> &str {
        &self.config.name
    }

    pub fn prune(&self) {
        self.known.prune();
        self.strangers.prune();
    }

    /// Prepares a visit to the provider. It fails only if the provider can't be used.
    pub async fn depart(&self, purpose: Purpose) -> Result<Departure, Error> {
        let mut url = self.discover().await?.authorization_endpoint;
        let (binding, nonce, verifier) = (random()?, random()?, random()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let waiting = match purpose {
            Purpose::SignIn | Purpose::Create(Grant::Open) => &self.strangers,
            Purpose::Create(Grant::First | Grant::Invite(_)) | Purpose::Link(_) => &self.known,
        };
        let state = waiting.begin(Visit {
            purpose,
            binding: Sha256::digest(&binding).into(),
            nonce: nonce.clone(),
            verifier,
        })?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("scope", "openid")
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(Departure {
            url: url.into(),
            binding,
        })
    }

    /// Finds out who came back, and what for. `binding` is the cookie from the browser.
    ///
    /// Returns nothing if this browser isn't waiting for an answer, or no longer is.
    pub async fn arrive(
        &self,
        response: &SingleSignOnResponse,
        binding: &str,
    ) -> Result<Option<(Purpose, NewIdentity)>, Error> {
        let state = &response.state;
        let visit = self
            .known
            .claim(state)
            .or_else(|| self.strangers.claim(state));
        let presented: [u8; 32] = Sha256::digest(binding).into();
        let Some(visit) = visit.filter(|visit| visit.binding.ct_eq(&presented).into()) else {
            return Ok(None);
        };
        let discovery = self.discover().await?;
        let token = self
            .redeem(&discovery, &response.code, &visit.verifier)
            .await?;
        // Fetched each time, so there is nothing to do when the provider changes them.
        let keys: Keys = self.fetch(&discovery.jwks_uri, "signing keys").await?;
        let subject = check(
            &token,
            &keys,
            &discovery.issuer,
            &self.config.client_id,
            &visit.nonce,
        )
        .map_err(|why| {
            system(
                format!("The identity provider's token can't be trusted: {why}."),
                ADVICE_PROVIDER,
            )
        })?;
        let identity = NewIdentity::new(self.config.issuer(), &subject);
        Ok(Some((visit.purpose, identity)))
    }

    async fn discover(&self) -> Result<Discovery, Error> {
        if let Some((at, discovery)) = &*self.known_discovery()
            && at.elapsed() < DISCOVERY_LIFETIME
        {
            return Ok(discovery.clone());
        }
        let issuer = self.config.issuer();
        let url = format!("{issuer}/.well-known/openid-configuration");
        let url =
            Url::parse(&url).wrap_user_err("[oidc] endpoint can't be used.", ADVICE_PROVIDER)?;
        let discovery: Discovery = self.fetch(&url, "description of itself").await?;
        // Otherwise one provider could pass itself off as another.
        if discovery.issuer.trim_end_matches('/') != issuer {
            return Err(system(
                format!(
                    "The identity provider at '{issuer}' says that it is '{}'.",
                    discovery.issuer
                ),
                &["Set [oidc] endpoint to exactly what the provider calls itself."],
            ));
        }
        for url in [
            &discovery.authorization_endpoint,
            &discovery.token_endpoint,
            &discovery.jwks_uri,
        ] {
            if !is_private(url) {
                return Err(system(
                    format!("The identity provider uses '{url}', which isn't https."),
                    ADVICE_PROVIDER,
                ));
            }
        }
        *self.known_discovery() = Some((Instant::now(), discovery.clone()));
        Ok(discovery)
    }

    fn known_discovery(&self) -> std::sync::MutexGuard<'_, Option<(Instant, Discovery)>> {
        self.discovery.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Swaps the code for a token that says who somebody is.
    async fn redeem(
        &self,
        discovery: &Discovery,
        code: &str,
        verifier: &str,
    ) -> Result<String, Error> {
        let (id, secret) = (&self.config.client_id, &self.config.client_secret);
        let mut form = Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code")
            .append_pair("code", code)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("code_verifier", verifier);
        let mut request = self
            .http
            .post(discovery.token_endpoint.clone())
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json");
        // A provider that doesn't say which it wants must accept the header.
        if discovery
            .token_endpoint_auth_methods_supported
            .iter()
            .any(|method| method == "client_secret_post")
        {
            form.append_pair("client_id", id)
                .append_pair("client_secret", secret);
        } else {
            let encode = |text: &str| byte_serialize(text.as_bytes()).collect::<String>();
            let pair = format!("{}:{}", encode(id), encode(secret));
            request = request.header("authorization", format!("Basic {}", STANDARD.encode(pair)));
        }

        let response = request.body(form.finish()).send().await.wrap_system_err(
            "We could not reach the identity provider to finish a sign-in.",
            ADVICE_PROVIDER,
        )?;
        let status = response.status();
        let body = read(response).await?;
        if !status.is_success() {
            let why = serde_json::from_slice::<Refusal>(&body)
                .map_or_else(|_| "no reason given".to_owned(), |refusal| refusal.error);
            return Err(system(
                format!("The identity provider refused to finish a sign-in: {status}, {why:?}."),
                ADVICE_CLIENT,
            ));
        }
        let tokens: Tokens = parse(&body, "answer to a sign-in")?;
        Ok(tokens.id_token)
    }

    async fn fetch<T: DeserializeOwned>(&self, url: &Url, what: &str) -> Result<T, Error> {
        let response = self
            .http
            .get(url.clone())
            .send()
            .await
            .and_then(|response| response.error_for_status())
            .wrap_system_err(
                format!("We could not get the identity provider's {what}."),
                ADVICE_PROVIDER,
            )?;
        parse(&read(response).await?, what)
    }
}

async fn read(mut response: reqwest::Response) -> Result<Vec<u8>, Error> {
    const UNREADABLE: &str = "We could not read the identity provider's answer.";
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .wrap_system_err(UNREADABLE, ADVICE_PROVIDER)?
    {
        if body.len() + chunk.len() > MAX_ANSWER {
            return Err(system(UNREADABLE, ADVICE_PROVIDER));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn parse<T: DeserializeOwned>(body: &[u8], what: &str) -> Result<T, Error> {
    serde_json::from_slice(body).wrap_system_err(
        format!("We could not understand the identity provider's {what}."),
        ADVICE_PROVIDER,
    )
}

fn random() -> Result<String, Error> {
    Ok(URL_SAFE_NO_PAD.encode(crypto::random::<32>()?))
}

/// Checks that a token came from the provider, for us, in answer to this visit. Returns who it is
/// about, or what was wrong with it.
fn check(
    token: &str,
    keys: &Keys,
    issuer: &str,
    client_id: &str,
    nonce: &str,
) -> Result<String, String> {
    let header = jsonwebtoken::decode_header(token).map_err(|err| err.to_string())?;
    if !ALGORITHMS.contains(&header.alg) {
        return Err(format!("it is signed with {:?}", header.alg));
    }
    let id = header.kid.ok_or("it doesn't say which key signed it")?;
    let key = keys
        .keys
        .iter()
        .find(|key| key["kid"] == id.as_str())
        .ok_or("its key isn't one that they publish")?;
    let key: Jwk = serde_json::from_value(key.clone()).map_err(|err| err.to_string())?;
    let key = DecodingKey::from_jwk(&key).map_err(|err| err.to_string())?;

    let mut rules = Validation::new(header.alg);
    rules.set_audience(&[client_id]);
    rules.set_issuer(&[issuer]);
    rules.set_required_spec_claims(&["exp", "aud", "iss", "sub"]);
    rules.validate_nbf = true;
    let claims = jsonwebtoken::decode::<Claims>(token, &key, &rules)
        .map_err(|err| err.to_string())?
        .claims;

    let shared = claims.aud.as_array().is_some_and(|all| all.len() > 1);
    if (shared || claims.azp.is_some()) && claims.azp.as_deref() != Some(client_id) {
        return Err("it was made for a different application".into());
    }
    if claims.nonce.as_deref() != Some(nonce) {
        return Err("it answers a different sign-in".into());
    }
    if claims.sub.is_empty() {
        return Err("it doesn't say who it is about".into());
    }
    Ok(claims.sub)
}
