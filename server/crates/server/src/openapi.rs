//! Offline description of the actual HTTP binding. The route registry owns
//! the method signatures and examples. Only the HTTP details belong here.

mod schemas;

use crate::{api_reference, http::status};
use anyhow::{Result, ensure};
use miso_protocol::{ChangeEvent, Empty, Failure, Refresh, Reset, TextDelta};
use miso_runtime::{Kind, MAX_BODY};
use schemars::schema_for;
use schemas::Schemas;
use serde_json::{Map, Value, json};

/// Generate a standalone OpenAPI 3.1 document from the compiled v1 methods.
/// Fails on ambiguous operation names or references outside a method's schema.
pub fn openapi() -> Result<Value> {
    let reference = api_reference();
    let mut schemas = Schemas::default();
    let failure = schemas.add("Failure", schema_for!(Failure).to_value())?;
    let errors = error_responses(failure);
    let mut paths = Map::new();
    for description in reference.descriptions {
        let method = description.method;
        let name = &method.name;
        let prefix = operation_name(name)?;
        let mut id = prefix.clone();
        id[..1].make_ascii_lowercase();
        let input = schemas.add(&format!("{prefix}Input"), description.input_schema)?;
        let result = schemas.add(&format!("{prefix}Result"), description.result_schema)?;
        let responses = responses(
            &errors,
            json!({
                "description": "Success",
                "content": {"application/json": {"schema": result}}
            }),
        );
        let path = format!("/v{}/{name}", reference.version);
        paths.insert(path, json!({"post": {
            "operationId": id,
            "summary": method.summary,
            "x-miso-grant": method.grant,
            "x-miso-mutation": method.mutation,
            "requestBody": {
                "required": true,
                "content": {"application/json": {"schema": input, "example": description.example}}
            },
            "responses": responses
        }}));
    }
    let ready = schemas.add("Ready", schema_for!(Empty).to_value())?;
    let changed = schemas.add("Refresh", schema_for!(Refresh).to_value())?;
    let text = schemas.add("TextDelta", schema_for!(TextDelta).to_value())?;
    let change = schemas.add("ChangeEvent", schema_for!(ChangeEvent).to_value())?;
    let reset = schemas.add("Reset", schema_for!(Reset).to_value())?;
    let mut after = json!({"reset": reset});
    for name in [
        "text", "entry", "thread", "turn", "approval", "question", "project", "account", "sidebar",
        "removed",
    ] {
        after[name] = json!({"allOf": [change, {"properties":{"type":{"const":name}}}]});
    }
    let stream = json!({
        "description": "With after, follow the changes in x-miso-after-events. Otherwise reload visible state on ready and reload the named project on changed, or all visible state when projectId is absent.",
        "content": {"text/event-stream": {"schema": {"type": "string", "format": "binary"}}},
        "x-miso-events": {"ready": ready, "changed": changed, "text": text},
        "x-miso-after-events": after
    });
    paths.insert(
        format!("/v{}/events", reference.version),
        json!({"get": {
            "operationId": "events",
            "summary": "Follow changes from a snapshot or subscribe to refresh hints",
            "x-miso-grant": "read",
            "parameters": [{
                "name": "text",
                "in": "query",
                "required": false,
                "schema": {"type": "boolean", "default": false},
                "description": "With text=true, text events replace changed hints for new message text. Append at the UTF-8 byte offset in the message, skip bytes already received and reread the conversation if there is a gap."
            },{
                "name":"after",
                "in":"query",
                "required":false,
                "schema":{"type":"string"},
                "description":"Use the opaque cursor from workspace.read or thread.read without text. This stream starts after that snapshot. Each SSE event name matches its JSON type. Apply a group with the same cursor together. Only the last visible frame carries an SSE id. On disconnect discard an incomplete group and resume after the last applied id. On reset read a fresh snapshot."
            }],
            "responses": responses(&errors, stream)
        }}),
    );
    Ok(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Miso",
            "version": reference.version.to_string(),
            "description": "Use the local loopback endpoint and a private bearer token. Check server.hello, api.list and client.current before using optional features. Retry a mutation with the same client, method, requestId and complete original JSON input."
        },
        "x-miso-max-request-bytes": MAX_BODY,
        "security": [{"BearerAuth": []}],
        "paths": paths,
        "components": {
            "securitySchemes": {"BearerAuth": {"type": "http", "scheme": "bearer"}},
            "schemas": schemas.into_map(),
            "responses": errors
        }
    }))
}

fn operation_name(name: &str) -> Result<String> {
    let mut prefix = String::new();
    for part in name.split('.') {
        ensure!(
            part.starts_with(|c: char| c.is_ascii_lowercase())
                && part.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Invalid OpenAPI method name {name}"
        );
        prefix.push_str(&part[..1].to_ascii_uppercase());
        prefix.push_str(&part[1..]);
    }
    Ok(prefix)
}

fn error_responses(schema: Value) -> Map<String, Value> {
    use Kind::*;
    [
        Invalid,
        Unauthorized,
        Forbidden,
        NotFound,
        Conflict,
        TooLarge,
        Unavailable,
        Internal,
    ]
    .into_iter()
    .map(|kind| {
        let code = status(kind);
        (
            format!("Error{}", code.as_u16()),
            json!({
                "description": code.canonical_reason().unwrap_or("Request failed"),
                "content": {"application/json": {"schema": schema}}
            }),
        )
    })
    .collect()
}

fn responses(errors: &Map<String, Value>, success: Value) -> Value {
    let mut result = json!({"200": success});
    for name in errors.keys() {
        result[name.trim_start_matches("Error")] =
            json!({"$ref": format!("#/components/responses/{name}")});
    }
    result
}
