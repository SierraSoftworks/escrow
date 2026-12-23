//! Signing in, and looking after passkeys.

use actix_web::{HttpResponse, web};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{Me, Passkey, PasskeyChallenge, PasskeyResponse, ProblemCode, StartRegistration};

use super::App;
use super::error::Failure;
use super::extract::{Json, SignInAllowance};
use crate::auth::session::{Account, Token, ended_cookie};
use crate::db::accounts::{Removed, User};

pub fn routes(config: &mut web::ServiceConfig) {
    config
        .route("/auth/register/start", web::post().to(start_registration))
        .route("/auth/register/finish", web::post().to(finish_registration))
        .route("/auth/sign-in/start", web::post().to(start_sign_in))
        .route("/auth/sign-in/finish", web::post().to(finish_sign_in))
        .route("/auth/sign-out", web::post().to(sign_out))
        .route("/me", web::get().to(me))
        .route("/passkeys", web::get().to(passkeys))
        .route("/passkeys/start", web::post().to(start_adding))
        .route("/passkeys/finish", web::post().to(finish_adding))
        .route("/passkeys/{id}", web::delete().to(remove_passkey));
}

async fn start_registration(
    app: web::Data<App>,
    _: SignInAllowance,
    Json(body): Json<StartRegistration>,
) -> Result<web::Json<PasskeyChallenge>, Failure> {
    if !app.setup.required() {
        return Err(sign_ups_closed());
    }
    if !app.setup.accepts(&body.setup_token) {
        return Err(Failure::forbidden(
            ProblemCode::Forbidden,
            "That isn't the setup token. It is in the 'setup-token' file in the server's data folder.",
        ));
    }
    Ok(web::Json(app.passkeys.start_first_account()?))
}

async fn finish_registration(
    app: web::Data<App>,
    _: SignInAllowance,
    Json(body): Json<PasskeyResponse>,
) -> Result<HttpResponse, Failure> {
    let token = Token::new()?;
    let created = app
        .passkeys
        .finish_first_account(&app.db, &body, token.session())
        .await?;
    if !created {
        return Err(sign_ups_closed());
    }
    app.setup.finish();
    tracing::info!("The first account was made.");
    signed_in(&app, token).await
}

async fn start_sign_in(
    app: web::Data<App>,
    _: SignInAllowance,
) -> Result<web::Json<PasskeyChallenge>, Failure> {
    Ok(web::Json(app.passkeys.start_sign_in()?))
}

async fn finish_sign_in(
    app: web::Data<App>,
    _: SignInAllowance,
    Json(body): Json<PasskeyResponse>,
) -> Result<HttpResponse, Failure> {
    let token = Token::new()?;
    app.passkeys
        .finish_sign_in(&app.db, &body, token.session())
        .await?;
    signed_in(&app, token).await
}

async fn sign_out(app: web::Data<App>, account: Account) -> Result<HttpResponse, Failure> {
    app.db.end_session(account.token.hash()).await?;
    Ok(HttpResponse::NoContent()
        .cookie(ended_cookie(&app.config.server))
        .finish())
}

async fn me(account: Account) -> web::Json<Me> {
    web::Json(describe(&account.user, &account.token))
}

async fn passkeys(
    app: web::Data<App>,
    account: Account,
) -> Result<web::Json<Vec<Passkey>>, Failure> {
    let rows = app.db.passkeys(account.user.id).await?;
    Ok(web::Json(
        rows.into_iter()
            .map(|row| Passkey {
                id: URL_SAFE_NO_PAD.encode(row.credential_id),
                created_at: row.created_at,
                last_used_at: row.last_used_at,
                synced: row.backup_state,
            })
            .collect(),
    ))
}

async fn start_adding(
    app: web::Data<App>,
    account: Account,
) -> Result<web::Json<PasskeyChallenge>, Failure> {
    let challenge = app.passkeys.start_adding(&app.db, &account.user).await?;
    Ok(web::Json(challenge))
}

async fn finish_adding(
    app: web::Data<App>,
    account: Account,
    Json(body): Json<PasskeyResponse>,
) -> Result<HttpResponse, Failure> {
    app.passkeys
        .finish_adding(&app.db, &account.user, &body)
        .await?;
    Ok(HttpResponse::NoContent().finish())
}

/// Removing a passkey also ends every session it started, in case the device was lost.
async fn remove_passkey(
    app: web::Data<App>,
    account: Account,
    id: web::Path<String>,
) -> Result<HttpResponse, Failure> {
    let id = URL_SAFE_NO_PAD.decode(&*id).unwrap_or_default();
    match app.db.remove_passkey(account.user.id, id).await? {
        Removed::Yes => Ok(HttpResponse::NoContent().finish()),
        Removed::NotFound => Err(Failure::not_found("You don't have that passkey.")),
        Removed::LastOne => Err(Failure::conflict(
            ProblemCode::WrongState,
            "This is your only passkey, and without it nobody could ever sign in to this account again. Add another one first.",
        )),
    }
}

async fn signed_in(app: &App, token: Token) -> Result<HttpResponse, Failure> {
    let user = app
        .db
        .session_user(token.hash())
        .await?
        .ok_or_else(Failure::sign_in_required)?;
    let me = describe(&user, &token);
    Ok(HttpResponse::Ok()
        .cookie(token.cookie(&app.config.server))
        .json(me))
}

fn describe(user: &User, token: &Token) -> Me {
    Me {
        created_at: user.created_at,
        admin: user.admin,
        csrf_token: token.csrf(),
    }
}

fn sign_ups_closed() -> Failure {
    Failure::forbidden(
        ProblemCode::Forbidden,
        "This server isn't accepting new accounts.",
    )
}
