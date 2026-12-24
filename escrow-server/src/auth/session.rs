//! Staying signed in.
//!
//! The browser holds a random token in a cookie that scripts can't read, and the database holds
//! only its hash. Asking for an [`Account`] in a handler that changes something also checks the
//! CSRF token, so a handler can't forget to.

use std::future::Future;
use std::pin::Pin;

use actix_web::cookie_0_18::time::Duration as CookieDuration;
use actix_web::cookie_0_18::{Cookie, SameSite};
use actix_web::dev::Payload;
use actix_web::{FromRequest, HttpRequest, web};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{CSRF_HEADER, ProblemCode};
use human_errors::Error;
use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::Server;
use crate::crypto;
use crate::db::accounts::{NewSession, TokenHash, User};
use crate::web::error::Failure;
use crate::web::{App, is_read_only};

const LIFETIME_DAYS: i64 = 30;

/// A session token. Whoever has it is signed in.
pub struct Token(String);

impl Token {
    pub fn new() -> Result<Self, Error> {
        Ok(Self(URL_SAFE_NO_PAD.encode(crypto::random::<32>()?)))
    }

    fn from_request(server: &Server, request: &HttpRequest) -> Option<Self> {
        request
            .cookie_0_18(cookie_name(server))
            .map(|cookie| Self(cookie.value().to_owned()))
    }

    pub fn hash(&self) -> TokenHash {
        Sha256::digest(&self.0).into()
    }

    /// Derived from the token, so it can't be planted by another site on the same domain, and
    /// doesn't give the token away.
    pub fn csrf(&self) -> String {
        let digest = Sha256::new()
            .chain_update(b"escrow/csrf/v1")
            .chain_update(&self.0)
            .finalize();
        URL_SAFE_NO_PAD.encode(digest)
    }

    pub fn session(&self) -> NewSession {
        NewSession {
            token_hash: self.hash(),
            expires_at: Timestamp::now() + SignedDuration::from_hours(LIFETIME_DAYS * 24),
        }
    }

    pub fn cookie(self, server: &Server) -> Cookie<'static> {
        cookie(server, self.0, CookieDuration::days(LIFETIME_DAYS))
    }
}

/// Tells the browser to forget its token.
pub fn ended_cookie(server: &Server) -> Cookie<'static> {
    cookie(server, String::new(), CookieDuration::ZERO)
}

fn cookie(server: &Server, value: String, max_age: CookieDuration) -> Cookie<'static> {
    Cookie::build((cookie_name(server), value))
        .path("/")
        .http_only(true)
        .secure(server.is_https())
        .same_site(SameSite::Strict)
        .max_age(max_age)
        .build()
}

/// A short-lived cookie that ties an answer from the identity provider to the browser that asked.
pub fn sso_cookie(server: &Server, value: String) -> Cookie<'static> {
    Cookie::build((sso_cookie_name(server), value))
        .path("/")
        .http_only(true)
        .secure(server.is_https())
        .same_site(SameSite::Strict)
        .max_age(super::oidc::PATIENCE.try_into().unwrap_or_default())
        .build()
}

pub fn sso_cookie_name(server: &Server) -> &'static str {
    if server.is_https() {
        "__Host-escrow_sso"
    } else {
        "escrow_sso"
    }
}

/// The `__Host-` prefix stops other sites on the same domain from setting it. It needs https.
fn cookie_name(server: &Server) -> &'static str {
    if server.is_https() {
        "__Host-escrow_session"
    } else {
        "escrow_session"
    }
}

/// The account making the request. Refuses the request if there isn't one.
pub struct Account {
    pub user: User,
    pub token: Token,
}

/// The account making the request, if any. Only for requests that change nothing.
pub struct Visitor(pub Option<User>);

impl Account {
    async fn load(app: &App, request: &HttpRequest) -> Result<Option<Self>, Failure> {
        let Some(token) = Token::from_request(&app.config.server, request) else {
            return Ok(None);
        };
        let user = app.db.session_user(token.hash()).await?;
        Ok(user.map(|user| Self { user, token }))
    }

    fn check_csrf(&self, request: &HttpRequest) -> Result<(), Failure> {
        let presented = request
            .headers()
            .get(CSRF_HEADER)
            .map_or(&[][..], |value| value.as_bytes());
        if self.token.csrf().as_bytes().ct_eq(presented).into() {
            Ok(())
        } else {
            Err(Failure::forbidden(
                ProblemCode::CsrfFailed,
                "This page is out of date. Reload it and try again.",
            ))
        }
    }
}

impl FromRequest for Account {
    type Error = Failure;
    type Future = Pin<Box<dyn Future<Output = Result<Self, Failure>>>>;

    fn from_request(request: &HttpRequest, _: &mut Payload) -> Self::Future {
        let request = request.clone();
        Box::pin(async move {
            let account = Self::load(app(&request)?, &request)
                .await?
                .ok_or_else(Failure::sign_in_required)?;
            if !is_read_only(request.method()) {
                account.check_csrf(&request)?;
            }
            Ok(account)
        })
    }
}

impl FromRequest for Visitor {
    type Error = Failure;
    type Future = Pin<Box<dyn Future<Output = Result<Self, Failure>>>>;

    fn from_request(request: &HttpRequest, _: &mut Payload) -> Self::Future {
        let request = request.clone();
        Box::pin(async move {
            let account = Account::load(app(&request)?, &request).await?;
            Ok(Self(account.map(|account| account.user)))
        })
    }
}

fn app(request: &HttpRequest) -> Result<&App, Error> {
    request
        .app_data::<web::Data<App>>()
        .map(|app| app.get_ref())
        .ok_or_else(|| human_errors::system("The server was not put together properly.", &[]))
}
