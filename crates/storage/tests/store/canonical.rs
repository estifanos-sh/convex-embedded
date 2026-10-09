//! canonical — the laws of the record codec a text page keeps its mark values in, over drawn
//! values of every shape:
//!
//! - Round trip: decoding what was encoded gives back the same value, every string as it was.
//! - Truncation: every strict prefix of an encoding is refused as a decode error.
//! - Garbling: bytes with one byte changed, or one appended, are refused as a decode error or read
//!   as the value that encodes to exactly those bytes.
//!
//! Run with `--features testkit`.

use crate::support::codec::laws_by;
use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry};
use merge::{GroupId, OperationId};
use storage::testkit::Canonical;

fn text(tc: &TestCase) -> String {
    tc.draw(gs::text().max_size(8))
}

/// The container `actor`'s group `counter` created first.
fn created(actor: u8, counter: u64) -> OperationId {
    OperationId::of(
        GroupId::of([actor | 1; 16], counter).expect("a nonzero actor"),
        0,
    )
}

fn few(tc: &TestCase) -> usize {
    tc.draw(gs::integers::<usize>().max_value(3))
}

fn kind(tc: &TestCase) -> ContainerKind {
    match tc.draw(gs::integers::<u8>().max_value(6)) {
        0 => ContainerKind::Cell,
        1 => ContainerKind::Count,
        2 => ContainerKind::Set,
        3 => ContainerKind::Map,
        4 => ContainerKind::Sequence,
        5 => ContainerKind::Text,
        _ => ContainerKind::Tree,
    }
}

fn value(tc: &TestCase, depth: usize) -> CanonicalValue {
    let most = if depth >= 3 { 6 } else { 8 };
    match tc.draw(gs::integers::<u8>().max_value(most)) {
        0 => CanonicalValue::Null,
        1 => CanonicalValue::Boolean {
            value: tc.draw(gs::booleans()),
        },
        2 => CanonicalValue::String { value: text(tc) },
        3 => CanonicalValue::Integer { value: text(tc) },
        4 => CanonicalValue::Float { bits: text(tc) },
        5 => CanonicalValue::Bytes { base64: text(tc) },
        6 => CanonicalValue::Container {
            container_id: created(
                tc.draw(gs::integers::<u8>()),
                tc.draw(gs::integers::<u64>()),
            ),
            kind: kind(tc),
        },
        7 => CanonicalValue::Array {
            items: (0..few(tc)).map(|_| value(tc, depth + 1)).collect(),
        },
        _ => CanonicalValue::Object {
            entries: (0..few(tc))
                .map(|_| ObjectEntry {
                    key: text(tc),
                    value: value(tc, depth + 1),
                })
                .collect(),
        },
    }
}

/// Law: a mark value a text page keeps round-trips, and truncated or garbled bytes are refused or
/// read only as the value they exactly encode.
#[test]
fn a_mark_value_round_trips_and_refuses_damaged_bytes() {
    Hegel::new(|tc: TestCase| {
        let value = value(&tc, 0);
        laws_by(
            &tc,
            &value,
            &Canonical::encode(&value),
            &Canonical::decode,
            &Canonical::encode,
            &|left, right| left == right,
        );
    })
    .settings(crate::support::settings(100))
    .run();
}

/// Law: a container value of every kind round-trips.
#[test]
fn a_container_value_of_every_kind_round_trips() {
    for kind in [
        ContainerKind::Cell,
        ContainerKind::Count,
        ContainerKind::Set,
        ContainerKind::Map,
        ContainerKind::Sequence,
        ContainerKind::Text,
        ContainerKind::Tree,
    ] {
        let value = CanonicalValue::Container {
            container_id: created(1, 0),
            kind,
        };
        let decoded = Canonical::decode(&Canonical::encode(&value)).expect("decodes");
        assert_eq!(decoded, value, "{kind:?}");
    }
}

/// `levels` arrays, or objects, each holding the next.
fn nested(levels: usize, object: bool) -> CanonicalValue {
    (0..levels).fold(CanonicalValue::Null, |inner, _| {
        if object {
            CanonicalValue::Object {
                entries: vec![ObjectEntry {
                    key: "k".to_owned(),
                    value: inner,
                }],
            }
        } else {
            CanonicalValue::Array { items: vec![inner] }
        }
    })
}

/// Law: a value nests at most 64 containers deep; one deeper is refused before it is read.
#[test]
fn a_value_nested_past_its_depth_is_refused() {
    for object in [false, true] {
        assert!(Canonical::decode(&Canonical::encode(&nested(64, object))).is_ok());
        assert!(Canonical::decode(&Canonical::encode(&nested(65, object))).is_err());
    }
}
