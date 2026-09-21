use std::fmt::Display;

use serde::{
    de::DeserializeOwned,
    ser::{
        self, Impossible, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
        SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
    },
    Deserialize, Serialize,
};

use crate::{BridgeError, BridgeResult};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(Serialize))]
pub(crate) struct Request {
    #[serde(rename = "bridgeContractId")]
    bridge_contract_id: String,
    pub operation: String,
    pub json: String,
    #[serde(default, with = "base64_buffers")]
    pub buffers: Vec<Vec<u8>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
pub(crate) struct Response {
    pub ok: bool,
    pub json: String,
    #[serde(with = "base64_buffers")]
    pub buffers: Vec<Vec<u8>>,
    pub error: Option<ResponseError>,
    #[serde(rename = "bridgeContractId")]
    bridge_contract_id: String,
}

#[cfg(test)]
impl Request {
    pub(crate) fn new(operation: &str, json: &str, buffers: Vec<Vec<u8>>) -> Self {
        Self {
            bridge_contract_id: storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.to_owned(),
            operation: operation.to_owned(),
            json: json.to_owned(),
            buffers,
        }
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
pub(crate) struct ResponseError {
    pub code: String,
    pub message: String,
}

impl Response {
    fn new(ok: bool, json: String, buffers: Vec<Vec<u8>>, error: Option<ResponseError>) -> Self {
        Self {
            ok,
            json,
            buffers,
            error,
            bridge_contract_id: storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.to_owned(),
        }
    }

    #[cfg(test)]
    pub(crate) fn decode(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
    }

    pub(crate) fn value(value: &impl Serialize) -> BridgeResult<Self> {
        Self::with_buffers(value, Vec::new())
    }

    pub(crate) fn bytes(value: Option<Vec<u8>>) -> Self {
        let (json, buffers) = value.map_or_else(
            || ("null".to_owned(), Vec::new()),
            |bytes| (r#"{"$buffer":0}"#.to_owned(), vec![bytes]),
        );
        Self::new(true, json, buffers, None)
    }

    pub(crate) fn with_buffers(
        value: &impl Serialize,
        buffers: Vec<Vec<u8>>,
    ) -> BridgeResult<Self> {
        let value = wire_value(value)?;
        Ok(Self::new(
            true,
            serde_json::to_string(&value)?,
            buffers,
            None,
        ))
    }

    pub(crate) fn failure(error: &BridgeError) -> Self {
        Self::new(
            false,
            "null".to_owned(),
            Vec::new(),
            Some(ResponseError {
                code: error.code().to_owned(),
                message: error.to_string(),
            }),
        )
    }
}

/// The envelope's buffers as base64 text, since JSON has no bytes of its own.
mod base64_buffers {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        buffers: &[Vec<u8>],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        buffers
            .iter()
            .map(base64::encode)
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Vec<u8>>, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|text| base64::decode(text).map_err(serde::de::Error::custom))
            .collect()
    }
}

pub(crate) fn decode_request(bytes: &[u8]) -> BridgeResult<Request> {
    let request: Request = serde_json::from_slice(bytes)
        .map_err(|error| BridgeError::Protocol(format!("invalid request envelope: {error}")))?;
    if request.bridge_contract_id != storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID {
        return Err(BridgeError::Protocol(
            "mobile bridge contract mismatch; rebuild the native application".to_owned(),
        ));
    }
    Ok(request)
}

// The envelope holds only text, flags, and base64, none of which serde_json can refuse.
pub(crate) fn encode_response(response: &Response) -> Vec<u8> {
    serde_json::to_vec(response).unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn encode_request(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).expect("a request envelope serializes")
}

pub(crate) fn payload<T: DeserializeOwned>(request: &Request) -> BridgeResult<T> {
    let mut value: serde_json::Value = serde_json::from_str(&request.json)?;
    inflate(&mut value, &request.buffers)?;
    serde_json::from_value(value).map_err(BridgeError::from)
}

fn wire_value(value: &(impl Serialize + ?Sized)) -> Result<serde_json::Value, serde_json::Error> {
    value.serialize(WireValueSerializer).map(present)
}

// An absent `Option` is omitted from the struct that holds it, as the napi artifact omits it; it
// crosses as `null` only where nothing holds it: at the top level or inside a sequence or map.
const ABSENT: &str = "\u{0}absent";

fn absent(value: &serde_json::Value) -> bool {
    value.as_str() == Some(ABSENT)
}

fn present(value: serde_json::Value) -> serde_json::Value {
    if absent(&value) {
        serde_json::Value::Null
    } else {
        value
    }
}

struct WireValueSerializer;

struct SequenceSerializer {
    values: Vec<serde_json::Value>,
}

struct ObjectSerializer {
    fields: serde_json::Map<String, serde_json::Value>,
    next_key: Option<String>,
}

struct TupleVariantSerializer {
    name: String,
    values: Vec<serde_json::Value>,
}

struct StructVariantSerializer {
    name: String,
    fields: serde_json::Map<String, serde_json::Value>,
}

fn serialization_error(message: impl Display) -> serde_json::Error {
    <serde_json::Error as ser::Error>::custom(message)
}

// JavaScript keeps an integer exact up to 2^53 - 1; anything beyond travels as its digits.
const MAX_SAFE_INTEGER: u128 = 9_007_199_254_740_991;

fn integer(value: i128) -> serde_json::Value {
    match i64::try_from(value) {
        Ok(exact) if value.unsigned_abs() <= MAX_SAFE_INTEGER => serde_json::Value::from(exact),
        _ => serde_json::json!({"$integer": value.to_string()}),
    }
}

fn unsigned_integer(value: u128) -> serde_json::Value {
    match u64::try_from(value) {
        Ok(exact) if value <= MAX_SAFE_INTEGER => serde_json::Value::from(exact),
        _ => serde_json::json!({"$integer": value.to_string()}),
    }
}

fn float(value: f64) -> Result<serde_json::Value, serde_json::Error> {
    if value.is_finite() && value.to_bits() != (-0.0_f64).to_bits() {
        return serde_json::Number::from_f64(value)
            .map(serde_json::Value::Number)
            .ok_or_else(|| serialization_error("finite float must be a JSON number"));
    }
    Ok(serde_json::json!({"$float": format!("{:016x}", value.to_bits())}))
}

impl ser::Serializer for WireValueSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;
    type SerializeSeq = SequenceSerializer;
    type SerializeTuple = SequenceSerializer;
    type SerializeTupleStruct = SequenceSerializer;
    type SerializeTupleVariant = TupleVariantSerializer;
    type SerializeMap = ObjectSerializer;
    type SerializeStruct = ObjectSerializer;
    type SerializeStructVariant = StructVariantSerializer;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::Bool(value))
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        Ok(integer(i128::from(value)))
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        Ok(integer(i128::from(value)))
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        Ok(integer(i128::from(value)))
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        Ok(integer(i128::from(value)))
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        Ok(integer(value))
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        Ok(unsigned_integer(u128::from(value)))
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        Ok(unsigned_integer(u128::from(value)))
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        Ok(unsigned_integer(u128::from(value)))
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        Ok(unsigned_integer(u128::from(value)))
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        Ok(unsigned_integer(value))
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        float(f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        float(value)
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::String(value.to_string()))
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::String(value.to_owned()))
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::Array(
            value.iter().copied().map(serde_json::Value::from).collect(),
        ))
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::String(ABSENT.to_owned()))
    }

    fn serialize_some<T>(self, value: &T) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        wire_value(value)
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::Null)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        self.serialize_unit()
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        wire_value(value)
    }

    fn serialize_newtype_variant<T>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        let mut fields = serde_json::Map::new();
        fields.insert(variant.to_owned(), wire_value(value)?);
        Ok(serde_json::Value::Object(fields))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(SequenceSerializer {
            values: Vec::with_capacity(len.unwrap_or_default()),
        })
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Ok(TupleVariantSerializer {
            name: variant.to_owned(),
            values: Vec::with_capacity(len),
        })
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Ok(ObjectSerializer {
            fields: serde_json::Map::new(),
            next_key: None,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        self.serialize_map(None)
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Ok(StructVariantSerializer {
            name: variant.to_owned(),
            fields: serde_json::Map::new(),
        })
    }
}

