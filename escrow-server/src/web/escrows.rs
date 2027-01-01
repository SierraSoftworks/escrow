//! Sealing, releasing and reading escrows.
//!
//! Nothing here answers "does this match?" about an escrow that is still sealed. Whoever asked
//! could guess until the answer was yes, and the secret salt would have protected nothing. The
//! exception is a seal whose author chose to have no salt, which anybody can check for themselves.

use actix_web::http::StatusCode;
use actix_web::http::header::{
    self, Charset, ContentDisposition, DispositionParam, DispositionType, ExtendedValue,
};
use actix_web::{HttpRequest, HttpResponse, web};
use escrow_api::{
    Custody, Escrow, EscrowPage, Expiry, MAX_LABEL_CHARS, MIN_KEEP_DAYS, NewEscrow, Opening,
    Original, ProblemCode, Release, State,
};
use escrow_proof::{Proof, Salt, Words};
use futures_util::stream;
use human_errors::{Error, ResultExt, system};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use super::error::Failure;
use super::submission::{Submission, is_deceptive};
use super::{App, MAX_JSON, limit, no_such_escrow};
use crate::auth::session::{Account, Visitor};
use crate::crypto::content::{ContentKey, ContentOpener, segments_for};
use crate::crypto::{KeyId, Sealed, SecretContext, SecretStore};
use crate::db::accounts::{User, UserId};
use crate::db::escrows::{
    Ending, NewSecrets, NewStoredEscrow, Reached, Registered, StoredEscrow, Wanted,
};

const PAGE: usize = 50;

/// For a clock that is a little behind ours, and for the time a request takes to get here.
const EARLIEST_LEEWAY: SignedDuration = SignedDuration::from_mins(10);

/// For the last allowed day to count in full, wherever in the world it is chosen.
const LATEST_LEEWAY: SignedDuration = SignedDuration::from_hours(24);

pub fn routes(config: &mut web::ServiceConfig) {
    config
        .route("/escrows", web::get().to(mine))
        .route("/escrows", web::post().to(seal))
        .route("/words/{words}", web::get().to(by_words))
        .route("/escrows/{proof}", web::get().to(by_proof))
        .route("/escrows/{proof}/opening", web::get().to(opening))
        .route("/escrows/{proof}/content", web::get().to(content))
        .route("/escrows/{proof}/release", web::post().to(release))
        .route("/escrows/{proof}/withdraw", web::post().to(withdraw))
        .route("/escrows/{proof}/erase", web::post().to(erase))
        .route("/escrows/{proof}/expiry", web::post().to(expiry));
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    /// True for those that are still sealed, and false for the rest.
    sealed: Option<bool>,
    before: Option<Proof>,
}

async fn mine(
    app: web::Data<App>,
    account: Account,
    query: web::Query<PageQuery>,
) -> Result<web::Json<EscrowPage>, Failure> {
    let wanted = query.sealed.map(|sealed| {
        if sealed {
            Wanted::Sealed
        } else {
            Wanted::Finished
        }
    });
    let mut rows = app
        .db
        .escrows_of(account.user.id, wanted, query.before, PAGE + 1)
        .await?
        .ok_or_else(|| {
            Failure::bad_request("Some of these have expired. Reload the page to see the rest.")
        })?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    let mut escrows = Vec::with_capacity(rows.len());
    for row in &rows {
        escrows.push(describe(&app, row, Some(&account.user)).await?);
    }
    Ok(web::Json(EscrowPage {
        next: rows.last().filter(|_| more).map(|row| row.proof),
        escrows,
    }))
}

