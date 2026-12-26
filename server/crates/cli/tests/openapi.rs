//! Check the offline generator against the same reference as the live CLI.

use serde_json::{Value, json};
use std::{collections::HashSet, process::Command};
use tempfile::tempdir;

fn export(format: &str) -> Vec<u8> {
    let home = tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_miso"))
        .env_clear()
        .current_dir(home.path())
        .env("HOME", home.path())
        .args(["api", format])
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert!(result.stderr.is_empty());
    assert!(home.path().read_dir().unwrap().next().is_none());
    result.stdout
}

fn resolve<'a>(doc: &'a Value, reference: &Value) -> &'a Value {
    let pointer = reference["$ref"]
        .as_str()
        .unwrap()
        .strip_prefix('#')
        .unwrap();
    doc.pointer(pointer)
        .unwrap_or_else(|| panic!("Missing {pointer}"))
}

// Compare the reverse mapping independently of the generator. Keep required
// fields, nullable references, unsigned ranges, defaults and closed objects.
fn check_schema(doc: &Value, reference: &Value, original: &Value, prefix: &str) {
    let path = format!("#/components/schemas/{prefix}");
    assert_eq!(reference, &json!({"$ref": path}));
    let mut root = original.clone();
    let body = root.as_object_mut().unwrap();
    assert_eq!(
        body.remove("$schema").unwrap(),
        "https://json-schema.org/draft/2020-12/schema"
    );
    let definitions = body.remove("$defs");
    let mut expected = vec![(prefix.to_owned(), root)];
    if let Some(Value::Object(definitions)) = definitions {
        for (name, schema) in definitions {
            expected.push((format!("{prefix}{name}"), schema));
        }
    }
    for (name, mut schema) in expected {
        normalize_booleans(&mut schema);
        let value = &doc["components"]["schemas"][&name];
        let restored = value.to_string().replace(&path, "#/$defs/");
        assert_eq!(
            serde_json::from_str::<Value>(&restored).unwrap(),
            schema,
            "{name}"
        );
    }
}

// The registry uses true for any JSON value. SDK generators can read its
// equivalent empty object. Do not rewrite boolean defaults.
fn normalize_booleans(schema: &mut Value) {
    if let Some(members) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for field in members.values_mut() {
            normalize_booleans(field);
        }
    }
    if let Some(extra) = schema.get_mut("additionalProperties") {
        normalize_booleans(extra);
    }
    if *schema == true {
        *schema = json!({});
    }
}

#[test]
fn every_registered_method_has_a_lossless_deterministic_operation() {
    let output = export("openapi");
    assert!(output == export("openapi"), "unstable OpenAPI output");
    let doc: Value = serde_json::from_slice(&output).unwrap();
    let registry: Value = serde_json::from_slice(&export("export")).unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"]["version"], registry["version"].to_string());
    assert_eq!(doc["security"], json!([{"BearerAuth":[]}]));
    assert_eq!(
        doc["components"]["securitySchemes"]["BearerAuth"],
        json!({"type":"http","scheme":"bearer"})
    );
    let descriptions = registry["descriptions"].as_array().unwrap();
    let paths = doc["paths"].as_object().unwrap();
    assert_eq!(paths.len(), descriptions.len() + 1);
    let mut ids = HashSet::from(["events"]);
    for row in descriptions {
        let method = &row["method"];
        let name = method["name"].as_str().unwrap();
        let op = &paths[&format!("/v1/{name}")]["post"];
        let id = op["operationId"].as_str().unwrap();
        assert!(ids.insert(id));
        assert_eq!(id.to_lowercase(), name.replace('.', "").to_lowercase());
        if name == "turn.start" {
            assert_eq!(id, "turnStart");
        }
        assert_eq!(op["summary"], method["summary"]);
        assert_eq!(op["x-miso-grant"], method["grant"]);
        assert_eq!(op["x-miso-mutation"], method["mutation"]);
        assert_eq!(op["requestBody"]["required"], true);
        let input = &op["requestBody"]["content"]["application/json"];
        assert_eq!(input["example"], row["example"]);
        let output = &op["responses"]["200"]["content"]["application/json"];
        let prefix = format!("{}{}", id[..1].to_uppercase(), &id[1..]);
        check_schema(
            &doc,
            &input["schema"],
            &row["inputSchema"],
            &format!("{prefix}Input"),
        );
        check_schema(
            &doc,
            &output["schema"],
            &row["resultSchema"],
            &format!("{prefix}Result"),
        );
        for code in ["400", "401", "403", "404", "409", "413", "500", "503"] {
            let failure = resolve(&doc, &op["responses"][code]);
            let schema = &failure["content"]["application/json"]["schema"];
            let problem = &resolve(&doc, schema)["properties"]["error"];
            assert_eq!(
                resolve(&doc, problem)["required"],
                json!(["code", "message"])
            );
        }
    }
    let events = &paths["/v1/events"]["get"];
    assert_eq!(events["operationId"], "events");
    assert_eq!(events["x-miso-grant"], "read");
    assert_eq!(events["parameters"].as_array().unwrap().len(), 1);
    for code in ["400", "401", "403", "404", "409", "413", "500", "503"] {
        assert_eq!(
            events["responses"][code]["$ref"],
            format!("#/components/responses/Error{code}")
        );
        let failure = resolve(&doc, &events["responses"][code]);
        assert_eq!(
            failure["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Failure"
        );
    }
    let stream = &events["responses"]["200"];
    assert!(stream["content"]["text/event-stream"].is_object());
    let after = &events["parameters"][0];
    assert_eq!(after["required"], true);
    assert_eq!(after["name"], "after");
    assert_eq!(after["in"], "query");
    assert_eq!(after["schema"], json!({"type":"string", "minLength":1}));
    let replay = &stream["x-miso-events"];
    assert_eq!(replay.as_object().unwrap().len(), 11);
    for kind in [
        "text", "entry", "thread", "turn", "approval", "question", "project", "account", "sidebar",
        "removed",
    ] {
        assert_eq!(
            replay[kind]["allOf"][1]["properties"]["type"]["const"],
            kind
        );
    }
    let changes = resolve(&doc, &replay["entry"]["allOf"][0]);
    assert_eq!(changes["properties"]["cursor"]["type"], "string");
    assert!(resolve(&doc, &replay["reset"]).is_object());
    let delta = changes["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["properties"]["type"]["const"] == "text")
        .unwrap();
    assert_eq!(delta["type"], "object");
    let required = delta["required"].as_array().unwrap();
    assert_eq!(required.len(), 8);
    for field in ["threadId", "turnId", "entryId", "text", "ownerId", "type"] {
        assert!(required.contains(&json!(field)));
        assert_eq!(delta["properties"][field]["type"], "string");
    }
    for field in ["position", "offset"] {
        assert!(required.contains(&json!(field)));
        let number = &delta["properties"][field];
        assert_eq!(number["type"], "integer");
        assert_eq!(number["format"], "uint64");
        assert_eq!(number["minimum"], 0);
    }
}
