//! Inviting people, which only an administrator can do.

use actix_web::{HttpResponse, web};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use escrow_api::{Invite, NewInvite, ProblemCode, SignUps};
use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};

use super::App;
use super::error::Failure;
use crate::auth::session::Account;
use crate::crypto;
use crate::db::accounts::TokenHash;
use crate::db::invites::InviteRow;

const LIFETIME_DAYS: i64 = 7;

pub fn routes(config: &mut web::ServiceConfig) {
    config
        .route("/invites", web::get().to(list))
        .route("/invites", web::post().to(create))
        .route("/invites/{id}", web::delete().to(remove));
}

async fn list(app: web::Data<App>, account: Account) -> Result<web::Json<Vec<Invite>>, Failure> {
    admin_only(&account)?;
    let rows = app.db.invites().await?;
    Ok(web::Json(rows.into_iter().map(describe).collect()))
}

async fn create(app: web::Data<App>, account: Account) -> Result<HttpResponse, Failure> {
    admin_only(&account)?;
    if app.config.accounts.sign_ups == SignUps::Closed
        && app.config.oidc_sign_ups() == SignUps::Closed
    {
        return Err(Failure::conflict(
            ProblemCode::WrongState,
            "Sign-ups are closed on this server, so an invite wouldn't work.",
        ));
    }
    let token = URL_SAFE_NO_PAD.encode(crypto::random::<16>()?);
    let expires_at = Timestamp::now() + SignedDuration::from_hours(LIFETIME_DAYS * 24);
    let row = app.db.create_invite(hash(&token), expires_at).await?;
    let row = row.ok_or_else(|| {
        Failure::conflict(
            ProblemCode::OverLimit,
            "There are too many invites already. Cancel some, or wait for them to expire.",
        )
    })?;
    Ok(HttpResponse::Created().json(NewInvite {
        invite: describe(row),
        token,
    }))
}

async fn remove(
    app: web::Data<App>,
    account: Account,
    id: web::Path<i64>,
) -> Result<HttpResponse, Failure> {
    admin_only(&account)?;
    if app.db.remove_invite(*id).await? {
        Ok(HttpResponse::NoContent().finish())
    } else {
        Err(Failure::not_found("That invite has already gone."))
    }
}

pub fn hash(token: &str) -> TokenHash {
    Sha256::digest(token.trim()).into()
}

fn admin_only(account: &Account) -> Result<(), Failure> {
    if account.user.admin {
        return Ok(());
    }
    Err(Failure::forbidden(
        ProblemCode::Forbidden,
        "Only an administrator can invite people.",
    ))
}

fn describe(row: InviteRow) -> Invite {
    Invite {
        id: row.id,
        used: row.used,
        created_at: row.created_at,
        expires_at: row.expires_at,
    }
}