async fn seal(
    app: web::Data<App>,
    account: Account,
    request: HttpRequest,
    payload: web::Payload,
) -> Result<HttpResponse, Failure> {
    let mut submission = Submission::<NewEscrow>::read(&request, payload).await?;
    let NewEscrow {
        proof,
        label,
        custody,
        guessable,
        expires_at,
        salt,
        original,
    } = submission.details.clone();
    let label = valid_label(&label)?;
    let expires_at = match expires_at {
        Some(chosen) => valid_expiry(&app, chosen)?,
        None => Timestamp::now() + days(app.info().default_keep_days()),
    };

    let salt = match (guessable, custody, salt) {
        (true, Custody::Salt, _) | (true, _, Some(_)) => {
            return Err(Failure::bad_request(
                "You chose not to prevent guessing, so there is no salt to send or keep.",
            ));
        }
        (true, Custody::Held, None) => Some(Salt::NONE),
        (true, Custody::None, None) => None,
        (false, _, salt) => {
            refuse_no_salt(salt.as_ref())?;
            salt
        }
    };

    let secrets = match (custody, salt, original) {
        (Custody::Held, Some(salt), Some(original)) => {
            // Checked again when it is stored, but this saves a long upload that can't succeed.
            if app.db.escrow(proof).await?.is_some() {
                return Err(already_sealed(guessable));
            }
            check_room(&app, &account, &request).await?;
            let (store, key) = new_key(&app)?;
            let sealed = submission
                .seal_original(&app, &store, &proof, &salt, original)
                .await?;
            NewSecrets {
                key: Some(key),
                salt: Some(seal_salt(&store, &proof, &salt)?),
                original: Some(sealed),
            }
        }
        (Custody::Salt, Some(salt), None) => {
            submission.expect_no_original().await?;
            let (store, key) = new_key(&app)?;
            NewSecrets {
                key: Some(key),
                salt: Some(seal_salt(&store, &proof, &salt)?),
                original: None,
            }
        }
        (Custody::None, None, None) => {
            submission.expect_no_original().await?;
            NewSecrets::default()
        }
        (Custody::Held, ..) => {
            return Err(Failure::bad_request(
                "To keep the original, the server needs both the original and the salt.",
            ));
        }
        (Custody::Salt, ..) => {
            return Err(Failure::bad_request(
                "To keep the salt, the server needs the salt and nothing else.",
            ));
        }
        (Custody::None, ..) => {
            return Err(Failure::bad_request(
                "You chose to keep everything yourself, but the request included a secret. Nothing was stored.",
            ));
        }
    };

    let registered = app
        .db
        .register(
            NewStoredEscrow {
                proof,
                user_id: account.user.id,
                label,
                custody,
                guessable,
                expires_at,
                secrets,
            },
            app.config.limits,
        )
        .await?;
    match registered {
        Registered::Yes(row) => {
            Ok(HttpResponse::Created().json(describe(&app, &row, Some(&account.user)).await?))
        }
        Registered::AlreadySealed => Err(already_sealed(guessable)),
        Registered::OverLimit(reached) => Err(over_limit(reached)),
        Registered::WordsTaken => Err(Failure::conflict(
            ProblemCode::WordsTaken,
            if guessable {
                "By a rare coincidence, another seal has the same six words. Prevent guessing to get different ones."
            } else {
                "By a rare coincidence, another seal has the same six words. Seal it again to get different ones."
            },
        )),
    }
}

async fn by_words(
    app: web::Data<App>,
    visitor: Visitor,
    request: HttpRequest,
    words: web::Path<String>,
) -> Result<web::Json<Escrow>, Failure> {
    limit(&app.lookup_limit, &app, &request)?;
    let words: Words = words
        .parse()
        .map_err(|err| Failure::bad_request(format!("{err}")))?;
    let row = app.db.escrow_by_words(words).await?;
    let row = row.ok_or_else(no_such_escrow)?;
    Ok(web::Json(describe(&app, &row, visitor.0.as_ref()).await?))
}

async fn by_proof(
    app: web::Data<App>,
    visitor: Visitor,
    request: HttpRequest,
    proof: web::Path<Proof>,
) -> Result<web::Json<Escrow>, Failure> {
    limit(&app.lookup_limit, &app, &request)?;
    let row = find(&app, *proof).await?;
    Ok(web::Json(describe(&app, &row, visitor.0.as_ref()).await?))
}

/// Gives the author back what they left with the server, whatever state the escrow is in.
///
/// This is separate from the public record so that a sealed salt can never end up in it.
async fn opening(
    app: web::Data<App>,
    account: Account,
    proof: web::Path<Proof>,
) -> Result<web::Json<Opening>, Failure> {
    let row = find_own(&app, *proof, &account).await?;
    let opening = open(&app, &row).await?;
    opening.map(web::Json).ok_or_else(nothing_here)
}