impl SerializeSeq for SequenceSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_element<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        self.values.push(wire_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::Array(self.values))
    }
}

impl SerializeTuple for SequenceSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_element<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        SerializeSeq::end(self)
    }
}

impl SerializeTupleStruct for SequenceSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_field<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        SerializeSeq::end(self)
    }
}

impl SerializeTupleVariant for TupleVariantSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_field<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        self.values.push(wire_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        let mut fields = serde_json::Map::new();
        fields.insert(self.name, serde_json::Value::Array(self.values));
        Ok(serde_json::Value::Object(fields))
    }
}

impl SerializeMap for ObjectSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_key<T>(&mut self, key: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        self.next_key = Some(key.serialize(MapKeySerializer)?);
        Ok(())
    }

    fn serialize_value<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        let key = self
            .next_key
            .take()
            .ok_or_else(|| serialization_error("map value serialized before its key"))?;
        self.fields.insert(key, wire_value(value)?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        if self.next_key.is_some() {
            return Err(serialization_error("map key missing a value"));
        }
        Ok(serde_json::Value::Object(self.fields))
    }
}

impl SerializeStruct for ObjectSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        let value = value.serialize(WireValueSerializer)?;
        if !absent(&value) {
            self.fields.insert(key.to_owned(), value);
        }
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(serde_json::Value::Object(self.fields))
    }
}

