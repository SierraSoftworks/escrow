//! The HTTP API, and the web pages that use it.

mod accounts;
pub mod error;
mod escrows;
mod extract;
mod identities;
mod invites;
mod preview;
mod submission;
#[cfg(test)]
mod tests;
mod ui;

use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::time::{Duration, Instant};

use actix_web::body::MessageBody;
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::{Method, header};
use actix_web::middleware::{Compress, DefaultHeaders, Next, from_fn};
use actix_web::{HttpRequest, HttpResponse, HttpServer, web};
use escrow_api::{ProblemCode, ServerInfo, SingleSignOn};
use human_errors::{Error, ResultExt, user};
use tokio::sync::Semaphore;
use url::Url;

use crate::auth::limiter::Limiter;
use crate::auth::{Oidc, Passkeys, Setup};
use crate::config::{Config, is_loopback};
use crate::crypto::{SecretKey, SecretStore, missing_key};
use crate::db::Database;
use error::Failure;

/// Requests with no original in them are small.
const MAX_JSON: usize = 64 * 1024;

/// Each upload is held in memory while it is encrypted, so only a few run at once.
const UPLOADS: usize = 4;

/// Drawing a picture keeps a processor busy, so leave some for everything else.
const PICTURES: usize = 2;

/// Everything a request handler needs.
pub struct App {
    pub config: Config,
    pub db: Database,
    pub secrets: SecretStore,
    pub passkeys: Passkeys,
    pub oidc: Option<Oidc>,
    pub setup: Setup,
    sign_in_limit: Limiter,
    lookup_limit: Limiter,
    preview_limit: Limiter,
    sign_up_limit: Limiter,
    uploads: Semaphore,
    pictures: Semaphore,
}

impl App {
    pub async fn new(config: Config) -> Result<Self, Error> {
        if config.limits.anonymous_seals_per_day.is_some() {
            tracing::warn!(
                "[limits] anonymous_seals_per_day no longer does anything, so you can remove it. Seals made without an account aren't stored."
            );
        }
        let server = &config.server;
        let mut folder = std::fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(&server.data_dir).wrap_user_err(
            format!("We could not create '{}'.", server.data_dir.display()),
            &["Set [server] data_dir to a folder this user can write to."],
        )?;

        // The key comes first. If this is interrupted, a key with no database does no harm.
        let key = match &server.secret_key {
            Some(key) => SecretKey::parse(key)?,
            None => SecretKey::load_or_create(&server.key_file(), &server.database())?,
        };
        let previous = server
            .previous_secret_keys
            .iter()
            .map(|key| SecretKey::parse(key))
            .collect::<Result<_, _>>()?;
        let secrets = SecretStore::new(key, previous);

        let db = Database::open(&server.database(), &server.vault()).await?;
        // Better to find out now than when somebody tries to release something.
        if let Some(kid) = db
            .keys_in_use()
            .await?
            .into_iter()
            .find(|kid| !secrets.has_key(kid))
        {
            return Err(missing_key(&kid));
        }
        match db.missing_keys().await? {
            (_, 0) => {}
            (needed, missing) if missing == needed => {
                return Err(user(
                    format!(
                        "'{}' has none of the keys to the seals.",
                        server.vault().display()
                    ),
                    &["Restore it from a backup. Nothing the server holds can be read without it."],
                ));
            }
            // Expected after restoring an older backup of the main database than of the keys.
            (_, missing) => tracing::warn!(
                missing,
                "Some seals can't be opened, because their keys were destroyed or lost."
            ),
        }

        Ok(Self {
            passkeys: Passkeys::new(server)?,
            oidc: config
                .oidc
                .as_ref()
                .map(|oidc| Oidc::new(oidc, server))
                .transpose()?,
            setup: Setup::prepare(&server.setup_token(), db.has_users().await?)?,
            sign_in_limit: Limiter::new(20, Duration::from_secs(3)),
            lookup_limit: Limiter::new(60, Duration::from_secs(1)),
            preview_limit: Limiter::new(60, Duration::from_secs(1)),
            // A household or an office can join together, but one person can't make a crowd.
            sign_up_limit: Limiter::new(10, Duration::from_secs(10 * 60)),
            uploads: Semaphore::new(UPLOADS),
            pictures: Semaphore::new(PICTURES),
            db,
            secrets,
            config,
        })
    }