/// The original, to its author at any time and to everybody once it is released.
async fn content(
    app: web::Data<App>,
    visitor: Visitor,
    request: HttpRequest,
    proof: web::Path<Proof>,
) -> Result<HttpResponse, Failure> {
    limit(&app.lookup_limit, &app, &request)?;
    let row = find(&app, *proof).await?;
    if row.state != State::Released && !is_owner(&row, visitor.0.as_ref()) {
        return Err(nothing_here());
    }
    let stored = row.original.as_ref().ok_or_else(nothing_here)?;
    let store = store_of(&app, &row).await?.ok_or_else(nothing_here)?;
    let details = open_details(&store, &row.proof, &stored.details)?;
    let key = store.open(&stored.key, SecretContext::ContentKey(&row.proof))?;
    let key = ContentKey::new(key.as_slice().try_into().wrap_system_err(
        "A stored content key is the wrong length.",
        &["The database may be damaged. Restore it from a backup."],
    )?);

    let opener = ContentOpener::new(&key, details.size);
    let segments = segments_for(details.size);
    let (db, proof) = (app.db.clone(), row.proof);
    let body = stream::try_unfold((opener, 0), move |(mut opener, seq)| {
        let db = db.clone();
        async move {
            if seq == segments {
                return Ok::<_, StreamFailed>(None);
            }
            let segment = db.segment(proof, seq).await?.ok_or_else(|| {
                system(
                    "An original was withdrawn or expired while it was being sent.",
                    &[],
                )
            })?;
            let opened = opener.open(&segment)?;
            Ok(Some((web::Bytes::from(opened), (opener, seq + 1))))
        }
    });

    // Always a download, whatever it is: somebody else's page must never run as ours.
    Ok(HttpResponse::Ok()
        .insert_header(header::ContentType::octet_stream())
        .insert_header(attachment(details.name))
        .no_chunking(details.size)
        .streaming(body))
}

async fn release(
    app: web::Data<App>,
    account: Account,
    request: HttpRequest,
    payload: web::Payload,
    proof: web::Path<Proof>,
) -> Result<web::Json<Escrow>, Failure> {
    let row = find_own(&app, *proof, &account).await?;
    if row.state != State::Sealed {
        return Err(wrong_state(row.state));
    }
    let mut submission = Submission::<Release>::read(&request, payload).await?;
    let Release { salt, original } = submission.details.clone();
    let proof = row.proof;

    if row.guessable && salt.is_some() {
        return Err(Failure::bad_request("This was sealed without a salt."));
    }
    refuse_no_salt(salt.as_ref())?;
    let salt = match &row.salt {
        None if row.guessable => Some(Salt::NONE),
        _ => salt,
    };

    let mut secrets = NewSecrets::default();
    let store = match store_of(&app, &row).await? {
        Some(store) => store,
        // It expired while the request was arriving, and its key has been destroyed.
        None if app.db.escrow(proof).await?.is_none() => return Err(no_such_escrow()),
        None => {
            let (store, key) = new_key(&app)?;
            secrets.key = Some(key);
            store
        }
    };
    let salt = match (&row.salt, salt) {
        (Some(_), Some(_)) => {
            return Err(Failure::bad_request("The server already has the salt."));
        }
        (Some(sealed), None) => open_salt(&store, &proof, sealed)?,
        (None, Some(salt)) => {
            secrets.salt = Some(seal_salt(&store, &proof, &salt)?);
            salt
        }
        (None, None) => {
            return Err(Failure::bad_request(
                "The server doesn't have the salt, so it can't open this without your key file.",
            ));
        }
    };
    match original {
        Some(_) if row.original.is_some() => {
            return Err(Failure::bad_request("The server already has the original."));
        }
        Some(original) => {
            check_room(&app, &account, &request).await?;
            let sealed = submission
                .seal_original(&app, &store, &proof, &salt, original)
                .await?;
            secrets.original = Some(sealed);
        }
        None => submission.expect_no_original().await?,
    }

    let released = app
        .db
        .release(proof, account.user.id, secrets, app.config.limits)
        .await?
        .map_err(over_limit)?;
    finish(&app, proof, &account, released).await
}

async fn withdraw(
    app: web::Data<App>,
    account: Account,
    proof: web::Path<Proof>,
) -> Result<web::Json<Escrow>, Failure> {
    end(&app, account, *proof, Ending::Withdraw).await
}

async fn erase(
    app: web::Data<App>,
    account: Account,
    proof: web::Path<Proof>,
) -> Result<web::Json<Escrow>, Failure> {
    end(&app, account, *proof, Ending::Erase).await
}

/// Changes when it will be forgotten.
async fn expiry(
    app: web::Data<App>,
    account: Account,
    proof: web::Path<Proof>,
    chosen: web::Json<Expiry>,
) -> Result<web::Json<Escrow>, Failure> {
    find_own(&app, *proof, &account).await?;
    let expires_at = valid_expiry(&app, chosen.expires_at)?;
    let changed = app
        .db
        .set_expiry(*proof, account.user.id, expires_at)
        .await?;
    // It was there a moment ago, so it has only just expired.
    let row = changed.ok_or_else(no_such_escrow)?;
    Ok(web::Json(describe(&app, &row, Some(&account.user)).await?))
}

