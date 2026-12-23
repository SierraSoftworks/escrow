use rstest::rstest;

use super::escrows::sealed;
use super::*;

/// Seals something without leaving anything with the server.
async fn seal(browser: &Browser, label: &str) -> escrow_proof::Proof {
    let (_, proof) = sealed(b"IT WILL RAIN ON TUESDAY");
    let details = json!({ "proof": proof, "label": label, "custody": "none" });
    browser.post("/escrows", &details).await.ok();
    proof
}

async fn get(site: &Site, path: &str) -> Reply {
    (site.handler)(test::TestRequest::with_uri(path)).await
}

#[actix_web::test]
async fn a_link_has_a_preview_of_its_seal() {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = seal(&author, r#"Who "wins"</head><script>"#).await;
    let words = proof.words();

    for path in [format!("/p/{words}"), format!("/p/{words}/{proof}")] {
        let page = get(&site, &path).await;
        let policy = page.headers.get("content-security-policy").unwrap();
        assert!(policy.to_str().unwrap().contains("script-src 'self'"));
        let html = page.text();
        for expected in [
            r#""og:title" content="Sealed: Who &quot;wins&quot;&lt;/head&gt;&lt;script&gt;""#
                .into(),
            format!(r#"content="{}. Sealed on "#, words.spaced()),
            format!(r#""og:image" content="https://escrow.example.com/preview/{words}.png""#),
            format!(r#""og:url" content="https://escrow.example.com/p/{words}""#),
        ] {
            assert!(html.contains(&expected), "{path}: {expected}\n{html}");
        }
    }

    let picture = get(&site, &format!("/preview/{words}.png")).await;
    assert_eq!(picture.status, StatusCode::OK);
    assert_eq!(picture.headers.get("content-type").unwrap(), "image/png");
    assert_eq!(picture.headers.get("x-robots-tag").unwrap(), "noindex");
    assert!(picture.body.unwrap().starts_with(b"\x89PNG"));
}

#[rstest]
#[case::no_such_seal("/p/{other}")]
#[case::another_seals_proof("/p/{words}/{other-proof}")]
#[case::not_words("/p/nonsense")]
#[actix_web::test]
async fn a_link_that_matches_nothing_has_no_preview(#[case] path: &str) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = seal(&author, "My prediction").await;
    let (_, other) = sealed(b"something else");
    let path = path
        .replace("{words}", &proof.words().to_string())
        .replace("{other}", &other.words().to_string())
        .replace("{other-proof}", &other.to_string());

    let page = get(&site, &path).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.text().contains("og:"));
    let picture = get(&site, &format!("/preview/{}.png", other.words())).await;
    assert_eq!(picture.status, StatusCode::NOT_FOUND);
}

#[actix_web::test]
async fn asking_for_too_many_previews_still_shows_the_page() {
    let site = Site::new().await;
    let author = site.member().await;
    let path = format!("/p/{}", seal(&author, "My prediction").await.words());
    let mut last = get(&site, &path).await;
    for _ in 0..80 {
        last = get(&site, &path).await;
    }
    assert_eq!(last.status, StatusCode::OK);
    assert!(!last.text().contains("og:"));
}