impl SerializeStructVariant for StructVariantSerializer {
    type Ok = serde_json::Value;
    type Error = serde_json::Error;

    fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error>
    where
        T: ?Sized + Serialize,
    {
        let value = value.serialize(WireValueSerializer)?;
        if !absent(&value) {
            self.fields.insert(key.to_owned(), value);
        }
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        let mut fields = serde_json::Map::new();
        fields.insert(self.name, serde_json::Value::Object(self.fields));
        Ok(serde_json::Value::Object(fields))
    }
}

struct MapKeySerializer;

fn map_key_error() -> serde_json::Error {
    serialization_error("key must be a string")
}

impl ser::Serializer for MapKeySerializer {
    type Ok = String;
    type Error = serde_json::Error;
    type SerializeSeq = Impossible<String, serde_json::Error>;
    type SerializeTuple = Impossible<String, serde_json::Error>;
    type SerializeTupleStruct = Impossible<String, serde_json::Error>;
    type SerializeTupleVariant = Impossible<String, serde_json::Error>;
    type SerializeMap = Impossible<String, serde_json::Error>;
    type SerializeStruct = Impossible<String, serde_json::Error>;
    type SerializeStructVariant = Impossible<String, serde_json::Error>;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        if value.is_finite() {
            Ok(value.to_string())
        } else {
            Err(serialization_error("float key must be finite"))
        }
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        if value.is_finite() {
            Ok(value.to_string())
        } else {
            Err(serialization_error("float key must be finite"))
        }
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_string())
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        Ok(value.to_owned())
    }

    fn serialize_bytes(self, _value: &[u8]) -> Result<Self::Ok, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_some<T>(self, _value: &T) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        Err(map_key_error())
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Ok(variant.to_owned())
    }

    fn serialize_newtype_struct<T>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T>(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Serialize,
    {
        Err(map_key_error())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Err(map_key_error())
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(map_key_error())
    }

    fn collect_str<T>(self, value: &T) -> Result<Self::Ok, Self::Error>
    where
        T: ?Sized + Display,
    {
        Ok(value.to_string())
    }
}

