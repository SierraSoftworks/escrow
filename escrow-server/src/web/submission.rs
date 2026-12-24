//! Requests that may carry an original.
//!
//! One with no original is plain JSON. One with an original is `multipart/form-data`: the same
//! JSON in a part called `details`, then the exact bytes in a part called `original`. The JSON
//! comes first so that the salt is known before the bytes arrive, and they can be checked and
//! encrypted as they go by.

use std::time::Duration;

use actix_multipart::{Field, Multipart};
use actix_web::http::header;
use actix_web::{HttpRequest, web};
use escrow_api::{
    DETAILS_PART, MAX_NAME_CHARS, NewOriginal, ORIGINAL_PART, Original, OriginalKind, ProblemCode,
};
use escrow_proof::{Proof, Prover, Salt};
use futures_util::TryStreamExt;
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use super::error::Failure;
use super::{App, MAX_JSON};
use crate::crypto::content::ContentSealer;
use crate::crypto::{SecretContext, SecretStore};
use crate::db::escrows::StoredOriginal;

/// Slow enough for a poor connection, but not for somebody holding up the queue on purpose.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Nobody needs longer to send a few kilobytes.
const DETAILS_TIMEOUT: Duration = Duration::from_secs(15);

/// A request whose details have been read, and whose original (if any) has not.
pub struct Submission<T> {
    pub details: T,
    rest: Option<Multipart>,
}

/// An original that matched its proof, encrypted and ready to store.
pub type SealedOriginal = (StoredOriginal, Vec<Vec<u8>>);

impl<T: DeserializeOwned> Submission<T> {
    pub async fn read(request: &HttpRequest, payload: web::Payload) -> Result<Self, Failure> {
        tokio::time::timeout(DETAILS_TIMEOUT, Self::read_details(request, payload))
            .await
            .map_err(|_| Failure::bad_request("The request took too long to arrive."))?
    }

    async fn read_details(request: &HttpRequest, payload: web::Payload) -> Result<Self, Failure> {
        let multipart = request
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|value| value.as_bytes().starts_with(b"multipart/"));

        let (body, rest) = if multipart {
            let mut parts = Multipart::new(request.headers(), payload);
            let mut details = part(&mut parts, DETAILS_PART).await?.ok_or_else(|| {
                Failure::bad_request(format!("The first part must be '{DETAILS_PART}'."))
            })?;
            let body = details
                .bytes(MAX_JSON)
                .await
                .map_err(|_| Failure::too_large("The details are too long."))?
                .map_err(interrupted)?;
            (body, Some(parts))
        } else {
            let body = payload
                .to_bytes_limited(MAX_JSON)
                .await
                .map_err(|_| Failure::too_large("The details are too long."))?
                .map_err(interrupted)?;
            (body, None)
        };

        let details = serde_json::from_slice(&body)
            .map_err(|err| Failure::bad_request(format!("We couldn't read that request: {err}")))?;
        Ok(Self { details, rest })
    }
}

impl<T> Submission<T> {
    /// Makes sure that no original came with the request, in case the sender believes that the
    /// server now has it.
    pub async fn expect_no_original(&mut self) -> Result<(), Failure> {
        if let Some(parts) = &mut self.rest
            && next(parts).await?.is_some()
        {
            return Err(Failure::bad_request(
                "An original was attached, but the details don't mention one.",
            ));
        }
        Ok(())
    }

