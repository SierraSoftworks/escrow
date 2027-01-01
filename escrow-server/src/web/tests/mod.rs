//! The whole application, from request to database and back.

mod accounts;
mod authenticator;
mod escrows;
mod expiry;
mod previews;
mod sign_ups;
mod single_sign_on;

use std::path::Path;
use std::rc::Rc;

use actix_web::body::MessageBody;
use actix_web::cookie_0_18::Cookie;
use actix_web::dev::Service;
use actix_web::http::header::HeaderMap;
use actix_web::http::{Method, StatusCode};
use actix_web::{App as ActixApp, test, web};
use escrow_api::{CSRF_HEADER, Me, PasskeyChallenge, Problem, ProblemCode};
use futures_util::future::LocalBoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::{App, routes};
use crate::auth::session::Token;
use crate::config::Config;
use authenticator::Authenticator;

type Handler = Rc<dyn Fn(test::TestRequest) -> LocalBoxFuture<'static, Reply>>;

/// A running server with its own empty data folder.
struct Site {
    app: web::Data<App>,
    handler: Handler,
    dir: tempfile::TempDir,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    cookie: Option<Cookie<'static>>,
    /// Missing if the response broke off part way.
    body: Option<web::Bytes>,
}

impl Site {
    async fn new() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(change: impl FnOnce(&mut Config)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config(dir.path());
        change(&mut config);
        Self::at(config, dir).await
    }

    async fn at(config: Config, dir: tempfile::TempDir) -> Self {
        let app = web::Data::new(App::new(config).await.unwrap());

        let shared = app.clone();
        let service = Rc::new(
            test::init_service(ActixApp::new().configure(|config| routes(config, shared))).await,
        );
        let handler: Handler = Rc::new(move |request| {
            let service = service.clone();
            Box::pin(async move {
                match service.call(request.to_request()).await {
                    Ok(response) => Reply::read(response.into_parts().1).await,
                    Err(error) => Reply::read(error.error_response()).await,
                }
            })
        });
        Self { app, handler, dir }
    }

    /// A browser that hasn't signed in.
    fn visitor(&self) -> Browser {
        Browser {
            handler: self.handler.clone(),
            cookie: None,
            csrf: String::new(),
        }
    }

    /// A browser signed in to an account of its own.
    async fn member(&self) -> Browser {
        let token = Token::new().unwrap();
        self.app.db.create_test_user(token.session()).await;
        Browser {
            handler: self.handler.clone(),
            csrf: token.csrf(),
            cookie: Some(token.cookie(&self.app.config.server)),
        }
    }

    /// Makes the first account, as its operator would.
    async fn set_up(&self, authenticator: &Authenticator) -> Browser {
        let mut browser = self.visitor();
        let token = std::fs::read_to_string(self.dir.path().join("setup-token")).unwrap();
        let challenge: PasskeyChallenge = browser
            .post("/auth/register/start", &json!({ "setup_token": token }))
            .await
            .json();
        let reply = browser
            .answer("/auth/register/finish", &challenge, |options| {
                authenticator.create(options)
            })
            .await;
        browser.signed_in(&reply);
        browser
    }

    /// Everything in the database's files, including what SQLite considers deleted.
    fn files(&self) -> Vec<u8> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(self.dir.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.to_string_lossy().contains(".sqlite")
                && !path.to_string_lossy().ends_with("-shm")
            {
                all.extend(std::fs::read(path).unwrap());
            }
        }
        all
    }
}

fn config(dir: &Path) -> Config {
    let mut config = Config::default();
    config.server.base_url = "https://escrow.example.com".parse().unwrap();
    config.server.data_dir = dir.to_owned();
    config
}

/// Keeps its cookie and CSRF token like the real page would.
#[derive(Clone)]
struct Browser {
    handler: Handler,
    cookie: Option<Cookie<'static>>,
    csrf: String,
}

