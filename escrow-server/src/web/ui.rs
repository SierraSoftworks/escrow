//! The web pages, which are built from `escrow-ui` and embedded in the program.

use std::sync::LazyLock;

use actix_web::http::header::{self, ContentType};
use actix_web::{HttpRequest, HttpResponse};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use include_dir::{Dir, include_dir};
use sha2::{Digest, Sha256};

static FILES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../escrow-ui/dist");

const NOT_BUILT: &str = "<!doctype html><html lang=\"en\"><head><title>Escrow</title></head><body><p>This copy of Escrow was built without its web pages. Run <code>trunk build --release</code> in <code>escrow-ui</code>, then build the server again.</p></body></html>";

struct Page {
    html: &'static str,
    policy: String,
}

static PAGE: LazyLock<Page> = LazyLock::new(|| {
    let html = FILES
        .get_file("index.html")
        .and_then(|file| file.contents_utf8())
        .unwrap_or(NOT_BUILT);
    Page {
        html,
        policy: policy(html),
    }
});

/// Lets the page run its own scripts and nothing else, and talk to nowhere but this server.
fn policy(html: &str) -> String {
    let scripts: String = inline_scripts(html)
        .map(|script| format!(" 'sha256-{}'", STANDARD.encode(Sha256::digest(script))))
        .collect();
    // Components set styles on their elements. `blob:` is for pictures that were in a seal.
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'{scripts}; \
         style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; font-src 'self'; \
         connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

fn inline_scripts(html: &str) -> impl Iterator<Item = &str> {
    html.split("<script").skip(1).filter_map(|rest| {
        let (attributes, rest) = rest.split_once('>')?;
        let (script, _) = rest.split_once("</script>")?;
        (!attributes.contains("src=")).then_some(script)
    })
}

/// A file if there is one, and otherwise the page, which works out for itself what to show.
pub async fn serve(request: HttpRequest) -> HttpResponse {
    let path = request.path().trim_start_matches('/');
    match FILES.get_file(path) {
        Some(file) if path != "index.html" => asset(path, file.contents()),
        None if path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.')) =>
        {
            HttpResponse::NotFound().finish()
        }
        _ => page(""),
    }
}

/// The page, with `tags` added to its head.
pub fn page(tags: &str) -> HttpResponse {
    let mut response = HttpResponse::Ok();
    response
        .content_type(ContentType::html())
        .insert_header((header::CACHE_CONTROL, "no-cache"))
        .insert_header((header::CONTENT_SECURITY_POLICY, PAGE.policy.as_str()));
    match PAGE.html.split_once("</head>") {
        Some((head, rest)) if !tags.is_empty() => {
            response.body(format!("{head}{tags}</head>{rest}"))
        }
        _ => response.body(PAGE.html),
    }
}

fn asset(path: &str, contents: &'static [u8]) -> HttpResponse {
    let kind = match path.rsplit('.').next() {
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    // Trunk puts a hash of the contents in the names of the files it makes.
    let cache = if path.starts_with("escrow-ui-") || path.starts_with("styles-") {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600"
    };
    HttpResponse::Ok()
        .insert_header((header::CONTENT_TYPE, kind))
        .insert_header((header::CACHE_CONTROL, cache))
        .body(contents)
}

/// Links are for the people they were sent to, not for search engines. Some apps won't show a
/// preview of a page that is off limits here, so those pages say `noindex` instead.
pub async fn robots() -> HttpResponse {
    HttpResponse::Ok()
        .content_type(ContentType::plaintext())
        .body("User-agent: *\nAllow: /p/\nAllow: /s/\nAllow: /preview/\nDisallow: /\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pages_own_inline_scripts_are_allowed() {
        let html = "<script>one</script><script src=\"/two.js\"></script><script type=\"module\">three</script>";
        let found: Vec<_> = inline_scripts(html).collect();
        assert_eq!(found, ["one", "three"]);
        let policy = policy(html);
        assert_eq!(policy.matches("'sha256-").count(), 2);
        assert!(!policy.contains("script-src 'self' 'unsafe-inline'"));
    }
}
