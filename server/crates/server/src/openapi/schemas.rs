//! Each schemars root owns its own definitions. Even matching titles can
//! describe different types (for example `Remote<Start>` and `Remote<Cancel>`).

use anyhow::{Context, Result, ensure};
use schemars::{
    Schema,
    transform::{Transform, transform_subschemas},
};
use serde_json::{Map, Value, json};

#[derive(Default)]
pub(super) struct Schemas(Map<String, Value>);

impl Schemas {
    pub(super) fn into_map(self) -> Map<String, Value> {
        self.0
    }

    pub(super) fn add(&mut self, prefix: &str, mut root: Value) -> Result<Value> {
        let object = root.as_object_mut().context("Expected a schema object")?;
        object.remove("$schema");
        let definitions = match object.remove("$defs") {
            Some(Value::Object(defs)) => defs,
            None => Map::new(),
            _ => anyhow::bail!("Invalid schema definitions"),
        };
        let mut references = Map::new();
        for name in definitions.keys() {
            ensure!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "Invalid schema name {name}"
            );
            references.insert(
                format!("#/$defs/{name}"),
                Value::String(format!("#/components/schemas/{prefix}{name}")),
            );
        }
        for (name, schema) in definitions {
            self.insert(format!("{prefix}{name}"), schema, &references)?;
        }
        self.insert(prefix.to_owned(), root, &references)?;
        Ok(json!({"$ref": format!("#/components/schemas/{prefix}")}))
    }

    fn insert(
        &mut self,
        name: String,
        schema: Value,
        references: &Map<String, Value>,
    ) -> Result<()> {
        ensure!(!self.0.contains_key(&name), "Duplicate schema {name}");
        let mut schema = Schema::try_from(schema).context("Invalid component")?;
        let mut visitor = Namespace {
            references,
            unresolved: false,
        };
        visitor.transform(&mut schema);
        ensure!(!visitor.unresolved, "Unbound schema reference in {name}");
        self.0.insert(name, schema.to_value());
        Ok(())
    }
}

// Visit schema positions only. A default or example containing a key called
// "$ref" is data. Preserve it, along with nullability and constraints.
struct Namespace<'a> {
    references: &'a Map<String, Value>,
    unresolved: bool,
}

impl Transform for Namespace<'_> {
    fn transform(&mut self, schema: &mut Schema) {
        // An empty schema is equivalent to true and accepted by more generators.
        if schema.as_bool() == Some(true) {
            schema.ensure_object();
        }
        if let Some(reference) = schema.get_mut("$ref") {
            match reference
                .as_str()
                .and_then(|path| self.references.get(path))
            {
                Some(target) => *reference = target.clone(),
                None => self.unresolved = true,
            }
        }
        transform_subschemas(self, schema);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_names_and_nonlocal_references_fail_export() {
        let mut schemas = Schemas::default();
        schemas.add("One", json!({})).unwrap();
        assert!(schemas.add("One", json!({})).is_err());
        for link in ["#/$defs/Missing", "https://example.invalid/type"] {
            assert!(schemas.add("Two", json!({"items":{"$ref":link}})).is_err());
        }
    }

    #[test]
    fn data_keys_and_defaults_are_preserved() {
        let data = json!({"$ref": "literal", "default": true});
        let mut schemas = Schemas::default();
        schemas.add("Data", json!({"properties":{"$ref": true}, "default": data, "additionalProperties": false})).unwrap();
        assert_eq!(
            schemas.0["Data"],
            json!({"properties":{"$ref":{}}, "default": data, "additionalProperties": false})
        );
    }
}
