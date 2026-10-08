use std::fmt;

use base64::Engine as _;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value as JsonValue};

use crate::{codec::Number, sync::Value, RemoteError, RemoteResult};

/// A wire object's fields, taken one at a time and each read as the one type it holds, so a
/// message decodes through this one reader rather than through serde's code for every type.
pub(crate) struct Fields {
    map: Map<String, JsonValue>,
    what: &'static str,
}

impl Fields {
    /// The fields of `value`, an object; `what` names it in a refusal.
    pub(crate) fn open(value: JsonValue, what: &'static str) -> RemoteResult<Self> {
        match value {
            JsonValue::Object(map) => Ok(Self { map, what }),
            _ => Err(Self::refuse(what, "", "an object")),
        }
    }

    /// The JSON `text` spells, refusing an object that names one key twice, as a decode straight
    /// into a struct would.
    pub(crate) fn parse(text: &str, what: &'static str) -> RemoteResult<JsonValue> {
        let mut deserializer = serde_json::Deserializer::from_str(text);
        Strict
            .deserialize(&mut deserializer)
            .and_then(|value| deserializer.end().map(|()| value))
            .map_err(|error| RemoteError::Protocol(format!("{what}: {error}")))
    }

    /// The fields of `value`, an object naming no field outside `allowed`.
    pub(crate) fn exact(
        value: JsonValue,
        what: &'static str,
        allowed: &[&str],
    ) -> RemoteResult<Self> {
        let fields = Self::open(value, what)?;
        if let Some(unknown) = fields
            .map
            .keys()
            .find(|key| !allowed.contains(&key.as_str()))
        {
            return Err(RemoteError::Protocol(format!(
                "{what}: unknown field `{unknown}`"
            )));
        }
        Ok(fields)
    }

    #[cold]
    #[inline(never)]
    fn refuse(what: &str, name: &str, expected: &str) -> RemoteError {
        RemoteError::Protocol(format!("{what}: {name}: expected {expected}"))
    }

    fn invalid(&self, name: &str, expected: &str) -> RemoteError {
        Self::refuse(self.what, name, expected)
    }

    /// The field `name` as the wire holds it, `None` when it is absent; `null` is a value.
    pub(crate) fn present(&mut self, name: &str) -> Option<JsonValue> {
        self.map.remove(name)
    }

    /// The field `name`, `None` when it is absent or `null`.
    pub(crate) fn optional(&mut self, name: &str) -> Option<JsonValue> {
        self.map.remove(name).filter(|value| !value.is_null())
    }

    pub(crate) fn required(&mut self, name: &str) -> RemoteResult<JsonValue> {
        self.map
            .remove(name)
            .ok_or_else(|| RemoteError::Protocol(format!("{}: missing field `{name}`", self.what)))
    }

