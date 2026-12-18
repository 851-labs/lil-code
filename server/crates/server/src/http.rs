//! The HTTP boundary maps domain failures to the v1 wire format.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use lil_code_protocol::{Failure, Problem};
use lil_code_runtime::{Error, Kind, MAX_BODY, Runtime};
use serde_json::Value;
use std::convert::Infallible;

struct HttpError(Error);

impl From<Error> for HttpError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let status = match self.0.kind {
            Kind::Invalid => StatusCode::BAD_REQUEST,
            Kind::Unauthorized => StatusCode::UNAUTHORIZED,
            Kind::Forbidden => StatusCode::FORBIDDEN,
            Kind::NotFound => StatusCode::NOT_FOUND,
            Kind::Conflict => StatusCode::CONFLICT,
            Kind::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Kind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            Kind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let error = Problem {
            code: self.0.code.to_owned(),
            message: self.0.message.to_owned(),
        };
        (status, Json(Failure { error })).into_response()
    }
}

pub(crate) fn router(runtime: Runtime) -> Router {
    Router::new()
        .route("/v1/events", get(events))
        .route("/v1/{method}", post(call))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(axum::middleware::map_response(
            |mut res: Response| async move {
                res.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                res
            },
        ))
        .with_state(runtime)
}

fn bearer(headers: &HeaderMap) -> Result<&str, Error> {
    if headers.contains_key(header::ORIGIN) {
        return Err(Error::forbidden());
    }
    headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(Error::auth)
}

async fn call(
    State(runtime): State<Runtime>,
    Path(method): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<Value>, HttpError> {
    let token = bearer(&headers)?;
    let body = body.map_err(|reason| {
        if reason.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Error::new(
                Kind::TooLarge,
                "request_too_large",
                "Requests must fit within 1 MiB",
            )
        } else {
            Error::invalid("Cannot read request body")
        }
    })?;
    let input: Value = serde_json::from_slice(&body).map_err(|_| Error::invalid("Invalid JSON"))?;
    Ok(Json(runtime.call(token, &method, input).await?))
}

async fn events(
    State(runtime): State<Runtime>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, HttpError> {
    let mut subscription = runtime.subscribe(bearer(&headers)?).await?;
    let stream = async_stream::stream! {
        yield Ok::<_, Infallible>(Event::default().event("ready").data("{}"));
        while let Some(refresh) = subscription.recv().await {
            let Ok(hint) = Event::default().event("changed").json_data(refresh) else {
                break;
            };
            yield Ok(hint);
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn internal_failures_never_echo_storage_or_parser_details() {
        let storage = rusqlite::Error::InvalidParameterName("private database field".into());
        let parser = serde_json::from_str::<bool>(r#""private input""#).unwrap_err();
        for error in [Error::from(storage), Error::from(parser)] {
            let response = HttpError(error).into_response();
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({
                    "error": {
                        "code": "internal",
                        "message": "Server could not complete the operation"
                    }
                })
            );
        }
    }
}
