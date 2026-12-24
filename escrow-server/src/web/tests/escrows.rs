use std::collections::HashSet;

use escrow_api::{Custody, Escrow, EscrowPage, Opening, OriginalKind, ProblemCode, State};
use escrow_proof::{Proof, Salt, prove, verify};
use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::crypto::content::SEGMENT;

/// A new salt, and the proof it makes.
pub fn sealed(content: &[u8]) -> (Salt, Proof) {
    let salt = Salt::generate().unwrap();
    let proof = prove(&salt, content);
    (salt, proof)
}

fn details(proof: &Proof, custody: &str, salt: Option<&Salt>, original: Option<Value>) -> Value {
    let mut details = json!({ "proof": proof, "label": "My prediction", "custody": custody });
    if let Some(salt) = salt {
        details["salt"] = json!(*salt.expose_hex());
    }
    if let Some(original) = original {
        details["original"] = original;
    }
    details
}

fn file() -> Option<Value> {
    Some(json!({ "kind": "file", "name": "plans/plan.pdf" }))
}

async fn upload(browser: &Browser, path: &str, details: &Value, content: &[u8]) -> Reply {
    let details = details.to_string();
    browser
        .upload(
            path,
            &[("details", details.as_bytes()), ("original", content)],
        )
        .await
}

