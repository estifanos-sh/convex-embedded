use std::fmt::Display;

use serde::{
    de::DeserializeOwned,
    ser::{
        self, Impossible, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
        SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
    },
    Serialize,
};

use crate::{BridgeError, BridgeResult};

#[derive(Debug)]
pub(crate) struct Request {
    pub operation: String,
    pub json: String,
    pub buffers: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub(crate) struct Response {
    pub ok: bool,
    pub json: String,
    pub buffers: Vec<Vec<u8>>,
    pub error: Option<ResponseError>,
}

#[derive(Debug)]
pub(crate) struct ResponseError {
    pub code: String,
    pub message: String,
}

impl Response {
    pub(crate) fn value(value: &impl Serialize) -> BridgeResult<Self> {
        let value = wire_value(value)?;
        Ok(Self {
            ok: true,
            json: serde_json::to_string(&value)?,
            buffers: Vec::new(),
            error: None,
        })
    }

    pub(crate) fn bytes(value: Option<Vec<u8>>) -> Self {
        let (json, buffers) = value.map_or_else(
            || ("null".to_owned(), Vec::new()),
            |bytes| (r#"{"$buffer":0}"#.to_owned(), vec![bytes]),
        );
        Self {
            ok: true,
            json,
            buffers,
            error: None,
        }
    }

    pub(crate) fn with_buffers(
        value: &impl Serialize,
        buffers: Vec<Vec<u8>>,
    ) -> BridgeResult<Self> {
        let value = wire_value(value)?;
        Ok(Self {
            ok: true,
            json: serde_json::to_string(&value)?,
            buffers,
            error: None,
        })
    }

    pub(crate) fn failure(error: &BridgeError) -> Self {
        Self {
            ok: false,
            json: "null".to_owned(),
            buffers: Vec::new(),
            error: Some(ResponseError {
                code: error.code().to_owned(),
                message: error.to_string(),
            }),
        }
    }
}

pub(crate) fn decode_request(bytes: &[u8]) -> BridgeResult<Request> {
    let mut reader = Reader::new(bytes);
    let fields = reader.map_len()?;
    let mut bridge_contract_id = None;
    let mut operation = None;
    let mut json = None;
    let mut buffers = None;
    for _ in 0..fields {
        match reader.string()?.as_str() {
            "bridgeContractId" => bridge_contract_id = Some(reader.string()?),
            "operation" => operation = Some(reader.string()?),
            "json" => json = Some(reader.string()?),
            "buffers" => {
                let len = reader.array_len()?;
                let mut values = Vec::with_capacity(len);
                for _ in 0..len {
                    values.push(reader.binary()?);
                }
                buffers = Some(values);
            }
            other => {
                return Err(BridgeError::Protocol(format!(
                    "unknown request envelope field {other}"
                )));
            }
        }
    }
    if !reader.is_finished() {
        return Err(BridgeError::Protocol(
            "request envelope has trailing bytes".to_owned(),
        ));
    }
    let bridge_contract_id = bridge_contract_id
        .ok_or_else(|| BridgeError::Protocol("request bridge contract is missing".to_owned()))?;
    if bridge_contract_id != storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID {
        return Err(BridgeError::Protocol(
            "mobile bridge contract mismatch; rebuild the native application".to_owned(),
        ));
    }
    Ok(Request {
        operation: operation
            .ok_or_else(|| BridgeError::Protocol("request operation is missing".to_owned()))?,
        json: json.ok_or_else(|| BridgeError::Protocol("request JSON is missing".to_owned()))?,
        buffers: buffers.unwrap_or_default(),
    })
}

pub(crate) fn encode_response(response: &Response) -> Vec<u8> {
    let mut bytes = Vec::new();
    map(&mut bytes, 5);
    string(&mut bytes, "ok");
    boolean(&mut bytes, response.ok);
    string(&mut bytes, "json");
    string(&mut bytes, &response.json);
    string(&mut bytes, "buffers");
    array(&mut bytes, response.buffers.len());
    for buffer in &response.buffers {
        binary(&mut bytes, buffer);
    }
    string(&mut bytes, "error");
    if let Some(error) = &response.error {
        map(&mut bytes, 2);
        string(&mut bytes, "code");
        string(&mut bytes, &error.code);
        string(&mut bytes, "message");
        string(&mut bytes, &error.message);
    } else {
        bytes.push(0xc0);
    }
    string(&mut bytes, "bridgeContractId");
    string(&mut bytes, storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID);
    bytes
}

#[cfg(test)]
pub(crate) fn encode_request(request: &Request) -> Vec<u8> {
    let mut bytes = Vec::new();
    map(&mut bytes, 4);
    string(&mut bytes, "bridgeContractId");
    string(&mut bytes, storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID);
    string(&mut bytes, "operation");
    string(&mut bytes, &request.operation);
    string(&mut bytes, "json");
    string(&mut bytes, &request.json);
    string(&mut bytes, "buffers");
    array(&mut bytes, request.buffers.len());
    for buffer in &request.buffers {
        binary(&mut bytes, buffer);
    }
    bytes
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

struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    fn is_finished(&self) -> bool {
        self.cursor == self.bytes.len()
    }

    fn byte(&mut self) -> BridgeResult<u8> {
        let byte =
            self.bytes.get(self.cursor).copied().ok_or_else(|| {
                BridgeError::Protocol("truncated MessagePack envelope".to_owned())
            })?;
        self.cursor += 1;
        Ok(byte)
    }

    fn take(&mut self, len: usize) -> BridgeResult<&'a [u8]> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or_else(|| BridgeError::Protocol("MessagePack length overflow".to_owned()))?;
        let value = self
            .bytes
            .get(self.cursor..end)
            .ok_or_else(|| BridgeError::Protocol("truncated MessagePack envelope".to_owned()))?;
        self.cursor = end;
        Ok(value)
    }

