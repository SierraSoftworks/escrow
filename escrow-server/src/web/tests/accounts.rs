use escrow_api::{Me, Passkey, PasskeyChallenge, ProblemCode, ServerInfo};
use rstest::rstest;
use serde_json::json;

use super::*;

#[actix_web::test]
async fn the_setup_token_makes_exactly_one_account() {
    let site = Site::new().await;
    let visitor = site.visitor();
    assert!(
        visitor
            .get("/config")
            .await
            .json::<ServerInfo>()
            .setup_required
    );
    let wrong = json!({ "setup_token": "guess" });
    let reply = visitor.post("/auth/register/start", &wrong).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);

    // Two people use the token at once. Only the first to finish gets an account.
    let token = std::fs::read_to_string(site.dir.path().join("setup-token")).unwrap();
    let start = json!({ "setup_token": token });
    let slower: PasskeyChallenge = visitor.post("/auth/register/start", &start).await.json();

    let authenticator = Authenticator::new();
    let owner = site.set_up(&authenticator).await;
    assert!(owner.get("/me").await.json::<Me>().admin);

    let other = Authenticator::new();
    let reply = visitor
        .answer("/auth/register/finish", &slower, |o| other.create(o))
        .await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    assert!(reply.cookie.is_none());

    assert!(
        !visitor
            .get("/config")
            .await
            .json::<ServerInfo>()
            .setup_required
    );
    assert!(!site.dir.path().join("setup-token").exists());
    let reply = visitor.post("/auth/register/start", &start).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
}