async fn end(
    app: &App,
    account: Account,
    proof: Proof,
    ending: Ending,
) -> Result<web::Json<Escrow>, Failure> {
    find_own(app, proof, &account).await?;
    let ended = app.db.end(proof, account.user.id, ending).await?;
    if ended.is_some() {
        // This is what makes it unreadable, so don't claim success without it.
        app.db.destroy_ended_keys().await?;
        // The rest is only tidiness.
        app.db.flush().await?;
    }
    finish(app, proof, &account, ended).await
}

/// Describes the result of a change, or explains why it could no longer be made.
async fn finish(
    app: &App,
    proof: Proof,
    account: &Account,
    changed: Option<StoredEscrow>,
) -> Result<web::Json<Escrow>, Failure> {
    match changed {
        Some(row) => Ok(web::Json(describe(app, &row, Some(&account.user)).await?)),
        None => Err(wrong_state(find(app, proof).await?.state)),
    }
}

async fn find(app: &App, proof: Proof) -> Result<StoredEscrow, Failure> {
    app.db.escrow(proof).await?.ok_or_else(no_such_escrow)
}

async fn find_own(app: &App, proof: Proof, account: &Account) -> Result<StoredEscrow, Failure> {
    let row = find(app, proof).await?;
    if is_owner(&row, Some(&account.user)) {
        Ok(row)
    } else {
        Err(Failure::forbidden(
            ProblemCode::Forbidden,
            "Only the account that sealed this can do that.",
        ))
    }
}

fn is_owner(row: &StoredEscrow, user: Option<&User>) -> bool {
    let user: Option<UserId> = user.map(|user| user.id);
    user.is_some() && row.user_id == user
}

/// The public record. Its secrets are included only once they are public.
async fn describe(app: &App, row: &StoredEscrow, viewer: Option<&User>) -> Result<Escrow, Error> {
    Ok(Escrow {
        proof: row.proof,
        label: row.label.clone(),
        custody: row.custody,
        guessable: row.guessable,
        anonymous: row.user_id.is_none(),
        state: row.state,
        created_at: row.created_at,
        released_at: row.released_at,
        ended_at: row.ended_at,
        expires_at: row.expires_at,
        opening: match row.state {
            State::Released => open(app, row).await?,
            State::Sealed | State::Withdrawn | State::Erased => None,
        },
        mine: is_owner(row, viewer),
    })
}

async fn open(app: &App, row: &StoredEscrow) -> Result<Option<Opening>, Error> {
    let (Some(salt), Some(store)) = (&row.salt, store_of(app, row).await?) else {
        return Ok(None);
    };
    Ok(Some(Opening {
        salt: open_salt(&store, &row.proof, salt)?,
        original: row
            .original
            .as_ref()
            .map(|original| open_details(&store, &row.proof, &original.details))
            .transpose()?,
    }))
}

/// Makes the key to an escrow that doesn't have one yet.
fn new_key(app: &App) -> Result<(SecretStore, (KeyId, Sealed)), Error> {
    let id = crate::crypto::random()?;
    let (store, sealed) = app.secrets.new_escrow_key(&id)?;
    Ok((store, (id, sealed)))
}

/// Opens an escrow's secrets. There is nothing to open if the server never had any, or if they
/// were destroyed after `row` was read.
async fn store_of(app: &App, row: &StoredEscrow) -> Result<Option<SecretStore>, Error> {
    let Some(id) = row.key_id else {
        return Ok(None);
    };
    let sealed = app.db.escrow_key(id).await?;
    sealed
        .map(|sealed| app.secrets.open_escrow_key(&id, &sealed))
        .transpose()
}

fn seal_salt(store: &SecretStore, proof: &Proof, salt: &Salt) -> Result<Sealed, Error> {
    store.seal(salt.expose(), SecretContext::Salt(proof))
}

fn open_salt(store: &SecretStore, proof: &Proof, sealed: &Sealed) -> Result<Salt, Error> {
    let salt = store.open(sealed, SecretContext::Salt(proof))?;
    salt.as_slice()
        .try_into()
        .map(Salt::from_bytes)
        .wrap_system_err(
            "A stored salt is the wrong length.",
            &["The database may be damaged. Restore it from a backup."],
        )
}

fn open_details(store: &SecretStore, proof: &Proof, sealed: &Sealed) -> Result<Original, Error> {
    let details = store.open(sealed, SecretContext::Original(proof))?;
    serde_json::from_slice(&details).wrap_system_err(
        "An original's details could not be read.",
        &["It may have been stored by a newer version of Escrow."],
    )
}