    /// What anyone may know about this server.
    fn info(&self) -> ServerInfo {
        ServerInfo {
            setup_required: self.setup.required(),
            sign_ups: self.config.accounts.sign_ups,
            single_sign_on: self.config.oidc.as_ref().map(|oidc| SingleSignOn {
                name: oidc.name.clone(),
                sign_ups: self.config.oidc_sign_ups(),
            }),
            max_content: self.config.limits.max_content,
            max_keep_days: self.config.limits.max_keep_days,
        }
    }

    /// The identity provider in use now.
    fn issuer(&self) -> Option<String> {
        self.config
            .oidc
            .as_ref()
            .map(|oidc| oidc.issuer().to_owned())
    }

    /// Clears out what has expired, and anything deleted that couldn't be cleared at the time.
    async fn tidy(&self) -> Result<(), Error> {
        self.passkeys.prune();
        if let Some(oidc) = &self.oidc {
            oidc.prune();
        }
        self.db.remove_expired_sessions().await?;
        self.db.remove_expired_invites().await?;
        self.db.destroy_ended_keys().await?;
        self.db.remove_expired().await?;
        self.db.flush().await?;
        Ok(())
    }
}

/// Runs the server until it is told to stop.
pub async fn serve(config: Config) -> Result<(), Error> {
    let listen = config.server.listen;
    // Claim the address before touching any files. Otherwise, starting the server twice by
    // mistake would replace the setup token that the first one is waiting for.
    let listener = TcpListener::bind(listen).wrap_user_err(
        format!("We could not listen on {listen}."),
        &[
            "Check that Escrow isn't already running, and that nothing else is using that port.",
            "Choose a different address with [server] listen.",
        ],
    )?;
    let app = web::Data::new(App::new(config).await?);

    let factory = app.clone();
    let server = HttpServer::new(move || {
        let app = factory.clone();
        actix_web::App::new()
            .wrap(from_fn(log_request))
            .configure(|config| routes(config, app))
    })
    .shutdown_timeout(8)
    .listen(listener)
    .wrap_system_err(
        format!("We could not listen on {listen}."),
        &["Restart the server. If it keeps happening, check the health of the machine."],
    )?;
    tracing::info!(%listen, url = %app.config.server.base_url, "Escrow is ready.");

    let tidying = app.clone();
    let tidy = actix_web::rt::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(10 * 60));
        loop {
            every.tick().await;
            if let Err(error) = tidying.tidy().await {
                tracing::error!("{}", human_errors::pretty(&error));
            }
        }
    });

    server.run().await.wrap_system_err(
        "The server stopped unexpectedly.",
        &["Look for an earlier message in the log."],
    )?;
    tidy.abort();
    app.db.flush().await?;
    Ok(())
}

