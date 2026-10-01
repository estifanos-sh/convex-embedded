//! items — the laws of the record codec a retained change version's items, and a text page's mark
//! values, are kept in, over drawn items of every change kind, origin and value shape:
//!
//! - Round trip: decoding what was encoded gives back the same items, every string as it was.
//! - Truncation: every strict prefix of an encoding is refused as a decode error.
//! - Garbling: bytes with one byte changed, or one appended, are refused as a decode error or read
//!   as the items that encode to exactly those bytes.
//!
//! Run with `--features testkit`.

use crate::support::codec::laws_by;
use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use merge::change::{
    BaselineOrigin, BaselineTag, CellChange, CellEntry, CellTag, ChangeAddress, ChangeItem,
    ChangeOrigin, ContainerChange, ContainerStateTag, ContainerTag, CountChange, CountTag,
    MapChange, MapEntry, MapTag, OrdinaryKindTag, OrdinaryOrigin, OriginSource, RecoveryOrigin,
    RecoveryTag, RefusalRemoveTag, ResetChange, ResetTag, RestoreOrigin, RestoreTag, ScalarRun,
    SequenceChange, SequenceEntry, SequenceTag, SetChange, SetTag, TextChange, TextMarkChange,
    TextMarkEntry, TextMarkTag, TextRun, TextTag, TreeChange, TreeEntry, TreeTag,
    VisibilityKindTag, VisibilityOrigin,
};
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry};
use storage::testkit::{Canonical, ChangeItems};

fn text(tc: &TestCase) -> String {
    tc.draw(gs::text().max_size(8))
}

fn opt_text(tc: &TestCase) -> Option<String> {
    tc.draw(gs::booleans()).then(|| text(tc))
}

fn few(tc: &TestCase) -> usize {
    tc.draw(gs::integers::<usize>().max_value(3))
}

fn source(tc: &TestCase) -> OriginSource {
    if tc.draw(gs::booleans()) {
        OriginSource::Authoring
    } else {
        OriginSource::Import
    }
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

fn address(tc: &TestCase) -> ChangeAddress {
    ChangeAddress {
        kind: kind(tc),
        reference: opt_text(tc),
    }
}

fn origin(tc: &TestCase) -> ChangeOrigin {
    match tc.draw(gs::integers::<u8>().max_value(4)) {
        0 => ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: source(tc),
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: text(tc),
        }),
        1 => ChangeOrigin::Visibility(VisibilityOrigin {
            source: source(tc),
            group_kind: VisibilityKindTag::Visibility,
            group_id: text(tc),
            target_group_id: text(tc),
            visible: tc.draw(gs::booleans()),
        }),
        2 => ChangeOrigin::Recovery(RecoveryOrigin {
            tag: RecoveryTag::Recovery,
            group_id: text(tc),
            action: RefusalRemoveTag::RefusalRemove,
        }),
        3 => ChangeOrigin::Restore(RestoreOrigin {
            tag: RestoreTag::Restore,
            previous_epoch: text(tc),
            epoch: text(tc),
        }),
        _ => ChangeOrigin::Baseline(BaselineOrigin {
            tag: BaselineTag::Baseline,
        }),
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
            container_id: text(tc),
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

fn runs(tc: &TestCase) -> Vec<ScalarRun> {
    (0..few(tc))
        .map(|_| ScalarRun {
            operation_id: text(tc),
            scalar_offset: tc.draw(gs::integers::<u16>()),
            count: tc.draw(gs::integers::<u32>()),
        })
        .collect()
}

fn tree_entry(tc: &TestCase) -> Option<TreeEntry> {
    tc.draw(gs::booleans()).then(|| TreeEntry {
        id: text(tc),
        parent_node_id: opt_text(tc),
        position_id: text(tc),
        value: value(tc, 0),
    })
}

fn item(tc: &TestCase) -> ChangeItem {
    macro_rules! change {
        ($variant:ident, $name:ident, $tag:expr $(, $field:ident: $value:expr)*) => {
            ChangeItem::$variant($name {
                tag: $tag,
                version: text(tc),
                is_last: tc.draw(gs::booleans()),
                origin: origin(tc),
                container: address(tc),
                owners: (0..few(tc)).map(|_| address(tc)).collect(),
                $($field: $value,)*
            })
        };
    }
    match tc.draw(gs::integers::<u8>().max_value(9)) {
        0 => change!(Reset, ResetChange, ResetTag::Reset),
        1 => change!(Cell, CellChange, CellTag::Cell, value: tc.draw(gs::booleans()).then(|| {
            CellEntry {
                operation_id: text(tc),
                value: value(tc, 0),
            }
        })),
        2 => change!(Count, CountChange, CountTag::Count, value: text(tc)),
        3 => change!(Set, SetChange, SetTag::Set,
            value: value(tc, 0),
            present: tc.draw(gs::booleans())),
        4 => change!(Map, MapChange, MapTag::Map,
        key: text(tc),
        value: tc.draw(gs::booleans()).then(|| MapEntry {
            key: text(tc),
            operation_id: text(tc),
            value: value(tc, 0),
        })),
        5 => change!(Sequence, SequenceChange, SequenceTag::Sequence,
            left: opt_text(tc),
            right: opt_text(tc),
            removed: (0..few(tc)).map(|_| text(tc)).collect(),
            values: (0..few(tc))
                .map(|_| SequenceEntry {
                    id: text(tc),
                    position_id: text(tc),
                    value: value(tc, 0),
                })
                .collect()),
        6 => change!(Text, TextChange, TextTag::Text,
            left: opt_text(tc),
            right: opt_text(tc),
            removed: runs(tc),
            values: (0..few(tc))
                .map(|_| TextRun {
                    text: text(tc),
                    scalars: runs(tc),
                })
                .collect()),
        7 => change!(TextMark, TextMarkChange, TextMarkTag::TextMark,
        key: text(tc),
        scalars: runs(tc),
        value: tc.draw(gs::booleans()).then(|| TextMarkEntry {
            key: text(tc),
            operation_id: text(tc),
            value: value(tc, 0),
        })),
        8 => change!(Tree, TreeChange, TreeTag::Tree,
            node_id: text(tc),
            previous: tree_entry(tc),
            value: tree_entry(tc)),
        _ => change!(Container, ContainerChange, ContainerTag::Container,
        state: if tc.draw(gs::booleans()) {
            ContainerStateTag::Active
        } else {
            ContainerStateTag::Dormant
        }),
    }
}

/// Law: a change version's items round-trip, and truncated or garbled bytes are refused or read
/// only as the items they exactly encode.
#[test]
fn change_items_round_trip_and_refuse_damaged_bytes() {
    Hegel::new(|tc: TestCase| {
        let items: Vec<ChangeItem> = (0..tc.draw(gs::integers::<usize>().max_value(4)))
            .map(|_| item(&tc))
            .collect();
        laws_by(
            &tc,
            &items,
            &ChangeItems::encode(&items),
            &ChangeItems::decode,
            &|items| ChangeItems::encode(items),
            &|left, right| {
                serde_json::to_value(left).expect("items serialize")
                    == serde_json::to_value(right).expect("items serialize")
            },
        );
    })
    .run();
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
            &|left, right| {
                serde_json::to_value(left).expect("value serializes")
                    == serde_json::to_value(right).expect("value serializes")
            },
        );
    })
    .run();
}