fn valid_label(label: &str) -> Result<String, Failure> {
    let label = label.trim();
    if label.is_empty() {
        return Err(Failure::bad_request("Give it a title."));
    }
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(Failure::bad_request(format!(
            "The title can be up to {MAX_LABEL_CHARS} characters long."
        )));
    }
    if label.chars().any(is_deceptive) {
        return Err(Failure::bad_request(
            "The title can only be one line of ordinary text.",
        ));
    }
    Ok(label.to_owned())
}

/// Checks when somebody wants an escrow to expire.
fn valid_expiry(app: &App, chosen: Timestamp) -> Result<Timestamp, Failure> {
    let now = Timestamp::now();
    if chosen < now + days(MIN_KEEP_DAYS) - EARLIEST_LEEWAY {
        return Err(Failure::bad_request(
            "A seal has to be kept for at least a day. Choose a later date.",
        ));
    }
    let longest = app.config.limits.max_keep_days;
    if chosen > now + days(longest) + LATEST_LEEWAY {
        return Err(Failure::bad_request(format!(
            "This server keeps seals for up to {longest} {}. Choose an earlier date.",
            if longest == 1 { "day" } else { "days" }
        )));
    }
    Ok(chosen)
}

fn days(count: u32) -> SignedDuration {
    SignedDuration::from_hours(24 * i64::from(count))
}

fn attachment(name: Option<String>) -> ContentDisposition {
    ContentDisposition {
        disposition: DispositionType::Attachment,
        parameters: vec![DispositionParam::FilenameExt(ExtendedValue {
            charset: Charset::Ext("UTF-8".into()),
            language_tag: None,
            value: name.unwrap_or_else(|| "message.txt".into()).into_bytes(),
        })],
    }
}

/// Turns away an upload that says it is too large for what is left, before it is sent.
async fn check_room(app: &App, account: &Account, request: &HttpRequest) -> Result<(), Failure> {
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        // What surrounds the original doesn't count.
        .map_or(1, |length| length.saturating_sub(MAX_JSON as u64).max(1));
    let limits = app.config.limits;
    let user = account.user.id;
    match app.db.storage_reached(user, declared, limits).await? {
        Some(reached) => Err(over_limit(reached)),
        None => Ok(()),
    }
}

fn over_limit(reached: Reached) -> Failure {
    let message = match reached {
        Reached::AccountStorage => {
            "Your account doesn't have enough space left to keep this. Delete the original of an older seal, or keep this one yourself."
        }
        Reached::TotalStorage => {
            "This server doesn't have enough space left to keep this. You can still seal it if you keep the original yourself."
        }
        Reached::SealsPerDay => {
            "You've made as many seals as you can in one day. Please try again tomorrow."
        }
    };
    Failure::conflict(ProblemCode::OverLimit, message)
}

fn already_sealed(guessable: bool) -> Failure {
    Failure::conflict(
        ProblemCode::AlreadySealed,
        if guessable {
            // Without a salt, everybody who seals the same thing gets the same proof.
            "Exactly this has already been sealed here. Prevent guessing, or add something of your own, such as today's date."
        } else {
            "This has already been sealed here."
        },
    )
}

/// Refuses a salt that protects nothing, on a seal that is supposed to be protected.
fn refuse_no_salt(salt: Option<&Salt>) -> Result<(), Failure> {
    if salt.is_some_and(Salt::is_none) {
        return Err(Failure::bad_request(
            "That salt is all zeros, so people could guess what was sealed. Use a random one.",
        ));
    }
    Ok(())
}

fn nothing_here() -> Failure {
    Failure::not_found(
        "There is nothing to show. The server may never have had it, or it may not have been released.",
    )
}

fn wrong_state(state: State) -> Failure {
    Failure::new(
        StatusCode::CONFLICT,
        ProblemCode::WrongState,
        match state {
            State::Sealed => "This is still sealed.",
            State::Released => "This has already been released.",
            State::Withdrawn => "This has been withdrawn, so its contents are gone.",
            State::Erased => "This has been erased, so its contents are gone.",
        },
    )
}

/// Ends a download part way. The visitor sees it fail, because it is shorter than promised.
#[derive(Debug)]
struct StreamFailed(Error);

impl From<Error> for StreamFailed {
    fn from(error: Error) -> Self {
        tracing::error!("{}", human_errors::pretty(&error));
        Self(error)
    }
}

impl std::fmt::Display for StreamFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for StreamFailed {}
