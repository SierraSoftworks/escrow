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

    // Each stays the kind of link that it was.
    for (link, picture) in [
        (format!("p/{words}"), words.to_string()),
        (format!("p/{words}/{}", proof.to_hex()), proof.to_hex()),
    ] {
        let page = get(&site, &format!("/{link}")).await;
        let policy = page.headers.get("content-security-policy").unwrap();
        assert!(policy.to_str().unwrap().contains("script-src 'self'"));
        let html = page.text();
        for expected in [
            r#""og:title" content="Sealed: Who &quot;wins&quot;&lt;/head&gt;&lt;script&gt;""#
                .into(),
            format!(r#"content="{}. Sealed on "#, words.spaced()),
            format!(r#""og:image" content="https://escrow.example.com/preview/{picture}.png""#),
            format!(r#""og:url" content="https://escrow.example.com/{link}""#),
        ] {
            assert!(html.contains(&expected), "{link}: {expected}\n{html}");
        }

        let picture = get(&site, &format!("/preview/{picture}.png")).await;
        assert_eq!(picture.status, StatusCode::OK);
        assert_eq!(picture.headers.get("content-type").unwrap(), "image/png");
        assert_eq!(picture.headers.get("x-robots-tag").unwrap(), "noindex");
        assert!(picture.body.unwrap().starts_with(b"\x89PNG"));
    }
}

/// Without a salt, somebody else's seal can have the same proof but their own title and date.
#[rstest]
#[case::never_recorded("p/{words}/{hex}", "p/{words}/{hex}", false, false)]
#[case::expired("p/{words}/{hex}", "p/{words}/{hex}", true, true)]
#[case::standalone("s/{short}", "s/{short}", false, false)]
#[case::standalone_but_somebody_has_a_record("s/{short}", "s/{short}", true, false)]
#[case::older_standalone("s/{words}/{hex}", "s/{short}", false, false)]
#[case::older_standalone_but_somebody_has_a_record("s/{words}/{hex}", "s/{short}", true, false)]
#[actix_web::test]
async fn a_full_link_without_a_record_has_a_preview_from_its_proof(
    #[case] link: &str,
    #[case] address: &str,
    #[case] recorded: bool,
    #[case] expired: bool,
) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = match recorded {
        true => seal(&author, "Not for this link").await,
        false => sealed(b"something else").1,
    };
    if expired {
        let now = Some(jiff::Timestamp::now());
        site.app.db.set_test_expiry(proof, now).await;
    }

    let (words, hex) = (proof.words(), proof.to_hex());
    let fill = |link: &str| {
        link.replace("{words}", &words.to_string())
            .replace("{hex}", &hex)
            .replace("{short}", &proof.to_base64url())
    };
    let (link, address) = (fill(link), fill(address));
    let page = get(&site, &format!("/{link}")).await;
    let html = page.text();
    for expected in [
        r#""og:title" content="Something sealed""#.to_owned(),
        format!(r#""og:description" content="{}.""#, words.spaced()),
        format!(r#""og:url" content="https://escrow.example.com/{address}""#),
        format!(r#""og:image" content="https://escrow.example.com/preview/{hex}.png""#),
    ] {
        assert!(html.contains(&expected), "{expected}\n{html}");
    }
    assert!(!html.contains("Not for this link") && !html.contains("Sealed on"));
    let picture = get(&site, &format!("/preview/{hex}.png")).await;
    assert!(picture.body.unwrap().starts_with(b"\x89PNG"));
}

/// Anybody who tries hard enough can make two seals with the same six words.
#[actix_web::test]
async fn a_full_link_is_not_shown_as_another_seal_with_the_same_words() {
    let site = Site::new().await;
    let proof = seal(&site.member().await, "Not for this link").await;
    let mut twin = *proof.as_bytes();
    twin[31] ^= 1;
    let twin = escrow_proof::Proof::from_bytes(twin);
    let path = format!("/p/{}/{}", twin.words(), twin.to_hex());
    let page = get(&site, &path).await;
    assert!(page.text().contains("Something sealed"));
    assert!(!page.text().contains("Not for this link"));
}

#[rstest]
#[case::no_such_seal("/p/{other}")]
#[case::another_seals_proof("/p/{words}/{other-proof}")]
#[case::not_words("/p/nonsense")]
#[case::standalone_without_its_proof("/s/{words}")]
#[case::standalone_cut_short("/s/{other-short}")]
#[case::standalone_with_another_proof("/s/{words}/{other-proof}")]
#[actix_web::test]
async fn a_link_that_matches_nothing_has_no_preview(#[case] path: &str) {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = seal(&author, "My prediction").await;
    let (_, other) = sealed(b"something else");
    let path = path
        .replace("{words}", &proof.words().to_string())
        .replace("{other}", &other.words().to_string())
        .replace("{other-short}", &other.to_base64url()[..42])
        .replace("{other-proof}", &other.to_string());

    let page = get(&site, &path).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.text().contains("og:"));
    for name in [
        &other.words().to_string(),
        &other.to_hex()[..60],
        "nonsense",
    ] {
        let picture = get(&site, &format!("/preview/{name}.png")).await;
        assert_eq!(picture.status, StatusCode::NOT_FOUND, "{name}");
    }
}

#[actix_web::test]
async fn asking_for_too_many_previews_still_shows_the_page() {
    let site = Site::new().await;
    let author = site.member().await;
    let proof = seal(&author, "My prediction").await;
    for _ in 0..80 {
        get(&site, &format!("/p/{}", proof.words())).await;
    }
    for path in [
        format!("/p/{}", proof.words()),
        format!("/s/{}", proof.to_base64url()),
    ] {
        let page = get(&site, &path).await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(!page.text().contains("og:"));
    }
    let picture = get(&site, &format!("/preview/{}.png", proof.to_hex())).await;
    assert_eq!(picture.problem(), ProblemCode::TooManyRequests);
}