#[actix_web::test]
async fn the_prompt_names_the_service_and_the_date_but_asks_for_nothing() {
    let site = Site::new().await;
    let token = std::fs::read_to_string(site.dir.path().join("setup-token")).unwrap();
    let challenge: PasskeyChallenge = site
        .visitor()
        .post("/auth/register/start", &json!({ "setup_token": token }))
        .await
        .json();
    let options = &challenge.options;
    assert_eq!(options["rp"]["id"], "escrow.example.com");
    assert_eq!(options["rp"]["name"], "Escrow");
    let name = options["user"]["name"].as_str().unwrap();
    assert!(
        name.starts_with("Escrow, ") && name.contains(" 20"),
        "{name}"
    );
    let selection = &options["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "required");
    assert_eq!(selection["userVerification"], "required");
}

#[actix_web::test]
async fn signing_in_and_out() {
    let site = Site::new().await;
    let authenticator = Authenticator::new();
    site.set_up(&authenticator).await;

    let mut browser = site.visitor();
    assert_eq!(
        browser.get("/me").await.problem(),
        ProblemCode::SignInRequired
    );
    let reply = browser.sign_in(&authenticator).await;
    let cookie = reply.cookie.clone().unwrap();
    assert!(cookie.name().starts_with("__Host-"));
    assert!(cookie.http_only().unwrap() && cookie.secure().unwrap());
    assert!(
        !site
            .files()
            .windows(43)
            .any(|w| w == cookie.value().as_bytes())
    );
    browser.signed_in(&reply);
    browser.get("/me").await.ok();

    browser.post("/auth/sign-out", &json!({})).await.ok();
    // The cookie is still being sent, but no longer means anything.
    assert_eq!(
        browser.get("/me").await.problem(),
        ProblemCode::SignInRequired
    );
}

#[rstest]
#[case::another_site(|a: &mut Authenticator| a.origin = "https://escrow.example.org".into())]
#[case::another_port(|a: &mut Authenticator| a.origin += ":8443")]
#[case::another_relying_party(|a: &mut Authenticator| a.rp_id = "example.org".into())]
#[case::nobody_verified(|a: &mut Authenticator| a.verifies = false)]
#[case::forged_signature(|a: &mut Authenticator| a.signs_honestly = false)]
#[case::copied(|a: &mut Authenticator| a.counter.set(0))]
#[actix_web::test]
async fn a_dishonest_passkey_is_refused(#[case] lie: fn(&mut Authenticator)) {
    let site = Site::new().await;
    let mut authenticator = Authenticator::new();
    site.set_up(&authenticator).await;
    let browser = site.visitor();
    browser.sign_in(&authenticator).await.ok();

    lie(&mut authenticator);
    let reply = browser.sign_in(&authenticator).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    assert!(reply.cookie.is_none());
}

#[actix_web::test]
async fn an_answer_works_once_and_only_for_its_own_prompt() {
    let site = Site::new().await;
    let authenticator = Authenticator::new();
    let owner = site.set_up(&authenticator).await;
    let start = json!({});

    let challenge: PasskeyChallenge = owner.post("/auth/sign-in/start", &start).await.json();
    let answer = authenticator.get(&challenge.options);
    let send = || owner.answer("/auth/sign-in/finish", &challenge, |_| answer.clone());
    send().await.ok();
    assert_eq!(send().await.problem(), ProblemCode::BadRequest);

    // One member can't finish adding a passkey that another started.
    let challenge: PasskeyChallenge = owner.post("/passkeys/start", &start).await.json();
    let second = Authenticator::new();
    let reply = site
        .member()
        .await
        .answer("/passkeys/finish", &challenge, |o| second.create(o))
        .await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
}

#[actix_web::test]
async fn a_second_passkey_can_replace_a_lost_one() {
    let site = Site::new().await;
    let (lost, spare) = (Authenticator::new(), Authenticator::new());
    let owner = site.set_up(&lost).await;

    let only: Vec<Passkey> = owner.get("/passkeys").await.json();
    assert!(only[0].synced);
    let remove = format!("/passkeys/{}", only[0].id);
    assert_eq!(
        owner.delete(&remove).await.problem(),
        ProblemCode::WrongState
    );
    assert_eq!(
        site.member().await.delete(&remove).await.problem(),
        ProblemCode::NotFound
    );

    let challenge: PasskeyChallenge = owner.post("/passkeys/start", &json!({})).await.json();
    assert_eq!(challenge.options["excludeCredentials"][0]["id"], only[0].id);
    owner
        .answer("/passkeys/finish", &challenge, |o| spare.create(o))
        .await
        .ok();

    let mut browser = site.visitor();
    let reply = browser.sign_in(&spare).await;
    browser.signed_in(&reply);
    browser.delete(&remove).await.ok();

    // Whoever has the lost device is signed out, and can't get back in.
    assert_eq!(
        owner.get("/me").await.problem(),
        ProblemCode::SignInRequired
    );
    assert!(!site.visitor().sign_in(&lost).await.status.is_success());
    browser.get("/me").await.ok();
}

#[actix_web::test]
async fn an_expired_session_is_over() {
    let site = Site::new().await;
    let token = Token::new().unwrap();
    let mut session = token.session();
    session.expires_at = jiff::Timestamp::now();
    site.app.db.create_test_user(session).await;
    let mut browser = site.visitor();
    browser.cookie = Some(token.cookie(&site.app.config.server));

    assert_eq!(
        browser.get("/me").await.problem(),
        ProblemCode::SignInRequired
    );
    assert_eq!(site.app.db.remove_expired_sessions().await.unwrap(), 1);
}

#[actix_web::test]
async fn other_websites_cannot_act_for_you() {
    let site = Site::new().await;
    let member = site.member().await;

    let mut stale = member.clone();
    stale.csrf = "something else".into();
    let reply = stale.post("/auth/sign-out", &json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::CsrfFailed);

    let from = async |origin: &str| {
        let request = member
            .request(Method::POST, "/auth/sign-in/start")
            .insert_header(("origin", origin));
        member.send(request).await
    };
    from("https://escrow.example.com").await.ok();
    for origin in ["https://example.com", "http://escrow.example.com", "null"] {
        let reply = from(origin).await;
        assert_eq!(reply.problem(), ProblemCode::Forbidden, "{origin}");
        assert!(reply.headers.contains_key("content-security-policy"));
    }
    member.get("/me").await.ok();
}
