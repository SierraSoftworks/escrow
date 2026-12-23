use std::fmt;
use std::time::Duration;

use actix_web::http::{StatusCode, header};
use actix_web::{HttpResponse, ResponseError};
use escrow_api::{Problem, ProblemCode};
use human_errors::Error;

/// An unsuccessful response. Its message is written for the person using the page.
#[derive(Debug)]
pub struct Failure {
    status: StatusCode,
    problem: Problem,
    retry_after: Option<Duration>,
}

impl Failure {
    pub fn new(status: StatusCode, code: ProblemCode, message: impl Into<String>) -> Self {
        Self {
            status,
            problem: Problem {
                code,
                message: message.into(),
            },
            retry_after: None,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, ProblemCode::BadRequest, message)
    }

    pub fn sign_in_required() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            ProblemCode::SignInRequired,
            "Sign in to do that.",
        )
    }

    pub fn forbidden(code: ProblemCode, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, ProblemCode::NotFound, message)
    }

    pub fn conflict(code: ProblemCode, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            ProblemCode::TooLarge,
            message,
        )
    }

    pub fn too_many_requests(wait: Duration) -> Self {
        Self {
            retry_after: Some(wait),
            ..Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                ProblemCode::TooManyRequests,
                "That was too many tries in a short time. Wait a moment and try again.",
            )
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.problem.message)
    }
}

impl std::error::Error for Failure {}

impl ResponseError for Failure {
    fn status_code(&self) -> StatusCode {
        self.status
    }

    fn error_response(&self) -> HttpResponse {
        let mut response = HttpResponse::build(self.status);
        if let Some(wait) = self.retry_after {
            let seconds = wait.as_secs_f64().ceil() as u64;
            response.insert_header((header::RETRY_AFTER, seconds.max(1)));
        }
        response.json(&self.problem)
    }
}

/// Anything that goes wrong inside the server. The details are for its operator, so they go to
/// the log and not to the visitor.
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        tracing::error!("{}", human_errors::pretty(&error));
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ProblemCode::Internal,
            "Something went wrong on our side. Please try again in a moment.",
        )
    }
}
