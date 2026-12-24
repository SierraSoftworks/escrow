//! Signing in with an identity provider, and linking it to an account.

use actix_web::http::StatusCode;
use actix_web::{HttpRequest, HttpResponse, web};
use escrow_api::{
    Identity, ProblemCode, SingleSignOnRedirect, SingleSignOnResponse, StartSingleSignOn,
};

use super::App;
use super::accounts::{account_made, describe, grant, signed_in};
use super::error::Failure;
use super::extract::{Json, SignInAllowance};
use crate::auth::oidc::{Oidc, Purpose};
use crate::auth::session::{Account, Token, sso_cookie, sso_cookie_name};
use crate::auth::too_late;
use crate::crypto;
use crate::db::accounts::{Added, Joined, NewMethod, Removed};

pub fn routes(config: &mut web::ServiceConfig) {
    config
        .route("/auth/single-sign-on/start", web::post().to(start))
        .route("/auth/single-sign-on/finish", web::post().to(finish))
        .route("/identities", web::get().to(list))
        .route("/identities/start", web::post().to(start_linking))
        .route("/identities/{id}", web::delete().to(remove));
}

async fn start(
    app: web::Data<App>,
    _: SignInAllowance,
    request: HttpRequest,
    Json(body): Json<StartSingleSignOn>,
) -> Result<HttpResponse, Failure> {
    let oidc = provider(&app)?;
    let purpose = match body.create {
        Some(body) => {
            Purpose::Create(grant(&app, &request, app.config.oidc_sign_ups(), body).await?)
        }
        None => Purpose::SignIn,
    };
    depart(&app, oidc, purpose).await
}

/// Anybody with an account may link one, whoever is allowed to join.
async fn start_linking(
    app: web::Data<App>,
    _: SignInAllowance,
    account: Account,
) -> Result<HttpResponse, Failure> {
    depart(&app, provider(&app)?, Purpose::Link(account.user.id)).await
}

async fn depart(app: &App, oidc: &Oidc, purpose: Purpose) -> Result<HttpResponse, Failure> {
    let departure = oidc.depart(purpose).await.map_err(|error| {
        tracing::error!("{}", human_errors::pretty(&error));
        Failure::new(
            StatusCode::BAD_GATEWAY,
            ProblemCode::Internal,
            format!(
                "We can't reach {} at the moment. Please try again later.",
                oidc.name()
            ),
        )
    })?;
    Ok(HttpResponse::Ok()
        .cookie_0_18(sso_cookie(&app.config.server, departure.binding))
        .json(SingleSignOnRedirect { url: departure.url }))
}

/// Finishes whatever they left for, and answers with the account they are now signed in to.
async fn finish(
    app: web::Data<App>,
    _: SignInAllowance,
    request: HttpRequest,
    account: Option<Account>,
    Json(body): Json<SingleSignOnResponse>,
) -> Result<HttpResponse, Failure> {
    let oidc = provider(&app)?;
    let server = &app.config.server;
    let binding = request
        .cookie_0_18(sso_cookie_name(server))
        .map(|cookie| cookie.value().to_owned())
        .unwrap_or_default();
    let (purpose, identity) = oidc
        .arrive(&body, &binding)
        .await
        .map_err(|error| {
            tracing::error!("{}", human_errors::pretty(&error));
            Failure::bad_request(format!(
                "Signing in with {} didn't work. Please try again.",
                oidc.name()
            ))
        })?
        .ok_or_else(|| {
            Failure::bad_request("That took too long, or was already used. Please try again.")
        })?;

    let used = sso_cookie(server, binding);
    let mut response = match purpose {
        Purpose::Link(user) => {
            let account = account
                .filter(|account| account.user.id == user)
                .ok_or_else(Failure::sign_in_required)?;
            match app.db.link_identity(user, identity).await? {
                Added::Yes => HttpResponse::Ok().json(describe(&account.user, &account.token)),
                Added::AlreadyRegistered => return Err(taken(oidc)),
            }
        }
        Purpose::SignIn | Purpose::Create(_) => {
            let token = Token::new()?;
            let known = app
                .db
                .sign_in_with_identity(identity.clone(), token.session())
                .await?;
            match purpose {
                _ if known => {}
                Purpose::Create(grant) => {
                    let method = NewMethod::Identity(identity);
                    match app
                        .db
                        .create_user(grant, crypto::random()?, method, token.session())
                        .await?
                    {
                        Joined::Yes => account_made(&app, grant),
                        Joined::AlreadyRegistered => return Err(taken(oidc)),
                        Joined::TooLate => return Err(too_late(grant)),
                    }
                }
                _ => {
                    return Err(Failure::not_found(format!(
                        "No account here uses that {name} sign-in yet. If you have an account, sign in with your passkey, then add {name} under “Ways to sign in”. If you're new, make an account first.",
                        name = oidc.name()
                    )));
                }
            }
            signed_in(&app, token).await?
        }
    };
    if let Err(error) = response.add_removal_cookie_0_18(&used) {
        tracing::debug!(%error, "A cookie could not be removed.");
    }
    Ok(response)
}

async fn list(app: web::Data<App>, account: Account) -> Result<web::Json<Vec<Identity>>, Failure> {
    let issuer = app.issuer();
    let rows = app.db.identities(account.user.id).await?;
    Ok(web::Json(
        rows.into_iter()
            .map(|row| Identity {
                id: row.id,
                created_at: row.created_at,
                last_used_at: row.last_used_at,
                usable: Some(row.issuer) == issuer,
            })
            .collect(),
    ))
}

/// Removing one also ends every session it started.
async fn remove(
    app: web::Data<App>,
    account: Account,
    id: web::Path<i64>,
) -> Result<HttpResponse, Failure> {
    match app
        .db
        .remove_identity(account.user.id, *id, app.issuer())
        .await?
    {
        Removed::Yes => Ok(HttpResponse::NoContent().finish()),
        Removed::NotFound => Err(Failure::not_found("That has already been removed.")),
        Removed::LastOne => Err(Failure::conflict(
            ProblemCode::WrongState,
            "This is the only way to sign in to your account, and without it nobody ever could again. Add a passkey first.",
        )),
    }
}

fn provider(app: &App) -> Result<&Oidc, Failure> {
    app.oidc
        .as_ref()
        .ok_or_else(|| Failure::not_found("This site doesn't have single sign-on."))
}

fn taken(oidc: &Oidc) -> Failure {
    Failure::conflict(
        ProblemCode::WrongState,
        format!(
            "That {} sign-in already belongs to a different account here.",
            oidc.name()
        ),
    )
}
