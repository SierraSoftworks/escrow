//! Talking to the server.

use std::cell::RefCell;

use escrow_api::{
    CSRF_HEADER, DETAILS_PART, Escrow, EscrowPage, Expiry, Identity, Invite, Me, NewEscrow,
    NewInvite, ORIGINAL_PART, Opening, Passkey, PasskeyChallenge, PasskeyResponse, Problem,
    ProblemCode, Release, ServerInfo, SingleSignOnRedirect, SingleSignOnResponse,
    StartRegistration, StartSingleSignOn,
};
use escrow_proof::{Proof, Words};
use gloo_net::http::{Method, RequestBuilder, Response};
use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsValue;
use web_sys::{Blob, FormData};

thread_local! {
    static CSRF: RefCell<String> = const { RefCell::new(String::new()) };
}

pub type Result<T> = std::result::Result<T, Problem>;

/// A problem that didn't come from the server.
pub fn problem(message: impl Into<String>) -> Problem {
    Problem {
        code: ProblemCode::Unknown,
        message: message.into(),
    }
}

pub async fn info() -> Result<ServerInfo> {
    get("/config").await
}

/// The signed-in account, if there is one.
pub async fn me() -> Result<Option<Me>> {
    match get("/me").await {
        Ok(me) => Ok(Some(remember(me))),
        Err(err) if err.code == ProblemCode::SignInRequired => Ok(None),
        Err(err) => Err(err),
    }
}

fn remember(me: Me) -> Me {
    CSRF.with_borrow_mut(|token| token.clone_from(&me.csrf_token));
    me
}

pub async fn start_registration(start: &StartRegistration) -> Result<PasskeyChallenge> {
    post("/auth/register/start", start).await
}

pub async fn finish_registration(answer: &PasskeyResponse) -> Result<Me> {
    post("/auth/register/finish", answer).await.map(remember)
}

pub async fn start_sign_in() -> Result<PasskeyChallenge> {
    post("/auth/sign-in/start", &()).await
}

pub async fn finish_sign_in(answer: &PasskeyResponse) -> Result<Me> {
    post("/auth/sign-in/finish", answer).await.map(remember)
}

pub async fn start_single_sign_on(start: &StartSingleSignOn) -> Result<SingleSignOnRedirect> {
    post("/auth/single-sign-on/start", start).await
}

pub async fn finish_single_sign_on(answer: &SingleSignOnResponse) -> Result<Me> {
    post("/auth/single-sign-on/finish", answer)
        .await
        .map(remember)
}

pub async fn sign_out() -> Result<()> {
    change(Method::POST, "/auth/sign-out", Body::None).await?;
    Ok(())
}

pub async fn passkeys() -> Result<Vec<Passkey>> {
    get("/passkeys").await
}

pub async fn start_adding_passkey() -> Result<PasskeyChallenge> {
    post("/passkeys/start", &()).await
}

pub async fn finish_adding_passkey(answer: &PasskeyResponse) -> Result<()> {
    let body = Body::json(answer)?;
    change(Method::POST, "/passkeys/finish", body).await?;
    Ok(())
}

pub async fn remove_passkey(id: &str) -> Result<()> {
    change(Method::DELETE, &format!("/passkeys/{id}"), Body::None).await?;
    Ok(())
}

pub async fn identities() -> Result<Vec<Identity>> {
    get("/identities").await
}

pub async fn start_linking() -> Result<SingleSignOnRedirect> {
    post("/identities/start", &()).await
}

pub async fn remove_identity(id: i64) -> Result<()> {
    change(Method::DELETE, &format!("/identities/{id}"), Body::None).await?;
    Ok(())
}

pub async fn invites() -> Result<Vec<Invite>> {
    get("/invites").await
}

pub async fn create_invite() -> Result<NewInvite> {
    post("/invites", &()).await
}

pub async fn remove_invite(id: i64) -> Result<()> {
    change(Method::DELETE, &format!("/invites/{id}"), Body::None).await?;
    Ok(())
}

/// The account's own seals: those still sealed, or the rest.
pub async fn escrows(sealed: bool, before: Option<Proof>) -> Result<EscrowPage> {
    let before = before.map_or_else(String::new, |proof| format!("&before={proof}"));
    get(&format!("/escrows?sealed={sealed}{before}")).await
}

pub async fn escrow(proof: Proof) -> Result<Escrow> {
    get(&format!("/escrows/{proof}")).await
}