async fn hold(browser: &Browser, content: &[u8]) -> (Salt, Proof) {
    let (salt, proof) = sealed(content);
    let details = details(&proof, "held", Some(&salt), file());
    upload(browser, "/escrows", &details, content).await.ok();
    (salt, proof)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[actix_web::test]
async fn a_held_original_stays_secret_until_it_is_released() {
    let site = Site::new().await;
    let (author, visitor) = (site.member().await, site.visitor());
    // Spans three segments, with something recognisable at the start.
    let mut content = b"IT WILL RAIN ON TUESDAY".to_vec();
    content.resize(2 * SEGMENT + 10, b'.');
    let (salt, proof) = hold(&author, &content).await;
    let path = format!("/escrows/{proof}");

    let reply = visitor.get(&path).await;
    let escrow: Escrow = reply.json();
    assert_eq!(
        (escrow.state, escrow.custody),
        (State::Sealed, Custody::Held)
    );
    assert!(escrow.opening.is_none() && !escrow.mine);
    assert!(!reply.text().contains(&*salt.expose_hex()));
    assert!(!reply.text().contains("plan.pdf"));
    for secret in ["content", "opening"] {
        let reply = visitor.get(&format!("{path}/{secret}")).await;
        assert!(!reply.status.is_success(), "{secret}");
    }
    let stored = site.files();
    assert!(!contains(&stored, b"IT WILL RAIN") && !contains(&stored, b"plan.pdf"));
    assert!(!contains(&stored, salt.expose()));

    // Its author can still see what they left.
    let opening: Opening = author.get(&format!("{path}/opening")).await.json();
    assert_eq!(opening.salt.expose(), salt.expose());
    assert!(author.get(&format!("{path}/content")).await.body.unwrap() == content);

    let released: Escrow = author
        .post(&format!("{path}/release"), &json!({}))
        .await
        .json();
    assert_eq!(released.state, State::Released);
    assert!(released.released_at.unwrap() >= released.created_at);

    let escrow: Escrow = visitor.get(&path).await.json();
    let opening = escrow.opening.unwrap();
    let original = opening.original.unwrap();
    assert_eq!(original.kind, OriginalKind::File);
    assert_eq!(original.name.as_deref(), Some("plan.pdf"));
    assert_eq!(original.size, content.len() as u64);
    let reply = visitor.get(&format!("{path}/content")).await;
    let header = |name: &str| {
        reply
            .headers
            .get(name)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(
        header("content-disposition"),
        "attachment; filename*=UTF-8''plan.pdf"
    );
    assert!(header("content-security-policy").contains("sandbox"));
    assert!(verify(&proof, &opening.salt, &reply.body.unwrap()));
}

#[actix_web::test]
async fn the_short_link_finds_the_same_record() {
    let site = Site::new().await;
    let (_, proof) = hold(&site.member().await, b"hello").await;
    let visitor = site.visitor();
    let words = proof.words().to_string();
    let escrow: Escrow = visitor.get(&format!("/words/{words}")).await.json();
    assert_eq!(escrow.proof, proof);

    let (_, other) = sealed(b"never registered");
    let reply = visitor.get(&format!("/words/{}", other.words())).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    let reply = visitor.get("/words/not-real-words").await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
}

#[rstest]
#[case::withdrawn("withdraw", State::Withdrawn)]
#[case::erased("erase", State::Erased)]
#[actix_web::test]
async fn ending_destroys_everything_but_the_record(#[case] how: &str, #[case] state: State) {
    let site = Site::new().await;
    let author = site.member().await;
    let (_, proof) = hold(&author, &vec![b'x'; SEGMENT + 1]).await;
    let row = site.app.db.escrow(proof).await.unwrap().unwrap();
    let key = serde_json::to_value(&row.original.unwrap().key).unwrap();
    let salt = serde_json::to_value(row.salt.unwrap()).unwrap();
    let segment = site.app.db.segment(proof, 0).await.unwrap().unwrap();
    // From the middle, where a page boundary is unlikely to split it.
    let traces = [
        key["c"].as_str().unwrap().as_bytes(),
        salt["c"].as_str().unwrap().as_bytes(),
        &segment[SEGMENT / 2..][..32],
        &segment[SEGMENT - 64..][..32],
    ];
    let before = site.files();
    assert!(traces.iter().all(|trace| contains(&before, trace)));

    let path = format!("/escrows/{proof}");
    if state == State::Erased {
        author
            .post(&format!("{path}/release"), &json!({}))
            .await
            .ok();
    }
    let ended: Escrow = author
        .post(&format!("{path}/{how}"), &json!({}))
        .await
        .json();
    assert_eq!(ended.state, state);

    let after = site.files();
    assert!(!traces.iter().any(|trace| contains(&after, trace)));
    let escrow: Escrow = site.visitor().get(&path).await.json();
    assert_eq!(
        (escrow.state, escrow.label.as_str()),
        (state, "My prediction")
    );
    assert!(escrow.opening.is_none() && escrow.ended_at.is_some());
    assert_eq!(
        author.get(&format!("{path}/content")).await.problem(),
        ProblemCode::NotFound
    );

    // And there is no way back, for this record or for a new one with the same proof.
    for action in ["release", "withdraw", "erase"] {
        let reply = author.post(&format!("{path}/{action}"), &json!({})).await;
        assert_eq!(reply.problem(), ProblemCode::WrongState, "{action}");
    }
    let again = details(&proof, "none", None, None);
    let reply = author.post("/escrows", &again).await;
    assert_eq!(reply.problem(), ProblemCode::AlreadySealed);
}

#[actix_web::test]
async fn a_released_escrow_cannot_be_withdrawn_nor_a_sealed_one_erased() {
    let site = Site::new().await;
    let author = site.member().await;
    let (_, proof) = hold(&author, b"hello").await;
    let post = async |action: &str| {
        let path = format!("/escrows/{proof}/{action}");
        author.post(&path, &json!({})).await
    };
    assert_eq!(post("erase").await.problem(), ProblemCode::WrongState);
    post("release").await.ok();
    assert_eq!(post("withdraw").await.problem(), ProblemCode::WrongState);
    assert_eq!(post("release").await.problem(), ProblemCode::WrongState);
}

#[actix_web::test]
async fn only_the_author_is_in_control() {
    let site = Site::new().await;
    let (author, other) = (site.member().await, site.member().await);
    let (_, proof) = hold(&author, b"hello").await;
    let path = format!("/escrows/{proof}");

    for action in ["release", "withdraw", "erase"] {
        let url = format!("{path}/{action}");
        assert_eq!(
            other.post(&url, &json!({})).await.problem(),
            ProblemCode::Forbidden
        );
        let reply = site.visitor().post(&url, &json!({})).await;
        assert_eq!(reply.problem(), ProblemCode::SignInRequired);
    }
    assert_eq!(
        other.get(&format!("{path}/opening")).await.problem(),
        ProblemCode::Forbidden
    );
    assert_eq!(
        other.get(&format!("{path}/content")).await.problem(),
        ProblemCode::NotFound
    );
    assert!(!other.get(&path).await.json::<Escrow>().mine);
    assert!(author.get(&path).await.json::<Escrow>().mine);
    assert!(
        other
            .get("/escrows")
            .await
            .json::<EscrowPage>()
            .escrows
            .is_empty()
    );
    let (_, another) = sealed(b"another");
    let details = details(&another, "none", None, None);
    let nobody = site.visitor().post("/escrows", &details).await;
    assert_eq!(nobody.problem(), ProblemCode::SignInRequired);
}

#[actix_web::test]
async fn keeping_only_the_salt() {
    let site = Site::new().await;
    let author = site.member().await;
    let (salt, proof) = sealed(b"hello");
    let body = details(&proof, "salt", Some(&salt), None);
    author.post("/escrows", &body).await.ok();
    let path = format!("/escrows/{proof}");

    // The wrong original is refused, and the escrow stays sealed.
    let original = json!({ "original": { "kind": "text" } });
    let release = format!("{path}/release");
    let reply = upload(&author, &release, &original, b"goodbye").await;
    assert_eq!(reply.problem(), ProblemCode::DoesNotMatch);
    let reply = author
        .post(&release, &json!({ "salt": *salt.expose_hex() }))
        .await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    assert_eq!(
        author.get(&path).await.json::<Escrow>().state,
        State::Sealed
    );

    upload(&author, &release, &original, b"hello").await.ok();
    let reply = site.visitor().get(&format!("{path}/content")).await;
    assert_eq!(reply.text(), "hello");
}

#[actix_web::test]
async fn releasing_a_salt_without_its_original() {
    let site = Site::new().await;
    let author = site.member().await;
    let (salt, proof) = sealed(b"hello");
    let body = details(&proof, "salt", Some(&salt), None);
    author.post("/escrows", &body).await.ok();

    let path = format!("/escrows/{proof}");
    author
        .post(&format!("{path}/release"), &json!({}))
        .await
        .ok();
    let opening = site
        .visitor()
        .get(&path)
        .await
        .json::<Escrow>()
        .opening
        .unwrap();
    assert_eq!(opening.salt.expose(), salt.expose());
    assert!(opening.original.is_none());
}

#[rstest]
#[case::with_the_original(true)]
#[case::with_only_the_salt(false)]
#[actix_web::test]
async fn keeping_nothing(#[case] send_original: bool) {
    let site = Site::new().await;
    let author = site.member().await;
    let (salt, proof) = sealed(b"");
    author
        .post("/escrows", &details(&proof, "none", None, None))
        .await
        .ok();
    let path = format!("/escrows/{proof}");
    assert_eq!(
        author.get(&format!("{path}/opening")).await.problem(),
        ProblemCode::NotFound
    );

    let release = format!("{path}/release");
    assert_eq!(
        author.post(&release, &json!({})).await.problem(),
        ProblemCode::BadRequest
    );
    let mut body = json!({ "salt": *salt.expose_hex() });
    if send_original {
        body["original"] = json!({ "kind": "text" });
        upload(&author, &release, &body, b"").await.ok();
    } else {
        author.post(&release, &body).await.ok();
    }
    let opening = site
        .visitor()
        .get(&path)
        .await
        .json::<Escrow>()
        .opening
        .unwrap();
    assert_eq!(opening.original.is_some(), send_original);
}

#[actix_web::test]
async fn a_request_that_contradicts_itself_stores_nothing() {
    let site = Site::with(|config| config.limits.max_content = 100).await;
    let author = site.member().await;
    let (salt, proof) = sealed(b"hello");
    let salt = Some(&salt);
    let post = async |details: Value| author.post("/escrows", &details).await.problem();
    let send = async |details: Value, content: &[u8]| {
        upload(&author, "/escrows", &details, content)
            .await
            .problem()
    };

    use ProblemCode::*;
    assert_eq!(post(details(&proof, "none", salt, None)).await, BadRequest);
    assert_eq!(post(details(&proof, "salt", None, None)).await, BadRequest);
    assert_eq!(post(details(&proof, "held", salt, None)).await, BadRequest);
    assert_eq!(
        post(details(&proof, "held", salt, file())).await,
        BadRequest
    );
    assert_eq!(
        send(details(&proof, "held", salt, file()), b"other").await,
        DoesNotMatch
    );
    assert_eq!(
        send(details(&proof, "held", salt, file()), &[0; 101]).await,
        TooLarge
    );
    assert_eq!(
        send(details(&proof, "none", None, None), b"hello").await,
        BadRequest
    );
    assert_eq!(
        send(details(&proof, "salt", salt, None), b"hello").await,
        BadRequest
    );
    for label in [
        "",
        "  ",
        "two\nlines",
        "\u{202e}backwards",
        &"x".repeat(201),
    ] {
        let mut body = details(&proof, "none", None, None);
        body["label"] = json!(label);
        assert_eq!(post(body).await, BadRequest, "{label:?}");
    }

    let body = details(&proof, "held", salt, file()).to_string();
    let parts: [&[(&str, &[u8])]; 4] = [
        &[("original", b"hello"), ("details", body.as_bytes())],
        &[("details", body.as_bytes())],
        &[("details", body.as_bytes()), ("something", b"hello")],
        &[
            ("details", body.as_bytes()),
            ("original", b"hello"),
            ("original", b"hello"),
        ],
    ];
    for parts in parts {
        assert_eq!(author.upload("/escrows", parts).await.problem(), BadRequest);
    }
    assert_eq!(
        author.get(&format!("/escrows/{proof}")).await.problem(),
        NotFound
    );
}

#[actix_web::test]
async fn a_proof_or_its_words_can_be_registered_only_once() {
    let site = Site::new().await;
    let (first, second) = (site.member().await, site.member().await);
    let (salt, proof) = hold(&first, b"hello").await;
    let body = details(&proof, "held", Some(&salt), file());
    let reply = upload(&second, "/escrows", &body, b"hello").await;
    assert_eq!(reply.problem(), ProblemCode::AlreadySealed);

    let mut twin = *proof.as_bytes();
    twin[31] ^= 1;
    let twin = Proof::from_bytes(twin);
    assert_eq!(twin.words(), proof.words());
    let reply = second
        .post("/escrows", &details(&twin, "none", None, None))
        .await;
    assert_eq!(reply.problem(), ProblemCode::WordsTaken);
}

#[actix_web::test]
async fn an_authors_list_is_complete_and_newest_first() {
    let site = Site::new().await;
    let author = site.member().await;
    let mut expected = HashSet::new();
    for n in 0..120u8 {
        let (_, proof) = sealed(&[n]);
        author
            .post("/escrows", &details(&proof, "none", None, None))
            .await
            .ok();
        expected.insert(proof);
    }

    let mut seen: Vec<Escrow> = Vec::new();
    let mut path = "/escrows".to_owned();
    loop {
        let page: EscrowPage = author.get(&path).await.json();
        seen.extend(page.escrows);
        match page.next {
            Some(next) => path = format!("/escrows?before={next}"),
            None => break,
        }
    }
    assert_eq!(seen.len(), 120);
    assert!(seen.is_sorted_by(|a, b| a.created_at >= b.created_at));
    assert_eq!(
        seen.into_iter().map(|e| e.proof).collect::<HashSet<_>>(),
        expected
    );
}

#[actix_web::test]
async fn an_authors_list_can_be_split_into_sealed_and_finished() {
    let site = Site::new().await;
    let author = site.member().await;
    let mut proofs = Vec::new();
    for n in 0..115u8 {
        let (_, proof) = sealed(&[n]);
        author
            .post("/escrows", &details(&proof, "none", None, None))
            .await
            .ok();
        proofs.push(proof);
    }
    // Finished in a different order from the one they were sealed in.
    let finished: Vec<Proof> = proofs[..60].iter().rev().copied().collect();
    for proof in &finished {
        author
            .post(&format!("/escrows/{proof}/withdraw"), &json!({}))
            .await
            .ok();
    }

    for (sealed, expected) in [
        (true, proofs[60..].iter().rev().copied().collect()),
        (false, finished.into_iter().rev().collect::<Vec<_>>()),
    ] {
        let mut seen = Vec::new();
        let mut path = format!("/escrows?sealed={sealed}");
        loop {
            let page: EscrowPage = author.get(&path).await.json();
            seen.extend(page.escrows);
            match page.next {
                Some(next) => path = format!("/escrows?sealed={sealed}&before={next}"),
                None => break,
            }
        }
        assert!(
            seen.iter()
                .all(|escrow| (escrow.state == State::Sealed) == sealed)
        );
        let at = |escrow: &Escrow| escrow.ended_at.unwrap_or(escrow.created_at);
        assert!(seen.is_sorted_by(|a, b| at(a) >= at(b)));
        let seen: Vec<Proof> = seen.into_iter().map(|escrow| escrow.proof).collect();
        assert_eq!(seen.len(), expected.len());
        assert_eq!(
            seen.into_iter().collect::<HashSet<_>>(),
            expected.into_iter().collect()
        );
    }
}

#[actix_web::test]
async fn a_download_breaks_off_if_the_original_is_withdrawn_or_altered() {
    let site = Site::new().await;
    let author = site.member().await;
    let (_, a) = hold(&author, &vec![1; SEGMENT + 1]).await;
    let (_, b) = hold(&author, &vec![1; SEGMENT + 1]).await;

    let connection = rusqlite::Connection::open(site.dir.path().join("escrow.sqlite")).unwrap();
    connection
        .execute(
            "UPDATE escrow_segments SET data = (SELECT data FROM escrow_segments WHERE proof = ?2 AND seq = 1)
             WHERE proof = ?1 AND seq = 1",
            (a.as_bytes(), b.as_bytes()),
        )
        .unwrap();
    assert!(
        author
            .get(&format!("/escrows/{a}/content"))
            .await
            .body
            .is_none()
    );
    assert!(
        author
            .get(&format!("/escrows/{b}/content"))
            .await
            .body
            .is_some()
    );
}

#[actix_web::test]
async fn only_one_of_two_simultaneous_changes_happens() {
    let site = Site::new().await;
    let author = site.member().await;
    for _ in 0..20 {
        let (salt, proof) = sealed(b"hello");
        let body = details(&proof, "salt", Some(&salt), None);
        author.post("/escrows", &body).await.ok();

        let path = format!("/escrows/{proof}");
        let original = json!({ "original": { "kind": "text" } });
        let (release, withdraw) = (format!("{path}/release"), format!("{path}/withdraw"));
        let nothing = json!({});
        let (released, withdrawn) = futures_util::join!(
            upload(&author, &release, &original, b"hello"),
            author.post(&withdraw, &nothing),
        );
        assert_ne!(released.status.is_success(), withdrawn.status.is_success());

        let state = author.get(&path).await.json::<Escrow>().state;
        let content = site.app.db.segment(proof, 0).await.unwrap();
        if released.status.is_success() {
            assert_eq!((state, content.is_some()), (State::Released, true));
        } else {
            assert_eq!((state, content.is_some()), (State::Withdrawn, false));
        }
    }
}

#[actix_web::test]
async fn a_key_that_could_not_be_destroyed_at_once_is_destroyed_later() {
    let site = Site::new().await;
    let author = site.member().await;
    let (_, proof) = hold(&author, b"hello").await;
    let id = site
        .app
        .db
        .escrow(proof)
        .await
        .unwrap()
        .unwrap()
        .key_id
        .unwrap();

    // Another program is reading the keys, so the log can't be cleared.
    let mut other = rusqlite::Connection::open(site.dir.path().join("escrow-keys.sqlite")).unwrap();
    let reading = other.transaction().unwrap();
    let count = |c: &rusqlite::Connection| {
        c.query_row("SELECT COUNT(*) FROM escrow_keys", [], |row| {
            row.get::<_, i64>(0)
        })
    };
    assert_eq!(count(&reading).unwrap(), 1);
    let path = format!("/escrows/{proof}/withdraw");
    let reply = author.post(&path, &json!({})).await;
    assert_eq!(reply.problem(), ProblemCode::Internal);
    let row = site.app.db.escrow(proof).await.unwrap().unwrap();
    assert_eq!((row.state, row.key_id), (State::Withdrawn, Some(id)));

    drop(reading);
    site.app.tidy().await.unwrap();
    assert!(
        site.app
            .db
            .escrow(proof)
            .await
            .unwrap()
            .unwrap()
            .key_id
            .is_none()
    );
    assert!(site.app.db.escrow_key(id).await.unwrap().is_none());
}

#[rstest]
#[case::held(true)]
#[case::kept(false)]
#[actix_web::test]
async fn without_a_salt_the_original_is_all_anybody_needs(#[case] held: bool) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = prove(&Salt::NONE, b"heads");
    let path = format!("/escrows/{proof}");
    let release = format!("{path}/release");
    let mut new = details(&proof, if held { "held" } else { "none" }, None, None);
    new["guessable"] = json!(true);
    if held {
        new["original"] = json!({ "kind": "text" });
        upload(&author, "/escrows", &new, b"heads").await.ok();
    } else {
        author.post("/escrows", &new).await.ok();
    }

    // Everyone can see that it has no salt, but the server still doesn't show the original.
    let reply = site.visitor().get(&path).await;
    let escrow: Escrow = reply.json();
    assert!(escrow.guessable && escrow.opening.is_none());
    let reply = site.visitor().get(&format!("{path}/content")).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);

    // Somebody else who seals the same thing would get the same proof.
    let reply = if held {
        upload(&site.member().await, "/escrows", &new, b"heads").await
    } else {
        site.member().await.post("/escrows", &new).await
    };
    assert_eq!(reply.problem(), ProblemCode::AlreadySealed);

    let salted = json!({ "salt": *Salt::generate().unwrap().expose_hex() });
    let reply = author.post(&release, &salted).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    if held {
        author.post(&release, &json!({})).await.ok();
    } else {
        let original = json!({ "original": { "kind": "text" } });
        let reply = upload(&author, &release, &original, b"tails").await;
        assert_eq!(reply.problem(), ProblemCode::DoesNotMatch);
        upload(&author, &release, &original, b"heads").await.ok();
    }
    let opening = site.visitor().get(&path).await.json::<Escrow>().opening;
    assert!(opening.unwrap().salt.is_none());
    let reply = site.visitor().get(&format!("{path}/content")).await;
    assert_eq!(reply.text(), "heads");
}

#[actix_web::test]
async fn a_seal_never_claims_protection_it_does_not_have() {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = prove(&Salt::NONE, b"heads");
    let refused = async |new: Value| {
        let reply = author.post("/escrows", &new).await;
        assert_eq!(reply.problem(), ProblemCode::BadRequest, "{new}");
    };
    refused(details(&proof, "salt", Some(&Salt::NONE), None)).await;
    for (custody, salt) in [
        ("salt", None),
        ("salt", Some(Salt::generate().unwrap())),
        ("none", Some(Salt::generate().unwrap())),
    ] {
        let mut new = details(&proof, custody, salt.as_ref(), None);
        new["guessable"] = json!(true);
        refused(new).await;
    }

    // One that the server only finds out about at the end.
    let new = details(&proof, "none", None, None);
    author.post("/escrows", &new).await.ok();
    let body = json!({ "salt": *Salt::NONE.expose_hex() });
    let release = format!("/escrows/{proof}/release");
    assert_eq!(
        author.post(&release, &body).await.problem(),
        ProblemCode::BadRequest
    );
}

fn anonymous(proof: &Proof) -> Value {
    let mut details = details(proof, "none", None, None);
    details["anonymous"] = json!(true);
    details
}

#[actix_web::test]
async fn anybody_can_seal_something_that_they_keep() {
    let site = Site::new().await;
    let info: escrow_api::ServerInfo = site.visitor().get("/config").await.json();
    assert!(info.anonymous_seals);
    let member = site.member().await;
    let (_, proof) = sealed(b"kept at home");
    // Even for somebody who is signed in, it belongs to nobody.
    let (_, other) = sealed(b"also kept at home");
    for (browser, proof) in [(site.visitor(), proof), (member.clone(), other)] {
        let made: Escrow = browser.post("/escrows", &anonymous(&proof)).await.json();
        assert!(made.anonymous && !made.mine);
        assert_eq!((made.state, made.custody), (State::Sealed, Custody::None));

        let found: Escrow = member.get(&format!("/escrows/{proof}")).await.json();
        assert!(found.anonymous && !found.mine);
        for change in ["release", "withdraw", "erase"] {
            let path = format!("/escrows/{proof}/{change}");
            let reply = site.visitor().post(&path, &json!({})).await;
            assert_eq!(reply.problem(), ProblemCode::SignInRequired);
            let reply = member.post(&path, &json!({})).await;
            assert_eq!(reply.problem(), ProblemCode::Forbidden);
        }
    }
    let list: EscrowPage = member.get("/escrows").await.json();
    assert!(list.escrows.is_empty());

    let (_, owned) = sealed(b"mine");
    let details = details(&owned, "none", None, None);
    let owned: Escrow = member.post("/escrows", &details).await.json();
    assert!(!owned.anonymous && owned.mine);
}

#[actix_web::test]
async fn nothing_is_sealed_or_kept_for_a_stranger_by_mistake() {
    let site = Site::new().await;
    let visitor = site.visitor();
    let (salt, proof) = sealed(b"hello");

    // Their session may have ended, and they still expect to be able to open it.
    let expected = details(&proof, "none", None, None);
    let reply = visitor.post("/escrows", &expected).await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);

    let mut with_salt = details(&proof, "salt", Some(&salt), None);
    with_salt["anonymous"] = json!(true);
    let reply = visitor.post("/escrows", &with_salt).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    let mut with_original = details(&proof, "held", Some(&salt), file());
    with_original["anonymous"] = json!(true);
    let reply = upload(&visitor, "/escrows", &with_original, b"hello").await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    let mut leaked = anonymous(&proof);
    leaked["salt"] = json!(*salt.expose_hex());
    let reply = visitor.post("/escrows", &leaked).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);

    let reply = visitor.get(&format!("/escrows/{proof}")).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    assert!(!contains(&site.files(), salt.expose()));
}

#[actix_web::test]
async fn seals_without_an_account_are_limited_and_can_be_turned_off() {
    let site = Site::with(|config| config.limits.anonymous_seals_per_day = 0).await;
    let info: escrow_api::ServerInfo = site.visitor().get("/config").await.json();
    assert!(!info.anonymous_seals);
    let seal = async |browser: &Browser| {
        let (_, proof) = sealed(b"x");
        browser.post("/escrows", &anonymous(&proof)).await
    };
    let reply = seal(&site.visitor()).await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);

    // Everybody shares the day's allowance, but it doesn't touch anybody's own.
    let site = Site::with(|config| config.limits.anonymous_seals_per_day = 2).await;
    let member = site.member().await;
    hold(&member, b"mine").await;
    seal(&site.visitor()).await.ok();
    seal(&site.visitor()).await.ok();
    let reply = seal(&site.visitor()).await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);
    hold(&member, b"mine too").await;

    // One address can't use it all up at once.
    let site = Site::new().await;
    for _ in 0..10 {
        seal(&site.visitor()).await.ok();
    }
    let reply = seal(&site.visitor()).await;
    assert_eq!(reply.problem(), ProblemCode::TooManyRequests);
}