/// Every route. Tests use this too, so they exercise the same application.
fn routes(config: &mut web::ServiceConfig, app: web::Data<App>) {
    let headers = DefaultHeaders::new()
        .add((header::CACHE_CONTROL, "no-store"))
        .add((header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .add((header::REFERRER_POLICY, "no-referrer"))
        .add((
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'; sandbox",
        ))
        .add(("cross-origin-resource-policy", "same-origin"));

    config
        .app_data(app)
        .app_data(
            web::JsonConfig::default()
                .limit(MAX_JSON)
                .error_handler(|err, _| {
                    Failure::bad_request(format!("We couldn't read that request: {err}")).into()
                }),
        )
        .app_data(web::PathConfig::default().error_handler(|_, _| no_such_escrow().into()))
        .app_data(web::QueryConfig::default().error_handler(|err, _| {
            Failure::bad_request(format!("We couldn't read that request: {err}")).into()
        }))
        .service(
            web::scope("/api/v1")
                .wrap(from_fn(same_site_only))
                .wrap(headers)
                .route("/health", web::get().to(health))
                .route("/config", web::get().to(info))
                .configure(accounts::routes)
                .configure(identities::routes)
                .configure(escrows::routes)
                .configure(invites::routes)
                .default_service(web::to(|| async {
                    Err::<HttpResponse, _>(Failure::not_found("There is nothing here."))
                })),
        )
        .service(
            web::scope("")
                .wrap(Compress::default())
                .wrap(
                    DefaultHeaders::new()
                        .add((header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
                        .add((header::REFERRER_POLICY, "no-referrer"))
                        .add(("cross-origin-opener-policy", "same-origin")),
                )
                .route("/robots.txt", web::get().to(ui::robots))
                .route("/p/{words}", web::get().to(preview::page))
                .route("/p/{words}/{proof}", web::get().to(preview::page))
                .route("/s/{proof}", web::get().to(preview::page))
                // Links were longer at first, and people still have them.
                .route("/s/{words}/{proof}", web::get().to(preview::page))
                .route("/preview/{name}.png", web::get().to(preview::picture))
                .default_service(web::get().to(ui::serve)),
        );
}

async fn health(app: web::Data<App>) -> Result<HttpResponse, Failure> {
    app.db.ping().await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn info(app: web::Data<App>) -> web::Json<ServerInfo> {
    web::Json(app.info())
}

fn no_such_escrow() -> Failure {
    Failure::not_found(
        "There is no seal here. It may have expired, or there may be a mistake in the link or the words.",
    )
}

pub fn is_read_only(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Refuses changes asked for by other websites, including before anybody has signed in.
async fn same_site_only<B: MessageBody + 'static>(
    app: web::Data<App>,
    request: ServiceRequest,
    next: Next<B>,
) -> Result<ServiceResponse<impl MessageBody>, actix_web::Error> {
    if !is_read_only(request.method())
        && let Some(origin) = request.headers().get(header::ORIGIN)
        && !origin
            .to_str()
            .is_ok_and(|origin| is_ours(origin, &app.config.server.base_url))
    {
        let refusal = Failure::forbidden(
            ProblemCode::Forbidden,
            "That request came from a different website.",
        );
        return Ok(request.error_response(refusal).map_into_right_body());
    }
    Ok(next.call(request).await?.map_into_left_body())
}

fn is_ours(origin: &str, base: &Url) -> bool {
    let Ok(origin) = Url::parse(origin) else {
        return false;
    };
    // During development the page is served from a different port to the API.
    origin.origin() == base.origin()
        || base.domain().is_some_and(is_loopback) && origin.domain() == base.domain()
}

/// Logs what kind of request it was, but not which seal it was for or who asked.
async fn log_request<B: MessageBody + 'static>(
    request: ServiceRequest,
    next: Next<B>,
) -> Result<ServiceResponse<impl MessageBody>, actix_web::Error> {
    let started = Instant::now();
    let method = request.method().clone();
    let response = next.call(request).await?;
    let status = response.status();
    let route = response.request().match_pattern();
    let route = route.as_deref().unwrap_or("(unknown)");
    let took = started.elapsed().as_millis() as u64;
    if status.is_server_error() {
        tracing::warn!(%method, route, status = status.as_u16(), took, "A request failed.");
    } else {
        tracing::debug!(%method, route, status = status.as_u16(), took, "Answered a request.");
    }
    Ok(response)
}

/// Counts a request against its sender's allowance.
fn limit(limiter: &Limiter, app: &App, request: &HttpRequest) -> Result<(), Failure> {
    limiter
        .check(client_address(
            request,
            app.config.server.trusted_proxy_hops.unwrap_or(0),
        ))
        .map_err(Failure::too_many_requests)
}

/// The visitor's address, as seen by the outermost proxy we trust. Anything further left in the
/// header came from the visitor and could be made up.
fn client_address(request: &HttpRequest, hops: usize) -> IpAddr {
    let peer = request
        .peer_addr()
        .map_or(Ipv4Addr::UNSPECIFIED.into(), |address| address.ip());
    if hops == 0 {
        return peer;
    }
    let forwarded: Vec<&str> = request
        .headers()
        .get_all("x-forwarded-for")
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .collect();
    forwarded
        .len()
        .checked_sub(hops)
        .and_then(|index| forwarded[index].trim().parse().ok())
        .unwrap_or(peer)
}
