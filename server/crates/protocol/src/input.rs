//! Serde can also read a unit enum as {"variant": null} and a named
//! struct as an array. Require the advertised JSON form at command fields,
//! including commands nested in a paired request. Keep the derived decoders
//! for variant names, required fields and defaults.

use crate::{Location, TaskTrigger};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error, IntoDeserializer},
};
use serde_json::{Map, Value};

pub(crate) fn name<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(d)?.into_deserializer())
}

// Omission preserves an older request. An explicit null must never drop
// a billing or authorization constraint during decoding.
pub(crate) fn present_name<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    name(d).map(Some)
}

pub(crate) fn optional_name<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|value| T::deserialize(value.into_deserializer()))
        .transpose()
}

pub(crate) fn names<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    Vec::<String>::deserialize(d)?
        .into_iter()
        .map(|value| T::deserialize(value.into_deserializer()))
        .collect()
}

pub(crate) fn objects<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    Vec::<Map<String, Value>>::deserialize(d)?
        .into_iter()
        .map(|fields| serde_json::from_value(Value::Object(fields)).map_err(D::Error::custom))
        .collect()
}

pub(crate) fn location<'de, D: Deserializer<'de>>(d: D) -> Result<Location, D::Error> {
    let fields = Map::deserialize(d)?;
    // Internally tagged unit variants otherwise ignore every other key.
    if fields.get("kind").is_some_and(|kind| kind == "local") && fields.len() != 1 {
        return Err(D::Error::custom("Local accepts only kind"));
    }
    serde_json::from_value(Value::Object(fields)).map_err(D::Error::custom)
}

pub(crate) fn trigger<'de, D: Deserializer<'de>>(d: D) -> Result<TaskTrigger, D::Error> {
    let fields = Map::deserialize(d)?;
    if fields
        .get("repeat")
        .is_some_and(|value| !value.is_object() && !value.is_null())
    {
        return Err(D::Error::custom("Expected a repeat object or null"));
    }
    serde_json::from_value(Value::Object(fields)).map_err(D::Error::custom)
}
