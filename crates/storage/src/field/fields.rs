use base64::Engine as _;
use merge::protocol::ContainerKind;
use serde_json::{Map, Value as Json};

use super::MergeToken;
use crate::StorageError;

/// A JSON object's fields, taken one at a time and each read as the one type it holds, so a
/// request decodes through this one reader rather than through serde's code for every type.
pub(crate) struct Fields {
    map: Map<String, Json>,
    refuse: fn(&str) -> StorageError,
}

impl Fields {
    /// The fields of `value`, which must be an object naming no field outside `allowed`.
    pub(crate) fn open(
        value: Json,
        allowed: &[&str],
        refuse: fn(&str) -> StorageError,
    ) -> Result<Self, StorageError> {
        let Json::Object(map) = value else {
            return Err(refuse("expected an object"));
        };
        if let Some(unknown) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(refuse(&format!("unknown field `{unknown}`")));
        }
        Ok(Self { map, refuse })
    }

    /// The object's `type` tag, read without taking it.
    pub(crate) fn tag(value: &Json) -> &str {
        value.get("type").and_then(Json::as_str).unwrap_or_default()
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn invalid(&self, name: &str, expected: &str) -> StorageError {
        (self.refuse)(&format!("{name}: expected {expected}"))
    }

    /// The field `name`, `None` when it is absent or null.
    pub(crate) fn optional(&mut self, name: &str) -> Option<Json> {
        self.map.remove(name).filter(|value| !value.is_null())
    }

    pub(crate) fn required(&mut self, name: &str) -> Result<Json, StorageError> {
        self.optional(name)
            .ok_or_else(|| (self.refuse)(&format!("missing field `{name}`")))
    }

    pub(crate) fn string(&mut self, name: &str) -> Result<String, StorageError> {
        match self.required(name)? {
            Json::String(text) => Ok(text),
            _ => Err(self.invalid(name, "a string")),
        }
    }

    pub(crate) fn boolean(&mut self, name: &str) -> Result<bool, StorageError> {
        self.required(name)?
            .as_bool()
            .ok_or_else(|| self.invalid(name, "a boolean"))
    }

    pub(crate) fn u32(&mut self, name: &str) -> Result<u32, StorageError> {
        let value = self.required(name)?;
        value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .ok_or_else(|| self.invalid(name, "a u32"))
    }

    pub(crate) fn optional_u16(&mut self, name: &str) -> Result<Option<u16>, StorageError> {
        self.optional(name)
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|number| u16::try_from(number).ok())
                    .ok_or_else(|| self.invalid(name, "a u16"))
            })
            .transpose()
    }

    pub(crate) fn u16(&mut self, name: &str) -> Result<u16, StorageError> {
        self.optional_u16(name)?
            .ok_or_else(|| (self.refuse)(&format!("missing field `{name}`")))
    }

    pub(crate) fn array(&mut self, name: &str) -> Result<Vec<Json>, StorageError> {
        match self.required(name)? {
            Json::Array(items) => Ok(items),
            _ => Err(self.invalid(name, "an array")),
        }
    }

    pub(crate) fn kind(&mut self, name: &str) -> Result<ContainerKind, StorageError> {
        let text = self.string(name)?;
        ContainerKind::decode(&text).ok_or_else(|| self.invalid(name, "a container kind"))
    }

    pub(crate) fn token(&mut self, name: &str) -> Result<MergeToken, StorageError> {
        let value = self.required(name)?;
        Self::merge_token(value, self.refuse)
    }

    /// A token as its JSON spells it: its bytes as base64 text, or as an array of bytes, and its key.
    pub(crate) fn merge_token(
        value: Json,
        refuse: fn(&str) -> StorageError,
    ) -> Result<MergeToken, StorageError> {
        let mut fields = Self::open(value, &["bytes", "key"], refuse)?;
        Ok(MergeToken {
            bytes: fields.bytes("bytes")?,
            key: fields.string("key")?,
        })
    }

    /// Identity bytes as base64 text, or as an array of bytes.
    pub(crate) fn bytes(&mut self, name: &str) -> Result<Vec<u8>, StorageError> {
        match self.required(name)? {
            Json::String(text) => base64::engine::general_purpose::STANDARD
                .decode(text)
                .map_err(|_| self.invalid(name, "base64 bytes")),
            Json::Array(items) => items
                .iter()
                .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect::<Option<_>>()
                .ok_or_else(|| self.invalid(name, "an array of bytes")),
            _ => Err(self.invalid(name, "bytes")),
        }
    }
}