impl Browser {
    async fn get(&self, path: &str) -> Reply {
        self.send(self.request(Method::GET, path)).await
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Reply {
        self.send(self.request(Method::POST, path).set_json(body))
            .await
    }

    async fn delete(&self, path: &str) -> Reply {
        self.send(self.request(Method::DELETE, path)).await
    }

    /// Sends parts in the order given.
    async fn upload(&self, path: &str, parts: &[(&str, &[u8])]) -> Reply {
        let mut body = Vec::new();
        for (name, content) in parts {
            body.extend(
                format!("--edge\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                    .as_bytes(),
            );
            body.extend(*content);
            body.extend(b"\r\n");
        }
        body.extend(b"--edge--\r\n");
        let request = self
            .request(Method::POST, path)
            .insert_header(("content-type", "multipart/form-data; boundary=edge"))
            .set_payload(body);
        self.send(request).await
    }

    fn request(&self, method: Method, path: &str) -> test::TestRequest {
        let mut request = test::TestRequest::with_uri(&format!("/api/v1{path}"))
            .method(method)
            .insert_header((CSRF_HEADER, self.csrf.as_str()));
        if let Some(cookie) = &self.cookie {
            request = request.cookie_0_18(cookie.clone());
        }
        request
    }

    async fn send(&self, request: test::TestRequest) -> Reply {
        (self.handler)(request).await
    }

    async fn answer(
        &self,
        path: &str,
        challenge: &PasskeyChallenge,
        respond: impl FnOnce(&serde_json::Value) -> serde_json::Value,
    ) -> Reply {
        let body = json!({
            "challenge_id": challenge.challenge_id,
            "credential": respond(&challenge.options),
        });
        self.post(path, &body).await
    }

    async fn sign_in(&self, authenticator: &Authenticator) -> Reply {
        let challenge = self.post("/auth/sign-in/start", &json!({})).await.json();
        self.answer("/auth/sign-in/finish", &challenge, |options| {
            authenticator.get(options)
        })
        .await
    }

    fn signed_in(&mut self, reply: &Reply) {
        let me: Me = reply.json();
        self.csrf = me.csrf_token;
        self.cookie = reply.cookie.clone();
    }
}

impl Reply {
    async fn read(response: actix_web::HttpResponse) -> Self {
        let cookie = response
            .cookies_0_18()
            .next()
            .map(|cookie| cookie.into_owned());
        Self {
            status: response.status(),
            headers: response.headers().clone(),
            cookie,
            body: actix_web::body::to_bytes(response.into_body().boxed())
                .await
                .ok(),
        }
    }

    fn text(&self) -> &str {
        std::str::from_utf8(self.body.as_ref().expect("a whole response")).unwrap()
    }

    #[track_caller]
    fn json<T: DeserializeOwned>(&self) -> T {
        assert!(self.status.is_success(), "{} {}", self.status, self.text());
        serde_json::from_str(self.text()).unwrap()
    }

    #[track_caller]
    fn problem(&self) -> ProblemCode {
        assert!(!self.status.is_success(), "{} {}", self.status, self.text());
        serde_json::from_str::<Problem>(self.text()).unwrap().code
    }

    #[track_caller]
    fn ok(&self) {
        assert!(self.status.is_success(), "{} {}", self.status, self.text());
    }
}

#[actix_web::test]
async fn every_response_is_locked_down() {
    let site = Site::new().await;
    for path in ["/config", "/me", "/nothing-here"] {
        let reply = site.visitor().get(path).await;
        let header = |name: &str| reply.headers.get(name).unwrap().to_str().unwrap();
        assert_eq!(header("cache-control"), "no-store", "{path}");
        assert_eq!(header("x-content-type-options"), "nosniff", "{path}");
        assert!(header("content-security-policy").contains("default-src 'none'"));
    }
    assert_eq!(
        site.visitor().get("/health").await.status,
        StatusCode::NO_CONTENT
    );
}

#[actix_web::test]
async fn an_installation_without_its_key_does_not_start() {
    let site = Site::new().await;
    let (salt, proof) = escrows::sealed(b"secret");
    let member = site.member().await;
    member
        .post(
            "/escrows",
            &json!({ "proof": proof, "label": "x", "custody": "salt", "salt": *salt.expose_hex() }),
        )
        .await
        .ok();

    let start = |change: fn(&mut Config)| {
        let mut config = config(site.dir.path());
        change(&mut config);
        App::new(config)
    };
    assert!(start(|_| {}).await.is_ok());
    // A different key, with and without the old one to fall back on.
    assert!(
        start(|c| c.server.secret_key = Some("00".repeat(32)))
            .await
            .is_err()
    );
    let old = std::fs::read_to_string(site.dir.path().join("escrow.sqlite.key")).unwrap();
    let mut rotated = config(site.dir.path());
    rotated.server.secret_key = Some("00".repeat(32));
    rotated.server.previous_secret_keys = vec![old];
    assert!(App::new(rotated).await.is_ok());

    // The keys to each seal are lost.
    let vault = site.dir.path().join("escrow-keys.sqlite");
    let aside = site.dir.path().join("aside");
    std::fs::rename(&vault, &aside).unwrap();
    assert!(start(|_| {}).await.is_err());
    std::fs::rename(&aside, &vault).unwrap();

    std::fs::remove_file(site.dir.path().join("escrow.sqlite.key")).unwrap();
    assert!(start(|_| {}).await.is_err());
}

#[actix_web::test]
async fn lookups_are_rate_limited_by_the_address_a_trusted_proxy_saw() {
    let site = Site::with(|config| config.server.trusted_proxy_hops = Some(1)).await;
    let visitor = site.visitor();
    let look = async |forwarded: String| {
        let request = visitor
            .request(Method::GET, &format!("/escrows/{}", "0".repeat(64)))
            .insert_header(("x-forwarded-for", forwarded));
        visitor.send(request).await
    };

    // Inventing an address on the left doesn't help.
    for n in 0..60 {
        let reply = look(format!("198.51.100.{n}, 192.0.2.1")).await;
        assert_eq!(reply.problem(), ProblemCode::NotFound);
    }
    let reply = look("203.0.113.9, 192.0.2.1".into()).await;
    assert_eq!(reply.problem(), ProblemCode::TooManyRequests);
    assert!(reply.headers.contains_key("retry-after"));
}

#[actix_web::test]
async fn the_pages_answer_every_address_but_not_missing_files() {
    let site = Site::new().await;
    let get = async |path: &str| (site.handler)(test::TestRequest::with_uri(path)).await;
    for path in ["/", "/p/one-two-three-four-five-six", "/check"] {
        let reply = get(path).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        assert!(reply.text().starts_with("<!"), "{path}");
        let policy = reply.headers.get("content-security-policy").unwrap();
        assert!(policy.to_str().unwrap().contains("connect-src 'self'"));
    }
    assert_eq!(get("/missing.js").await.status, StatusCode::NOT_FOUND);
    assert!(get("/robots.txt").await.text().contains("Disallow: /"));
    // A mistyped API address is still answered as one.
    assert_eq!(get("/api/v1/nope").await.problem(), ProblemCode::NotFound);
}