    fn map_len(&mut self) -> BridgeResult<usize> {
        let tag = self.byte()?;
        match tag {
            0x80..=0x8f => Ok(usize::from(tag & 0x0f)),
            0xde => Ok(usize::from(self.u16()?)),
            0xdf => usize::try_from(self.u32()?)
                .map_err(|_| BridgeError::Protocol("map is too large".to_owned())),
            _ => Err(BridgeError::Protocol("expected MessagePack map".to_owned())),
        }
    }

    fn array_len(&mut self) -> BridgeResult<usize> {
        let tag = self.byte()?;
        match tag {
            0x90..=0x9f => Ok(usize::from(tag & 0x0f)),
            0xdc => Ok(usize::from(self.u16()?)),
            0xdd => usize::try_from(self.u32()?)
                .map_err(|_| BridgeError::Protocol("array is too large".to_owned())),
            _ => Err(BridgeError::Protocol(
                "expected MessagePack array".to_owned(),
            )),
        }
    }

    fn string(&mut self) -> BridgeResult<String> {
        let tag = self.byte()?;
        let len = match tag {
            0xa0..=0xbf => usize::from(tag & 0x1f),
            0xd9 => usize::from(self.byte()?),
            0xda => usize::from(self.u16()?),
            0xdb => usize::try_from(self.u32()?)
                .map_err(|_| BridgeError::Protocol("string is too large".to_owned()))?,
            _ => {
                return Err(BridgeError::Protocol(
                    "expected MessagePack string".to_owned(),
                ));
            }
        };
        std::str::from_utf8(self.take(len)?)
            .map(str::to_owned)
            .map_err(|error| {
                BridgeError::Protocol(format!("MessagePack string is not UTF-8: {error}"))
            })
    }

    fn binary(&mut self) -> BridgeResult<Vec<u8>> {
        let tag = self.byte()?;
        let len = match tag {
            0xc4 => usize::from(self.byte()?),
            0xc5 => usize::from(self.u16()?),
            0xc6 => usize::try_from(self.u32()?)
                .map_err(|_| BridgeError::Protocol("binary value is too large".to_owned()))?,
            _ => {
                return Err(BridgeError::Protocol(
                    "expected MessagePack binary".to_owned(),
                ));
            }
        };
        Ok(self.take(len)?.to_vec())
    }

    fn u16(&mut self) -> BridgeResult<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().map_err(
            |_| BridgeError::Protocol("truncated u16".to_owned()),
        )?))
    }

    fn u32(&mut self) -> BridgeResult<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().map_err(
            |_| BridgeError::Protocol("truncated u32".to_owned()),
        )?))
    }
}

