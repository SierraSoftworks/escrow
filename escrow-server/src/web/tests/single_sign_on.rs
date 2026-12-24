//! Signing in with an identity provider, against one that is served over HTTP.

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::Mutex;

use actix_web::{HttpRequest, HttpResponse, HttpServer};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64};
use escrow_api::{Identity, Invite, Me, NewInvite, Passkey, ServerInfo, SignUps};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use rstest::rstest;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use super::*;
use crate::config::Oidc;

const REDIRECT: &str = "https://escrow.example.com/sign-in/return";

/// An identity provider, which can also be made to lie.
struct Provider {
    issuer: String,
    shared: web::Data<Shared>,
}

struct Shared {
    key: SigningKey,
    description: Mutex<Value>,
    /// What each code is worth, and the challenge it was asked for with.
    codes: Mutex<HashMap<String, (String, String)>>,
}

/// What the provider says about somebody, and how it says it.
struct Token {
    header: Value,
    claims: Value,
    key: SigningKey,
}

impl Provider {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let issuer = format!("http://localhost:{}", listener.local_addr().unwrap().port());
        let shared = web::Data::new(Shared {
            key: new_key(),
            description: Mutex::new(json!({
                "issuer": issuer,
                "authorization_endpoint": format!("{issuer}/authorize?tenant=us"),
                "token_endpoint": format!("{issuer}/token"),
                "jwks_uri": format!("{issuer}/keys"),
            })),
            codes: Mutex::default(),
        });
        let data = shared.clone();
        let server = HttpServer::new(move || {
            ActixApp::new()
                .app_data(data.clone())
                .route(
                    "/.well-known/openid-configuration",
                    web::get().to(async |shared: web::Data<Shared>| {
                        HttpResponse::Ok().json(&*shared.description.lock().unwrap())
                    }),
                )
                .route("/keys", web::get().to(keys))
                .route("/token", web::post().to(token))
        })
        .workers(1)
        .disable_signals()
        .listen(listener)
        .unwrap()
        .run();
        actix_web::rt::spawn(server);
        Self { issuer, shared }
    }

    fn config(&self) -> Oidc {
        Oidc {
            name: "Example".into(),
            endpoint: self.issuer.parse().unwrap(),
            client_id: "escrow".into(),
            client_secret: "s3cret & more".into(),
            sign_ups: None,
        }
    }

    /// Somebody signs in at the address they were sent to. Returns what comes back with them.
    fn approve(&self, url: &str, subject: &str, lie: impl FnOnce(&mut Token)) -> Value {
        let url = Url::parse(url).unwrap();
        assert!(url.as_str().starts_with(&self.issuer));
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query["tenant"], "us");
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["redirect_uri"], REDIRECT);
        assert_eq!(query["code_challenge_method"], "S256");
        // It isn't asked for a name or an email address.
        assert_eq!(query["scope"], "openid");

        let mut token = Token {
            header: json!({ "alg": "ES256", "kid": "main" }),
            claims: json!({
                "iss": self.issuer, "aud": query["client_id"], "sub": subject,
                "nonce": query["nonce"], "exp": jiff::Timestamp::now().as_second() + 300,
            }),
            key: self.shared.key.clone(),
        };
        lie(&mut token);
        let code = B64.encode(crate::crypto::random::<16>().unwrap());
        self.shared.codes.lock().unwrap().insert(
            code.clone(),
            (token.sign(), query["code_challenge"].clone()),
        );
        json!({ "state": query["state"], "code": code })
    }
}

impl Token {
    fn sign(&self) -> String {
        let part = |value: &Value| B64.encode(value.to_string());
        let text = format!("{}.{}", part(&self.header), part(&self.claims));
        let signature: Signature = self.key.sign(text.as_bytes());
        format!("{text}.{}", B64.encode(signature.to_bytes()))
    }
}

fn new_key() -> SigningKey {
    SigningKey::from_slice(&crate::crypto::random::<32>().unwrap()).unwrap()
}

async fn keys(shared: web::Data<Shared>) -> HttpResponse {
    let point = shared.key.verifying_key().to_sec1_point(false);
    HttpResponse::Ok().json(json!({ "keys": [
        { "kty": "invented later", "kid": "odd" },
        {
            "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": "main",
            "x": B64.encode(point.x().unwrap()), "y": B64.encode(point.y().unwrap()),
        },
    ]}))
}

