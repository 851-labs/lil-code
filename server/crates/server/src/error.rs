use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use lil_code_protocol::{Failure, Problem};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error(pub StatusCode, pub &'static str, pub &'static str);

impl Error {
    pub fn invalid(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, "invalid_params", message)
    }
    pub fn conflict(code: &'static str, message: &'static str) -> Self {
        Self(StatusCode::CONFLICT, code, message)
    }
    pub fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "not_found", "No matching resource")
    }
    pub fn auth() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Bearer token required",
        )
    }
    pub fn forbidden() -> Self {
        Self(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This client cannot perform that operation",
        )
    }
    pub fn internal() -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Server could not complete the operation",
        )
    }
}
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::internal()
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::internal()
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(Failure {
                error: Problem {
                    code: self.1.to_owned(),
                    message: self.2.to_owned(),
                },
            }),
        )
            .into_response()
    }
}
