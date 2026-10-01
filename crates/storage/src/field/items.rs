//! A retained change version's items in the store's record codec. Every string the engine wrote
//! is kept as it was, so the items read back are the ones derived, field for field.
#![cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]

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
        got: "a malformed change item".to_owned(),
    }
}

/// The codec of a change version's items.
pub struct ChangeItems;

impl ChangeItems {
    #[must_use]
    pub fn encode(items: &[ChangeItem]) -> Vec<u8> {
        let mut record = Record::default().int(len(items.len()));
        for item in items {
            record = Self::item(record, item);
        }
        record.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Vec<ChangeItem>, StorageError> {
        let mut values = Values::new(bytes);
        let count = count(&mut values)?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(Self::read_item(&mut values)?);
        }
        values.end()?;
        Ok(items)
    }

    fn item(record: Record, item: &ChangeItem) -> Record {
        macro_rules! common {
            ($change:expr, $tag:expr) => {{
                let change = $change;
                let header = Self::origin(
                    $tag.text(&change.version).flag(change.is_last),
                    &change.origin,
                );
                let mut record = address(header, &change.container).int(len(change.owners.len()));
                for owner in &change.owners {
                    record = address(record, owner);
                }
                record
            }};
        }
        match item {
            ChangeItem::Reset(change) => common!(change, record.int(0)),
            ChangeItem::Cell(change) => {
                let record = common!(change, record.int(1));
                match &change.value {
                    None => record.flag(false),
                    Some(entry) => value(record.flag(true).text(&entry.operation_id), &entry.value),
                }
            }
            ChangeItem::Count(change) => common!(change, record.int(2)).text(&change.value),
            ChangeItem::Set(change) => {
                value(common!(change, record.int(3)), &change.value).flag(change.present)
            }
            ChangeItem::Map(change) => {
                let record = common!(change, record.int(4)).text(&change.key);
                match &change.value {
                    None => record.flag(false),
                    Some(entry) => value(
                        record.flag(true).text(&entry.key).text(&entry.operation_id),
                        &entry.value,
                    ),
                }
            }
            ChangeItem::Sequence(change) => {
                let mut record = common!(change, record.int(5))
                    .opt_text(change.left.as_deref())
                    .opt_text(change.right.as_deref())
                    .int(len(change.removed.len()));
                for id in &change.removed {
                    record = record.text(id);
                }
                record = record.int(len(change.values.len()));
                for entry in &change.values {
                    record = value(
                        record.text(&entry.id).text(&entry.position_id),
                        &entry.value,
                    );
                }
                record
            }
            ChangeItem::Text(change) => {
                let mut record = common!(change, record.int(6))
                    .opt_text(change.left.as_deref())
                    .opt_text(change.right.as_deref());
                record = runs(record, &change.removed).int(len(change.values.len()));
                for run in &change.values {
                    record = runs(record.text(&run.text), &run.scalars);
                }
                record
            }
            ChangeItem::TextMark(change) => {
                let record = runs(
                    common!(change, record.int(7)).text(&change.key),
                    &change.scalars,
                );
                match &change.value {
                    None => record.flag(false),
                    Some(entry) => value(
                        record.flag(true).text(&entry.key).text(&entry.operation_id),
                        &entry.value,
                    ),
                }
            }
            ChangeItem::Tree(change) => {
                let record = common!(change, record.int(8)).text(&change.node_id);
                let record = tree_entry(record, change.previous.as_ref());
                tree_entry(record, change.value.as_ref())
            }
            ChangeItem::Container(change) => {
                common!(change, record.int(9)).flag(change.state == ContainerStateTag::Dormant)
            }
        }
    }

