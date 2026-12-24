//! The same tolerant decoder as `lil-code-client`, for replies that arrive
//! through the owner channel or need a second, typed look.
//!
//! Ignore extra HTTP response fields only where Serde knows the struct's
//! field names. Stream through the original decoder so duplicate known
//! fields still fail. Open JSON, map keys and enum variants keep their
//! normal meanings. The shared protocol types stay strict everywhere else.

use serde::de::{
    Deserialize, DeserializeOwned, DeserializeSeed, Deserializer, IgnoredAny, IntoDeserializer,
    MapAccess, SeqAccess, Visitor,
};
use std::{borrow::Cow, fmt};

/// Decode a reply, skipping fields this build doesn't know.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let value = T::deserialize(Reply(&mut json))?;
    json.end()?;
    Ok(value)
}

// Wrap the decoder for each nested value, including optional objects and
// list entries. Untyped JSON (e.g. an approval action) passes through whole.
struct Reply<T>(T);
type Fields = &'static [&'static str];
struct Container<T>(T, Option<Fields>);

// Borrow ordinary keys and enum names directly from the response buffer.
// JSON escapes still decode to the same logical field name.
#[derive(serde::Deserialize)]
#[serde(transparent)]
struct Name<'a>(#[serde(borrow)] Cow<'a, str>);

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Reply<D> {
    type Error = D::Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: Fields,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.0.deserialize_map(Container(visitor, Some(fields)))
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.0.deserialize_map(Container(visitor, None))
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.0.deserialize_seq(Container(visitor, None))
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.0.deserialize_option(Container(visitor, None))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: Fields,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        // V1 unit enums are strings. Serde's default JSON decoder would
        // also interpret {"completed": null} as a completed turn.
        let Name(variant) = Name::deserialize(self.0)?;
        visitor.visit_enum(variant.into_deserializer())
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.0.deserialize_any(visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct newtype_struct tuple tuple_struct identifier ignored_any
    }
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Container<V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.expecting(f)
    }

    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
        self.0.visit_map(Container(map, self.1))
    }

    fn visit_seq<S: SeqAccess<'de>>(self, seq: S) -> Result<Self::Value, S::Error> {
        self.0.visit_seq(Reply(seq))
    }

    fn visit_some<D: Deserializer<'de>>(self, value: D) -> Result<Self::Value, D::Error> {
        self.0.visit_some(Reply(value))
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        self.0.visit_none()
    }
}

impl<'de, M: MapAccess<'de>> MapAccess<'de> for Container<M> {
    type Error = M::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        key: K,
    ) -> Result<Option<K::Value>, M::Error> {
        let Some(fields) = self.1 else {
            return self.0.next_key_seed(key);
        };
        while let Some(Name(name)) = self.0.next_key::<Name>()? {
            if fields.contains(&name.as_ref()) {
                return key.deserialize(name.into_deserializer()).map(Some);
            }
            self.0.next_value::<IgnoredAny>()?;
        }
        Ok(None)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, value: V) -> Result<V::Value, M::Error> {
        self.0.next_value_seed(Reply(value))
    }
}

impl<'de, S: SeqAccess<'de>> SeqAccess<'de> for Reply<S> {
    type Error = S::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, S::Error> {
        self.0.next_element_seed(Reply(seed))
    }
}

impl<'de, T: DeserializeSeed<'de>> DeserializeSeed<'de> for Reply<T> {
    type Value = T::Value;

    fn deserialize<D: Deserializer<'de>>(self, value: D) -> Result<Self::Value, D::Error> {
        self.0.deserialize(Reply(value))
    }
}
