use escrow_api::{Invite, Me, NewInvite, PasskeyChallenge, ProblemCode, ServerInfo, SignUps};
use escrow_proof::prove;
use rstest::rstest;
use serde_json::{Value, json};

use super::escrows::sealed;
use super::*;

async fn site(sign_ups: SignUps) -> (Site, Browser) {
    let site = Site::with(|config| config.accounts.sign_ups = sign_ups).await;
    let owner = site.set_up(&Authenticator::new()).await;
    (site, owner)
}

async fn start(site: &Site, body: Value) -> Reply {
    site.visitor().post("/auth/register/start", &body).await
}

async fn finish(site: &Site, challenge: &PasskeyChallenge, device: &Authenticator) -> Reply {
    site.visitor()
        .answer("/auth/register/finish", challenge, |o| device.create(o))
        .await
}

#[rstest]
#[case(SignUps::Closed)]
#[case(SignUps::Invite)]
#[case(SignUps::Open)]
#[actix_web::test]
async fn only_open_servers_let_strangers_in(#[case] sign_ups: SignUps) {
    let (site, _) = site(sign_ups).await;
    let info: ServerInfo = site.visitor().get("/config").await.json();
    assert_eq!(info.sign_ups, sign_ups);

    // Neither of these ever helps, even on an open server.
    for body in [
        json!({ "setup_token": "guess" }),
        json!({ "invite": "guess" }),
    ] {
        assert_eq!(start(&site, body).await.problem(), ProblemCode::Forbidden);
    }

    let reply = start(&site, json!({})).await;
    if sign_ups != SignUps::Open {
        assert_eq!(reply.problem(), ProblemCode::Forbidden);
        return;
    }
    let device = Authenticator::new();
    let reply = finish(&site, &reply.json(), &device).await;
    let mut member = site.visitor();
    member.signed_in(&reply);
    assert!(!member.get("/me").await.json::<Me>().admin);
    // The passkey really is an account, not just a session.
    site.visitor().sign_in(&device).await.ok();

    // It can't become a second one.
    let again = start(&site, json!({})).await.json();
    let reply = finish(&site, &again, &device).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
}

#[actix_web::test]
async fn an_open_server_waits_for_its_administrator() {
    let site = Site::with(|config| config.accounts.sign_ups = SignUps::Open).await;
    let reply = start(&site, json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
}

#[actix_web::test]
async fn one_address_cannot_make_a_crowd() {
    let (site, _) = site(SignUps::Open).await;
    for _ in 0..10 {
        start(&site, json!({})).await.ok();
    }
    let reply = start(&site, json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::TooManyRequests);
    // That doesn't stop anybody signing in.
    let reply = site.visitor().post("/auth/sign-in/start", &json!({})).await;
    reply.ok();
}

#[actix_web::test]
async fn an_invite_makes_one_account() {
    let (site, owner) = site(SignUps::Invite).await;
    let reply = owner.post("/invites", &json!({})).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let NewInvite { invite, token } = reply.json();
    assert!(!invite.used && invite.expires_at > invite.created_at);
    assert!(
        !site
            .files()
            .windows(token.len())
            .any(|w| w == token.as_bytes())
    );

    // Two people open it at once. Only the first to finish gets an account.
    let body = json!({ "invite": token });
    let first = start(&site, body.clone()).await.json();
    let second = start(&site, body.clone()).await.json();
    let reply = finish(&site, &first, &Authenticator::new()).await;
    assert!(!reply.json::<Me>().admin);
    let late = Authenticator::new();
    let reply = finish(&site, &second, &late).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    assert!(reply.cookie.is_none());
    assert!(!site.visitor().sign_in(&late).await.status.is_success());
    assert_eq!(start(&site, body).await.problem(), ProblemCode::Forbidden);

    let listed = owner.get("/invites").await;
    assert!(!listed.text().contains(&token));
    let listed: Vec<Invite> = listed.json();
    assert_eq!((listed.len(), listed[0].used), (1, true));
}

#[actix_web::test]
async fn a_cancelled_or_expired_invite_stops_working() {
    let (site, owner) = site(SignUps::Invite).await;
    let NewInvite { invite, token } = owner.post("/invites", &json!({})).await.json();
    let body = json!({ "invite": token });
    let begun = start(&site, body.clone()).await.json();
    let path = format!("/invites/{}", invite.id);
    owner.delete(&path).await.ok();
    assert_eq!(owner.delete(&path).await.problem(), ProblemCode::NotFound);
    assert_eq!(start(&site, body).await.problem(), ProblemCode::Forbidden);
    let reply = finish(&site, &begun, &Authenticator::new()).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);

    let past = jiff::Timestamp::now() - jiff::SignedDuration::from_secs(1);
    let hash = crate::web::invites::hash("old");
    site.app.db.create_invite(hash, past).await.unwrap();
    let reply = start(&site, json!({ "invite": "old" })).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    assert!(owner.get("/invites").await.json::<Vec<Invite>>().is_empty());
    assert_eq!(site.app.db.remove_expired_invites().await.unwrap(), 1);
}