    fn origin(record: Record, origin: &ChangeOrigin) -> Record {
        match origin {
            ChangeOrigin::Ordinary(origin) => record
                .int(0)
                .flag(origin.source == OriginSource::Import)
                .text(&origin.group_id),
            ChangeOrigin::Visibility(origin) => record
                .int(1)
                .flag(origin.source == OriginSource::Import)
                .text(&origin.group_id)
                .text(&origin.target_group_id)
                .flag(origin.visible),
            ChangeOrigin::Recovery(origin) => record.int(2).text(&origin.group_id),
            ChangeOrigin::Restore(origin) => record
                .int(3)
                .text(&origin.previous_epoch)
                .text(&origin.epoch),
            ChangeOrigin::Baseline(_) => record.int(4),
        }
    }

    fn read_item(values: &mut Values<'_>) -> Result<ChangeItem, StorageError> {
        let tag = values.int()?;
        let version = values.text()?;
        let is_last = values.flag()?;
        let origin = Self::read_origin(values)?;
        let container = read_address(values)?;
        let owners = (0..count(values)?)
            .map(|_| read_address(values))
            .collect::<Result<Vec<_>, _>>()?;
        macro_rules! change {
            ($variant:ident, $name:ident, $tag:expr $(, $field:ident: $value:expr)*) => {
                ChangeItem::$variant($name {
                    tag: $tag,
                    version,
                    is_last,
                    origin,
                    container,
                    owners,
                    $($field: $value,)*
                })
            };
        }
        Ok(match tag {
            0 => change!(Reset, ResetChange, ResetTag::Reset),
            1 => change!(Cell, CellChange, CellTag::Cell, value: if values.flag()? {
                Some(CellEntry {
                    operation_id: values.text()?,
                    value: read_value(values, 0)?,
                })
            } else {
                None
            }),
            2 => change!(Count, CountChange, CountTag::Count, value: values.text()?),
            3 => change!(Set, SetChange, SetTag::Set,
                value: read_value(values, 0)?,
                present: values.flag()?),
            4 => change!(Map, MapChange, MapTag::Map,
            key: values.text()?,
            value: if values.flag()? {
                Some(MapEntry {
                    key: values.text()?,
                    operation_id: values.text()?,
                    value: read_value(values, 0)?,
                })
            } else {
                None
            }),
            5 => change!(Sequence, SequenceChange, SequenceTag::Sequence,
                left: values.opt_text()?,
                right: values.opt_text()?,
                removed: (0..count(values)?)
                    .map(|_| values.text())
                    .collect::<Result<Vec<_>, _>>()?,
                values: (0..count(values)?)
                    .map(|_| {
                        Ok(SequenceEntry {
                            id: values.text()?,
                            position_id: values.text()?,
                            value: read_value(values, 0)?,
                        })
                    })
                    .collect::<Result<Vec<_>, StorageError>>()?),
            6 => change!(Text, TextChange, TextTag::Text,
                left: values.opt_text()?,
                right: values.opt_text()?,
                removed: read_runs(values)?,
                values: (0..count(values)?)
                    .map(|_| {
                        Ok(TextRun {
                            text: values.text()?,
                            scalars: read_runs(values)?,
                        })
                    })
                    .collect::<Result<Vec<_>, StorageError>>()?),
            7 => change!(TextMark, TextMarkChange, TextMarkTag::TextMark,
            key: values.text()?,
            scalars: read_runs(values)?,
            value: if values.flag()? {
                Some(TextMarkEntry {
                    key: values.text()?,
                    operation_id: values.text()?,
                    value: read_value(values, 0)?,
                })
            } else {
                None
            }),
            8 => change!(Tree, TreeChange, TreeTag::Tree,
                node_id: values.text()?,
                previous: read_tree_entry(values)?,
                value: read_tree_entry(values)?),
            9 => change!(Container, ContainerChange, ContainerTag::Container,
            state: if values.flag()? {
                ContainerStateTag::Dormant
            } else {
                ContainerStateTag::Active
            }),
            _ => return Err(corrupt("change item kind")),
        })
    }

