//! What chat apps and social networks show beside a link to a seal.
//!
//! A preview has only what the public page has at any time: the title, the words, the picture and
//! when it was sealed. It leaves out whether the seal has been opened, because apps keep previews
//! and wouldn't notice when that changes.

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
    ui::page(&find(&app, &request).await.map_or_else(String::new, |row| {
        describe(&app.config.server.base_url, &row)
    }))
}

async fn find(app: &App, request: &HttpRequest) -> Option<StoredEscrow> {
    let reference = Reference::parse(request.path()).ok()?;
    limit(&app.preview_limit, app, request).ok()?;
    let row = match app.db.escrow_by_words(reference.words()).await {
        Ok(row) => row?,
        Err(error) => {
            tracing::warn!("{}", human_errors::pretty(&error));
            return None;
        }
    };
    match reference {
        Reference::Proof(proof) if proof != row.proof => None,
        _ => Some(row),
    }
}

fn describe(base: &Url, row: &StoredEscrow) -> String {
    let words = row.proof.words();
    let sealed = row.created_at.strftime("%-d %B %Y");
    let address = |path: String| base.join(&path).map(String::from).unwrap_or_default();
    let (width, height) = (Card::WIDTH.to_string(), Card::HEIGHT.to_string());

    let tags = [
        ("og:type", "website".to_owned()),
        ("og:site_name", "Escrow".to_owned()),
        ("og:url", address(format!("p/{words}"))),
        ("og:title", format!("Sealed: {}", row.label)),
        (
            "og:description",
            format!("{}. Sealed on {sealed}.", words.spaced()),
        ),
        ("og:image", address(format!("preview/{words}.png"))),
        ("og:image:type", "image/png".to_owned()),
        ("og:image:width", width),
        ("og:image:height", height),
        (
            "og:image:alt",
            format!(
                "A seal: {}. Its six words are {}.",
                SealArt::new(&row.proof).describe(),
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

/// The picture in a preview.
pub async fn picture(
    app: web::Data<App>,
    request: HttpRequest,
    words: web::Path<String>,
) -> Result<HttpResponse, Failure> {
    limit(&app.preview_limit, &app, &request)?;
    let words: Words = words.parse().map_err(|_| no_such_escrow())?;
    let row = app.db.escrow_by_words(words).await?;
    let proof = row.ok_or_else(no_such_escrow)?.proof;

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