/// Looks a seal up by its words, and checks that they really are its words. Otherwise the server
/// could show somebody a different seal.
pub async fn escrow_by_words(words: Words) -> Result<Escrow> {
    let escrow: Escrow = get(&format!("/words/{words}")).await?;
    if escrow.proof.words() == words {
        Ok(escrow)
    } else {
        Err(problem(
            "This site answered with a different seal, so don't trust what it says about this one.",
        ))
    }
}

pub async fn opening(proof: Proof) -> Result<Opening> {
    get(&format!("/escrows/{proof}/opening")).await
}

pub async fn content(proof: Proof) -> Result<Vec<u8>> {
    let request = RequestBuilder::new(&url(&format!("/escrows/{proof}/content")));
    let response = checked(request.send().await).await?;
    response.binary().await.map_err(|_| unreachable())
}

pub async fn seal(new: &NewEscrow, original: Option<&Blob>) -> Result<Escrow> {
    submit("/escrows", new, original).await
}

pub async fn release(proof: Proof, release: &Release, original: Option<&Blob>) -> Result<Escrow> {
    submit(&format!("/escrows/{proof}/release"), release, original).await
}

pub async fn withdraw(proof: Proof) -> Result<Escrow> {
    post(&format!("/escrows/{proof}/withdraw"), &()).await
}

pub async fn erase(proof: Proof) -> Result<Escrow> {
    post(&format!("/escrows/{proof}/erase"), &()).await
}

pub async fn set_expiry(proof: Proof, expires_at: Timestamp) -> Result<Escrow> {
    post(&format!("/escrows/{proof}/expiry"), &Expiry { expires_at }).await
}

async fn submit(path: &str, details: &impl Serialize, original: Option<&Blob>) -> Result<Escrow> {
    let Some(original) = original else {
        return post(path, details).await;
    };
    let form = || {
        let form = FormData::new()?;
        let details = serde_json::to_string(details).unwrap_or_default();
        form.append_with_str(DETAILS_PART, &details)?;
        form.append_with_blob_and_filename(ORIGINAL_PART, original, "original")?;
        Ok(form)
    };
    let form = form().map_err(|_: JsValue| problem("Your browser couldn't prepare the upload."))?;
    parse(change(Method::POST, path, Body::Form(form)).await?).await
}

#[derive(Clone)]
enum Body {
    None,
    Json(String),
    Form(FormData),
}

impl Body {
    fn json(value: &impl Serialize) -> Result<Self> {
        serde_json::to_string(value)
            .map(Self::Json)
            .map_err(|_| problem("Your browser couldn't prepare the request."))
    }
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    parse(checked(RequestBuilder::new(&url(path)).send().await).await?).await
}

async fn post<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Result<T> {
    parse(change(Method::POST, path, Body::json(body)?).await?).await
}

/// Sends a request that changes something. If another tab signed in since this page loaded, the
/// CSRF token is out of date, so it is fetched and the request sent once more.
async fn change(method: Method, path: &str, body: Body) -> Result<Response> {
    match send(method.clone(), path, body.clone()).await {
        Err(err) if err.code == ProblemCode::CsrfFailed => {
            me().await?;
            send(method, path, body).await
        }
        result => result,
    }
}

async fn send(method: Method, path: &str, body: Body) -> Result<Response> {
    let request = RequestBuilder::new(&url(path))
        .method(method)
        .header(CSRF_HEADER, &CSRF.with_borrow(String::clone));
    let request = match body {
        Body::None => request.build(),
        Body::Json(text) => request
            .header("content-type", "application/json")
            .body(text),
        Body::Form(form) => request.body(form),
    };
    let request = request.map_err(|_| problem("Your browser couldn't prepare the request."))?;
    checked(request.send().await).await
}

async fn checked(result: std::result::Result<Response, gloo_net::Error>) -> Result<Response> {
    let response = result.map_err(|_| unreachable())?;
    if response.ok() {
        return Ok(response);
    }
    Err(response.json().await.unwrap_or_else(|_| {
        problem("Something went wrong on the server. Please try again in a moment.")
    }))
}

async fn parse<T: DeserializeOwned>(response: Response) -> Result<T> {
    response.json().await.map_err(|_| {
        problem("We didn't understand the server's answer. Reload the page and try again.")
    })
}

fn unreachable() -> Problem {
    problem("We couldn't reach the server. Check your connection and try again.")
}

fn url(path: &str) -> String {
    format!("/api/v1{path}")
}
