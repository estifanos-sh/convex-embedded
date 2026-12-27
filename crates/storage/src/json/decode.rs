//! docs/spec/storage/layout.md, Json

use std::sync::Arc;

use rustc_hash::FxHashSet;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use value::{Object, Value};

use super::tagged::{PENDING, Tagged};
use super::{invalid, nested};
use crate::StorageError;

pub fn value(text: &str) -> Result<Value, StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    let mut reading = Decoder::default();
    let value = Seed::new(&mut reading)
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
    reader.end().map_err(|_| invalid("JSON past the value"))?;
    Ok(value)
}

#[derive(Default)]
pub struct Decoder {
    names: FxHashSet<Arc<str>>,
    fields: Vec<(Arc<str>, Value)>,
    items: Vec<Value>,
}

pub struct Seed<'r> {
    depth: usize,
    reading: &'r mut Decoder,
}

impl<'r> Seed<'r> {
    #[must_use]
    pub const fn new(reading: &'r mut Decoder) -> Self {
        Self { depth: 0, reading }
    }

    fn object(fields: Object) -> Result<Value, &'static str> {
        let spelled = (fields.iter().next())
            .filter(|_| fields.len() == 1)
            .and_then(|(key, held)| match (Tagged::decode(key)?, held) {
                (Tagged::CommitTs, Value::Null) => Some(Err(PENDING)),
                (tag, Value::String(text)) => tag.string(text),
                _ => None,
            });
        spelled.unwrap_or(Ok(Value::Object(fields)))
    }
}

impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Boolean(value))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/value.yaml, Json"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/value.yaml, Json"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::Float64(value))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let depth = nested(self.depth)?;
        let reading = self.reading;
        let start = reading.items.len();
        while let Some(item) = items.next_element_seed(Seed {
            depth,
            reading: &mut *reading,
        })? {
            reading.items.push(item);
        }
        Ok(Value::Array(reading.items.drain(start..).collect()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let depth = nested(self.depth)?;
        let reading = self.reading;
        let start = reading.fields.len();
        while let Some(name) = entries.next_key_seed(Name(&mut reading.names))? {
            let field = entries.next_value_seed(Seed {
                depth,
                reading: &mut *reading,
            })?;
            reading.fields.push((name, field));
        }
        Self::object(reading.fields.drain(start..).collect()).map_err(de::Error::custom)
    }
}

struct Name<'r>(&'r mut FxHashSet<Arc<str>>);

impl<'de> DeserializeSeed<'de> for Name<'_> {
    type Value = Arc<str>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Arc<str>, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Name<'_> {
    type Value = Arc<str>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Arc<str>, E> {
        if let Some(held) = self.0.get(name) {
            return Ok(Arc::clone(held));
        }
        let held = Arc::<str>::from(name);
        self.0.insert(Arc::clone(&held));
        Ok(held)
    }
}