    pub(crate) fn string(&mut self, name: &str) -> RemoteResult<String> {
        match self.required(name)? {
            JsonValue::String(text) => Ok(text),
            _ => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the wire may omit, or spell as `null`.
    pub(crate) fn optional_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.optional(name) {
            None => Ok(None),
            Some(JsonValue::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the wire may omit but never spell as `null`.
    pub(crate) fn present_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(JsonValue::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    pub(crate) fn strings(&mut self, name: &str) -> RemoteResult<Vec<String>> {
        let items = self.array(name)?;
        self.texts(name, items)
    }

    /// A list of strings the wire may omit.
    pub(crate) fn optional_strings(&mut self, name: &str) -> RemoteResult<Vec<String>> {
        match self.present(name) {
            None => Ok(Vec::new()),
            Some(JsonValue::Array(items)) => self.texts(name, items),
            Some(_) => Err(self.invalid(name, "an array")),
        }
    }

    fn texts(&self, name: &str, items: Vec<JsonValue>) -> RemoteResult<Vec<String>> {
        items
            .into_iter()
            .map(|item| match item {
                JsonValue::String(text) => Ok(text),
                _ => Err(self.invalid(name, "an array of strings")),
            })
            .collect()
    }

    pub(crate) fn array(&mut self, name: &str) -> RemoteResult<Vec<JsonValue>> {
        match self.required(name)? {
            JsonValue::Array(items) => Ok(items),
            _ => Err(self.invalid(name, "an array")),
        }
    }

    pub(crate) fn f64(&mut self, name: &str) -> RemoteResult<f64> {
        self.required(name)?
            .as_f64()
            .ok_or_else(|| self.invalid(name, "a number"))
    }

    pub(crate) fn i64(&mut self, name: &str) -> RemoteResult<i64> {
        self.required(name)?
            .as_i64()
            .ok_or_else(|| self.invalid(name, "an integer"))
    }

    pub(crate) fn usize(&mut self, name: &str) -> RemoteResult<usize> {
        self.required(name)?
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .ok_or_else(|| self.invalid(name, "a nonnegative integer"))
    }

    /// An integral wire number, a double with no fraction or a Convex `Int64` marker, that is
    /// nonnegative.
    pub(crate) fn index(&mut self, name: &str) -> RemoteResult<usize> {
        let integer = match self.required(name)? {
            JsonValue::Number(number) => number.as_f64().and_then(Number::decode),
            JsonValue::Object(mut marker) => match marker.remove("$integer") {
                Some(JsonValue::String(text)) => {
                    let mut tagged = Map::new();
                    tagged.insert("$integer".to_owned(), JsonValue::String(text));
                    match Value::try_from(JsonValue::Object(tagged)) {
                        Ok(Value::Int64(value)) => Some(value),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        integer
            .and_then(|integer| usize::try_from(integer).ok())
            .ok_or_else(|| self.invalid(name, "a nonnegative integer"))
    }

    /// Convex bytes as JSON carries them: `{ "$bytes": base64 }`.
    pub(crate) fn bytes(&mut self, name: &str) -> RemoteResult<Vec<u8>> {
        let value = self.required(name)?;
        self.marker(name, value)
    }

    /// Bytes the wire may omit, or spell as `null`.
    pub(crate) fn optional_bytes(&mut self, name: &str) -> RemoteResult<Option<Vec<u8>>> {
        self.optional(name)
            .map(|value| self.marker(name, value))
            .transpose()
    }

    fn marker(&self, name: &str, value: JsonValue) -> RemoteResult<Vec<u8>> {
        let mut marker = Self::exact(value, self.what, &["$bytes"])?;
        let text = marker.string("$bytes")?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| self.invalid(name, "base64 bytes"))
    }

    pub(crate) fn boolean(&mut self, name: &str) -> RemoteResult<bool> {
        self.required(name)?
            .as_bool()
            .ok_or_else(|| self.invalid(name, "a boolean"))
    }

    /// A boolean the wire may omit, or spell as `null`.
    pub(crate) fn optional_boolean(&mut self, name: &str) -> RemoteResult<Option<bool>> {
        self.optional(name)
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| self.invalid(name, "a boolean"))
            })
            .transpose()
    }

    /// A required wire identity: a string that is not empty.
    pub(crate) fn text(&mut self, name: &str) -> RemoteResult<String> {
        let text = self.string(name)?;
        if text.is_empty() {
            return Err(self.invalid(name, "a nonempty identity"));
        }
        Ok(text)
    }

    /// A cursor the wire must name: `null`, or a nonempty string, never `""`.
    pub(crate) fn cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        let value = self.required(name)?;
        self.cursor_of(name, value)
    }

    /// A cursor the wire may omit: absent, `null`, or a nonempty string, never `""`.
    pub(crate) fn optional_cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(value) => self.cursor_of(name, value),
        }
    }

    fn cursor_of(&self, name: &str, value: JsonValue) -> RemoteResult<Option<String>> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::String(cursor) if !cursor.is_empty() => Ok(Some(cursor)),
            _ => Err(self.invalid(name, "a nonempty cursor")),
        }
    }

    pub(crate) fn kind(&mut self, name: &str) -> RemoteResult<storage::MergeFieldKind> {
        let text = self.string(name)?;
        storage::MergeFieldKind::decode(&text).ok_or_else(|| self.invalid(name, "a field kind"))
    }

    /// A lowercase hex string of exactly `digits` digits; `nonzero` refuses all zeros.
    pub(crate) fn hex(&mut self, name: &str, digits: usize, nonzero: bool) -> RemoteResult<String> {
        let text = self.string(name)?;
        (text.len() == digits
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && (!nonzero || text.bytes().any(|byte| byte != b'0')))
        .then_some(text)
        .ok_or_else(|| self.invalid(name, "lowercase hex"))
    }
}

/// Builds a JSON value as `serde_json` does, but refuses a key an object names twice.
struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = JsonValue;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<JsonValue, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = JsonValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_bool<E>(self, value: bool) -> Result<JsonValue, E> {
        Ok(JsonValue::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<JsonValue, E> {
        Ok(JsonValue::String(value.to_owned()))
    }

    fn visit_unit<E>(self) -> Result<JsonValue, E> {
        Ok(JsonValue::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonValue, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Strict)? {
            items.push(item);
        }
        Ok(JsonValue::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonValue, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(serde::de::Error::custom(format!("duplicate field `{key}`")));
            }
            let value = map.next_value_seed(Strict)?;
            fields.insert(key, value);
        }
        Ok(JsonValue::Object(fields))
    }
}

#[cfg(test)]
mod tests {
    use hegel::generators as gs;
    use serde_json::json;

    use super::*;