    /// Checks the original against its proof while encrypting it.
    pub async fn seal_original(
        &mut self,
        app: &App,
        secrets: &SecretStore,
        proof: &Proof,
        salt: &Salt,
        described: NewOriginal,
    ) -> Result<SealedOriginal, Failure> {
        let missing =
            || Failure::bad_request(format!("The original must follow in '{ORIGINAL_PART}'."));
        let parts = self.rest.as_mut().ok_or_else(missing)?;

        let _permit = app.uploads.acquire().await.map_err(interrupted)?;
        tokio::time::timeout(UPLOAD_TIMEOUT, async {
            let max = app.config.limits.max_content;
            let mut field = part(parts, ORIGINAL_PART).await?.ok_or_else(missing)?;
            let sealed = seal(&mut field, max, secrets, proof, salt, described).await?;
            drop(field);
            if next(parts).await?.is_some() {
                return Err(Failure::bad_request("Only one original can be sent."));
            }
            Ok(sealed)
        })
        .await
        .map_err(|_| Failure::bad_request("The upload took too long. Please try again."))?
    }
}

async fn seal(
    field: &mut Field,
    max: u64,
    secrets: &SecretStore,
    proof: &Proof,
    salt: &Salt,
    described: NewOriginal,
) -> Result<SealedOriginal, Failure> {
    let (mut sealer, key) = ContentSealer::new()?;
    let mut prover = Prover::new(salt);
    let mut size = 0u64;

    while let Some(chunk) = field.try_next().await.map_err(interrupted)? {
        size += chunk.len() as u64;
        if size > max {
            return Err(Failure::too_large(format!(
                "This server keeps originals up to {}. You can still seal this if you keep the original yourself.",
                describe_size(max)
            )));
        }
        prover.update(&chunk);
        sealer.push(&chunk)?;
    }
    if prover.finish() != *proof {
        return Err(Failure::new(
            actix_web::http::StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::DoesNotMatch,
            "This isn't exactly what was sealed. Check that you chose the right file and haven't changed it.",
        ));
    }

    let details = Original {
        kind: described.kind,
        name: match described.kind {
            OriginalKind::File => described.name.as_deref().and_then(safe_name),
            OriginalKind::Text => None,
        },
        size,
    };
    let details = Zeroizing::new(serde_json::to_vec(&details).map_err(|err| {
        human_errors::wrap_system(err, "An original's details could not be written.", &[])
    })?);
    let stored = StoredOriginal {
        key: secrets.seal(key.as_slice(), SecretContext::ContentKey(proof))?,
        details: secrets.seal(&details, SecretContext::Original(proof))?,
    };
    Ok((stored, sealer.finish()?))
}

async fn next(parts: &mut Multipart) -> Result<Option<Field>, Failure> {
    parts.try_next().await.map_err(interrupted)
}

/// The next part, which must have this name if there is one.
async fn part(parts: &mut Multipart, name: &str) -> Result<Option<Field>, Failure> {
    match next(parts).await? {
        Some(field) if field.name() != Some(name) => Err(Failure::bad_request(format!(
            "The parts must be '{DETAILS_PART}' and then '{ORIGINAL_PART}'."
        ))),
        field => Ok(field),
    }
}

fn interrupted(err: impl std::fmt::Display) -> Failure {
    Failure::bad_request(format!("We couldn't read the whole request: {err}"))
}

/// A file name that can't point at another folder, or disguise what kind of file it is.
fn safe_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?;
    let name: String = name
        .chars()
        .filter(|c| !is_deceptive(*c))
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim();
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_owned())
}

/// Control characters, and those that reverse the direction of the text around them.
pub fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}')
}

fn describe_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{} MiB", b >> 20),
        b if b >= 1 << 10 => format!("{} KiB", b >> 10),
        b => format!("{b} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("report.pdf", Some("report.pdf"))]
    #[case("../../etc/passwd", Some("passwd"))]
    #[case(r"C:\Users\me\plan.docx", Some("plan.docx"))]
    #[case("invoice\u{202e}fdp.exe", Some("invoicefdp.exe"))]
    #[case("a\r\nX-Header: b", Some("aX-Header: b"))]
    #[case("  ", None)]
    #[case("..", None)]
    #[case("folder/", None)]
    fn file_names_are_made_safe(#[case] name: &str, #[case] expected: Option<&str>) {
        assert_eq!(safe_name(name).as_deref(), expected);
    }
}
