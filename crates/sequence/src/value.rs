//! The values a collaborative field holds where they are plain, and the one byte form the digest,
//! a set's member key and every wire message write them in: fixed-width big-endian integers,
//! `lp(x) = u32be(len) ‖ x`, and a tag before each value. `sequence/kinds/value.ts` writes the same
//! bytes.

use std::collections::BTreeMap;

use crate::id::{Hash, Scalar, SCALAR};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(BTreeMap<String, Value>),
}

impl Value {
    pub fn encode(&self, out: &mut Bytes) {
        match self {
            Self::Null => out.u8(0),
            Self::Bool(false) => out.u8(1),
            Self::Bool(true) => out.u8(2),
            Self::Num(number) => {
                out.u8(3);
                out.0.extend_from_slice(&number.to_bits().to_be_bytes());
            }
            Self::Str(text) => {
                out.u8(4);
                out.str(text);
            }
            Self::Arr(items) => {
                out.u8(5);
                out.len(items.len());
                for item in items {
                    item.encode(out);
                }
            }
            Self::Obj(fields) => {
                out.u8(6);
                out.len(fields.len());
                for (key, value) in fields {
                    out.str(key);
                    value.encode(out);
                }
            }
        }
    }

    /// The value's bytes: a set's member key, and what two values are compared by.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Bytes::default();
        self.encode(&mut out);
        out.0
    }

    /// `val(v) = H(value, encode(v))`.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        Hash::of("value", &[&self.bytes()])
    }

    #[must_use]
    pub fn str(text: &str) -> Self {
        Self::Str(text.to_owned())
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(fields) => fields.get(key),
            _ => None,
        }
    }

    #[must_use]
    pub fn items(&self) -> &[Self] {
        match self {
            Self::Arr(items) => items,
            _ => &[],
        }
    }

    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Str(text) => text,
            _ => "",
        }
    }

    #[must_use]
    pub fn number(&self) -> f64 {
        match self {
            Self::Num(number) => *number,
            _ => 0.0,
        }
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// An element id as an application reads it: the 25 bytes in lowercase hex.
#[must_use]
pub fn hex(id: &Scalar) -> String {
    let mut out = String::with_capacity(SCALAR * 2);
    for byte in id.bytes() {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 15)]));
    }
    out
}

/// The element an application's `_id` names, when it is one.
#[must_use]
pub fn unhex(text: &str) -> Option<Scalar> {
    if text.len() != SCALAR * 2 {
        return None;
    }
    let mut bytes = [0u8; SCALAR];
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Scalar::decode(&bytes)
}

/// The writer every message and digest input is framed by.
#[derive(Default)]
pub struct Bytes(pub Vec<u8>);

impl Bytes {
    pub fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn len(&mut self, value: usize) {
        self.u32(u32::try_from(value).unwrap_or(u32::MAX));
    }

    pub fn lp(&mut self, bytes: &[u8]) {
        self.len(bytes.len());
        self.0.extend_from_slice(bytes);
    }

    pub fn str(&mut self, text: &str) {
        self.lp(text.as_bytes());
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    pub fn id(&mut self, id: &Scalar) {
        self.0.extend_from_slice(&id.bytes());
    }

    pub fn opt_id(&mut self, id: Option<&Scalar>) {
        match id {
            None => self.u8(0),
            Some(id) => {
                self.u8(1);
                self.id(id);
            }
        }
    }

    pub fn opt_value(&mut self, value: Option<&Value>) {
        match value {
            None => self.u8(0),
            Some(value) => {
                self.u8(1);
                value.encode(self);
            }
        }
    }
}
