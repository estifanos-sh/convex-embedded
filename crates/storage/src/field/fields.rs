use base64::Engine as _;
use merge::protocol::{ContainerKind, MarkBoundaryAffinity, TextMarkAffinity};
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

    pub(crate) fn optional_string(&mut self, name: &str) -> Result<Option<String>, StorageError> {
        match self.optional(name) {
            None => Ok(None),
            Some(Json::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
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

    pub(crate) fn usize(&mut self, name: &str) -> Result<usize, StorageError> {
        let value = self.required(name)?;
        value
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .ok_or_else(|| self.invalid(name, "a usize"))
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

    pub(crate) fn affinity(&mut self, name: &str) -> Result<TextMarkAffinity, StorageError> {
        let refuse = self.refuse;
        let mut affinity = Self::open(self.required(name)?, &["start", "end"], refuse)?;
        Ok(TextMarkAffinity {
            start: affinity.boundary("start")?,
            end: affinity.boundary("end")?,
        })
    }

    fn boundary(&mut self, name: &str) -> Result<MarkBoundaryAffinity, StorageError> {
        match self.string(name)?.as_str() {
            "fixed" => Ok(MarkBoundaryAffinity::Fixed),
            "expand" => Ok(MarkBoundaryAffinity::Expand),
            _ => Err(self.invalid(name, "`fixed` or `expand`")),
        }
    }

    pub(crate) fn token(&mut self, name: &str) -> Result<MergeToken, StorageError> {
        let value = self.required(name)?;
        MergeToken::decode(value, self.refuse)
    }

    pub(crate) fn optional_token(
        &mut self,
        name: &str,
    ) -> Result<Option<MergeToken>, StorageError> {
        self.optional(name)
            .map(|value| MergeToken::decode(value, self.refuse))
            .transpose()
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn refuse(message: &str) -> StorageError {
        StorageError::InvalidArgument(message.to_owned())
    }

    fn at(value: Json) -> Fields {
        let mut map = Map::new();
        map.insert("at".to_owned(), value);
        Fields::open(Json::Object(map), &["at"], refuse).unwrap()
    }

    fn absent() -> Fields {
        Fields::open(json!({}), &["at"], refuse).unwrap()
    }

    /// What `read` answers for the field present as each value, and absent.
    fn reads<T: std::fmt::Debug + PartialEq>(
        read: &dyn Fn(&mut Fields) -> Result<T, StorageError>,
        cases: &[(Json, Option<T>)],
        missing: Option<&T>,
    ) {
        for (value, expected) in cases {
            assert_eq!(read(&mut at(value.clone())).ok(), *expected, "{value}");
        }
        assert_eq!(read(&mut absent()).ok().as_ref(), missing, "absent");
    }

    #[test]
    fn an_object_opens_naming_only_its_fields() {
        assert!(Fields::open(json!({ "a": 1 }), &["a", "b"], refuse).is_ok());
        assert!(Fields::open(json!({ "c": 1 }), &["a", "b"], refuse).is_err());
        assert!(Fields::open(json!([]), &["a"], refuse).is_err());
        assert_eq!(Fields::tag(&json!({ "type": "slot" })), "slot");
        assert_eq!(Fields::tag(&json!({ "type": 7 })), "");
        assert_eq!(Fields::tag(&json!([])), "");
    }

    #[test]
    fn a_null_field_is_an_absent_one() {
        reads(
            &|fields| Ok(fields.optional("at")),
            &[(json!(null), Some(None)), (json!(1), Some(Some(json!(1))))],
            Some(&None),
        );
        reads(
            &|fields| fields.required("at"),
            &[(json!(null), None), (json!(1), Some(json!(1)))],
            None,
        );
    }

    #[test]
    fn scalar_fields_read_exactly_their_type() {
        reads(
            &|fields| fields.string("at"),
            &[(json!("x"), Some("x".to_owned())), (json!(7), None)],
            None,
        );
        reads(
            &|fields| fields.optional_string("at"),
            &[
                (json!("x"), Some(Some("x".to_owned()))),
                (json!(null), Some(None)),
                (json!(7), None),
            ],
            Some(&None),
        );
        reads(
            &|fields| fields.boolean("at"),
            &[
                (json!(true), Some(true)),
                (json!(false), Some(false)),
                (json!(1), None),
            ],
            None,
        );
        reads(
            &|fields| fields.u32("at"),
            &[
                (json!(0), Some(0)),
                (json!(u32::MAX), Some(u32::MAX)),
                (json!(u64::from(u32::MAX) + 1), None),
                (json!(-1), None),
                (json!(1.0), None),
                (json!("1"), None),
            ],
            None,
        );
        let sixteen = [
            (json!(0), Some(0)),
            (json!(u16::MAX), Some(u16::MAX)),
            (json!(u32::from(u16::MAX) + 1), None),
            (json!(-1), None),
            (json!("1"), None),
        ];
        reads(&|fields| fields.u16("at"), &sixteen, None);
        let mut optional = sixteen
            .iter()
            .map(|(value, number)| (value.clone(), number.map(Some)))
            .collect::<Vec<_>>();
        optional.push((json!(null), Some(None)));
        reads(&|fields| fields.optional_u16("at"), &optional, Some(&None));
        reads(
            &|fields| fields.usize("at"),
            &[(json!(7), Some(7)), (json!(-1), None), (json!(1.5), None)],
            None,
        );
        reads(
            &|fields| fields.array("at"),
            &[(json!([1]), Some(vec![json!(1)])), (json!({}), None)],
            None,
        );
    }

    #[test]
    fn closed_spellings_read_only_their_names() {
        for (name, kind) in [
            ("cell", ContainerKind::Cell),
            ("count", ContainerKind::Count),
            ("set", ContainerKind::Set),
            ("map", ContainerKind::Map),
            ("sequence", ContainerKind::Sequence),
            ("text", ContainerKind::Text),
            ("tree", ContainerKind::Tree),
        ] {
            assert_eq!(at(json!(name)).kind("at").ok(), Some(kind));
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
        }
        assert!(at(json!("list")).kind("at").is_err());
        let affinity = |start: &str, end: &str| {
            at(json!({ "start": start, "end": end }))
                .affinity("at")
                .ok()
        };
        assert_eq!(
            affinity("fixed", "expand"),
            Some(TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Expand,
            })
        );
        assert_eq!(
            affinity("expand", "fixed"),
            Some(TextMarkAffinity {
                start: MarkBoundaryAffinity::Expand,
                end: MarkBoundaryAffinity::Fixed,
            })
        );
        assert_eq!(affinity("fixed", "loose"), None);
        assert!(at(json!({ "start": "fixed", "end": "fixed", "more": 1 }))
            .affinity("at")
            .is_err());
    }

    #[test]
    fn a_token_reads_its_bytes_as_base64_or_an_array() {
        let token = |bytes: Json| at(json!({ "bytes": bytes, "key": "k" })).token("at").ok();
        let expected = Some(MergeToken {
            bytes: vec![1, 2, 3],
            key: "k".to_owned(),
        });
        assert_eq!(token(json!("AQID")), expected);
        assert_eq!(token(json!([1, 2, 3])), expected);
        assert_eq!(token(json!("not base64!")), None);
        assert_eq!(token(json!([1, 256])), None);
        assert_eq!(token(json!(7)), None);
        assert!(at(json!({ "bytes": "AQID", "key": "k", "more": 1 }))
            .token("at")
            .is_err());
        assert!(at(json!({ "bytes": "AQID" })).token("at").is_err());
        assert_eq!(
            at(json!({ "bytes": "AQID", "key": "k" }))
                .optional_token("at")
                .unwrap(),
            expected
        );
        assert_eq!(at(json!(null)).optional_token("at").unwrap(), None);
        assert!(at(json!(7)).optional_token("at").is_err());
    }
}
