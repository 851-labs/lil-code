//! Turn a tool's JSON Schema into a form, and a form into arguments. Schemas
//! are untrusted, so depth and size are bounded, and anything this can't
//! represent exactly becomes a JSON field instead of a guess.

use super::text;
use rune::TextEdit;
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_DEPTH: usize = 4;
const MAX_FIELDS: usize = 64;
const MAX_ITEMS: usize = 50;
/// The server's limit for one call.
const MAX_BYTES: usize = 64 * 1024;

/// Keywords that change what's valid in ways a simple field can't show.
const COMPOSED: &[&str] = &[
    "$ref",
    "$dynamicRef",
    "allOf",
    "anyOf",
    "oneOf",
    "not",
    "if",
    "dependentRequired",
    "dependentSchemas",
    "dependencies",
    "patternProperties",
    "prefixItems",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text {
        secret: bool,
    },
    Number {
        whole: bool,
        secret: bool,
    },
    Flag,
    Choice(Vec<Value>),
    List(Box<Node>),
    Group(Vec<Field>),
    /// `secret` when some part of it is, wherever that is.
    Json {
        secret: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub schema: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub required: bool,
    pub node: Node,
}

/// The form for a tool's whole input. `Json` when only raw JSON is faithful.
pub fn plan(schema: &BTreeMap<String, Value>) -> Node {
    let schema = Value::Object(schema.clone().into_iter().collect());
    let mut budget = MAX_FIELDS;
    let mut node = node(&schema, 0, &mut budget);
    if budget == 0 {
        node.kind = Kind::Json { secret: false };
    }
    // A reference names a definition elsewhere, so any secret there counts.
    let shared = ["$defs", "definitions"];
    let shared = shared
        .iter()
        .any(|key| schema.get(key).is_some_and(private));
    mark(&mut node, shared, false);
    node
}

/// Say which fields hold a secret, so they're masked and forgotten. Everything
/// `inside` a secret list or object is one.
fn mark(node: &mut Node, shared: bool, inside: bool) {
    let schema = &node.schema;
    let inside = inside || schema.as_object().is_some_and(is_secret);
    match &mut node.kind {
        Kind::Json { secret } => {
            *secret = inside || private(schema) || (shared && refers(schema));
        }
        Kind::Text { secret } | Kind::Number { secret, .. } => *secret = inside,
        Kind::Group(fields) => fields
            .iter_mut()
            .for_each(|f| mark(&mut f.node, shared, inside)),
        Kind::List(item) => mark(item, shared, inside),
        _ => {}
    }
}

fn is_secret(map: &Map<String, Value>) -> bool {
    map.get("format").is_some_and(|f| f == "password")
        || map.get("writeOnly").is_some_and(|w| w == true)
}

/// Whether anything inside matches.
fn any(schema: &Value, test: &dyn Fn(&Map<String, Value>) -> bool) -> bool {
    match schema {
        Value::Object(map) => test(map) || map.values().any(|value| any(value, test)),
        Value::Array(list) => list.iter().any(|value| any(value, test)),
        _ => false,
    }
}

fn private(schema: &Value) -> bool {
    any(schema, &is_secret)
}

fn refers(schema: &Value) -> bool {
    any(schema, &|map| {
        map.contains_key("$ref") || map.contains_key("$dynamicRef")
    })
}

/// What an optional field accepts besides null. Only when leaving it out means
/// null, or when it's a secret, which JSON would show less well.
fn besides_null(schema: &Value) -> Option<Value> {
    let map = schema.as_object()?;
    if map.get("default") != Some(&Value::Null) && !private(schema) {
        return None;
    }
    if let Some(Value::Array(types)) = map.get("type") {
        let rest: Vec<_> = types.iter().filter(|name| *name != "null").collect();
        let [only] = rest[..] else { return None };
        let mut map = map.clone();
        map.insert("type".into(), only.clone());
        return Some(map.into());
    }
    let key = ["anyOf", "oneOf"]
        .into_iter()
        .find(|key| map.contains_key(*key))?;
    let other = COMPOSED
        .iter()
        .any(|word| *word != key && map.contains_key(*word));
    let options = map[key].as_array()?;
    let null = |option: &&Value| option.get("type").is_some_and(|name| name == "null");
    let rest: Vec<_> = options.iter().filter(|option| !null(option)).collect();
    let [only] = rest[..] else { return None };
    if other || options.len() != 2 || map.contains_key("type") {
        return None;
    }
    let mut merged = only.as_object()?.clone();
    for (word, value) in map.iter().filter(|(word, _)| *word != key) {
        merged.insert(word.clone(), value.clone());
    }
    Some(merged.into())
}

fn node(schema: &Value, depth: usize, budget: &mut usize) -> Node {
    Node {
        kind: kind(schema, depth, budget),
        schema: schema.clone(),
    }
}

fn kind(schema: &Value, depth: usize, budget: &mut usize) -> Kind {
    let Some(map) = schema.as_object() else {
        return Kind::Json { secret: false };
    };
    if depth > MAX_DEPTH || COMPOSED.iter().any(|key| map.contains_key(*key)) {
        return Kind::Json { secret: false };
    }
    if let Some(options) = map.get("enum") {
        return match options.as_array() {
            Some(options) if (1..=200).contains(&options.len()) => Kind::Choice(options.clone()),
            _ => Kind::Json { secret: false },
        };
    }
    if let Some(only) = map.get("const") {
        return Kind::Choice(vec![only.clone()]);
    }
    match map.get("type").and_then(Value::as_str) {
        Some("string") => Kind::Text { secret: false },
        Some("number") => Kind::Number {
            whole: false,
            secret: false,
        },
        Some("integer") => Kind::Number {
            whole: true,
            secret: false,
        },
        Some("boolean") => Kind::Flag,
        Some("array") => match map.get("items") {
            Some(items @ Value::Object(_)) => Kind::List(Box::new(node(items, depth + 1, budget))),
            _ => Kind::Json { secret: false },
        },
        Some("object") => group(map, depth, budget),
        _ => Kind::Json { secret: false },
    }
}

fn group(map: &Map<String, Value>, depth: usize, budget: &mut usize) -> Kind {
    let properties = match map.get("properties") {
        Some(Value::Object(properties)) => properties.clone(),
        None => Map::new(),
        Some(_) => return Kind::Json { secret: false },
    };
    let needed: BTreeSet<&str> = map
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    // An open object's undeclared names can only be written as JSON.
    if needed.iter().any(|name| !properties.contains_key(*name))
        || (properties.is_empty()
            && depth > 0
            && map.get("additionalProperties") != Some(&Value::Bool(false)))
    {
        return Kind::Json { secret: false };
    }
    let mut fields = vec![];
    for (name, schema) in &properties {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let required = needed.contains(name.as_str());
        let rest = (!required).then(|| besides_null(schema)).flatten();
        fields.push(Field {
            name: name.clone(),
            required,
            node: node(rest.as_ref().unwrap_or(schema), depth + 1, budget),
        });
    }
    fields.sort_by_key(|field| !field.required);
    Kind::Group(fields)
}

impl Node {
    pub fn description(&self) -> Option<&str> {
        self.schema.get("description").and_then(Value::as_str)
    }

    /// Limits and defaults in words. Nothing is filled in from them.
    pub fn hint(&self) -> String {
        let get = |key: &str| self.schema.get(key);
        let mut words = vec![];
        let range = |low: Option<&Value>, high: Option<&Value>, unit: &str| match (low, high) {
            (Some(low), Some(high)) => Some(format!("From {low} to {high}{unit}.")),
            (Some(low), None) => Some(format!("At least {low}{unit}.")),
            (None, Some(high)) => Some(format!("At most {high}{unit}.")),
            (None, None) => None,
        };
        words.extend(range(get("minimum"), get("maximum"), ""));
        words.extend(get("exclusiveMinimum").map(|n| format!("More than {n}.")));
        words.extend(get("exclusiveMaximum").map(|n| format!("Less than {n}.")));
        words.extend(get("multipleOf").map(|n| format!("A multiple of {n}.")));
        words.extend(range(get("minLength"), get("maxLength"), " characters"));
        words.extend(range(get("minItems"), get("maxItems"), " items"));
        words.extend(
            get("format")
                .and_then(Value::as_str)
                .map(|f| format!("Format: {f}.")),
        );
        words.extend(
            get("pattern")
                .and_then(Value::as_str)
                .map(|p| format!("Pattern: {p}")),
        );
        words.extend(get("default").map(|d| format!("Default: {d}.")));
        text::line(&words.join(" "), 240)
    }

    fn secrets(&self, path: &str, values: &mut Values) -> bool {
        match &self.kind {
            Kind::Text { secret: true }
            | Kind::Number { secret: true, .. }
            | Kind::Json { secret: true } => {
                if let Some(edit) = values.text.get_mut(path) {
                    // Overwrites the old allocation, unlike assigning.
                    edit.replace_text("");
                }
                values.text.remove(path);
                true
            }
            Kind::Group(fields) => {
                // Clear every one, not only the first.
                let mut found = false;
                for field in fields {
                    found |= field.node.secrets(&join(path, &field.name), values);
                }
                found
            }
            Kind::List(item) => {
                let ids = values.items.get(path).cloned().unwrap_or_default();
                ids.iter().fold(item.has_secret(), |found, id| {
                    item.secrets(&join(path, &id.to_string()), values) || found
                })
            }
            _ => false,
        }
    }

    pub fn has_secret(&self) -> bool {
        match &self.kind {
            Kind::Text { secret } | Kind::Number { secret, .. } | Kind::Json { secret } => *secret,
            Kind::Group(fields) => fields.iter().any(|field| field.node.has_secret()),
            Kind::List(item) => item.has_secret(),
            _ => false,
        }
    }
}

/// What the person entered. Paths are JSON pointers, except that list items
/// use a stable number so removing one keeps the others.
#[derive(Default)]
pub struct Values {
    pub text: HashMap<String, TextEdit>,
    /// Chosen option by index. For a flag, 0 is yes and 1 is no.
    pub pick: HashMap<String, usize>,
    pub items: HashMap<String, Vec<u64>>,
    /// Optional groups the person included.
    pub included: BTreeSet<String>,
    next: u64,
}

impl Values {
    pub fn add(&mut self, path: &str) {
        self.next += 1;
        let items = self.items.entry(path.to_owned()).or_default();
        if items.len() < MAX_ITEMS {
            items.push(self.next);
        }
    }

    pub fn full(&self, path: &str) -> bool {
        self.items
            .get(path)
            .is_some_and(|ids| ids.len() >= MAX_ITEMS)
    }

    pub fn remove(&mut self, path: &str, id: u64) {
        if let Some(items) = self.items.get_mut(path) {
            items.retain(|item| *item != id);
        }
        // Its answers go too, and a secret one is overwritten.
        let gone = join(path, &id.to_string());
        let inner = format!("{gone}/");
        let gone = |key: &str| key == gone || key.starts_with(&inner);
        for (_, edit) in self.text.iter_mut().filter(|(key, _)| gone(key)) {
            edit.replace_text("");
        }
        self.text.retain(|key, _| !gone(key));
        self.pick.retain(|key, _| !gone(key));
        self.items.retain(|key, _| !gone(key));
        self.included.retain(|key| !gone(key));
    }

    /// Forget secret answers after they're used. Returns whether the tool
    /// asks for any.
    pub fn clear_secrets(&mut self, node: &Node) -> bool {
        node.secrets("", self)
    }
}

/// Messages by JSON pointer.
pub type Errors = BTreeMap<String, String>;

pub fn join(path: &str, name: &str) -> String {
    format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"))
}

/// Read the form into arguments, or say what to fix.
pub fn read(node: &Node, values: &Values) -> Result<BTreeMap<String, Value>, Errors> {
    let mut errors = Errors::new();
    let value = collect(node, "", "", true, values, &mut errors).unwrap_or_default();
    finish(node, value, errors)
}

/// Read arguments typed as JSON.
pub fn read_json(node: &Node, words: &str) -> Result<BTreeMap<String, Value>, Errors> {
    let words = if words.trim().is_empty() { "{}" } else { words };
    let value = serde_json::from_str(words).map_err(|error| {
        let message = format!(
            "This isn’t valid JSON. Check line {}, column {}.",
            error.line(),
            error.column()
        );
        Errors::from([(String::new(), message)])
    })?;
    finish(node, value, Errors::new())
}

fn finish(
    node: &Node,
    value: Value,
    mut errors: Errors,
) -> Result<BTreeMap<String, Value>, Errors> {
    check(&node.schema, &value, "", &mut errors);
    let Value::Object(map) = value else {
        errors.insert(String::new(), "Enter a JSON object, such as {}.".into());
        return Err(errors);
    };
    let size = serde_json::to_vec(&map).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_BYTES {
        errors.insert(String::new(), "This input is larger than 64 KB.".into());
    }
    if errors.is_empty() {
        Ok(map.into_iter().collect())
    } else {
        Err(errors)
    }
}

fn collect(
    node: &Node,
    path: &str,
    at: &str,
    required: bool,
    values: &Values,
    errors: &mut Errors,
) -> Option<Value> {
    let typed = values.text.get(path).map_or("", |edit| edit.text.as_str());
    let mut fail = |message: &str| {
        errors.insert(at.to_owned(), message.to_owned());
        None
    };
    match &node.kind {
        Kind::Text { .. } if typed.is_empty() && required => fail("Enter a value."),
        Kind::Text { .. } => (!typed.is_empty()).then(|| typed.into()),
        Kind::Number { .. } | Kind::Json { .. } if typed.trim().is_empty() => {
            if required {
                fail("Enter a value.")
            } else {
                None
            }
        }
        Kind::Number { whole, .. } => {
            let number = serde_json::from_str::<Number>(typed.trim()).ok();
            match number {
                Some(number) if !whole || number.is_i64() || number.is_u64() => {
                    Some(Value::Number(number))
                }
                _ if *whole => fail("Enter a whole number."),
                _ => fail("Enter a number, such as 2.5."),
            }
        }
        Kind::Json { .. } => match serde_json::from_str(typed) {
            Ok(value) => Some(value),
            Err(_) => fail("This isn’t valid JSON."),
        },
        Kind::Flag => match values.pick.get(path) {
            Some(choice) => Some(Value::Bool(*choice == 0)),
            None if required => fail("Choose yes or no."),
            None => None,
        },
        Kind::Choice(options) => match values.pick.get(path).and_then(|i| options.get(*i)) {
            Some(option) => Some(option.clone()),
            None if required => fail("Choose one."),
            None => None,
        },
        Kind::List(item) => {
            let ids = values.items.get(path).map_or(&[][..], Vec::as_slice);
            if ids.is_empty() && !required {
                return None;
            }
            let mut list = vec![];
            for (index, id) in ids.iter().enumerate() {
                let at = join(at, &index.to_string());
                let value = collect(
                    item,
                    &join(path, &id.to_string()),
                    &at,
                    true,
                    values,
                    errors,
                );
                // Keep positions, so later messages land on the right item.
                list.push(value.unwrap_or_default());
            }
            Some(Value::Array(list))
        }
        Kind::Group(fields) => {
            if !required && !values.included.contains(path) {
                return None;
            }
            let mut map = Map::new();
            for field in fields {
                let (path, at) = (join(path, &field.name), join(at, &field.name));
                if let Some(value) =
                    collect(&field.node, &path, &at, field.required, values, errors)
                {
                    map.insert(field.name.clone(), value);
                }
            }
            Some(Value::Object(map))
        }
    }
}

fn is_type(name: &str, value: &Value) -> bool {
    match name {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        // Unfamiliar types are the tool's to judge.
        _ => true,
    }
}

/// Check the common keywords. The tool stays the judge of everything else.
fn check(schema: &Value, value: &Value, at: &str, errors: &mut Errors) {
    let Some(rules) = schema.as_object() else {
        return;
    };
    // Something more specific was already said here.
    if errors.contains_key(at) {
        return;
    }
    if let Some(message) = broken(rules, value) {
        errors.insert(at.to_owned(), message);
        return;
    }
    match value {
        Value::Array(items) => {
            if let Some(rule) = rules
                .get("items")
                .filter(|_| !rules.contains_key("prefixItems"))
            {
                for (index, item) in items.iter().enumerate() {
                    check(rule, item, &join(at, &index.to_string()), errors);
                }
            }
        }
        Value::Object(map) => {
            let known = rules.get("properties").and_then(Value::as_object);
            for name in rules
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(name) = name.as_str()
                    && !map.contains_key(name)
                {
                    let message = format!("“{}” is required.", text::line(name, 60));
                    errors.entry(join(at, name)).or_insert(message);
                }
            }
            for (name, item) in map {
                match known.and_then(|known| known.get(name)) {
                    Some(rule) => check(rule, item, &join(at, name), errors),
                    None if rules.get("additionalProperties") == Some(&Value::Bool(false))
                        && !rules.contains_key("patternProperties") =>
                    {
                        let message =
                            format!("This tool doesn’t accept “{}”.", text::line(name, 60));
                        errors.insert(join(at, name), message);
                    }
                    None => {}
                }
            }
        }
        _ => {}
    }
}