    fn at(value: JsonValue) -> Fields {
        let mut map = Map::new();
        map.insert("at".to_owned(), value);
        Fields::open(JsonValue::Object(map), "test").unwrap()
    }

    fn absent() -> Fields {
        Fields::open(json!({}), "test").unwrap()
    }

    /// What `read` answers for the field present as each value, and absent.
    fn reads<T: std::fmt::Debug + PartialEq>(
        read: &dyn Fn(&mut Fields) -> RemoteResult<T>,
        cases: &[(JsonValue, Option<T>)],
        missing: Option<&T>,
    ) {
        for (value, expected) in cases {
            assert_eq!(read(&mut at(value.clone())).ok(), *expected, "{value}");
        }
        assert_eq!(read(&mut absent()).ok().as_ref(), missing, "absent");
    }

    fn int64(value: i64) -> JsonValue {
        JsonValue::from(Value::Int64(value))
    }

    #[test]
    fn an_object_opens_and_an_exact_one_names_only_its_fields() {
        assert!(Fields::open(json!([]), "test").is_err());
        assert!(Fields::open(json!(null), "test").is_err());
        assert!(Fields::exact(json!({ "a": 1, "b": 2 }), "test", &["a", "b"]).is_ok());
        assert!(Fields::exact(json!({ "a": 1, "c": 2 }), "test", &["a", "b"]).is_err());
        assert!(Fields::exact(json!(7), "test", &["a"]).is_err());
    }

    #[test]
    fn a_field_is_present_optional_or_required_by_its_null() {
        reads(
            &|fields| Ok(fields.present("at")),
            &[(json!(null), Some(Some(json!(null))))],
            Some(&None),
        );
        reads(
            &|fields| Ok(fields.optional("at")),
            &[(json!(null), Some(None)), (json!(1), Some(Some(json!(1))))],
            Some(&None),
        );
        reads(
            &|fields| fields.required("at"),
            &[(json!(null), Some(json!(null))), (json!(1), Some(json!(1)))],
            None,
        );
    }

