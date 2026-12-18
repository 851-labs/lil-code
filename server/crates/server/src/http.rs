use crate::{
    App, Change, api,
    error::{Error, Result},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, HeaderValue, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use lil_code_protocol::Refresh;
use serde_json::Value;
use std::{convert::Infallible, sync::Arc};
use tokio::sync::broadcast::error::RecvError;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/events", get(events))
        .route("/v1/{method}", post(call))
        .layer(DefaultBodyLimit::max(api::MAX_BODY))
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
        if reason.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
            Error(
                reason.status(),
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
async fn events(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<impl IntoResponse> {
    let hash = auth(&headers)?;
    let mut rx = app.bus.subscribe();
    let stop = app.shutdown.clone();
    let check = move || {
        let app = app.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                let db = app.lock()?;
                let grant = api::authenticate(&db, &app.owner, &hash)?;
                if !grant.allows("read") {
                    return Err(Error::forbidden());
                }
                Ok(grant)
            })
            .await
            .map_err(|_| Error::internal())?
        }
    };
    check().await?;
    let stream = async_stream::stream! {
        yield Ok::<_,Infallible>(Event::default().event("ready").data("{}"));
        loop {
            let event=tokio::select!{
                _=stop.cancelled()=>break,
                event=rx.recv()=>event,
            };
            let Ok(grant)=check().await else{break};
            let project_id=match event{
                Ok(Change::Project(id)) if grant.permits(&id)=>Some(id),
                Ok(Change::Refresh)|Err(RecvError::Lagged(_))=>None,
                Err(RecvError::Closed)=>break,
                _=>continue,
            };
            let Ok(hint)=Event::default().event("changed").json_data(Refresh{project_id}) else{break};
            yield Ok(hint);
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}