#[actix_web::test]
async fn only_an_administrator_can_invite() {
    let (site, owner) = site(SignUps::Invite).await;
    owner.post("/invites", &json!({})).await.ok();
    let id = owner.get("/invites").await.json::<Vec<Invite>>()[0].id;
    let path = format!("/invites/{id}");
    for (browser, expected) in [
        (site.member().await, ProblemCode::Forbidden),
        (site.visitor(), ProblemCode::SignInRequired),
    ] {
        assert_eq!(browser.get("/invites").await.problem(), expected);
        let reply = browser.post("/invites", &json!({})).await;
        assert_eq!(reply.problem(), expected);
        assert_eq!(browser.delete(&path).await.problem(), expected);
    }

    let (_site, owner) = self::site(SignUps::Closed).await;
    let reply = owner.post("/invites", &json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::WrongState);
}

async fn hold(browser: &Browser, content: &[u8]) -> (String, Reply) {
    let (salt, proof) = sealed(content);
    let details = json!({
        "proof": proof, "label": "x", "custody": "held", "salt": *salt.expose_hex(),
        "original": { "kind": "file" },
    });
    let details = details.to_string();
    let parts: [(&str, &[u8]); 2] = [("details", details.as_bytes()), ("original", content)];
    let reply = browser.upload("/escrows", &parts).await;
    (format!("/escrows/{proof}"), reply)
}

#[actix_web::test]
async fn storage_is_limited_and_can_be_freed() {
    let site = Site::with(|config| {
        config.limits.account_storage = 2500;
        config.limits.total_storage = 4000;
    })
    .await;
    let (first, second) = (site.member().await, site.member().await);
    let kilobyte = [7; 1000];

    let (oldest, reply) = hold(&first, &kilobyte).await;
    reply.ok();
    hold(&first, &kilobyte).await.1.ok();
    let (refused, reply) = hold(&first, &kilobyte).await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);
    let reply = site.visitor().get(&refused).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);

    // Nobody else's use counts against an account, until the whole server is full.
    hold(&second, &kilobyte).await.1.ok();
    let (_, reply) = hold(&second, &kilobyte).await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);

    // Sealing without handing over the original always works, but handing it over later doesn't.
    let salt = escrow_proof::Salt::generate().unwrap();
    let proof = prove(&salt, &kilobyte);
    let body = json!({ "proof": proof, "label": "x", "custody": "none" });
    first.post("/escrows", &body).await.ok();
    let details = json!({ "salt": *salt.expose_hex(), "original": { "kind": "file" } }).to_string();
    let parts: [(&str, &[u8]); 2] = [("details", details.as_bytes()), ("original", &kilobyte)];
    let release = format!("/escrows/{proof}/release");
    let reply = first.upload(&release, &parts).await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);

    first
        .post(&format!("{oldest}/withdraw"), &json!({}))
        .await
        .ok();
    first.upload(&release, &parts).await.ok();
    first
        .post(&format!("/escrows/{proof}/erase"), &json!({}))
        .await
        .ok();
    hold(&first, &kilobyte).await.1.ok();
}

#[actix_web::test]
async fn seals_are_limited_each_day() {
    let site = Site::with(|config| config.limits.seals_per_day = 1).await;
    let (first, second) = (site.member().await, site.member().await);
    hold(&first, b"one").await.1.ok();
    let (_, reply) = hold(&first, b"two").await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);
    hold(&second, b"three").await.1.ok();
}