/// One msgpack length prefix. A format's fixed form carries lengths under `fixed`'s limit in its
/// tag byte; `narrow` is its 8-bit form when it has one; `wide` are its 16- and 32-bit forms.
fn length(
    bytes: &mut Vec<u8>,
    len: usize,
    fixed: Option<(u8, u8)>,
    narrow: Option<u8>,
    wide: [u8; 2],
) {
    let small = u8::try_from(len).ok();
    if let (Some((tag, limit)), Some(len)) = (fixed, small) {
        if len < limit {
            bytes.push(tag | len);
            return;
        }
    }
    if let (Some(tag), Some(len)) = (narrow, small) {
        bytes.extend_from_slice(&[tag, len]);
    } else if let Ok(len) = u16::try_from(len) {
        bytes.push(wide[0]);
        bytes.extend_from_slice(&len.to_be_bytes());
    } else {
        bytes.push(wide[1]);
        let len = u32::try_from(len).expect("a bridge payload stays below 4 GiB");
        bytes.extend_from_slice(&len.to_be_bytes());
    }
}

fn map(bytes: &mut Vec<u8>, len: usize) {
    length(bytes, len, Some((0x80, 16)), None, [0xde, 0xdf]);
}

fn array(bytes: &mut Vec<u8>, len: usize) {
    length(bytes, len, Some((0x90, 16)), None, [0xdc, 0xdd]);
}

fn string(bytes: &mut Vec<u8>, value: &str) {
    length(
        bytes,
        value.len(),
        Some((0xa0, 32)),
        Some(0xd9),
        [0xda, 0xdb],
    );
    bytes.extend_from_slice(value.as_bytes());
}

fn binary(bytes: &mut Vec<u8>, value: &[u8]) {
    length(bytes, value.len(), None, Some(0xc4), [0xc5, 0xc6]);
    bytes.extend_from_slice(value);
}

fn boolean(bytes: &mut Vec<u8>, value: bool) {
    bytes.push(if value { 0xc3 } else { 0xc2 });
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
        hex: String,
        json: serde_json::Value,
        operation: String,
    }

    #[derive(Deserialize)]
    struct RejectionVector {
        hex: String,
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
        hex: String,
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
        let encoded = encode_request(&Request {
            operation: "blobWrite".to_owned(),
            json: r#"{"bytes":{"$buffer":0}}"#.to_owned(),
            buffers: vec![vec![1, 2, 3]],
        });
        let request = decode_request(&encoded).expect("request should decode");
        let value: Binary = payload(&request).expect("binary marker should decode");
        assert_eq!(value.bytes, [1, 2, 3]);
    }

    #[test]
    fn request_rejects_a_foreign_bridge_contract() {
        let mut encoded = encode_request(&Request {
            operation: "setup".to_owned(),
            json: "[]".to_owned(),
            buffers: Vec::new(),
        });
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
        let request = Request {
            operation: "commit".to_owned(),
            json: r#"{"real":{"$float":"fff0000000000000"}}"#.to_owned(),
            buffers: Vec::new(),
        };
        let value: storage::ColValue = payload(&request).expect("float marker should decode");
        let storage::ColValue::Real(real) = value else {
            panic!("float marker should decode as a real");
        };
        assert_eq!(real.to_bits(), f64::NEG_INFINITY.to_bits());
    }

    #[test]
    fn payload_preserves_full_unsigned_integer_range() {
        let request = Request {
            operation: "setup".to_owned(),
            json: r#"{"value":{"$integer":"18446744073709551615"}}"#.to_owned(),
            buffers: Vec::new(),
        };
        let value: serde_json::Value = payload(&request).expect("u64 marker should decode");
        assert_eq!(value["value"].as_u64(), Some(u64::MAX));
    }

    #[test]
    fn request_corpus_decodes_current_typescript_frames() {
        let corpus = request_corpus();
        for vector in corpus.requests {
            let request = decode_request(&hex(&vector.hex)).expect("request vector should decode");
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
            assert!(decode_request(&hex(&vector.hex)).is_err());
        }
    }

    #[test]
    fn response_corpus_matches_current_rust_encoder() {
        let corpus = request_corpus();
        for vector in corpus.responses {
            let response = Response {
                ok: vector.ok,
                json: serde_json::to_string(&vector.json).expect("response JSON should encode"),
                buffers: vector.buffers,
                error: vector.error.map(|error| ResponseError {
                    code: error.code,
                    message: error.message,
                }),
            };
            assert_eq!(encode_response(&response), hex(&vector.hex));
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

    fn hex(value: &str) -> Vec<u8> {
        assert_eq!(value.len() % 2, 0, "hex vector has odd length");
        (0..value.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&value[index..index + 2], 16).expect("hex vector"))
            .collect()
    }
}
