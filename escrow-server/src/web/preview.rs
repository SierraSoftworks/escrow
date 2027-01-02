//! What chat apps and social networks show beside a link to a seal.
//!
//! A preview has only what the public page has at any time: the title, the words, the picture and
//! when it was sealed. It leaves out whether the seal has been opened, because apps keep previews
//! and wouldn't notice when that changes.
//!
//! A link that carries the whole proof has a preview even if there is no record of it. That one has
//! only the words and the picture, which come from the proof.

use std::fmt::Write as _;
use std::sync::LazyLock;

use actix_web::http::header::{self, ContentType};
use actix_web::{HttpRequest, HttpResponse, web};
use escrow_proof::{Card, Proof, Reference, SealArt, Words};
use human_errors::{Error, ResultExt, system};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{FontdbResolver, Options, Resolvers, Tree, fontdb};
use url::Url;

use super::error::Failure;
use super::{App, limit, no_such_escrow, ui};
use crate::db::escrows::StoredEscrow;

/// The letters that words and web addresses can have, so the picture is the same on any machine.
static FONTS: LazyLock<FontdbResolver> = LazyLock::new(|| {
    FontdbResolver::new(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_font_data(include_bytes!("../../assets/montserrat-medium-ascii.ttf").to_vec());
        fonts
    })
});

/// The page of a seal. If there is anything wrong with the link, the page itself will say so.
pub async fn page(app: web::Data<App>, request: HttpRequest) -> HttpResponse {
    ui::page(&tags(&app, &request).await.unwrap_or_default())
}

async fn tags(app: &App, request: &HttpRequest) -> Option<String> {
    let link = request.path();
    let reference = Reference::parse(link).ok()?;
    limit(&app.preview_limit, app, request).ok()?;
    let base = &app.config.server.base_url;
    if let Reference::Proof(proof) = reference
        && Reference::is_standalone(link)
    {
        // There may be a record of somebody else's seal with this proof, so don't look.
        let path = format!("s/{}", proof.to_base64url());
        return Some(describe(base, &path, &proof.to_hex(), &proof, None));
    }

    let row = match app.db.escrow_by_words(reference.words()).await {
        Ok(row) => row,
        Err(error) => {
            tracing::warn!("{}", human_errors::pretty(&error));
            return None;
        }
    };
    let (proof, row) = match (reference, row) {
        (Reference::Words(_), None) => return None,
        (Reference::Words(_), Some(row)) => (row.proof, Some(row)),
        (Reference::Proof(proof), row) => (proof, row.filter(|row| row.proof == proof)),
    };
    // A picture named by the whole proof can still be drawn once there is no record.
    let (path, picture) = match reference {
        Reference::Proof(_) => {
            let (words, proof) = (proof.words(), proof.to_hex());
            (format!("p/{words}/{proof}"), proof)
        }
        Reference::Words(words) => (format!("p/{words}"), words.to_string()),
    };
    Some(describe(base, &path, &picture, &proof, row.as_ref()))
}

/// The tags for the link at `path`, with the picture called `picture`.
fn describe(
    base: &Url,
    path: &str,
    picture: &str,
    proof: &Proof,
    row: Option<&StoredEscrow>,
) -> String {
    let words = proof.words();
    let (title, about) = match row {
        Some(row) => (
            format!("Sealed: {}", row.label),
            format!(
                "{}. Sealed on {}.",
                words.spaced(),
                row.created_at.strftime("%-d %B %Y")
            ),
        ),
        None => (
            "Something sealed".to_owned(),
            format!("{}.", words.spaced()),
        ),
    };
    let address = |path: &str| base.join(path).map(String::from).unwrap_or_default();
    let (width, height) = (Card::WIDTH.to_string(), Card::HEIGHT.to_string());

    let tags = [
        ("og:type", "website".to_owned()),
        ("og:site_name", "Escrow".to_owned()),
        ("og:url", address(path)),
        ("og:title", title),
        ("og:description", about),
        ("og:image", address(&format!("preview/{picture}.png"))),
        ("og:image:type", "image/png".to_owned()),
        ("og:image:width", width),
        ("og:image:height", height),
        (
            "og:image:alt",
            format!(
                "A seal: {}. Its six words are {}.",
                SealArt::new(proof).describe(),
                words.spaced()
            ),
        ),
    ];
    let mut html = String::from(r#"<meta name="twitter:card" content="summary_large_image">"#);
    for (name, value) in tags {
        let _ = write!(
            html,
            r#"<meta property="{name}" content="{}">"#,
            escape(&value)
        );
    }
    html
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The picture in a preview, named by the six words of a record or by any whole proof.
pub async fn picture(
    app: web::Data<App>,
    request: HttpRequest,
    name: web::Path<String>,
) -> Result<HttpResponse, Failure> {
    limit(&app.preview_limit, &app, &request)?;
    let proof = match name.parse::<Proof>() {
        Ok(proof) => proof,
        Err(_) => {
            let words: Words = name.parse().map_err(|_| no_such_escrow())?;
            let row = app.db.escrow_by_words(words).await?;
            row.ok_or_else(no_such_escrow)?.proof
        }
    };

    let base = &app.config.server.base_url;
    let site = base[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
    let png = {
        let _turn = app.pictures.acquire().await.wrap_system_err(
            "The server is stopping.",
            &["Try again once it has restarted."],
        )?;
        web::block(move || draw(proof, &site))
            .await
            .wrap_system_err(
                "A picture couldn't be drawn.",
                &["Try again. If it keeps happening, restart the server."],
            )??
    };
    Ok(HttpResponse::Ok()
        .content_type(ContentType::png())
        .insert_header((header::CACHE_CONTROL, "public, max-age=86400"))
        .insert_header(("x-robots-tag", "noindex"))
        .body(png))
}

fn draw(proof: Proof, site: &str) -> Result<Vec<u8>, Error> {
    const ADVICE: &[&str] = &["Please report this, because it should never happen."];
    let resolvers = Resolvers {
        font: &*FONTS,
        ..Resolvers::default()
    };
    let svg = Card { proof, site }.to_svg();
    let tree = Tree::from_str(&svg, &Options::default(), &resolvers)
        .wrap_system_err("A picture was invalid.", ADVICE)?;
    let mut pixels = Pixmap::new(Card::WIDTH, Card::HEIGHT)
        .ok_or_else(|| system("A picture had no size.", ADVICE))?;
    resvg::render(&tree, Transform::identity(), &mut pixels.as_mut());
    pixels
        .encode_png()
        .wrap_system_err("A picture couldn't be saved.", ADVICE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_include_their_text() {
        let proof = Proof::from_bytes([7; 32]);
        let drawn = draw(proof, "escrow.example.com").unwrap();
        let picture = Pixmap::decode_png(&drawn).unwrap();
        assert_eq!((picture.width(), picture.height()), (1200, 630));
        // Each line of words, and then the site. Without the font they would all be blank.
        for y in [165..215, 255..305, 345..395, 475..505] {
            let ink = y
                .flat_map(|y| (550..1200).map(move |x| (x, y)))
                .filter(|&(x, y)| picture.pixel(x, y).unwrap().red() < 128)
                .count();
            assert!(ink > 200, "{ink}");
        }
    }

    #[test]
    fn titles_cannot_add_to_the_page() {
        assert_eq!(escape(r#""><script>&"#), "&quot;&gt;&lt;script&gt;&amp;");
    }
}
