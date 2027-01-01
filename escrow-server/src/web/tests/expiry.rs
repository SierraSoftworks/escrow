use actix_web::body::{BodySize, BoxBody};
use escrow_api::{DEFAULT_KEEP_DAYS, Escrow, EscrowPage, ProblemCode, ServerInfo, State};
use escrow_proof::{Proof, Salt};
use futures_util::future::poll_fn;
use jiff::{SignedDuration, Timestamp};
use rstest::rstest;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::escrows::{contains, details, file, hold, sealed, upload};
use super::*;
use crate::crypto::content::SEGMENT;
use crate::db::escrows::{Ending, NewSecrets};

fn in_hours(hours: i64) -> Timestamp {
    Timestamp::now() + SignedDuration::from_hours(hours)
}

fn until(at: Timestamp) -> Value {
    json!({ "expires_at": at })
}

/// Whether two times are close enough to be the same, give or take the speed of the test.
fn about(a: Timestamp, b: Timestamp) -> bool {
    a.duration_since(b).abs() < SignedDuration::from_mins(1)
}

/// Makes time pass until a seal has only just expired.
async fn expire(site: &Site, proof: Proof) {
    site.app
        .db
        .set_test_expiry(proof, Some(Timestamp::now()))
        .await;
}

/// How many seals are in the database, whether or not they have expired.
fn rows(site: &Site) -> i64 {
    Connection::open(site.dir.path().join("escrow.sqlite"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM escrows", [], |row| row.get(0))
        .unwrap()
}

fn vault(site: &Site) -> Connection {
    Connection::open(site.dir.path().join("escrow-keys.sqlite")).unwrap()
}

/// Seals something that the server holds, and takes it to this state.
async fn hold_in(author: &Browser, state: State) -> Proof {
    let (_, proof) = hold(author, b"IT WILL RAIN ON TUESDAY").await;
    let steps: &[&str] = match state {
        State::Sealed => &[],
        State::Released => &["release"],
        State::Withdrawn => &["withdraw"],
        State::Erased => &["release", "erase"],
    };
    for step in steps {
        let path = format!("/escrows/{proof}/{step}");
        author.post(&path, &json!({})).await.ok();
    }
    proof
}

#[rstest]
#[case::usual(365, DEFAULT_KEEP_DAYS)]
#[case::less_is_allowed(30, 30)]
#[actix_web::test]
async fn a_seal_expires_even_if_nobody_says_when(#[case] longest: u32, #[case] expected: u32) {
    let site = Site::with(|config| config.limits.max_keep_days = longest).await;
    let info: ServerInfo = site.visitor().get("/config").await.json();
    assert_eq!(
        (info.max_keep_days, info.default_keep_days()),
        (longest, expected)
    );

    let author = site.member().await;
    let (_, proof) = sealed(b"hello");
    let made: Escrow = author
        .post("/escrows", &details(&proof, "none", None, None))
        .await
        .json();
    let expires_at = made.expires_at.unwrap();
    assert!(about(expires_at, in_hours(24 * i64::from(expected))));
    // Anybody with the link can see how long it will last.
    let seen: Escrow = site
        .visitor()
        .get(&format!("/escrows/{proof}"))
        .await
        .json();
    assert_eq!(seen.expires_at, Some(expires_at));
}

#[rstest]
#[case::long_ago(-24 * 365, false)]
#[case::now(0, false)]
#[case::too_soon(23, false)]
#[case::soonest(24, true)]
#[case::in_between(24 * 7, true)]
#[case::latest(24 * 30, true)]
#[case::later_that_day(24 * 31 - 1, true)]
#[case::too_late(24 * 31 + 1, false)]
#[case::never(24 * 365 * 7000, false)]
#[actix_web::test]
async fn an_author_chooses_when_within_limits(#[case] hours: i64, #[case] allowed: bool) {
    let site = Site::with(|config| config.limits.max_keep_days = 30).await;
    let author = site.member().await;
    let (_, existing) = hold(&author, b"made earlier").await;
    let (salt, proof) = sealed(b"hello");
    let chosen = in_hours(hours);
    let mut new = details(&proof, "held", Some(&salt), file());
    new["expires_at"] = json!(chosen);

    let replies = [
        upload(&author, "/escrows", &new, b"hello").await,
        author
            .post(&format!("/escrows/{existing}/expiry"), &until(chosen))
            .await,
    ];
    for reply in replies {
        if allowed {
            let escrow: Escrow = reply.json();
            assert!(about(escrow.expires_at.unwrap(), chosen));
        } else {
            assert_eq!(reply.problem(), ProblemCode::BadRequest);
        }
    }
    let found = author.get(&format!("/escrows/{proof}")).await;
    assert_eq!(found.status.is_success(), allowed);
}

#[rstest]
#[case(State::Sealed)]
#[case(State::Released)]
#[case(State::Withdrawn)]
#[case(State::Erased)]
#[actix_web::test]
async fn only_the_author_can_change_when_in_any_state(#[case] state: State) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = hold_in(&author, state).await;
    let before: Escrow = author.get(&format!("/escrows/{proof}")).await.json();
    let path = format!("/escrows/{proof}/expiry");

    let reply = site.visitor().post(&path, &until(in_hours(48))).await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);
    let reply = site.member().await.post(&path, &until(in_hours(48))).await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    let mut stale = author.clone();
    stale.csrf = "old".into();
    let reply = stale.post(&path, &until(in_hours(48))).await;
    assert_eq!(reply.problem(), ProblemCode::CsrfFailed);
    let unchanged: Escrow = author.get(&format!("/escrows/{proof}")).await.json();
    assert_eq!(unchanged.expires_at, before.expires_at);

    // Sooner and later than it was.
    for hours in [48, 24 * 300] {
        let changed: Escrow = author.post(&path, &until(in_hours(hours))).await.json();
        assert!(about(changed.expires_at.unwrap(), in_hours(hours)));
        assert!(changed.mine);
        assert_eq!(
            (changed.state, changed.created_at),
            (state, before.created_at)
        );
    }
    let (_, other) = sealed(b"never registered");
    let path = format!("/escrows/{other}/expiry");
    let reply = author.post(&path, &until(in_hours(48))).await;
    assert_eq!(reply.problem(), ProblemCode::NotFound);
    for body in [json!({}), json!({ "expires_at": null }), json!({ "at": 1 })] {
        let path = format!("/escrows/{proof}/expiry");
        let reply = author.post(&path, &body).await;
        assert_eq!(reply.problem(), ProblemCode::BadRequest, "{body}");
    }
}

#[rstest]
#[case(State::Sealed)]
#[case(State::Released)]
#[case(State::Withdrawn)]
#[case(State::Erased)]
#[actix_web::test]
async fn an_expired_seal_is_gone_at_once_and_for_good(#[case] state: State) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = hold_in(&author, state).await;
    let owner = site
        .app
        .db
        .escrow(proof)
        .await
        .unwrap()
        .unwrap()
        .user_id
        .unwrap();
    expire(&site, proof).await;

    // Before and after it is really deleted.
    for left in [1, 0] {
        let path = format!("/escrows/{proof}");
        for browser in [&author, &site.visitor()] {
            for path in [
                path.clone(),
                format!("{path}/content"),
                format!("/words/{}", proof.words()),
            ] {
                let reply = browser.get(&path).await;
                assert_eq!(reply.problem(), ProblemCode::NotFound, "{path}");
            }
        }
        let reply = author.get(&format!("{path}/opening")).await;
        assert_eq!(reply.problem(), ProblemCode::NotFound);
        for list in ["", "?sealed=true", "?sealed=false"] {
            let page: EscrowPage = author.get(&format!("/escrows{list}")).await.json();
            assert!(page.escrows.is_empty());
        }
        for action in ["release", "withdraw", "erase"] {
            let reply = author.post(&format!("{path}/{action}"), &json!({})).await;
            assert_eq!(reply.problem(), ProblemCode::NotFound, "{action}");
        }
        let reply = author
            .post(&format!("{path}/expiry"), &until(in_hours(48)))
            .await;
        assert_eq!(reply.problem(), ProblemCode::NotFound);

        // Even for a request that had already found it.
        let db = &site.app.db;
        let limits = site.app.config.limits;
        let released = db.release(proof, owner, NewSecrets::default(), limits);
        assert!(released.await.unwrap().unwrap().is_none());
        for ending in [Ending::Withdraw, Ending::Erase] {
            assert!(db.end(proof, owner, ending).await.unwrap().is_none());
        }
        let changed = db.set_expiry(proof, owner, in_hours(48));
        assert!(changed.await.unwrap().is_none());
        assert!(db.segment(proof, 0).await.unwrap().is_none());
        let changed: i64 = Connection::open(site.dir.path().join("escrow.sqlite"))
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM escrows WHERE state <> ?1 OR expires_at > ?2",
                (json!(state).as_str(), Timestamp::now().to_string()),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(changed, 0);

        assert_eq!(rows(&site), left);
        site.app.tidy().await.unwrap();
    }
}

#[actix_web::test]
async fn nothing_of_an_expired_seal_is_left_in_the_files() {
    let site = Site::new().await;
    let author = site.member().await;
    let (salt, proof) = sealed(&vec![b'x'; SEGMENT + 1]);
    let mut new = details(&proof, "held", Some(&salt), file());
    new["label"] = json!("A title to be forgotten");
    upload(&author, "/escrows", &new, &vec![b'x'; SEGMENT + 1])
        .await
        .ok();
    // Others are left alone: one with time left, and one from before there were dates.
    let (_, current) = hold(&author, b"current").await;
    let (_, undated) = hold(&author, b"undated").await;
    site.app.db.set_test_expiry(undated, None).await;

    let row = site.app.db.escrow(proof).await.unwrap().unwrap();
    let id = row.key_id.unwrap();
    let key = serde_json::to_value(site.app.db.escrow_key(id).await.unwrap().unwrap()).unwrap();
    let salt = serde_json::to_value(row.salt.unwrap()).unwrap();
    let segment = site.app.db.segment(proof, 0).await.unwrap().unwrap();
    let traces = [
        key["c"].as_str().unwrap().as_bytes(),
        salt["c"].as_str().unwrap().as_bytes(),
        &segment[SEGMENT / 2..][..32],
        b"A title to be forgotten",
        proof.as_bytes(),
        &id,
    ];
    let before = site.files();
    assert!(traces.iter().all(|trace| contains(&before, trace)));

    expire(&site, proof).await;
    site.app.tidy().await.unwrap();
    let after = site.files();
    for (index, trace) in traces.iter().enumerate() {
        assert!(!contains(&after, trace), "{index}");
    }

    for (kept, content, dated) in [(current, "current", true), (undated, "undated", false)] {
        let path = format!("/escrows/{kept}");
        let escrow: Escrow = author.get(&path).await.json();
        assert_eq!(escrow.expires_at.is_some(), dated);
        let reply = author.get(&format!("{path}/content")).await;
        assert_eq!(reply.text(), content);
    }
    // It gets a date once its author chooses one.
    let path = format!("/escrows/{undated}/expiry");
    let dated: Escrow = author.post(&path, &until(in_hours(48))).await.json();
    assert!(about(dated.expires_at.unwrap(), in_hours(48)));
}

#[actix_web::test]
async fn a_crash_after_destroying_the_key_is_recovered_from() {
    let site = Site::new().await;
    let author = site.member().await;
    let (_, proof) = hold(&author, b"hello").await;
    expire(&site, proof).await;
    // As far as it had got when it stopped.
    vault(&site).execute("DELETE FROM escrow_keys", []).unwrap();

    // Having none of the keys usually means that the wrong file was restored.
    let again = App::new(config(site.dir.path())).await.unwrap();
    assert_eq!(rows(&site), 1);
    again.tidy().await.unwrap();
    assert_eq!(rows(&site), 0);
}

#[actix_web::test]
async fn a_seal_whose_key_could_not_be_destroyed_is_deleted_later() {
    let site = Site::new().await;
    let author = site.member().await;
    let (salt, proof) = hold(&author, b"hello").await;
    expire(&site, proof).await;

    // Another program is reading the keys, so the log can't be cleared.
    let mut other = vault(&site);
    let reading = other.transaction().unwrap();
    let count: i64 = reading
        .query_row("SELECT COUNT(*) FROM escrow_keys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    assert!(site.app.tidy().await.is_err());
    assert_eq!(rows(&site), 1);
    let new = details(&proof, "held", Some(&salt), file());
    let reply = upload(&author, "/escrows", &new, b"hello").await;
    assert_eq!(reply.problem(), ProblemCode::Internal);

    drop(reading);
    site.app.tidy().await.unwrap();
    assert_eq!(rows(&site), 0);
    upload(&author, "/escrows", &new, b"hello").await.ok();
}

#[rstest]
#[case::the_same_proof(false)]
#[case::the_same_words(true)]
#[actix_web::test]
async fn something_expired_does_not_stop_it_being_sealed_again(#[case] twin: bool) {
    let site = Site::new().await;
    let (first, second) = (site.member().await, site.member().await);
    let (salt, proof) = hold(&first, b"hello").await;
    let old = site.app.db.escrow(proof).await.unwrap().unwrap().key_id;
    expire(&site, proof).await;

    let (again, mut new) = if twin {
        let mut twin = *proof.as_bytes();
        twin[31] ^= 1;
        let twin = Proof::from_bytes(twin);
        (twin, details(&twin, "none", None, None))
    } else {
        (proof, details(&proof, "held", Some(&salt), file()))
    };
    new["label"] = json!("Another go");
    let made: Escrow = if twin {
        second.post("/escrows", &new).await.json()
    } else {
        upload(&second, "/escrows", &new, b"hello").await.json()
    };
    assert_eq!(
        (made.proof, made.label.as_str(), made.mine),
        (again, "Another go", true)
    );
    let key = site.app.db.escrow_key(old.unwrap()).await.unwrap();
    assert!(key.is_none());

    // Neither clearing up nor its first author can touch the new one.
    site.app.tidy().await.unwrap();
    let path = format!("/escrows/{again}");
    let reply = first
        .post(&format!("{path}/expiry"), &until(in_hours(48)))
        .await;
    assert_eq!(reply.problem(), ProblemCode::Forbidden);
    assert!(second.get(&path).await.json::<Escrow>().mine);
    if !twin {
        let reply = second.get(&format!("{path}/content")).await;
        assert_eq!(reply.text(), "hello");
    }
}

#[rstest]
#[case::expired(false)]
#[case::then_deleted_and_sealed_again(true)]
#[actix_web::test]
async fn a_download_breaks_off_when_it_expires(#[case] again: bool) {
    let site = Site::new().await;
    let author = site.member().await;
    let content = vec![7; 2 * SEGMENT + 1];
    let (salt, proof) = hold(&author, &content).await;
    let path = format!("/escrows/{proof}/release");
    author.post(&path, &json!({})).await.ok();

    let shared = site.app.clone();
    let service = test::init_service(ActixApp::new().configure(|c| routes(c, shared))).await;
    let request = test::TestRequest::with_uri(&format!("/api/v1/escrows/{proof}/content"));
    let response = service.call(request.to_request()).await.unwrap();
    let mut body: BoxBody = response.into_body().boxed();
    assert_eq!(body.size(), BodySize::Sized(content.len() as u64));
    let mut next = async || poll_fn(|cx| std::pin::Pin::new(&mut body).poll_next(cx)).await;
    assert_eq!(next().await.unwrap().unwrap().len(), SEGMENT);

    expire(&site, proof).await;
    if again {
        let new = details(&proof, "held", Some(&salt), file());
        upload(&author, "/escrows", &new, &content).await.ok();
    }
    assert!(next().await.unwrap().is_err());
}

#[actix_web::test]
async fn a_list_says_if_its_place_has_been_lost() {
    let site = Site::new().await;
    let author = site.member().await;
    for n in 0..60u8 {
        let (_, proof) = sealed(&[n]);
        let new = details(&proof, "none", None, None);
        author.post("/escrows", &new).await.ok();
    }
    let page: EscrowPage = author.get("/escrows").await.json();
    let last = page.next.unwrap();
    let rest = format!("/escrows?before={last}");

    expire(&site, last).await;
    let page: EscrowPage = author.get(&rest).await.json();
    assert_eq!(page.escrows.len(), 10);
    // An empty page would look like the end of the list.
    site.app.tidy().await.unwrap();
    assert_eq!(author.get(&rest).await.problem(), ProblemCode::BadRequest);
}

#[actix_web::test]
async fn expired_seals_free_their_space_once_they_are_deleted() {
    let site = Site::with(|config| config.limits.account_storage = 100).await;
    let author = site.member().await;
    let (_, proof) = hold(&author, &[0; 60]).await;
    let (salt, next) = sealed(&[1; 60]);
    let new = details(&next, "held", Some(&salt), file());
    let reply = upload(&author, "/escrows", &new, &[1; 60]).await;
    assert_eq!(reply.problem(), ProblemCode::OverLimit);

    expire(&site, proof).await;
    site.app.tidy().await.unwrap();
    upload(&author, "/escrows", &new, &[1; 60]).await.ok();
}

/// They were shared as short links, which are no use without the record.
#[actix_web::test]
async fn seals_once_made_without_an_account_are_still_there() {
    let site = Site::new().await;
    let member = site.member().await;
    let (_, proof) = sealed(b"kept at home");
    let new = details(&proof, "none", None, None);
    member.post("/escrows", &new).await.ok();
    Connection::open(site.dir.path().join("escrow.sqlite"))
        .unwrap()
        .execute("UPDATE escrows SET user_id = NULL, expires_at = NULL", [])
        .unwrap();
    site.app.tidy().await.unwrap();

    let words = format!("/words/{}", proof.words());
    let found: Escrow = site.visitor().get(&words).await.json();
    assert!(found.anonymous && !found.mine && found.expires_at.is_none());
    assert_eq!(found.state, State::Sealed);
    let page = (site.handler)(test::TestRequest::with_uri(&format!(
        "/p/{}",
        proof.words()
    )))
    .await;
    assert!(page.text().contains("Sealed: My prediction"));
    for change in ["release", "withdraw", "erase", "expiry"] {
        let path = format!("/escrows/{proof}/{change}");
        let reply = member.post(&path, &until(in_hours(48))).await;
        assert_eq!(reply.problem(), ProblemCode::Forbidden, "{change}");
    }
}

#[actix_web::test]
async fn nothing_is_stored_without_an_account() {
    let site = Site::new().await;
    let visitor = site.visitor();
    let (salt, proof) = sealed(b"hello");
    let mut old = details(&proof, "none", None, None);
    old["anonymous"] = json!(true);
    for new in [details(&proof, "none", None, None), old.clone()] {
        let reply = visitor.post("/escrows", &new).await;
        assert_eq!(reply.problem(), ProblemCode::SignInRequired);
    }
    let new = details(&proof, "held", Some(&salt), file());
    let reply = upload(&visitor, "/escrows", &new, b"hello").await;
    assert_eq!(reply.problem(), ProblemCode::SignInRequired);

    // A page from before the server was upgraded mustn't make one that belongs to the account.
    let reply = site.member().await.post("/escrows", &old).await;
    assert_eq!(reply.problem(), ProblemCode::BadRequest);
    assert_eq!(rows(&site), 0);
    assert!(!contains(&site.files(), Salt::expose(&salt)));
}