async fn token(
    shared: web::Data<Shared>,
    request: HttpRequest,
    form: web::Form<HashMap<String, String>>,
) -> HttpResponse {
    let refuse = |why| HttpResponse::BadRequest().json(json!({ "error": why }));
    let in_header = request.headers().get("authorization").is_some_and(|value| {
        value == &format!("Basic {}", STANDARD.encode("escrow:s3cret+%26+more"))
    });
    let in_form = form
        .get("client_secret")
        .is_some_and(|s| s == "s3cret & more");
    let wants_form = shared.description.lock().unwrap()["token_endpoint_auth_methods_supported"]
        == json!(["client_secret_post"]);
    if in_form != wants_form || in_header == wants_form {
        return refuse("invalid_client");
    }
    let known = shared.codes.lock().unwrap().remove(&form["code"]);
    let Some((token, challenge)) = known else {
        return refuse("invalid_grant");
    };
    let answer = B64.encode(Sha256::digest(&form["code_verifier"]));
    if answer != challenge || form["redirect_uri"] != REDIRECT {
        return refuse("invalid_grant");
    }
    HttpResponse::Ok().json(json!({ "id_token": token, "token_type": "Bearer" }))
}

async fn site(provider: &Provider, accounts: SignUps, oidc: Option<SignUps>) -> Site {
    Site::with(|config| {
        config.accounts.sign_ups = accounts;
        config.oidc = Some(Oidc {
            sign_ups: oidc,
            ..provider.config()
        });
    })
    .await
}

impl Browser {
    async fn leave(&self, path: &str, body: Value) -> (String, Cookie<'static>) {
        let reply = self.post(path, &body).await;
        let url = reply.json::<Value>()["url"].as_str().unwrap().to_owned();
        (url, reply.cookie.unwrap())
    }

    async fn come_back(&self, answer: &Value, ticket: &Cookie<'static>) -> Reply {
        let request = self
            .request(Method::POST, "/auth/single-sign-on/finish")
            .cookie_0_18(ticket.clone())
            .set_json(answer);
        self.send(request).await
    }

    /// The whole journey, for somebody honest.
    async fn visit(&self, provider: &Provider, who: &str, path: &str, body: Value) -> Reply {
        let (url, ticket) = self.leave(path, body).await;
        self.come_back(&provider.approve(&url, who, |_| {}), &ticket)
            .await
    }

    async fn sso(&self, provider: &Provider, who: &str) -> Reply {
        self.visit(provider, who, START, json!({})).await
    }

    async fn join(&self, provider: &Provider, who: &str, with: Value) -> Reply {
        self.visit(provider, who, START, json!({ "create": with }))
            .await
    }

    async fn link(&self, provider: &Provider, who: &str) -> Reply {
        self.visit(provider, who, "/identities/start", json!({}))
            .await
    }

    async fn add_passkey(&self, device: &Authenticator) {
        let challenge: PasskeyChallenge = self.post("/passkeys/start", &json!({})).await.json();
        self.answer("/passkeys/finish", &challenge, |o| device.create(o))
            .await
            .ok();
    }

    /// The oldest passkey, which says which account this is.
    async fn first_passkey(&self) -> String {
        self.get("/passkeys").await.json::<Vec<Passkey>>()[0]
            .id
            .clone()
    }
}

const START: &str = "/auth/single-sign-on/start";

#[actix_web::test]
async fn an_account_made_with_single_sign_on_can_gain_a_passkey() {
    let provider = Provider::start();
    let site = site(&provider, SignUps::Closed, None).await;
    let info: ServerInfo = site.visitor().get("/config").await.json();
    assert_eq!(info.single_sign_on.unwrap().name, "Example");

    // It is the first account, so it needs the setup token like any other.
    let reply = site.visitor().post(START, &json!({ "create": {} })).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    let token = std::fs::read_to_string(site.dir.path().join("setup-token")).unwrap();
    let mut owner = site.visitor();
    let reply = owner
        .join(
            &provider,
            "ada@example.com",
            json!({ "setup_token": token }),
        )
        .await;
    owner.signed_in(&reply);
    assert!(owner.get("/me").await.json::<Me>().admin);
    assert!(!site.dir.path().join("setup-token").exists());

    // Who they are isn't kept.
    let held = site.files();
    assert!(!held.windows(3).any(|w| w == b"ada"));

    let mine: Vec<Identity> = owner.get("/identities").await.json();
    assert!(mine[0].usable && mine[0].last_used_at.is_none());
    let remove = format!("/identities/{}", mine[0].id);
    let reply = owner.delete(&remove).await;
    assert_eq!(reply.problem(), ProblemCode::WrongState);

    let device = Authenticator::new();
    owner.add_passkey(&device).await;
    let mut browser = site.visitor();
    let reply = browser.sign_in(&device).await;
    browser.signed_in(&reply);
    assert!(browser.get("/me").await.json::<Me>().admin);

    // With a passkey, they no longer need the provider. That ends the session it started.
    let stranger = site.member().await;
    let reply = stranger.delete(&remove).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    browser.delete(&remove).await.ok();
    let reply = owner.get("/me").await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);
    let reply = site.visitor().sso(&provider, "ada@example.com").await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    let last = format!("/passkeys/{}", browser.first_passkey().await);
    let reply = browser.delete(&last).await;
    assert_eq!(reply.problem(), ProblemCode::WrongState);
}