    fn read_origin(values: &mut Values<'_>) -> Result<ChangeOrigin, StorageError> {
        let source = |import: bool| {
            if import {
                OriginSource::Import
            } else {
                OriginSource::Authoring
            }
        };
        Ok(match values.int()? {
            0 => ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: source(values.flag()?),
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: values.text()?,
            }),
            1 => ChangeOrigin::Visibility(VisibilityOrigin {
                source: source(values.flag()?),
                group_kind: VisibilityKindTag::Visibility,
                group_id: values.text()?,
                target_group_id: values.text()?,
                visible: values.flag()?,
            }),
            2 => ChangeOrigin::Recovery(RecoveryOrigin {
                tag: RecoveryTag::Recovery,
                group_id: values.text()?,
                action: RefusalRemoveTag::RefusalRemove,
            }),
            3 => ChangeOrigin::Restore(RestoreOrigin {
                tag: RestoreTag::Restore,
                previous_epoch: values.text()?,
                epoch: values.text()?,
            }),
            4 => ChangeOrigin::Baseline(BaselineOrigin {
                tag: BaselineTag::Baseline,
            }),
            _ => return Err(corrupt("change origin")),
        })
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
        .ok_or_else(|| corrupt("change item count"))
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

fn address(record: Record, address: &ChangeAddress) -> Record {
    record
        .int(kind_tag(address.kind))
        .opt_text(address.reference.as_deref())
}

fn read_address(values: &mut Values<'_>) -> Result<ChangeAddress, StorageError> {
    Ok(ChangeAddress {
        kind: read_kind(values)?,
        reference: values.opt_text()?,
    })
}

fn runs(mut record: Record, runs: &[ScalarRun]) -> Record {
    record = record.int(len(runs.len()));
    for run in runs {
        record = record
            .text(&run.operation_id)
            .int(i64::from(run.scalar_offset))
            .int(i64::from(run.count));
    }
    record
}

fn read_runs(values: &mut Values<'_>) -> Result<Vec<ScalarRun>, StorageError> {
    (0..count(values)?)
        .map(|_| {
            Ok(ScalarRun {
                operation_id: values.text()?,
                scalar_offset: u16::try_from(values.int()?)
                    .map_err(|_| corrupt("scalar offset"))?,
                count: u32::try_from(values.int()?).map_err(|_| corrupt("scalar count"))?,
            })
        })
        .collect()
}

fn tree_entry(record: Record, entry: Option<&TreeEntry>) -> Record {
    match entry {
        None => record.flag(false),
        Some(entry) => value(
            record
                .flag(true)
                .text(&entry.id)
                .opt_text(entry.parent_node_id.as_deref())
                .text(&entry.position_id),
            &entry.value,
        ),
    }
}

fn read_tree_entry(values: &mut Values<'_>) -> Result<Option<TreeEntry>, StorageError> {
    if !values.flag()? {
        return Ok(None);
    }
    Ok(Some(TreeEntry {
        id: values.text()?,
        parent_node_id: values.opt_text()?,
        position_id: values.text()?,
        value: read_value(values, 0)?,
    }))
}

fn value(record: Record, value: &CanonicalValue) -> Record {
    match value {
        CanonicalValue::Null => record.int(0),
        CanonicalValue::Boolean { value } => record.int(1).flag(*value),
        CanonicalValue::String { value } => record.int(2).text(value),
        CanonicalValue::Integer { value } => record.int(3).text(value),
        CanonicalValue::Float { bits } => record.int(4).text(bits),
        CanonicalValue::Bytes { base64 } => record.int(5).text(base64),
        CanonicalValue::Container { container_id, kind } => {
            record.int(6).text(container_id).int(kind_tag(*kind))
        }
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
            container_id: values.text()?,
            kind: read_kind(values)?,
        },
        7 | 8 if depth >= DEPTH => return Err(corrupt("change value depth")),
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
        _ => return Err(corrupt("change value")),
    })
}