fn inflate(value: &mut serde_json::Value, buffers: &[Vec<u8>]) -> BridgeResult<()> {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                inflate(value, buffers)?;
            }
        }
        serde_json::Value::Object(fields) => {
            if fields.len() == 1 {
                if let Some(index) = fields.get("$buffer").and_then(serde_json::Value::as_u64) {
                    let bytes = usize::try_from(index)
                        .ok()
                        .and_then(|index| buffers.get(index))
                        .ok_or_else(|| {
                            BridgeError::Protocol(format!("buffer index {index} is out of range"))
                        })?;
                    *value = serde_json::Value::Array(
                        bytes
                            .iter()
                            .copied()
                            .map(|byte| serde_json::Value::from(u64::from(byte)))
                            .collect(),
                    );
                    return Ok(());
                }
                if let Some(integer) = fields.get("$integer").and_then(serde_json::Value::as_str) {
                    *value = if integer.starts_with('-') {
                        serde_json::Value::from(integer.parse::<i64>().map_err(|error| {
                            BridgeError::Protocol(format!("invalid integer marker: {error}"))
                        })?)
                    } else {
                        serde_json::Value::from(integer.parse::<u64>().map_err(|error| {
                            BridgeError::Protocol(format!("invalid integer marker: {error}"))
                        })?)
                    };
                    return Ok(());
                }
            }
            for value in fields.values_mut() {
                inflate(value, buffers)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::{ser::SerializeMap, Deserialize, Serialize, Serializer};

    use super::{
        decode_request, encode_request, encode_response, payload, Request, Response, ResponseError,
    };

    #[derive(Deserialize)]
    struct Binary {
        bytes: Vec<u8>,
    }

    #[derive(Serialize)]
    struct ResponseMarkers {
        integer: u64,
        nan: f64,
        positive_infinity: f64,
        negative_infinity: f64,
        negative_zero: f64,
    }

    #[derive(Serialize)]
    struct Newtype(f64);

    #[derive(Serialize)]
    enum Forms {
        Unit,
        Newtype(f64),
        Tuple(f64, Option<f64>),
        Struct { value: f64 },
    }

    #[derive(Serialize)]
    struct CompoundForms {
        bytes: Vec<u8>,
        map: BTreeMap<u8, f64>,
        newtype: Newtype,
        optional: Option<f64>,
        sequence: Vec<f64>,
        tuple: (f64, f64),
        unit: (),
        variants: Vec<Forms>,
        float32: f32,
    }

    struct FloatMapKey(f64);

    impl Serialize for FloatMapKey {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry(&self.0, &())?;
            map.end()
        }
    }

    #[derive(Deserialize)]
    struct RequestVector {
        buffers: Vec<Vec<u8>>,
        text: String,
        json: serde_json::Value,
        operation: String,
    }

    #[derive(Deserialize)]
    struct RejectionVector {
        text: String,
    }

    #[derive(Deserialize)]
    struct ResponseErrorVector {
        code: String,
        message: String,
    }

    #[derive(Deserialize)]
    struct ResponseVector {
        buffers: Vec<Vec<u8>>,
        error: Option<ResponseErrorVector>,
        text: String,
        json: serde_json::Value,
        ok: bool,
    }

    #[derive(Deserialize)]
    struct Corpus {
        #[serde(rename = "contractRejections")]
        contract_rejections: Vec<RejectionVector>,
        malformed: Vec<RejectionVector>,
        requests: Vec<RequestVector>,
        responses: Vec<ResponseVector>,
    }

    #[test]
    fn request_round_trips_and_inflates_binary_marker() {
        let encoded = encode_request(&request(
            "blobWrite",
            r#"{"bytes":{"$buffer":0}}"#,
            vec![vec![1, 2, 3]],
        ));
        let request = decode_request(&encoded).expect("request should decode");
        let value: Binary = payload(&request).expect("binary marker should decode");
        assert_eq!(value.bytes, [1, 2, 3]);
    }

    #[test]
    fn request_rejects_a_foreign_bridge_contract() {
        let mut encoded = encode_request(&request("setup", "[]", Vec::new()));
        let expected = storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.as_bytes();
        let start = encoded
            .windows(expected.len())
            .position(|window| window == expected)
            .expect("encoded bridge contract");
        encoded[start..start + expected.len()].fill(b'0');

        let error = decode_request(&encoded).expect_err("foreign bridge contract must fail");
        assert!(error.to_string().contains("rebuild the native application"));
    }

    #[test]
    fn payload_preserves_non_finite_float_bits() {
        let request = request(
            "commit",
            r#"{"real":{"$float":"fff0000000000000"}}"#,
            Vec::new(),
        );
        let value: storage::ColValue = payload(&request).expect("float marker should decode");
        let storage::ColValue::Real(real) = value else {
            panic!("float marker should decode as a real");
        };
        assert_eq!(real.to_bits(), f64::NEG_INFINITY.to_bits());
    }

    #[test]
    fn payload_preserves_full_unsigned_integer_range() {
        let request = request(
            "setup",
            r#"{"value":{"$integer":"18446744073709551615"}}"#,
            Vec::new(),
        );
        let value: serde_json::Value = payload(&request).expect("u64 marker should decode");
        assert_eq!(value["value"].as_u64(), Some(u64::MAX));
    }

    #[test]
    fn request_corpus_decodes_current_typescript_frames() {
        let corpus = request_corpus();
        for vector in corpus.requests {
            let request =
                decode_request(vector.text.as_bytes()).expect("request vector should decode");
            assert_eq!(request.operation, vector.operation);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&request.json)
                    .expect("request JSON should parse"),
                vector.json
            );
            assert_eq!(request.buffers, vector.buffers);
        }
    }

    #[test]
    fn request_corpus_rejects_malformed_and_foreign_contract_frames() {
        let corpus = request_corpus();
        for vector in corpus
            .malformed
            .iter()
            .chain(corpus.contract_rejections.iter())
        {
            assert!(decode_request(vector.text.as_bytes()).is_err());
        }
    }

    #[test]
    fn response_corpus_matches_current_rust_encoder() {
        let corpus = request_corpus();
        for vector in corpus.responses {
            let response = Response::new(
                vector.ok,
                serde_json::to_string(&vector.json).expect("response JSON should encode"),
                vector.buffers,
                vector.error.map(|error| ResponseError {
                    code: error.code,
                    message: error.message,
                }),
            );
            assert_eq!(encode_response(&response), vector.text.as_bytes());
        }
    }

    #[test]
    fn response_constructors_preserve_transport_markers_and_side_channels() {
        let values = Response::value(&ResponseMarkers {
            integer: 9_007_199_254_740_993,
            nan: f64::NAN,
            positive_infinity: f64::INFINITY,
            negative_infinity: f64::NEG_INFINITY,
            negative_zero: -0.0,
        })
        .expect("response values should encode");
        assert_eq!(
            values.json,
            r#"{"integer":{"$integer":"9007199254740993"},"nan":{"$float":"7ff8000000000000"},"positive_infinity":{"$float":"7ff0000000000000"},"negative_infinity":{"$float":"fff0000000000000"},"negative_zero":{"$float":"8000000000000000"}}"#
        );
        let bytes = Response::bytes(Some(vec![4, 5]));
        assert_eq!(bytes.json, r#"{"$buffer":0}"#);
        assert_eq!(bytes.buffers, [vec![4, 5]]);
        let failure = Response::failure(&crate::BridgeError::Storage("write rejected".to_owned()));
        assert_eq!(failure.error.expect("failure error").code, "storage");
    }

    #[test]
    fn response_values_preserve_markers_through_serde_compound_forms() {
        let values = Response::value(&CompoundForms {
            bytes: vec![1, 2],
            map: BTreeMap::from([(7, -0.0)]),
            newtype: Newtype(f64::NAN),
            optional: Some(f64::INFINITY),
            sequence: vec![f64::NEG_INFINITY],
            tuple: (-0.0, f64::NAN),
            unit: (),
            variants: vec![
                Forms::Unit,
                Forms::Newtype(f64::INFINITY),
                Forms::Tuple(f64::NEG_INFINITY, Some(-0.0)),
                Forms::Struct { value: f64::NAN },
            ],
            float32: -0.0,
        })
        .expect("compound forms should encode");
        let value: serde_json::Value =
            serde_json::from_str(&values.json).expect("response JSON should parse");

        assert_eq!(value["bytes"], serde_json::json!([1, 2]));
        assert_eq!(value["map"]["7"]["$float"], "8000000000000000");
        assert_eq!(value["newtype"]["$float"], "7ff8000000000000");
        assert_eq!(value["optional"]["$float"], "7ff0000000000000");
        assert_eq!(value["sequence"][0]["$float"], "fff0000000000000");
        assert_eq!(value["tuple"][0]["$float"], "8000000000000000");
        assert_eq!(value["tuple"][1]["$float"], "7ff8000000000000");
        assert_eq!(value["unit"], serde_json::Value::Null);
        assert_eq!(value["variants"][0], "Unit");
        assert_eq!(
            value["variants"][1]["Newtype"]["$float"],
            "7ff0000000000000"
        );
        assert_eq!(
            value["variants"][2]["Tuple"][0]["$float"],
            "fff0000000000000"
        );
        assert_eq!(
            value["variants"][2]["Tuple"][1]["$float"],
            "8000000000000000"
        );
        assert_eq!(
            value["variants"][3]["Struct"]["value"]["$float"],
            "7ff8000000000000"
        );
        assert_eq!(value["float32"]["$float"], "8000000000000000");

        let invalid_map = BTreeMap::from([(vec![1], 1)]);
        assert!(Response::value(&invalid_map).is_err());
    }

    #[test]
    fn response_map_keys_match_serde_json() {
        let finite = FloatMapKey(1.5);
        assert_eq!(
            Response::value(&finite)
                .expect("finite float key should encode")
                .json,
            serde_json::to_string(&finite).expect("serde_json should encode finite float key")
        );
        assert!(Response::value(&FloatMapKey(f64::NAN)).is_err());
        assert!(serde_json::to_value(FloatMapKey(f64::NAN)).is_err());
    }

    fn request_corpus() -> Corpus {
        serde_json::from_str(include_str!("../../../protocol/mobile/envelopes.json"))
            .expect("mobile envelope corpus should parse")
    }

    fn request(operation: &str, json: &str, buffers: Vec<Vec<u8>>) -> Request {
        Request::new(operation, json, buffers)
    }
}