#[actix_web::test]
async fn a_passkey_account_can_be_linked() {
    let provider = Provider::start();
    let site = site(&provider, SignUps::Closed, None).await;
    let device = Authenticator::new();
    let owner = site.set_up(&device).await;
    let reply = site.visitor().sso(&provider, "ada").await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    assert!(reply.cookie.is_none());

    owner.link(&provider, "ada").await.ok();
    // Doing it again changes nothing.
    owner.link(&provider, "ada").await.ok();
    let linked: Vec<Identity> = owner.get("/identities").await.json();
    assert_eq!(linked.len(), 1);

    let mut browser = site.visitor();
    let reply = browser.sso(&provider, "ada").await;
    let cookie = reply.cookie.clone().unwrap();
    assert!(cookie.name().starts_with("__Host-escrow_session"));
    browser.signed_in(&reply);
    let passkey = owner.first_passkey().await;
    assert_eq!(browser.first_passkey().await, passkey);
    // They can now do without the passkey.
    browser.delete(&format!("/passkeys/{passkey}")).await.ok();
    browser.get("/me").await.ok();

    // It can't also belong to somebody else.
    let other = site.member().await;
    let reply = other.link(&provider, "ada").await;
    assert_eq!(reply.problem(), ProblemCode::WrongState);
    other.link(&provider, "grace").await.ok();
}

#[rstest]
#[case::follows(SignUps::Open, None, true)]
#[case::only_here(SignUps::Closed, Some(SignUps::Open), true)]
#[case::not_here(SignUps::Open, Some(SignUps::Closed), false)]
#[case::by_invite(SignUps::Open, Some(SignUps::Invite), false)]
#[actix_web::test]
async fn it_can_have_its_own_rule_for_who_may_join(
    #[case] accounts: SignUps,
    #[case] oidc: Option<SignUps>,
    #[case] allowed: bool,
) {
    let provider = Provider::start();
    let site = site(&provider, accounts, oidc).await;
    site.set_up(&Authenticator::new()).await;
    if !allowed {
        let reply = site.visitor().post(START, &json!({ "create": {} })).await;
        assert_eq!(reply.problem(), ProblemCode::Forbidden);
        return;
    }
    let mut member = site.visitor();
    let reply = member.join(&provider, "ada", json!({})).await;
    member.signed_in(&reply);
    assert!(!member.get("/me").await.json::<Me>().admin);

    // Asking to join again only signs them in.
    let device = Authenticator::new();
    member.add_passkey(&device).await;
    let mut again = site.visitor();
    let reply = again.join(&provider, "ada", json!({})).await;
    again.signed_in(&reply);
    assert_eq!(again.first_passkey().await, member.first_passkey().await);
}

#[actix_web::test]
async fn an_invite_works_with_it_and_is_not_wasted() {
    let provider = Provider::start();
    // Invites make sense here even though nobody can join with a passkey.
    let site = site(&provider, SignUps::Closed, Some(SignUps::Invite)).await;
    let owner = site.set_up(&Authenticator::new()).await;
    owner.link(&provider, "ada").await.ok();
    let NewInvite { token, .. } = owner.post("/invites", &json!({})).await.json();
    let invite = json!({ "invite": token });

    // Somebody who has an account already is signed in, and leaves the invite for another.
    site.visitor()
        .join(&provider, "ada", invite.clone())
        .await
        .ok();
    assert!(!owner.get("/invites").await.json::<Vec<Invite>>()[0].used);

    let late = site.visitor();
    let (url, ticket) = late.leave(START, json!({ "create": invite })).await;
    site.visitor()
        .join(&provider, "grace", invite.clone())
        .await
        .ok();
    let reply = late
        .come_back(&provider.approve(&url, "late", |_| {}), &ticket)
        .await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    assert!(reply.cookie.is_none());
}

#[actix_web::test]
async fn an_answer_works_once_and_only_in_the_browser_that_asked() {
    let provider = Provider::start();
    let site = site(&provider, SignUps::Invite, None).await;
    let owner = site.set_up(&Authenticator::new()).await;
    owner.link(&provider, "ada").await.ok();
    let visitor = site.visitor();

    // An attacker's answer, opened by somebody else, mustn't sign them in as the attacker.
    let (url, _) = visitor.leave(START, json!({})).await;
    let (_, victims) = visitor.leave(START, json!({})).await;
    let answer = provider.approve(&url, "ada", |_| {});
    let reply = visitor.come_back(&answer, &victims).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);

    let (url, ticket) = visitor.leave(START, json!({})).await;
    assert!(ticket.name().starts_with("__Host-"));
    assert!(ticket.http_only().unwrap() && ticket.secure().unwrap());
    let answer = provider.approve(&url, "ada", |_| {});
    visitor.come_back(&answer, &ticket).await.ok();
    let reply = visitor.come_back(&answer, &ticket).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);

    // Linking needs the account that asked for it to be signed in still.
    let member = site.member().await;
    for browser in [&visitor, &owner] {
        let (url, ticket) = member.leave("/identities/start", json!({})).await;
        let answer = provider.approve(&url, "grace", |_| {});
        let reply = browser.come_back(&answer, &ticket).await;
        assert_eq!(reply.problem(), ProblemCode::SignInRequired);
    }
    let reply = visitor.post("/identities/start", &json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);
}

