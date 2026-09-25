//! An order-preserving, self-delimiting encoding of value tuples, as in `FoundationDB`'s tuple
//! layer: two encoded tuples compare bytewise as their values compare column by column, in
//! SQLite's cross-type order (NULL, then numbers, then text, then blobs). Text and blobs escape
//! `00` as `00 FF` and end with `00`; an integer is big-endian with its sign bit flipped; a float
//! is its IEEE bits flipped so they order as numbers. Integers and floats keep separate tags, so a
//! column holding both orders every integer before every float; no table mixes them.

use turso_core::{Numeric, Value};

use crate::error::StorageError;

const NULL: u8 = 0x00;
const INTEGER: u8 = 0x01;
const FLOAT: u8 = 0x02;
const TEXT: u8 = 0x03;
const BLOB: u8 = 0x04;
const SIGN: u64 = 0x8000_0000_0000_0000;

pub(crate) fn push(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(NULL),
        Value::Numeric(Numeric::Integer(int)) => {
            out.push(INTEGER);
            out.extend_from_slice(&(u64::from_be_bytes(int.to_be_bytes()) ^ SIGN).to_be_bytes());
        }
        Value::Numeric(Numeric::Float(float)) => {
            out.push(FLOAT);
            let bits = f64::from(*float).to_bits();
            let ordered = if bits & SIGN == 0 { bits ^ SIGN } else { !bits };
            out.extend_from_slice(&ordered.to_be_bytes());
        }
        Value::Text(text) => {
            out.push(TEXT);
            escaped(out, text.as_str().as_bytes());
        }
        Value::Blob(bytes) => {
            out.push(BLOB);
            escaped(out, bytes);
        }
    }
}

fn escaped(out: &mut Vec<u8>, bytes: &[u8]) {
    for &byte in bytes {
        out.push(byte);
        if byte == 0 {
            out.push(0xFF);
        }
    }
    out.push(0);
}

pub(crate) fn encode<'a>(values: impl IntoIterator<Item = &'a Value>) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        push(&mut out, value);
    }
    out
}

fn corrupt(detail: &str) -> StorageError {
    StorageError::Decode {
        expected: "stored tuple",
        index: 0,
        got: detail.to_owned(),
    }
}

/// The values `bytes` encodes, in order.
pub(crate) fn decode(mut bytes: &[u8]) -> Result<Vec<Value>, StorageError> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let (value, rest) = take(bytes)?;
        out.push(value);
        bytes = rest;
    }
    Ok(out)
}

/// The first value `bytes` encodes and what follows it.
pub(crate) fn take(bytes: &[u8]) -> Result<(Value, &[u8]), StorageError> {
    let (&tag, rest) = bytes.split_first().ok_or_else(|| corrupt("empty"))?;
    let word = |rest: &[u8]| -> Result<u64, StorageError> {
        Ok(u64::from_be_bytes(
            rest.get(..8)
                .ok_or_else(|| corrupt("truncated number"))?
                .try_into()
                .map_err(|_| corrupt("truncated number"))?,
        ))
    };
    match tag {
        NULL => Ok((Value::Null, rest)),
        INTEGER => Ok((
            Value::from_i64(i64::from_be_bytes((word(rest)? ^ SIGN).to_be_bytes())),
            &rest[8..],
        )),
        FLOAT => {
            let ordered = word(rest)?;
            let bits = if ordered & SIGN == 0 {
                !ordered
            } else {
                ordered ^ SIGN
            };
            Ok((Value::from_f64(f64::from_bits(bits)), &rest[8..]))
        }
        TEXT | BLOB => {
            let (bytes, rest) = unescaped(rest)?;
            let value = if tag == TEXT {
                Value::build_text(String::from_utf8(bytes).map_err(|_| corrupt("text"))?)
            } else {
                Value::Blob(bytes)
            };
            Ok((value, rest))
        }
        _ => Err(corrupt("tag")),
    }
}

fn unescaped(bytes: &[u8]) -> Result<(Vec<u8>, &[u8]), StorageError> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        match bytes.get(at) {
            None => return Err(corrupt("unterminated")),
            Some(0) if bytes.get(at + 1) == Some(&0xFF) => {
                out.push(0);
                at += 2;
            }
            Some(0) => return Ok((out, &bytes[at + 1..])),
            Some(&byte) => {
                out.push(byte);
                at += 1;
            }
        }
    }
}

/// The least key greater than every key that starts with `prefix`, or `None` when none is.
pub(crate) fn successor(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut out = prefix.to_vec();
    while let Some(last) = out.pop() {
        if last < 0xFF {
            out.push(last + 1);
            return Some(out);
        }
    }
    None
}
