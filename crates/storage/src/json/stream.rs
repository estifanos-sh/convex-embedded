//! docs/spec/storage/layout.md, Json

use std::borrow::Cow;

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

use super::{Raw, invalid};
use crate::StorageError;

/// docs/spec/storage/layout.md, Json
pub fn fields<'t>(
    text: &'t str,
    found: &mut dyn FnMut(&str, &'t Raw) -> bool,
) -> Result<(), StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader
        .deserialize_map(Visited(found))
        .map_err(|_| invalid("not a JSON object"))?;
    reader.end().map_err(|_| invalid("JSON past the value"))
}

/// docs/spec/storage/layout.md, Json
pub fn items<'t>(
    text: &'t str,
    found: &mut dyn FnMut(&'t Raw) -> bool,
) -> Result<(), StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader
        .deserialize_seq(Listed(found))
        .map_err(|_| invalid("not a JSON array"))?;
    reader.end().map_err(|_| invalid("JSON past the value"))
}

struct Visited<'f, 't>(&'f mut dyn FnMut(&str, &'t Raw) -> bool);

impl<'t> Visitor<'t> for Visited<'_, 't> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'t>>(self, mut entries: A) -> Result<(), A::Error> {
        while let Some(name) = entries.next_key_seed(Spelt)? {
            if !(self.0)(&name, entries.next_value()?) {
                return Err(de::Error::custom("a field the reader accepts"));
            }
        }
        Ok(())
    }
}

struct Listed<'f, 't>(&'f mut dyn FnMut(&'t Raw) -> bool);

impl<'t> Visitor<'t> for Listed<'_, 't> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a JSON array")
    }

    fn visit_seq<A: SeqAccess<'t>>(self, mut items: A) -> Result<(), A::Error> {
        while let Some(item) = items.next_element()? {
            if !(self.0)(item) {
                return Err(de::Error::custom("an item the reader accepts"));
            }
        }
        Ok(())
    }
}

pub(super) struct Spelt;

impl<'t> DeserializeSeed<'t> for Spelt {
    type Value = Cow<'t, str>;

    fn deserialize<D: Deserializer<'t>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl<'t> Visitor<'t> for Spelt {
    type Value = Cow<'t, str>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_borrowed_str<E: de::Error>(self, name: &'t str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(name))
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(name.to_owned()))
    }
}