#[rstest]
#[case::another_application(|t: &mut Token| t.claims["aud"] = "other".into())]
#[case::shared(|t: &mut Token| t.claims["aud"] = json!(["escrow", "other"]))]
#[case::made_for_another(|t: &mut Token| t.claims["azp"] = "other".into())]
#[case::another_issuer(|t: &mut Token| t.claims["iss"] = "https://id.example.org".into())]
#[case::another_visit(|t: &mut Token| t.claims["nonce"] = "other".into())]
#[case::expired(|t: &mut Token| t.claims["exp"] = 1_700_000_000.into())]
#[case::nobody(|t: &mut Token| t.claims["sub"] = "".into())]
#[case::no_audience(|t: &mut Token| { t.claims.as_object_mut().unwrap().remove("aud"); })]
#[case::forged(|t: &mut Token| t.key = new_key())]
#[case::unknown_key(|t: &mut Token| t.header["kid"] = "other".into())]
#[case::unsigned(|t: &mut Token| t.header["alg"] = "none".into())]
#[case::symmetric(|t: &mut Token| t.header["alg"] = "HS256".into())]
#[actix_web::test]
async fn a_dishonest_token_is_refused(#[case] lie: fn(&mut Token)) {
    let provider = Provider::start();
    let site = site(&provider, SignUps::Open, None).await;
    site.set_up(&Authenticator::new()).await;
    let visitor = site.visitor();
    let (url, ticket) = visitor.leave(START, json!({ "create": {} })).await;
    let reply = visitor
        .come_back(&provider.approve(&url, "ada", lie), &ticket)
        .await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    assert!(reply.cookie.is_none());
}

#[actix_web::test]
async fn providers_differ_in_how_they_want_the_secret() {
    let provider = Provider::start();
    provider.shared.description.lock().unwrap()["token_endpoint_auth_methods_supported"] =
        json!(["client_secret_post"]);
    let site = site(&provider, SignUps::Open, None).await;
    site.set_up(&Authenticator::new()).await;
    site.visitor().join(&provider, "ada", json!({})).await.ok();
}

#[rstest]
#[case::another_name("issuer", "https://id.example.org")]
#[case::exposed("token_endpoint", "http://id.example.com/token")]
#[actix_web::test]
async fn an_untrustworthy_provider_is_not_used(#[case] key: &str, #[case] value: &str) {
    let provider = Provider::start();
    provider.shared.description.lock().unwrap()[key] = value.into();
    let site = site(&provider, SignUps::Open, None).await;
    let device = Authenticator::new();
    site.set_up(&device).await;
    let reply = site.visitor().post(START, &json!({})).await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    // Passkeys don't depend on it.
    site.visitor().sign_in(&device).await.ok();
}

#[actix_web::test]
async fn an_old_provider_is_no_longer_a_way_in() {
    let (old, new) = (Provider::start(), Provider::start());
    let site = site(&old, SignUps::Invite, None).await;
    let owner = site.set_up(&Authenticator::new()).await;
    owner.link(&old, "ada").await.ok();

    let mut config = config(site.dir.path());
    config.oidc = Some(new.config());
    let site = Site::at(config, site.dir).await;
    let owner = Browser {
        handler: site.handler.clone(),
        ..owner
    };
    // The same name at the new one is a different person.
    let reply = site.visitor().sso(&new, "ada").await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);

    let linked: Vec<Identity> = owner.get("/identities").await.json();
    assert!(!linked[0].usable);
    let passkey = format!("/passkeys/{}", owner.first_passkey().await);
    let reply = owner.delete(&passkey).await;
    assert_eq!(reply.problem(), ProblemCode::WrongState);
    owner
        .delete(&format!("/identities/{}", linked[0].id))
        .await
        .ok();
}

#[actix_web::test]
async fn it_is_off_unless_it_is_configured() {
    let site = Site::new().await;
    let owner = site.set_up(&Authenticator::new()).await;
    let info: ServerInfo = owner.get("/config").await.json();
    assert_eq!(info.single_sign_on, None);
    for path in [START, "/identities/start"] {
        let reply = owner.post(path, &json!({})).await;
        assert_eq!(reply.problem(), ProblemCode::NotFound);
    }
}
