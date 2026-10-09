//! One canonical value in the store's record codec, as a text page keeps a mark's.
#![cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]

use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry};

use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

/// Containers a decoded value may nest; deeper bytes are refused before they can exhaust the
/// stack. The engine bounds its values well inside it.
const DEPTH: usize = 64;

#[cold]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "a malformed canonical value".to_owned(),
    }
}

/// The codec of one canonical value on its own, as a text page keeps a mark's.
pub struct Canonical;

impl Canonical {
    #[must_use]
    pub fn encode(value: &CanonicalValue) -> Vec<u8> {
        self::value(Record::default(), value).into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<CanonicalValue, StorageError> {
        let mut values = Values::new(bytes);
        let value = read_value(&mut values, 0)?;
        values.end()?;
        Ok(value)
    }
}

fn len(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// A count of entries that follow, refused when the bytes left cannot hold that many: each entry
/// takes at least one byte, so damaged bytes never ask for a large allocation.
fn count(values: &mut Values<'_>) -> Result<usize, StorageError> {
    usize::try_from(values.int()?)
        .ok()
        .filter(|count| *count <= values.remaining())
        .ok_or_else(|| corrupt("canonical value count"))
}

const fn kind_tag(kind: ContainerKind) -> i64 {
    match kind {
        ContainerKind::Cell => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

fn read_kind(values: &mut Values<'_>) -> Result<ContainerKind, StorageError> {
    Ok(match values.int()? {
        0 => ContainerKind::Cell,
        1 => ContainerKind::Count,
        2 => ContainerKind::Set,
        3 => ContainerKind::Map,
        4 => ContainerKind::Sequence,
        5 => ContainerKind::Text,
        6 => ContainerKind::Tree,
        _ => return Err(corrupt("container kind")),
    })
}

fn value(record: Record, value: &CanonicalValue) -> Record {
    match value {
        CanonicalValue::Null => record.int(0),
        CanonicalValue::Boolean { value } => record.int(1).flag(*value),
        CanonicalValue::String { value } => record.int(2).text(value),
        CanonicalValue::Integer { value } => record.int(3).text(value),
        CanonicalValue::Float { bits } => record.int(4).text(bits),
        CanonicalValue::Bytes { base64 } => record.int(5).text(base64),
        CanonicalValue::Container { container_id, kind } => record
            .int(6)
            .text(&container_id.to_string())
            .int(kind_tag(*kind)),
        CanonicalValue::Array { items } => {
            let mut record = record.int(7).int(len(items.len()));
            for item in items {
                record = self::value(record, item);
            }
            record
        }
        CanonicalValue::Object { entries } => {
            let mut record = record.int(8).int(len(entries.len()));
            for entry in entries {
                record = self::value(record.text(&entry.key), &entry.value);
            }
            record
        }
    }
}

fn read_value(values: &mut Values<'_>, depth: usize) -> Result<CanonicalValue, StorageError> {
    Ok(match values.int()? {
        0 => CanonicalValue::Null,
        1 => CanonicalValue::Boolean {
            value: values.flag()?,
        },
        2 => CanonicalValue::String {
            value: values.text()?,
        },
        3 => CanonicalValue::Integer {
            value: values.text()?,
        },
        4 => CanonicalValue::Float {
            bits: values.text()?,
        },
        5 => CanonicalValue::Bytes {
            base64: values.text()?,
        },
        6 => CanonicalValue::Container {
            container_id: container(&values.text()?)
                .ok_or_else(|| corrupt("container reference"))?,
            kind: read_kind(values)?,
        },
        7 | 8 if depth >= DEPTH => return Err(corrupt("canonical value depth")),
        7 => CanonicalValue::Array {
            items: (0..count(values)?)
                .map(|_| read_value(values, depth + 1))
                .collect::<Result<_, _>>()?,
        },
        8 => CanonicalValue::Object {
            entries: (0..count(values)?)
                .map(|_| {
                    Ok(ObjectEntry {
                        key: values.text()?,
                        value: read_value(values, depth + 1)?,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
        },
        _ => return Err(corrupt("canonical value")),
    })
}

/// The container a stored reference names, spelled `actor:counter:ordinal`.
fn container(text: &str) -> Option<merge::OperationId> {
    let raw = merge::raw_position(text)?;
    let (group, ordinal) = raw.split_last_chunk::<2>()?;
    let (actor, counter) = group.split_first_chunk::<16>()?;
    let group = merge::GroupId::of(*actor, u64::from_be_bytes(counter.try_into().ok()?))?;
    Some(merge::OperationId::of(group, u16::from_be_bytes(*ordinal)))
}