fn broken(rules: &Map<String, Value>, value: &Value) -> Option<String> {
    let names: Vec<&str> = match rules.get("type") {
        Some(Value::String(name)) => vec![name],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    if !names.is_empty() && !names.iter().any(|name| is_type(name, value)) {
        return Some(format!(
            "This needs to be {}.",
            text::line(&names.join(" or "), 60)
        ));
    }
    if let Some(options) = rules.get("enum").and_then(Value::as_array)
        && !options.contains(value)
    {
        return Some("Choose one of the listed values.".into());
    }
    if rules.get("const").is_some_and(|only| only != value) {
        return Some("This needs to be the listed value.".into());
    }
    let limit = |key: &str| rules.get(key).and_then(Value::as_f64);
    if let Some(number) = value.as_f64() {
        let outside = limit("minimum").is_some_and(|n| number < n)
            || limit("maximum").is_some_and(|n| number > n)
            || limit("exclusiveMinimum").is_some_and(|n| number <= n)
            || limit("exclusiveMaximum").is_some_and(|n| number >= n);
        return outside.then(|| "This number is out of range.".into());
    }
    let (size, low, high, what) = match value {
        Value::String(words) => (
            words.chars().count(),
            "minLength",
            "maxLength",
            "characters",
        ),
        Value::Array(items) => (items.len(), "minItems", "maxItems", "items"),
        _ => return None,
    };
    if let Some(low) = limit(low).filter(|n| (size as f64) < *n) {
        return Some(format!("This needs at least {low} {what}."));
    }
    if let Some(high) = limit(high).filter(|n| size as f64 > *n) {
        return Some(format!("This can have at most {high} {what}."));
    }
    let repeated = rules.get("uniqueItems") == Some(&Value::Bool(true))
        && value
            .as_array()
            .is_some_and(|items| (1..items.len()).any(|i| items[..i].contains(&items[i])));
    repeated.then(|| "Each item needs to be different.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn form(schema: Value) -> Node {
        plan(&serde_json::from_value(schema).unwrap())
    }

    fn kinds(node: &Node) -> Vec<(&str, &Kind)> {
        let Kind::Group(fields) = &node.kind else {
            panic!("{node:?}")
        };
        fields
            .iter()
            .map(|f| (f.name.as_str(), &f.node.kind))
            .collect()
    }

    #[test]
    fn unrepresentable_input_falls_back_to_json() {
        let node = form(json!({"type":"object","properties":{
            "a":{"type":["string","null"]}, "b":{"anyOf":[{"type":"string"}]},
            "c":{"type":"object","additionalProperties":{"type":"string"}},
            "d":{"type":"array"}, "e":true, "f":{"type":"string","$ref":"#/x"},
            "g":{"type":"string"}}}));
        for (name, kind) in kinds(&node) {
            assert_eq!(matches!(kind, Kind::Json { .. }), name != "g", "{name}");
        }
        assert_eq!(
            form(json!({"type":"object","oneOf":[]})).kind,
            Kind::Json { secret: false }
        );
        assert_eq!(
            form(json!({"type":"object","required":["ghost"]})).kind,
            Kind::Json { secret: false }
        );
        let mut many = Map::new();
        for i in 0..200 {
            many.insert(format!("p{i}"), json!({"type":"string"}));
        }
        assert_eq!(
            form(json!({"type":"object","properties":many})).kind,
            Kind::Json { secret: false }
        );
        let mut deep = json!({"type":"string"});
        for _ in 0..50 {
            deep = json!({"type":"object","properties":{"x":deep}});
        }
        let _ = form(deep);
    }

    #[test]
    fn a_form_becomes_exact_arguments() {
        let node = form(
            json!({"type":"object","required":["name","count","on"],"properties":{
            "name":{"type":"string"},"count":{"type":"integer","minimum":1,"maximum":5},
            "ratio":{"type":"number"},"on":{"type":"boolean"},"mode":{"enum":["fast",2,null]},
            "tags":{"type":"array","items":{"type":"string"}},
            "at":{"type":"object","properties":{"line":{"type":"integer"}}}}}),
        );
        let mut values = Values::default();
        let errors = read(&node, &values).unwrap_err();
        assert_eq!(
            errors.keys().collect::<Vec<_>>(),
            ["/count", "/name", "/on"]
        );

        let mut set = |path: &str, words: &str| {
            values.text.insert(path.into(), TextEdit::new(words));
        };
        set("/name", " x ");
        set("/count", "9");
        set("/ratio", "1e400");
        values.pick.insert("/on".into(), 1);
        let errors = read(&node, &values).unwrap_err();
        assert_eq!(errors["/count"], "This number is out of range.");
        assert!(errors.contains_key("/ratio"));

        values.text.insert("/count".into(), TextEdit::new("3"));
        values.text.insert("/ratio".into(), TextEdit::new("0.5"));
        values.pick.insert("/mode".into(), 2);
        values.add("/tags");
        values.add("/tags");
        values.text.insert("/tags/2".into(), TextEdit::new("b"));
        // Only the first item is empty, so only it is named.
        assert_eq!(
            read(&node, &values).unwrap_err().keys().collect::<Vec<_>>(),
            ["/tags/0"]
        );
        values.remove("/tags", 1);
        values.included.insert("/at".into());
        values.text.insert("/at/line".into(), TextEdit::new("7"));
        assert_eq!(
            json!(read(&node, &values).unwrap()),
            json!({"name":" x ","count":3,"ratio":0.5,"on":false,"mode":null,"tags":["b"],"at":{"line":7}})
        );
    }

    #[test]
    fn typed_json_is_checked_too() {
        let node = form(json!({"type":"object","additionalProperties":false,
            "required":["a"],"properties":{"a":{"type":"array","maxItems":1,"items":{"type":"string"}}}}));
        assert!(read_json(&node, "{").unwrap_err()[""].contains("valid JSON"));
        assert!(read_json(&node, "[]").is_err());
        assert!(read_json(&node, "").unwrap_err().contains_key("/a"));
        let errors = read_json(&node, r#"{"a":[1],"b":2}"#).unwrap_err();
        assert!(errors.contains_key("/a/0") && errors.contains_key("/b"));
        assert_eq!(
            json!(read_json(&node, r#"{"a":["x"]}"#).unwrap()),
            json!({"a":["x"]})
        );
        let large = json!({"a": ["x".repeat(65 * 1024)]}).to_string();
        assert!(read_json(&node, &large).unwrap_err()[""].contains("64 KB"));
    }

    #[test]
    fn secrets_are_forgotten_after_use() {
        let node = form(json!({"type":"object","properties":{
            "key":{"type":"string","format":"password"},"note":{"type":"string"}}}));
        let mut values = Values::default();
        values.text.insert("/key".into(), TextEdit::new("hunter2"));
        values.text.insert("/note".into(), TextEdit::new("keep"));
        assert!(values.clear_secrets(&node));
        assert!(!values.text.contains_key("/key") && values.text.contains_key("/note"));
    }

    #[test]
    fn a_removed_item_leaves_nothing_behind() {
        let mut values = Values::default();
        values.items.insert("/keys".into(), vec![1, 10]);
        values.items.insert("/keys/1/more".into(), vec![2]);
        for path in ["/keys/1", "/keys/1/more/2", "/keys/10"] {
            values.text.insert(path.into(), TextEdit::new("hunter2"));
        }
        values.pick.insert("/keys/1/kind".into(), 0);
        values.included.insert("/keys/1/extra".into());
        values.remove("/keys", 1);
        assert_eq!(values.items.len(), 1);
        assert_eq!(values.items["/keys"], [10]);
        assert_eq!(values.text.len(), 1);
        assert!(values.text.contains_key("/keys/10"));
        assert!(values.pick.is_empty() && values.included.is_empty());
    }

    #[test]
    fn everything_in_a_secret_is_masked_and_forgotten() {
        for (path, schema) in [
            ("/it", json!({"type":"integer","writeOnly":true})),
            (
                "/it/key",
                json!({"type":"object","format":"password","properties":{"key":{"type":"number"}}}),
            ),
            (
                "/it/0",
                json!({"type":"array","writeOnly":true,"items":{"type":"string"}}),
            ),
        ] {
            let node = form(json!({"type":"object","properties":{"it":schema}}));
            assert!(node.has_secret(), "{:?}", node.kind);
            let mut values = Values::default();
            values.items.insert("/it".into(), vec![0]);
            values.text.insert(path.into(), TextEdit::new("5"));
            assert!(values.clear_secrets(&node) && values.text.is_empty());
        }
    }

    #[test]
    fn a_secret_is_found_however_it_is_described() {
        let text = |schema: Value| {
            let node = form(json!({"type":"object","properties":{"key":schema},
                "$defs":{"Key":{"type":"string","format":"password"}}}));
            let Kind::Group(fields) = &node.kind else {
                panic!("not a form");
            };
            let kind = fields[0].node.kind.clone();
            assert!(node.has_secret(), "{kind:?}");
            let mut values = Values::default();
            values.text.insert("/key".into(), TextEdit::new("hunter2"));
            assert!(values.clear_secrets(&node) && values.text.is_empty());
            kind
        };
        let secret = Kind::Text { secret: true };
        let password = json!({"type":"string","format":"password"});
        assert_eq!(text(json!({"anyOf":[password,{"type":"null"}]})), secret);
        assert_eq!(text(json!({"oneOf":[{"type":"null"},password]})), secret);
        assert_eq!(
            text(json!({"type":["string","null"],"writeOnly":true})),
            secret
        );
        let raw = Kind::Json { secret: true };
        assert_eq!(text(json!({"anyOf":[password,{"type":"integer"}]})), raw);
        assert_eq!(text(json!({"$ref":"#/$defs/Key"})), raw);
        // A whole form that is only JSON.
        let node = form(json!({"type":"object","oneOf":[{"properties":{"key":password}}]}));
        assert_eq!(node.kind, raw);
        assert!(Values::default().clear_secrets(&node));
    }

    #[test]
    fn a_field_that_may_be_null_is_a_plain_field() {
        let node = form(json!({"type":"object","required":["b"],"properties":{
            "a":{"anyOf":[{"type":"integer","maximum":5},{"type":"null"}],"default":null},
            "b":{"type":["integer","null"]}}}));
        let Kind::Group(fields) = &node.kind else {
            panic!("not a form");
        };
        // A required one may need null itself, which only JSON can say.
        assert_eq!(fields[0].node.kind, Kind::Json { secret: false });
        assert_eq!(
            fields[1].node.kind,
            Kind::Number {
                whole: true,
                secret: false
            }
        );
        assert_eq!(fields[1].node.hint(), "At most 5. Default: null.");
    }
}
