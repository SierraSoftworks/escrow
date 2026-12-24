//! Signing in, and looking after passkeys.

use actix_web::{HttpRequest, HttpResponse, web};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{
    Me, Passkey, PasskeyChallenge, PasskeyResponse, ProblemCode, SignUps, StartRegistration,
};

use super::error::Failure;
use super::extract::{Json, SignInAllowance};
use super::{App, invites, limit};
use crate::auth::session::{Account, Token, ended_cookie};
use crate::auth::{bad_invite, sign_ups_closed};
use crate::db::accounts::{Grant, Removed, User};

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
    request: HttpRequest,
    Json(body): Json<StartRegistration>,
) -> Result<web::Json<PasskeyChallenge>, Failure> {
    let grant = grant(&app, &request, app.config.accounts.sign_ups, body).await?;
    Ok(web::Json(app.passkeys.start_account(grant)?))
}

/// Decides whether somebody may make an account. `sign_ups` is the rule for the way they want to
/// sign in to it.
pub async fn grant(
    app: &App,
    request: &HttpRequest,
    sign_ups: SignUps,
    body: StartRegistration,
) -> Result<Grant, Failure> {
    Ok(if app.setup.required() {
        // Nobody else can join until the administrator has.
        if !body
            .setup_token
            .is_some_and(|token| app.setup.accepts(&token))
        {
            return Err(Failure::forbidden(
                ProblemCode::Forbidden,
                "That isn't the setup code. Copy it again from the file called “setup-token” in the server's data folder.",
            ));
        }
        Grant::First
    } else if sign_ups == SignUps::Closed || body.setup_token.is_some() {
        return Err(sign_ups_closed());
    } else if let Some(token) = body.invite {
        // Checked again when it is used, but this saves making a passkey for nothing.
        let hash = invites::hash(&token);
        if !app.db.can_join(hash).await? {
            return Err(bad_invite());
        }
        Grant::Invite(hash)
    } else if sign_ups == SignUps::Open {
        limit(&app.sign_up_limit, app, request)?;
        Grant::Open
    } else {
        return Err(Failure::forbidden(
            ProblemCode::Forbidden,
            "You need an invite to make an account here.",
        ));
    })
}

async fn finish_registration(
    app: web::Data<App>,
    _: SignInAllowance,
    Json(body): Json<PasskeyResponse>,
) -> Result<HttpResponse, Failure> {
    let token = Token::new()?;
    let grant = app
        .passkeys
        .finish_account(&app.db, &body, token.session())
        .await?;
    account_made(&app, grant);
    signed_in(&app, token).await
}

pub fn account_made(app: &App, grant: Grant) {
    if matches!(grant, Grant::First) {
        app.setup.finish();
        tracing::info!("The first account was made.");
    }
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
        .cookie_0_18(ended_cookie(&app.config.server))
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
    match app
        .db
        .remove_passkey(account.user.id, id, app.issuer())
        .await?
    {
        Removed::Yes => Ok(HttpResponse::NoContent().finish()),
        Removed::NotFound => Err(Failure::not_found("You don't have that passkey.")),
        Removed::LastOne => Err(Failure::conflict(
            ProblemCode::WrongState,
            "This is the only way to sign in to your account, and without it nobody ever could again. Add another one first.",
        )),
    }
}

pub async fn signed_in(app: &App, token: Token) -> Result<HttpResponse, Failure> {
    let user = app
        .db
        .session_user(token.hash())
        .await?
        .ok_or_else(Failure::sign_in_required)?;
    let me = describe(&user, &token);
    Ok(HttpResponse::Ok()
        .cookie_0_18(token.cookie(&app.config.server))
        .json(me))
}

pub fn describe(user: &User, token: &Token) -> Me {
    Me {
        created_at: user.created_at,
        admin: user.admin,
        csrf_token: token.csrf(),
    }
}
