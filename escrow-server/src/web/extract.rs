//! Reading requests from people who haven't signed in.

use std::future::{Future, Ready, ready};
use std::pin::Pin;
use std::time::Duration;

use actix_web::dev::Payload;
use actix_web::{FromRequest, HttpRequest, web};
use serde::de::DeserializeOwned;

use super::error::Failure;
use super::{App, limit};

/// Nobody needs longer to send a few kilobytes.
const BODY_TIMEOUT: Duration = Duration::from_secs(15);

/// Counts a request against its sender's sign-in allowance.
///
/// Put it before [`Json`], so that nothing more is read from somebody who has used theirs up.
pub struct SignInAllowance;

impl FromRequest for SignInAllowance {
    type Error = Failure;
    type Future = Ready<Result<Self, Failure>>;

    fn from_request(request: &HttpRequest, _: &mut Payload) -> Self::Future {
        ready(match request.app_data::<web::Data<App>>() {
            Some(app) => limit(&app.sign_in_limit, app, request).map(|()| Self),
            None => {
                Err(human_errors::system("The server was not put together properly.", &[]).into())
            }
        })
    }
}

/// A JSON body that has to arrive promptly, so that nobody can hold memory by sending it slowly.
pub struct Json<T>(pub T);

impl<T: DeserializeOwned + 'static> FromRequest for Json<T> {
    type Error = actix_web::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self, actix_web::Error>>>>;

    fn from_request(request: &HttpRequest, payload: &mut Payload) -> Self::Future {
        let body = web::Json::<T>::from_request(request, payload);
        Box::pin(async move {
            match tokio::time::timeout(BODY_TIMEOUT, body).await {
                Ok(body) => Ok(Self(body?.into_inner())),
                Err(_) => Err(Failure::bad_request("The request took too long to arrive.").into()),
            }
        })
    }
}
