//! The HTTP boundary maps domain failures to the v1 wire format.

use crate::{
    App, Change,
    error::{Error, Kind, Result},
};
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
use lil_code_protocol::{Failure, Grant, Problem, Refresh};
use serde_json::Value;
use std::{convert::Infallible, sync::Arc};
use tokio::sync::broadcast::error::RecvError;

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self.kind {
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
            code: self.code.to_owned(),
            message: self.message.to_owned(),
        };
        (status, Json(Failure { error })).into_response()
    }
}

pub(crate) fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/events", get(events))
        .route("/v1/{method}", post(call))
        .layer(DefaultBodyLimit::max(super::MAX_BODY))
        .layer(axum::middleware::map_response(
            |mut res: Response| async move {
                res.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                res
            },
        ))
        .with_state(app)
}

fn auth(headers: &HeaderMap) -> Result<[u8; 32]> {
    if headers.contains_key(header::ORIGIN) {
        return Err(Error::forbidden());
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(Error::auth)?;
    Ok(*blake3::hash(token.as_bytes()).as_bytes())
}

async fn call(
    State(app): State<Arc<App>>,
    Path(method): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<Value>> {
    let hash = auth(&headers)?;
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
    if !input.is_object() {
        return Err(Error::invalid("Expected a JSON object"));
    }
    if method == "subagent.wait" {
        return Ok(Json(app.wait_for_subagents(hash, input).await?));
    }
    let out = tokio::task::spawn_blocking(move || app.execute(hash, &method, input))
        .await
        .map_err(|_| Error::internal())??;
    Ok(Json(out))
}

/// Recheck the token at each wakeup. A client can lose its grant while
/// the HTTP stream is still open, including when notifications were missed.
async fn reader(app: &Arc<App>, hash: [u8; 32]) -> Result<Grant> {
    let app = Arc::clone(app);
    tokio::task::spawn_blocking(move || {
        let db = app.lock()?;
        let grant = super::authenticate(&db, &app.owner, &hash)?;
        if !grant.allows("read") {
            return Err(Error::forbidden());
        }
        Ok(grant)
    })
    .await
    .map_err(|_| Error::internal())?
}

async fn events(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<impl IntoResponse> {
    let hash = auth(&headers)?;
    let mut rx = app.bus.subscribe();
    reader(&app, hash).await?;
    let stream = async_stream::stream! {
        yield Ok::<_, Infallible>(Event::default().event("ready").data("{}"));
        loop {
            let event = tokio::select! {
                _ = app.shutdown.cancelled() => break,
                event = rx.recv() => event,
            };
            let Ok(grant) = reader(&app, hash).await else {
                break;
            };
            let project_id = match event {
                Ok(Change::Project(id)) if grant.permits(&id) => Some(id),
                Ok(Change::Refresh) | Err(RecvError::Lagged(_)) => None,
                Err(RecvError::Closed) => break,
                _ => continue,
            };
            let change = Event::default().event("changed");
            let Ok(hint) = change.json_data(Refresh { project_id }) else {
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
            let response = error.into_response();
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