    #[test]
    fn text_fields_read_strings_and_refuse_everything_else() {
        reads(
            &|fields| fields.string("at"),
            &[
                (json!("x"), Some("x".to_owned())),
                (json!(7), None),
                (json!(null), None),
            ],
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
            &|fields| fields.present_string("at"),
            &[
                (json!("x"), Some(Some("x".to_owned()))),
                (json!(null), None),
                (json!(7), None),
            ],
            Some(&None),
        );
        reads(
            &|fields| fields.text("at"),
            &[
                (json!("x"), Some("x".to_owned())),
                (json!(""), None),
                (json!(7), None),
            ],
            None,
        );
        reads(
            &|fields| fields.strings("at"),
            &[
                (
                    json!(["a", "b"]),
                    Some(vec!["a".to_owned(), "b".to_owned()]),
                ),
                (json!([]), Some(Vec::new())),
                (json!(["a", 1]), None),
                (json!("a"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.optional_strings("at"),
            &[
                (json!(["a"]), Some(vec!["a".to_owned()])),
                (json!([1]), None),
                (json!(null), None),
                (json!("a"), None),
            ],
            Some(&Vec::new()),
        );
        reads(
            &|fields| fields.array("at"),
            &[(json!([1]), Some(vec![json!(1)])), (json!({}), None)],
            None,
        );
    }

    #[test]
    fn numbers_read_exactly_the_kind_they_name() {
        reads(
            &|fields| fields.f64("at"),
            &[
                (json!(1.5), Some(1.5)),
                (json!(2), Some(2.0)),
                (json!("1"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.i64("at"),
            &[
                (json!(5), Some(5)),
                (json!(-5), Some(-5)),
                (json!(1.5), None),
                (json!("5"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.usize("at"),
            &[
                (json!(3), Some(3)),
                (json!(0), Some(0)),
                (json!(-1), None),
                (json!(1.5), None),
                (json!("3"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.index("at"),
            &[
                (json!(3), Some(3)),
                (json!(42.0), Some(42)),
                (int64(7), Some(7)),
                (
                    json!({ "$integer": int64(9)["$integer"], "other": 1 }),
                    Some(9),
                ),
                (int64(-7), None),
                (json!(-1.0), None),
                (json!(1.5), None),
                (json!(1e300), None),
                (json!({ "$integer": 7 }), None),
                (json!({ "$integer": "not base64" }), None),
                (json!({}), None),
                (json!("7"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.boolean("at"),
            &[
                (json!(true), Some(true)),
                (json!(false), Some(false)),
                (json!("true"), None),
            ],
            None,
        );
        reads(
            &|fields| fields.optional_boolean("at"),
            &[
                (json!(true), Some(Some(true))),
                (json!(false), Some(Some(false))),
                (json!(null), Some(None)),
                (json!(1), None),
            ],
            Some(&None),
        );
    }

    #[test]
    fn bytes_read_only_the_convex_marker() {
        let cases = [
            (json!({ "$bytes": "AQID" }), Some(vec![1, 2, 3])),
            (json!({ "$bytes": "" }), Some(Vec::new())),
            (json!({ "$bytes": "not base64!" }), None),
            (json!({ "$bytes": "AQID", "more": 1 }), None),
            (json!({ "$bytes": 1 }), None),
            (json!("AQID"), None),
            (json!([1, 2, 3]), None),
        ];
        reads(&|fields| fields.bytes("at"), &cases, None);
        let mut optional = cases
            .iter()
            .map(|(value, bytes)| (value.clone(), bytes.clone().map(Some)))
            .collect::<Vec<_>>();
        optional.push((json!(null), Some(None)));
        reads(
            &|fields| fields.optional_bytes("at"),
            &optional,
            Some(&None),
        );
    }

    #[test]
    fn a_cursor_is_null_or_nonempty_text() {
        let cases = [
            (json!("c1"), Some(Some("c1".to_owned()))),
            (json!(null), Some(None)),
            (json!(""), None),
            (json!(7), None),
        ];
        reads(&|fields| fields.cursor("at"), &cases, None);
        reads(&|fields| fields.optional_cursor("at"), &cases, Some(&None));
    }

    #[test]
    fn kinds_and_hex_read_their_closed_spellings() {
        for kind in [
            storage::MergeFieldKind::Count,
            storage::MergeFieldKind::Set,
            storage::MergeFieldKind::Doc,
            storage::MergeFieldKind::Text,
        ] {
            assert_eq!(at(json!(kind.as_wire())).kind("at").unwrap(), kind);
        }
        assert!(at(json!("texts")).kind("at").is_err());
        let hex = |value: &str, digits, nonzero| at(json!(value)).hex("at", digits, nonzero).ok();
        assert_eq!(hex("0a1f", 4, true).as_deref(), Some("0a1f"));
        assert_eq!(hex("0000", 4, false).as_deref(), Some("0000"));
        assert_eq!(hex("0000", 4, true), None);
        assert_eq!(hex("0a1", 4, false), None);
        assert_eq!(hex("0a1f0", 4, false), None);
        assert_eq!(hex("0A1F", 4, false), None);
        assert_eq!(hex("0g1f", 4, false), None);
        assert_eq!(hex("9:1f", 4, false), None);
        assert!(at(json!(7)).hex("at", 4, false).is_err());
    }

    fn draw(tc: &hegel::TestCase, depth: usize) -> JsonValue {
        match tc.draw(gs::integers::<u8>().max_value(if depth == 0 { 4 } else { 6 })) {
            0 => JsonValue::Null,
            1 => JsonValue::Bool(tc.draw(gs::booleans())),
            2 => JsonValue::from(tc.draw(gs::integers::<i64>())),
            3 => {
                JsonValue::from(tc.draw(gs::floats::<f64>().allow_nan(false).allow_infinity(false)))
            }
            4 => JsonValue::String(tc.draw(gs::text().max_size(6))),
            5 => JsonValue::Array(
                (0..tc.draw(gs::integers::<usize>().max_value(3)))
                    .map(|_| draw(tc, depth - 1))
                    .collect(),
            ),
            _ => JsonValue::Object(
                (0..tc.draw(gs::integers::<usize>().max_value(3)))
                    .map(|_| (tc.draw(gs::text().max_size(3)), draw(tc, depth - 1)))
                    .collect(),
            ),
        }
    }

    /// The strict parse reads every JSON text as `serde_json` does, refusing only a key an
    /// object names twice.
    #[test]
    fn a_parse_reads_json_as_serde_json_does() {
        hegel::Hegel::new(|tc: hegel::TestCase| {
            let value = draw(&tc, 3);
            let text = value.to_string();
            assert_eq!(
                Fields::parse(&text, "test").unwrap(),
                serde_json::from_str::<JsonValue>(&text).unwrap()
            );
        })
        .settings(::testkit::settings(200))
        .run();
    }

    #[test]
    fn a_parse_refuses_a_key_named_twice_at_any_depth() {
        assert!(Fields::parse(r#"{"a":1,"b":{"c":2}}"#, "test").is_ok());
        assert!(Fields::parse(r#"{"a":1,"a":2}"#, "test").is_err());
        assert!(Fields::parse(r#"{"b":[{"c":1,"c":1}]}"#, "test").is_err());
        assert!(Fields::parse(r#"{"a":1} trailing"#, "test").is_err());
        let refused = Strict
            .deserialize(serde::de::value::BytesDeserializer::<serde::de::value::Error>::new(b"x"))
            .unwrap_err();
        assert!(refused.to_string().contains("expected JSON"), "{refused}");
    }
}
