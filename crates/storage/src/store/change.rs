use crate::sql;
use sha2::{Digest, Sha256};
use turso_core::Value;

use super::{text_value, FieldAt, Txn};
use crate::error::StorageError;
use crate::field::{
    MergeChangePage, MergeChangeVersion, CHANGE_PAGE_ITEM_LIMIT, CHANGE_RETAINED_BYTE_LIMIT,
    CHANGE_RETAINED_VERSION_LIMIT, CHANGE_VERSION_BYTE_LIMIT,
};

const CHANGE_TRIM_STRIDE: i64 = 64;
const CHANGE_TRIM_BYTES: usize = 65_536;

#[derive(Clone, Debug)]
pub(super) struct StoredMergeChangeVersion {
    pub(super) kind: crate::types::MergeFieldKind,
    pub(super) epoch: i64,
    pub(super) version: i64,
    pub(super) after_image: Option<Vec<u8>>,
    pub(super) items_json: Vec<u8>,
    pub(super) item_count: usize,
    pub(super) reset: bool,
}

#[derive(Clone, Copy)]
pub(super) struct MergeChangeField<'a> {
    pub(super) table: &'a str,
    pub(super) row_id: &'a str,
    pub(super) field: &'a str,
    pub(super) kind: crate::types::MergeFieldKind,
    pub(super) epoch: i64,
}

impl MergeChangeField<'_> {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(self.table, self.row_id, self.field)
    }
}

/// The field a change page is read from, with the scope its cursors are encoded in.
#[derive(Clone, Copy)]
struct ChangeSource<'a> {
    table: &'a str,
    row_id: &'a str,
    field: &'a str,
    manifest: &'a crate::types::MergeFieldManifest,
    cursor_scope: merge::change::ChangeCursorScope<'a>,
}

fn stored_version(version: u64) -> Result<i64, StorageError> {
    i64::try_from(version).map_err(|_| {
        StorageError::Unsatisfiable("merge change cursor version exceeds storage".to_owned())
    })
}

/// The oldest version to keep, given `(version, item_bytes)` newest first.
fn retained_floor(newest_version: i64, newest_first: &[(i64, usize)]) -> i64 {
    let mut retained_bytes = 0usize;
    let mut floor = newest_version;
    let mut retained_any = false;
    for &(version, item_bytes) in newest_first {
        let Some(next_bytes) = retained_bytes.checked_add(item_bytes) else {
            break;
        };
        if next_bytes > CHANGE_RETAINED_BYTE_LIMIT && retained_any {
            break;
        }
        retained_bytes = next_bytes;
        floor = version;
        retained_any = true;
    }
    floor
}

fn empty_change_page() -> MergeChangePage {
    MergeChangePage {
        page: Vec::new(),
        is_done: true,
        continue_cursor: String::new(),
    }
}

fn baseline_key(offset: usize) -> Result<Vec<u8>, StorageError> {
    Ok(u64::try_from(offset)
        .map_err(|_| {
            StorageError::Unsatisfiable("merge change baseline offset exceeds u64".to_owned())
        })?
        .to_be_bytes()
        .to_vec())
}

fn baseline_offset(value: &[u8]) -> Result<usize, StorageError> {
    if value.is_empty() {
        return Ok(0);
    }
    let encoded: [u8; 8] = value.try_into().map_err(|_| {
        StorageError::Unsatisfiable("merge change baseline cursor key is invalid".to_owned())
    })?;
    usize::try_from(u64::from_be_bytes(encoded)).map_err(|_| {
        StorageError::Unsatisfiable("merge change baseline cursor exceeds storage".to_owned())
    })
}

fn steady_cursor(
    version: i64,
    ordinal: usize,
) -> Result<merge::change::ChangeCursor, StorageError> {
    Ok(merge::change::ChangeCursor {
        version: u64::try_from(version).map_err(|_| {
            StorageError::Unsatisfiable("merge change version is invalid".to_owned())
        })?,
        phase: merge::change::ChangeCursorPhase::Steady {
            ordinal: u16::try_from(ordinal).map_err(|_| {
                StorageError::Unsatisfiable(
                    "merge change ordinal exceeds its canonical bound".to_owned(),
                )
            })?,
        },
    })
}

/// A retained version's items, refused when the row's own count or reset marker disagrees.
fn stored_change_items(
    row: &StoredMergeChangeVersion,
) -> Result<Vec<merge::change::ChangeItem>, StorageError> {
    let items: Vec<merge::change::ChangeItem> =
        serde_json::from_slice(&row.items_json).map_err(|error| {
            StorageError::Unsatisfiable(format!("stored merge change items are invalid: {error}"))
        })?;
    if items.len() != row.item_count || items.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "stored merge change item count is invalid".to_owned(),
        ));
    }
    if row.reset != (items.len() == 1 && matches!(items[0], merge::change::ChangeItem::Reset(_))) {
        return Err(StorageError::Unsatisfiable(
            "stored merge change reset marker is invalid".to_owned(),
        ));
    }
    Ok(items)
}

fn take_change_items(
    items: &[merge::change::ChangeItem],
    offset: usize,
    limit: usize,
) -> Result<(Vec<merge::change::ChangeItem>, usize), StorageError> {
    let mut page = Vec::with_capacity(limit);
    let mut bytes = 0usize;
    let mut next = offset;
    for item in items.iter().skip(offset).take(limit) {
        let item_bytes = merge::change::measure_change_version(
            std::slice::from_ref(item),
            &merge::change::ChangeActors::new(),
        )
        .map_err(StorageError::Unsatisfiable)?;
        if bytes.saturating_add(item_bytes) > CHANGE_VERSION_BYTE_LIMIT {
            break;
        }
        bytes += item_bytes;
        page.push(item.clone());
        next += 1;
    }
    if next < items.len() && page.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "one merge change item exceeds the page byte bound".to_owned(),
        ));
    }
    Ok((page, next))
}

fn change_page_with_cursor(
    page: Vec<merge::change::ChangeItem>,
    scope: merge::change::ChangeCursorScope<'_>,
    cursor: &merge::change::ChangeCursor,
) -> Result<MergeChangePage, StorageError> {
    Ok(MergeChangePage {
        page,
        is_done: false,
        continue_cursor: cursor.encode(scope).map_err(StorageError::Unsatisfiable)?,
    })
}

fn native_change_page(
    scope: merge::checkpoint::CausalScope,
    raw: MergeChangePage,
) -> Result<crate::MergeTokenizedChangePage, StorageError> {
    let MergeChangePage {
        page: raw_page,
        is_done,
        continue_cursor,
    } = raw;
    let page = raw_page
        .iter()
        .map(|item| tokenized_change_item(scope, item))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(crate::MergeTokenizedChangePage {
        page,
        is_done,
        continue_cursor,
    })
}

fn tokenized_change_page_bytes(
    page: &crate::MergeTokenizedChangePage,
) -> Result<usize, StorageError> {
    serde_json::to_vec(page)
        .map(|value| value.len())
        .map_err(|error| {
            StorageError::Unsatisfiable(format!(
                "tokenized merge change page does not serialize: {error}"
            ))
        })
}

fn tokenized_change_item(
    scope: merge::checkpoint::CausalScope,
    item: &merge::change::ChangeItem,
) -> Result<crate::field::MergeChangeItem, StorageError> {
    use crate::field::MergeChangeKind as Kind;
    use merge::change::ChangeItem;

    let (kind, version, is_last, origin, container, owners) = match item {
        ChangeItem::Reset(c) => (
            Kind::Reset,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Register(c) => (
            Kind::Register,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Count(c) => (
            Kind::Count,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Set(c) => (
            Kind::Set,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Map(c) => (
            Kind::Map,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Sequence(c) => (
            Kind::Sequence,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Text(c) => (
            Kind::Text,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::TextMark(c) => (
            Kind::TextMark,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Tree(c) => (
            Kind::Tree,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
        ChangeItem::Container(c) => (
            Kind::Container,
            &c.version,
            c.is_last,
            &c.origin,
            &c.container,
            &c.owners,
        ),
    };
    Ok(crate::field::MergeChangeItem {
        kind,
        version: version.clone(),
        is_last,
        origin: native_change_origin(scope, origin)?,
        container: native_change_address_token(scope, container)?,
        owners: owners
            .iter()
            .map(|address| native_change_address_token(scope, address))
            .collect::<Result<_, _>>()?,
        data: tokenized_change_data(scope, item)?,
    })
}

fn tokenized_change_data(
    scope: merge::checkpoint::CausalScope,
    item: &merge::change::ChangeItem,
) -> Result<crate::field::MergeChangeData, StorageError> {
    use crate::field::MergeChangeData as Data;
    use merge::change::ChangeItem;
    use merge::token::IdentityKind;

    let element = |id: &String| native_identity_token(scope, id, IdentityKind::Element);
    let scalar = |id: &String| native_scalar_token(scope, id);
    Ok(match item {
        ChangeItem::Reset(_) => Data::Empty {},
        ChangeItem::Register(change) => Data::Register {
            value: change
                .value
                .as_ref()
                .map(|entry| tokenized_value_entry(scope, &entry.operation_id, &entry.value))
                .transpose()?,
        },
        ChangeItem::Count(change) => Data::Count {
            value: change.value.clone(),
        },
        ChangeItem::Set(change) => Data::Set {
            value: native_change_value(scope, &change.value)?,
            present: change.present,
        },
        ChangeItem::Map(change) => Data::Map {
            key: change.key.clone(),
            value: change
                .value
                .as_ref()
                .map(|entry| {
                    let value = tokenized_value_entry(scope, &entry.operation_id, &entry.value)?;
                    Ok::<_, StorageError>(crate::field::MergeChangeMapEntry {
                        key: entry.key.clone(),
                        operation_id: value.operation_id,
                        value: value.value,
                    })
                })
                .transpose()?,
        },
        ChangeItem::Sequence(change) => Data::Sequence {
            left: change.left.as_ref().map(element).transpose()?,
            right: change.right.as_ref().map(element).transpose()?,
            removed: change
                .removed
                .iter()
                .map(element)
                .collect::<Result<_, _>>()?,
            values: change
                .values
                .iter()
                .map(|entry| tokenized_sequence_entry(scope, entry))
                .collect::<Result<_, _>>()?,
        },
        ChangeItem::Text(change) => Data::Text {
            left: change.left.as_ref().map(scalar).transpose()?,
            right: change.right.as_ref().map(scalar).transpose()?,
            removed: native_scalar_runs(scope, &change.removed)?,
            values: change
                .values
                .iter()
                .map(|entry| {
                    Ok(crate::field::MergeChangeTextRun {
                        text: entry.text.clone(),
                        scalars: native_scalar_runs(scope, &entry.scalars)?,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
        },
        ChangeItem::TextMark(change) => Data::TextMark {
            key: change.key.clone(),
            scalars: native_scalar_runs(scope, &change.scalars)?,
            value: change
                .value
                .as_ref()
                .map(|entry| tokenized_value_entry(scope, &entry.operation_id, &entry.value))
                .transpose()?,
        },
        ChangeItem::Tree(change) => {
            let tree = |entry: &merge::change::TreeEntry| native_tree_entry(scope, entry);
            Data::Tree {
                node_id: native_identity_token(scope, &change.node_id, IdentityKind::Node)?,
                previous: change.previous.as_ref().map(tree).transpose()?,
                value: change.value.as_ref().map(tree).transpose()?,
            }
        }
        ChangeItem::Container(change) => Data::Container {
            state: change.state,
        },
    })
}

fn tokenized_sequence_entry(
    scope: merge::checkpoint::CausalScope,
    entry: &merge::change::SequenceEntry,
) -> Result<crate::field::MergeChangeSequenceEntry, StorageError> {
    use merge::token::IdentityKind;
    Ok(crate::field::MergeChangeSequenceEntry {
        id: native_identity_token(scope, &entry.id, IdentityKind::Element)?,
        position_id: native_identity_token(scope, &entry.position_id, IdentityKind::Position)?,
        value: native_change_value(scope, &entry.value)?,
    })
}

fn tokenized_value_entry(
    scope: merge::checkpoint::CausalScope,
    operation_id: &str,
    value: &merge::protocol::CanonicalValue,
) -> Result<crate::field::MergeChangeValueEntry, StorageError> {
    Ok(crate::field::MergeChangeValueEntry {
        operation_id: native_identity_token(
            scope,
            operation_id,
            merge::token::IdentityKind::Operation,
        )?,
        value: native_change_value(scope, value)?,
    })
}

fn native_change_origin(
    scope: merge::checkpoint::CausalScope,
    origin: &merge::change::ChangeOrigin,
) -> Result<crate::field::MergeChangeOrigin, StorageError> {
    Ok(match origin {
        merge::change::ChangeOrigin::Ordinary(value) => match value.source {
            merge::change::OriginSource::Authoring => crate::field::MergeChangeOrigin::Authoring {
                group_kind: value.group_kind,
                group_id: native_group_token(scope, &value.group_id)?,
            },
            merge::change::OriginSource::Import => crate::field::MergeChangeOrigin::Import {
                group_kind: value.group_kind,
                group_id: native_group_token(scope, &value.group_id)?,
            },
        },
        merge::change::ChangeOrigin::Visibility(value) => match value.source {
            merge::change::OriginSource::Authoring => {
                crate::field::MergeChangeOrigin::AuthoringVisibility {
                    group_kind: value.group_kind,
                    group_id: native_group_token(scope, &value.group_id)?,
                    target_group_id: native_group_token(scope, &value.target_group_id)?,
                    visible: value.visible,
                }
            }
            merge::change::OriginSource::Import => {
                crate::field::MergeChangeOrigin::ImportVisibility {
                    group_kind: value.group_kind,
                    group_id: native_group_token(scope, &value.group_id)?,
                    target_group_id: native_group_token(scope, &value.target_group_id)?,
                    visible: value.visible,
                }
            }
        },
        merge::change::ChangeOrigin::Recovery(value) => crate::field::MergeChangeOrigin::Recovery {
            tag: value.tag,
            group_id: native_group_token(scope, &value.group_id)?,
            action: value.action,
        },
        merge::change::ChangeOrigin::Restore(value) => crate::field::MergeChangeOrigin::Restore {
            tag: value.tag,
            previous_epoch: value.previous_epoch.clone(),
            epoch: value.epoch.clone(),
        },
        merge::change::ChangeOrigin::Baseline(value) => {
            crate::field::MergeChangeOrigin::Baseline { tag: value.tag }
        }
    })
}

fn native_change_address_token(
    scope: merge::checkpoint::CausalScope,
    address: &merge::change::ChangeAddress,
) -> Result<crate::field::MergeChangeAddress, StorageError> {
    Ok(crate::field::MergeChangeAddress {
        kind: address.kind,
        reference: address
            .reference
            .as_deref()
            .map(|id| {
                Ok::<_, StorageError>(crate::field::MergeChangeReference {
                    id: native_identity_token(scope, id, merge::token::IdentityKind::Container)?,
                    kind: address.kind,
                })
            })
            .transpose()?,
    })
}

fn native_tree_entry(
    scope: merge::checkpoint::CausalScope,
    entry: &merge::change::TreeEntry,
) -> Result<crate::field::MergeChangeTreeEntry, StorageError> {
    Ok(crate::field::MergeChangeTreeEntry {
        id: native_identity_token(scope, &entry.id, merge::token::IdentityKind::Node)?,
        parent_node_id: entry
            .parent_node_id
            .as_deref()
            .map(|id| native_identity_token(scope, id, merge::token::IdentityKind::Node))
            .transpose()?,
        position_id: native_identity_token(
            scope,
            &entry.position_id,
            merge::token::IdentityKind::Position,
        )?,
        value: native_change_value(scope, &entry.value)?,
    })
}

fn native_change_value(
    scope: merge::checkpoint::CausalScope,
    value: &merge::protocol::CanonicalValue,
) -> Result<crate::field::MergeValue, StorageError> {
    use merge::protocol::CanonicalValue;
    Ok(match value {
        CanonicalValue::Null => crate::field::MergeValue::Null,
        CanonicalValue::Boolean { value } => crate::field::MergeValue::Boolean { value: *value },
        CanonicalValue::String { value } => crate::field::MergeValue::String {
            value: value.clone(),
        },
        CanonicalValue::Integer { value } => crate::field::MergeValue::Integer {
            value: value.clone(),
        },
        CanonicalValue::Float { bits } => crate::field::MergeValue::Float { bits: bits.clone() },
        CanonicalValue::Bytes { base64 } => crate::field::MergeValue::Bytes {
            base64: base64.clone(),
        },
        CanonicalValue::Container { container_id, kind } => crate::field::MergeValue::Container {
            id: native_identity_token(scope, container_id, merge::token::IdentityKind::Container)?,
            kind: *kind,
        },
        CanonicalValue::Array { items } => crate::field::MergeValue::Array {
            items: items
                .iter()
                .map(|item| native_change_value(scope, item))
                .collect::<Result<_, _>>()?,
        },
        CanonicalValue::Object { entries } => crate::field::MergeValue::Object {
            entries: entries
                .iter()
                .map(|entry| {
                    Ok(crate::field::MergeObjectEntry {
                        key: entry.key.clone(),
                        value: native_change_value(scope, &entry.value)?,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
        },
    })
}

fn native_group_token(
    scope: merge::checkpoint::CausalScope,
    value: &str,
) -> Result<crate::MergeToken, StorageError> {
    let mut parts = value.split(':');
    let actor = merge::bytes::decode_hex(
        parts
            .next()
            .ok_or_else(|| invalid_native_change("groupId"))?,
    )
    .map_err(|_| invalid_native_change("groupId"))?;
    let counter = parts
        .next()
        .filter(|_| parts.next().is_none())
        .ok_or_else(|| invalid_native_change("groupId"))?
        .parse::<u64>()
        .map_err(|_| invalid_native_change("groupId"))?;
    let actor: [u8; 16] = actor
        .try_into()
        .map_err(|_| invalid_native_change("groupId"))?;
    let mut raw_group_id = [0_u8; 24];
    raw_group_id[..16].copy_from_slice(&actor);
    raw_group_id[16..].copy_from_slice(&counter.to_be_bytes());
    let bytes = merge::token::GroupTokenValue {
        field_lineage_key: scope.lineage_key,
        epoch: scope.epoch,
        raw_group_id,
    }
    .encode()
    .map_err(StorageError::Unsatisfiable)?
    .to_vec();
    Ok(crate::MergeToken {
        key: merge::token::GroupTokenValue::key(&bytes),
        bytes,
    })
}

fn native_identity_token(
    scope: merge::checkpoint::CausalScope,
    value: &str,
    kind: merge::token::IdentityKind,
) -> Result<crate::MergeToken, StorageError> {
    let raw_identity = operation_text(value).map_err(|()| invalid_native_change("identity"))?;
    let bytes = merge::token::IdentityTokenValue {
        kind,
        field_lineage_key: scope.lineage_key,
        epoch: scope.epoch,
        raw_identity,
    }
    .encode()
    .map_err(StorageError::Unsatisfiable)?
    .to_vec();
    Ok(crate::MergeToken {
        key: merge::token::IdentityTokenValue::key(&bytes),
        bytes,
    })
}

/// Consecutive scalars of one insertion, as the runs their identities spell: `count` scalars
/// from `scalar_offset` of one operation. A pasted paragraph is one run rather than one token
/// per character.
fn native_scalar_runs(
    scope: merge::checkpoint::CausalScope,
    runs: &[merge::change::ScalarRun],
) -> Result<Vec<crate::field::MergeChangeScalarRun>, StorageError> {
    runs.iter()
        .map(|run| {
            Ok(crate::field::MergeChangeScalarRun {
                operation_id: native_identity_token(
                    scope,
                    &run.operation_id,
                    merge::token::IdentityKind::Operation,
                )?,
                scalar_offset: run.scalar_offset,
                count: run.count,
            })
        })
        .collect()
}

fn split_scalar(value: &str) -> Result<(&str, u16), StorageError> {
    let (operation, offset) = value
        .split_once('/')
        .ok_or_else(|| invalid_native_change("scalar"))?;
    let scalar_offset = offset
        .parse::<u16>()
        .map_err(|_| invalid_native_change("scalar"))?;
    Ok((operation, scalar_offset))
}

fn native_scalar_token(
    scope: merge::checkpoint::CausalScope,
    value: &str,
) -> Result<crate::field::MergeChangeScalar, StorageError> {
    let (operation, scalar_offset) = split_scalar(value)?;
    let operation_id =
        native_identity_token(scope, operation, merge::token::IdentityKind::Operation)?;
    let bytes = merge::token::IdentityTokenValue::scalar(&operation_id.bytes, scalar_offset)
        .map_err(StorageError::Unsatisfiable)?;
    let key = merge::token::IdentityTokenValue::scalar_key(&operation_id.bytes, scalar_offset)
        .map_err(StorageError::Unsatisfiable)?;
    Ok(crate::field::MergeChangeScalar {
        bytes,
        key,
        operation_id,
        scalar_offset,
    })
}

fn operation_text(value: &str) -> Result<[u8; 25], ()> {
    let mut parts = value.split(':');
    let actor = merge::bytes::decode_hex(parts.next().ok_or(())?).map_err(|_| ())?;
    let counter = parts.next().ok_or(())?.parse::<u64>().map_err(|_| ())?;
    let ordinal = parts
        .next()
        .filter(|_| parts.next().is_none())
        .ok_or(())?
        .parse::<u8>()
        .map_err(|_| ())?;
    let actor: [u8; 16] = actor.try_into().map_err(|_| ())?;
    let mut output = [0_u8; 25];
    output[..16].copy_from_slice(&actor);
    output[16..24].copy_from_slice(&counter.to_be_bytes());
    output[24] = ordinal;
    Ok(output)
}

fn invalid_native_change(key: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("merge change {key} is invalid"))
}

impl Txn<'_> {
    pub(super) fn merge_tokenized_change_page_read(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::MergeTokenizedChangePage, StorageError> {
        let scope = self.merge_lineage_scope(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge change list has no durable lineage".to_owned())
        })?;
        for bounded_limit in (1..=limit).rev() {
            let raw = self.merge_change_page_read(at, bounded_limit, cursor)?;
            let page = native_change_page(scope, raw)?;
            let bytes = tokenized_change_page_bytes(&page)?;
            if bytes <= CHANGE_VERSION_BYTE_LIMIT {
                return Ok(page);
            }
        }
        Err(StorageError::Unsatisfiable(
            "one tokenized merge change item exceeds the page byte bound".to_owned(),
        ))
    }

    /// The continuation cursor a reader holds once it has seen everything the field holds now:
    /// the next version's first item. A reader that wants only what changes from here on starts
    /// with it instead of paging the baseline the journal would otherwise open with.
    pub(super) fn merge_change_cursor_read(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<String, StorageError> {
        let manifest = self.merge_manifest_read(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT change cursor has no field manifest".to_owned())
        })?;
        let scope = self.merge_lineage_scope(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT change list has no durable lineage".to_owned())
        })?;
        if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "CRDT change lineage epoch does not match its manifest".to_owned(),
            ));
        }
        let lineage = merge::bytes::hex(&scope.lineage_key);
        let identity_hash = Sha256::digest(self.identity_key.read().as_bytes());
        let mut replica_id = [0; 16];
        replica_id.copy_from_slice(&identity_hash[..16]);
        let cursor_key = self.merge_materialized_cursor_key()?;
        let next_version = manifest.version.checked_add(1).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT change version overflow".to_owned())
        })?;
        merge::change::ChangeCursor {
            version: u64::try_from(next_version).map_err(|_| {
                StorageError::Unsatisfiable("CRDT change version is invalid".to_owned())
            })?,
            phase: merge::change::ChangeCursorPhase::Steady { ordinal: 0 },
        }
        .encode(merge::change::ChangeCursorScope {
            lineage: &lineage,
            replica_id,
            cursor_key,
        })
        .map_err(StorageError::Unsatisfiable)
    }

    pub(super) fn merge_change_page_read(
        &self,
        at: &FieldAt<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<MergeChangePage, StorageError> {
        if limit == 0 || limit > CHANGE_PAGE_ITEM_LIMIT {
            return Err(StorageError::Unsatisfiable(format!(
                "merge change page size {limit} outside 1..={CHANGE_PAGE_ITEM_LIMIT}"
            )));
        }
        let Some(manifest) = self.merge_manifest_read(at)? else {
            return Ok(empty_change_page());
        };
        let scope = self.merge_lineage_scope(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("merge change list has no durable lineage".to_owned())
        })?;
        if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "merge change lineage epoch does not match its manifest".to_owned(),
            ));
        }
        let lineage = merge::bytes::hex(&scope.lineage_key);
        let identity_hash = Sha256::digest(self.identity_key.read().as_bytes());
        let mut replica_id = [0; 16];
        replica_id.copy_from_slice(&identity_hash[..16]);
        let cursor_key = self.merge_materialized_cursor_key()?;
        let cursor_scope = merge::change::ChangeCursorScope {
            lineage: &lineage,
            replica_id,
            cursor_key,
        };
        let cursor = cursor
            .map(|value| merge::change::ChangeCursor::decode(cursor_scope, value))
            .transpose()
            .map_err(StorageError::Unsatisfiable)?;
        let source = ChangeSource {
            table: at.table,
            row_id: at.row_id,
            field: at.field,
            manifest: &manifest,
            cursor_scope,
        };
        match cursor {
            None => self.merge_change_baseline_page(&source, manifest.version, 0, limit),
            Some(merge::change::ChangeCursor {
                version,
                phase: merge::change::ChangeCursorPhase::Baseline { materialized_key },
            }) => self.merge_change_baseline_page(
                &source,
                stored_version(version)?,
                baseline_offset(&materialized_key)?,
                limit,
            ),
            Some(merge::change::ChangeCursor {
                version,
                phase: merge::change::ChangeCursorPhase::Steady { ordinal },
            }) => self.merge_change_steady_page(
                &source,
                stored_version(version)?,
                usize::from(ordinal),
                limit,
            ),
        }
    }

    fn merge_change_baseline_page(
        &self,
        source: &ChangeSource<'_>,
        high_water: i64,
        offset: usize,
        limit: usize,
    ) -> Result<MergeChangePage, StorageError> {
        let ChangeSource {
            table,
            row_id,
            field,
            manifest,
            cursor_scope,
        } = *source;
        if high_water <= 0 || high_water > manifest.version {
            return Err(StorageError::Unsatisfiable(
                "merge change baseline cursor is outside the current field".to_owned(),
            ));
        }
        let baseline = self.merge_change_baseline_items(
            &FieldAt::new(table, row_id, field),
            manifest,
            high_water,
        )?;
        if offset > baseline.len() {
            return Err(StorageError::Unsatisfiable(
                "merge change baseline cursor offset is invalid".to_owned(),
            ));
        }
        let (page, next) = take_change_items(&baseline, offset, limit)?;
        if next < baseline.len() {
            return change_page_with_cursor(
                page,
                cursor_scope,
                &merge::change::ChangeCursor {
                    version: u64::try_from(high_water).map_err(|_| {
                        StorageError::Unsatisfiable("merge change version is invalid".to_owned())
                    })?,
                    phase: merge::change::ChangeCursorPhase::Baseline {
                        materialized_key: baseline_key(next)?,
                    },
                },
            );
        }
        let next_version = high_water.checked_add(1).ok_or_else(|| {
            StorageError::Unsatisfiable("merge change version overflow".to_owned())
        })?;
        self.merge_change_steady_page(source, next_version, 0, limit.saturating_sub(page.len()))
            .map(|steady| MergeChangePage {
                page: page.into_iter().chain(steady.page).collect(),
                is_done: steady.is_done,
                continue_cursor: steady.continue_cursor,
            })
    }

    fn merge_change_steady_page(
        &self,
        source: &ChangeSource<'_>,
        version: i64,
        ordinal: usize,
        limit: usize,
    ) -> Result<MergeChangePage, StorageError> {
        let ChangeSource {
            table,
            row_id,
            field,
            manifest,
            cursor_scope,
        } = *source;
        if limit == 0 {
            return change_page_with_cursor(
                Vec::new(),
                cursor_scope,
                &steady_cursor(version, ordinal)?,
            );
        }
        let rows = self.merge_change_versions_read(
            &FieldAt::new(table, row_id, field),
            version,
            CHANGE_RETAINED_VERSION_LIMIT,
        )?;
        let mut page = Vec::new();
        let mut selected = false;
        for row in rows {
            if row.version < version || row.epoch != manifest.epoch || row.kind != manifest.kind {
                continue;
            }
            let items = stored_change_items(&row)?;
            let start = if row.version == version { ordinal } else { 0 };
            if start > items.len() {
                return Err(StorageError::Unsatisfiable(
                    "merge change cursor ordinal is outside its version".to_owned(),
                ));
            }
            selected = true;
            let (taken, next) = take_change_items(&items, start, limit.saturating_sub(page.len()))?;
            page.extend(taken);
            if next < items.len() {
                return change_page_with_cursor(
                    page,
                    cursor_scope,
                    &steady_cursor(row.version, next)?,
                );
            }
            if page.len() == limit {
                let next_version = row.version.checked_add(1).ok_or_else(|| {
                    StorageError::Unsatisfiable("merge change version overflow".to_owned())
                })?;
                return change_page_with_cursor(
                    page,
                    cursor_scope,
                    &steady_cursor(next_version, 0)?,
                );
            }
        }
        if !selected && ordinal != 0 {
            return Err(StorageError::Unsatisfiable(
                "merge change cursor version is no longer retained".to_owned(),
            ));
        }
        // Drained, and the cursor says where the next version will land: a reader that keeps it
        // resumes here when the field moves, instead of starting over from a baseline.
        let next_version = manifest
            .version
            .checked_add(1)
            .ok_or_else(|| StorageError::Unsatisfiable("CRDT change version overflow".to_owned()))?
            .max(version);
        Ok(MergeChangePage {
            page,
            is_done: true,
            continue_cursor: merge::change::ChangeCursor {
                version: u64::try_from(next_version).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT change version is invalid".to_owned())
                })?,
                phase: merge::change::ChangeCursorPhase::Steady { ordinal: 0 },
            }
            .encode(cursor_scope)
            .map_err(StorageError::Unsatisfiable)?,
        })
    }

    fn merge_change_baseline_items(
        &self,
        at: &FieldAt<'_>,
        manifest: &crate::types::MergeFieldManifest,
        version: i64,
    ) -> Result<std::sync::Arc<Vec<merge::change::ChangeItem>>, StorageError> {
        let key = super::ChangeBaselineKey {
            table: at.table.to_owned(),
            row_id: at.row_id.to_owned(),
            field: at.field.to_owned(),
            kind: manifest.kind,
            epoch: manifest.epoch,
            version,
        };
        if let Some((_, items)) = self
            .store()
            .change_baseline_cache
            .lock()
            .as_ref()
            .filter(|(cached, _)| *cached == key)
        {
            return Ok(std::sync::Arc::clone(items));
        }
        let items = std::sync::Arc::new(self.merge_change_baseline_derive(at, manifest, version)?);
        *self.store().change_baseline_cache.lock() = Some((key, std::sync::Arc::clone(&items)));
        Ok(items)
    }

    fn merge_change_baseline_derive(
        &self,
        at: &FieldAt<'_>,
        manifest: &crate::types::MergeFieldManifest,
        version: i64,
    ) -> Result<Vec<merge::change::ChangeItem>, StorageError> {
        let rows = self.merge_change_versions_read(at, version, 1)?;
        let image = rows
            .iter()
            .find(|row| {
                row.version == version && row.epoch == manifest.epoch && row.kind == manifest.kind
            })
            .and_then(|row| row.after_image.as_deref());
        let after = if let Some(image) = image {
            let mut after = crate::field::MergeField::default();
            after.admit_checkpoint(image)?;
            after
        } else {
            if version != manifest.version {
                return Err(StorageError::Unsatisfiable(
                    "merge change baseline cursor is no longer retained".to_owned(),
                ));
            }
            let (after, _) = self.merge_repository_hydrate(manifest)?;
            self.merge_change_baseline_forget(at);
            self.driver.execute(
                sql::merge_state::WRITE_CHANGE_AFTER_IMAGE,
                vec![
                    Value::Blob(after.checkpoint_bytes()),
                    text_value(self.identity_key),
                    text_value(at.table),
                    text_value(at.row_id),
                    text_value(at.field),
                    Value::from_i64(version),
                ],
            )?;
            after
        };
        MergeChangeVersion::derive(
            &crate::field::MergeField::default(),
            &after,
            manifest.kind,
            manifest.epoch,
            version,
            merge::change::ChangeOrigin::Baseline(merge::change::BaselineOrigin {
                tag: merge::change::BaselineTag::Baseline,
            }),
        )
        .map(|change| change.items)
    }

    pub(super) fn merge_import_update_changes(
        &self,
        target: MergeChangeField<'_>,
        manifest: &mut crate::types::MergeFieldManifest,
        materialized: &mut crate::field::MergeField,
        pending: &std::collections::HashSet<String>,
        update: &[u8],
    ) -> Result<bool, StorageError> {
        let mut admitted = false;
        for frame in crate::field::update_frames(update)? {
            // A group this replica already holds — its own, echoed back at its server cursor —
            // changes nothing it materializes, so it moves no version and wakes no reader.
            if materialized.holds(frame)? {
                continue;
            }
            let before = materialized.change_baseline(target.kind, frame)?;
            materialized.admit(frame)?;
            manifest.advance()?;
            manifest.accepted_frontier = materialized.frontier_without(pending);
            manifest.frontier = materialized.frontier();
            self.merge_manifest_write(manifest)?;
            let change = MergeChangeVersion::derive_delivery(
                &before,
                materialized,
                frame,
                target.kind,
                target.epoch,
                manifest.version,
                crate::field::update_change_origin(frame, merge::change::OriginSource::Import)?,
            )?;
            if !change.items.is_empty() {
                self.merge_change_version_write(&target.at(), target.kind, &change)?;
            }
            admitted = true;
        }
        Ok(admitted)
    }

    pub(super) fn merge_change_version_write(
        &self,
        at: &FieldAt<'_>,
        kind: crate::types::MergeFieldKind,
        change: &MergeChangeVersion,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::merge_state::WRITE_CHANGE_VERSION,
            vec![
                text_value(self.identity_key),
                text_value(at.table),
                text_value(at.row_id),
                text_value(at.field),
                text_value(kind.as_wire()),
                Value::from_i64(change.epoch),
                Value::from_i64(change.version),
                Value::Null,
                Value::Blob(change.items_json.clone()),
                Value::from_i64(i64::try_from(change.items.len()).map_err(|_| {
                    StorageError::Unsatisfiable(
                        "merge change item count exceeds storage".to_owned(),
                    )
                })?),
                Value::from_i64(i64::try_from(change.encoded_item_bytes).map_err(|_| {
                    StorageError::Unsatisfiable(
                        "merge change byte count exceeds storage".to_owned(),
                    )
                })?),
                Value::from_i64(i64::from(change.is_reset())),
            ],
        )?;
        // Trimming scans the retained window; a keystroke's version is small, so the window is
        // let run for a stride and cut back at once. A large version cuts it back immediately.
        if change.version % CHANGE_TRIM_STRIDE != 0 && change.encoded_item_bytes < CHANGE_TRIM_BYTES
        {
            return Ok(());
        }
        self.merge_change_versions_trim(at, change.version)
    }

    pub(super) fn merge_change_baseline_active(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<bool, StorageError> {
        let key = (
            at.table.to_owned(),
            at.row_id.to_owned(),
            at.field.to_owned(),
        );
        if let Some(active) = self.store().change_baseline_active.lock().get(&key) {
            return Ok(*active);
        }
        let active = self.merge_change_baseline_scan(at)?;
        self.store()
            .change_baseline_active
            .lock()
            .insert(key, active);
        Ok(active)
    }

    fn merge_change_baseline_forget(&self, at: &FieldAt<'_>) {
        self.store().change_baseline_active.lock().remove(&(
            at.table.to_owned(),
            at.row_id.to_owned(),
            at.field.to_owned(),
        ));
    }

    fn merge_change_baseline_scan(&self, at: &FieldAt<'_>) -> Result<bool, StorageError> {
        let mut active = false;
        self.driver.run_rows(
            sql::merge_state::READ_CHANGE_BASELINE,
            vec![
                text_value(self.identity_key),
                text_value(at.table),
                text_value(at.row_id),
                text_value(at.field),
            ],
            |_| {
                active = true;
                Ok(())
            },
        )?;
        Ok(active)
    }

    pub(super) fn merge_change_versions_read(
        &self,
        at: &FieldAt<'_>,
        from_version: i64,
        limit: usize,
    ) -> Result<Vec<StoredMergeChangeVersion>, StorageError> {
        let mut versions = Vec::with_capacity(limit);
        self.driver.run_rows(
            sql::merge_state::READ_CHANGE_VERSIONS,
            vec![
                text_value(self.identity_key),
                text_value(at.table),
                text_value(at.row_id),
                text_value(at.field),
                Value::from_i64(from_version),
                Value::from_i64(i64::try_from(limit).map_err(|_| {
                    StorageError::Unsatisfiable(
                        "merge change read limit exceeds storage".to_owned(),
                    )
                })?),
            ],
            |row| {
                let item_count = usize::try_from(row.int(5)?).map_err(|_| {
                    StorageError::Unsatisfiable("invalid merge change item count".to_owned())
                })?;
                let reset = row.int(6)?;
                if reset != 0 && reset != 1 {
                    return Err(StorageError::Unsatisfiable(
                        "invalid merge change reset flag".to_owned(),
                    ));
                }
                let after_image = match row.value(3) {
                    Value::Null => None,
                    Value::Blob(value) => Some(value.clone()),
                    value => {
                        return Err(StorageError::Decode {
                            expected: "optional blob",
                            index: 3,
                            got: format!("{value:?}"),
                        });
                    }
                };
                versions.push(StoredMergeChangeVersion {
                    kind: crate::types::MergeFieldKind::decode(&row.text(0)?).ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "invalid merge change container kind".to_owned(),
                        )
                    })?,
                    epoch: row.int(1)?,
                    version: row.int(2)?,
                    after_image,
                    items_json: row.blob(4)?.to_vec(),
                    item_count,
                    reset: reset == 1,
                });
                Ok(())
            },
        )?;
        Ok(versions)
    }

    fn merge_change_versions_trim(
        &self,
        at: &FieldAt<'_>,
        newest_version: i64,
    ) -> Result<(), StorageError> {
        let count_floor = newest_version
            .saturating_sub(i64::try_from(CHANGE_RETAINED_VERSION_LIMIT).unwrap_or(i64::MAX))
            .saturating_add(1)
            .max(0);
        let mut retained = Vec::new();
        self.driver.run_rows(
            sql::merge_state::READ_CHANGE_RETENTION,
            vec![
                text_value(self.identity_key.read()),
                text_value(at.table.to_owned()),
                text_value(at.row_id.to_owned()),
                text_value(at.field.to_owned()),
                Value::from_i64(count_floor),
                Value::from_i64(i64::try_from(CHANGE_RETAINED_VERSION_LIMIT).unwrap_or(i64::MAX)),
            ],
            |row| {
                let item_bytes = usize::try_from(row.int(1)?).map_err(|_| {
                    StorageError::Unsatisfiable("invalid CRDT change byte count".to_owned())
                })?;
                retained.push((row.int(0)?, item_bytes));
                Ok(())
            },
        )?;
        if retained.is_empty() {
            return Ok(());
        }
        let floor = retained_floor(newest_version, &retained);
        self.merge_change_baseline_forget(at);
        self.driver.execute(
            sql::merge_state::DELETE_CHANGE_VERSIONS_BEFORE,
            vec![
                text_value(self.identity_key),
                text_value(at.table),
                text_value(at.row_id),
                text_value(at.field),
                Value::from_i64(floor),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use merge::change::{ChangeOrigin, OrdinaryKindTag, OrdinaryOrigin, OriginSource};
    use merge::protocol::CanonicalValue;
    use merge::{AuthoredOperation, GroupHeader};

    use super::*;
    use crate::field::MergeField;
    use crate::store::lineage::InsertProvenance;
    use crate::store::EmbeddedStore;
    use crate::store::FieldAt;
    use crate::types::{
        MergeFieldDef, MergeFieldKind, MergeRepositoryIntent, MergeRepositoryIntentKind,
        StoreSchema, TableDef, TablePlacement,
    };

    fn apply(
        store: &EmbeddedStore,
        request: &MergeRepositoryIntent,
    ) -> Result<Option<crate::types::MergeEffectRecord>, StorageError> {
        store.read(|txn| {
            let reservation = match &request.intent {
                MergeRepositoryIntentKind::Initializer { .. }
                | MergeRepositoryIntentKind::Operation(
                    crate::types::MergeOperation::FieldMerge { .. },
                ) => None,
                _ => Some(txn.merge_writer_reserve_field(&request.at(), request.kind)?),
            };
            let (effect, manifest, doc, bytes) =
                txn.atomic(|| txn.merge_repository_intent_apply(request, reservation.as_ref()))?;
            store.hydrated_field_cache.lock().insert(
                crate::store::merge_hydrated_field_key(&manifest),
                doc,
                bytes,
            );
            Ok(effect)
        })
    }

    static NEXT_PATH: AtomicU64 = AtomicU64::new(0);
    const ACTOR: [u8; 16] = [0x31; 16];

    fn store() -> EmbeddedStore {
        let path = std::env::temp_dir().join(format!(
            "convex_embedded_change_journal_{}_{}.db",
            std::process::id(),
            NEXT_PATH.fetch_add(1, Ordering::Relaxed)
        ));
        let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "")
            .expect("open store");
        store
            .setup(&StoreSchema {
                hash: "0".repeat(64),
                setup_hash: String::new(),
                tables: vec![TableDef {
                    name: "issues".to_owned(),
                    placement: TablePlacement::Replicated,
                    columns: Vec::new(),
                    merge_fields: vec![MergeFieldDef {
                        field: "body".to_owned(),
                        kind: MergeFieldKind::Doc,
                        optional: false,
                        projection: None,
                        member: None,
                    }],
                    local_fields: Vec::new(),
                    document: None,
                    indexes: Vec::new(),
                }],
            })
            .expect("setup store");
        store
    }

    fn version(version: i64) -> MergeChangeVersion {
        let before = MergeField::default();
        let mut after = before.fork();
        after
            .author(
                MergeFieldKind::Doc,
                ACTOR,
                0,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "title".to_owned(),
                    value: CanonicalValue::String {
                        value: "hello".to_owned(),
                    },
                }],
            )
            .expect("author");
        MergeChangeVersion::derive(
            &before,
            &after,
            MergeFieldKind::Doc,
            0,
            version,
            ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: OriginSource::Authoring,
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: format!("{}:0", merge::bytes::hex(&ACTOR)),
            }),
        )
        .expect("derive")
    }

    fn map_frame(actor: [u8; 16], value: &str) -> Vec<u8> {
        map_frame_with_key(actor, "title", value)
    }

    fn map_frame_with_key(actor: [u8; 16], key: &str, value: &str) -> Vec<u8> {
        merge::encode_group(
            &GroupHeader {
                actor,
                counter: 0,
                epoch: 0,
                context_root: merge::engine::empty_context_root(0),
                context: Vec::new(),
            },
            &[AuthoredOperation::MapAssign {
                container: None,
                key: key.to_owned(),
                value: CanonicalValue::String {
                    value: value.to_owned(),
                },
            }],
        )
        .expect("encode group")
    }

    fn update(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut update = Vec::new();
        for frame in frames {
            update.extend_from_slice(
                &u32::try_from(frame.len())
                    .expect("frame length")
                    .to_be_bytes(),
            );
            update.extend_from_slice(frame);
        }
        update
    }

    #[test]
    fn journal_round_trips_pinned_state_and_canonical_counts() {
        let store = store();
        let change = version(7);
        store
            .read(|txn| {
                txn.merge_change_version_write(
                    &FieldAt::new("issues", "one", "body"),
                    MergeFieldKind::Doc,
                    &change,
                )
            })
            .expect("write journal version");
        let rows = store
            .read(|txn| {
                txn.merge_change_versions_read(&FieldAt::new("issues", "one", "body"), 0, 64)
            })
            .expect("read journal versions");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, MergeFieldKind::Doc);
        assert_eq!(rows[0].epoch, 0);
        assert_eq!(rows[0].version, 7);
        assert_eq!(rows[0].after_image, None);
        assert_eq!(rows[0].items_json, change.items_json);
        assert_eq!(rows[0].item_count, change.items.len());
        assert_eq!(rows[0].reset, change.is_reset());
    }

    #[test]
    fn change_page_starts_from_a_versioned_baseline() {
        let store = store();
        apply(
            &store,
            &MergeRepositoryIntent {
                effect_id: "baseline".to_owned(),
                actor_id: crate::field::SEED_ACTOR_ID.to_owned(),
                table: "issues".to_owned(),
                row_id: "one".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                intent: MergeRepositoryIntentKind::Initializer {
                    value: serde_json::json!({ "body": "first", "title": "hello" }),
                },
                created_time: 1,
            },
        )
        .expect("write field state");
        store
            .read(|txn| {
                txn.atomic(|| {
                    txn.merge_insert_provenance_write(
                        &FieldAt::new("issues", "one", "body"),
                        &InsertProvenance {
                            identity_key: [0x55; 32],
                            mutation_id: "mutation".to_owned(),
                            insert_ordinal: 0,
                        },
                    )
                })
            })
            .expect("install provenance");
        store
            .read(|txn| {
                txn.atomic(|| txn.merge_lineage_ensure(&FieldAt::new("issues", "one", "body")))
            })
            .expect("ensure lineage");

        let first = store
            .read(|txn| txn.merge_change_page_read(&FieldAt::new("issues", "one", "body"), 1, None))
            .expect("read first baseline page");
        assert_eq!(first.page.len(), 1);
        assert!(!first.continue_cursor.is_empty());
        let merge::change::ChangeItem::Map(item) = &first.page[0] else {
            panic!("expected map baseline item");
        };
        assert_eq!(item.version, "2");
        assert!(matches!(item.origin, ChangeOrigin::Baseline(_)));
        apply(
            &store,
            &MergeRepositoryIntent {
                effect_id: "later".to_owned(),
                actor_id: "00000000000000000000000000000007".to_owned(),
                table: "issues".to_owned(),
                row_id: "one".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                intent: MergeRepositoryIntentKind::Operation(
                    crate::types::MergeOperation::FieldMerge {
                        update: map_frame_with_key(ACTOR, "later", "later"),
                    },
                ),
                created_time: 2,
            },
        )
        .expect("append concurrent change");
        let second = store
            .read(|txn| {
                txn.merge_change_page_read(
                    &FieldAt::new("issues", "one", "body"),
                    1,
                    Some(&first.continue_cursor),
                )
            })
            .expect("read pinned baseline page");
        assert_eq!(second.page.len(), 1);
        let merge::change::ChangeItem::Map(item) = &second.page[0] else {
            panic!("expected map baseline item");
        };
        assert_eq!(item.version, "2");
        assert_ne!(item.key, "later");
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn imported_groups_get_distinct_versions_and_losing_groups_leave_a_gap() {
        let store = store();
        let mut manifest = crate::types::MergeFieldManifest {
            table: "issues".to_owned(),
            row_id: "one".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 0,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        };
        store
            .read(|txn| txn.atomic(|| txn.merge_manifest_write(&manifest)))
            .expect("write manifest");
        let mut materialized = MergeField::default();
        let pending = std::collections::HashSet::new();
        let first_actor = [0x31; 16];
        let winner_actor = [0x41; 16];
        let first = map_frame(first_actor, "first");
        let winner = map_frame(winner_actor, "winner");
        store
            .read(|txn| {
                txn.merge_import_update_changes(
                    MergeChangeField {
                        table: "issues",
                        row_id: "one",
                        field: "body",
                        kind: MergeFieldKind::Doc,
                        epoch: 0,
                    },
                    &mut manifest,
                    &mut materialized,
                    &pending,
                    &update(&[first, winner]),
                )
            })
            .expect("import two groups");
        assert_eq!(manifest.version, 3);
        let rows = store
            .read(|txn| {
                txn.merge_change_versions_read(&FieldAt::new("issues", "one", "body"), 0, 64)
            })
            .expect("read imported changes");
        assert_eq!(
            rows.iter().map(|row| row.version).collect::<Vec<_>>(),
            [2, 3]
        );
        let origins = rows
            .iter()
            .map(|row| {
                let items: serde_json::Value =
                    serde_json::from_slice(&row.items_json).expect("change JSON");
                (
                    items[0]["origin"]["type"].as_str().unwrap().to_owned(),
                    items[0]["origin"]["groupId"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            origins[0],
            (
                "import".to_owned(),
                format!("{}:0", merge::bytes::hex(&first_actor))
            )
        );
        assert_eq!(
            origins[1],
            (
                "import".to_owned(),
                format!("{}:0", merge::bytes::hex(&winner_actor))
            )
        );

        let losing = map_frame([0x11; 16], "losing");
        store
            .read(|txn| {
                txn.merge_import_update_changes(
                    MergeChangeField {
                        table: "issues",
                        row_id: "one",
                        field: "body",
                        kind: MergeFieldKind::Doc,
                        epoch: 0,
                    },
                    &mut manifest,
                    &mut materialized,
                    &pending,
                    &losing,
                )
            })
            .expect("import losing group");
        assert_eq!(manifest.version, 4);
        assert_eq!(
            store
                .read(|txn| txn.merge_change_versions_read(
                    &FieldAt::new("issues", "one", "body"),
                    0,
                    64
                ))
                .expect("read changes after loser")
                .len(),
            2
        );
    }

    #[test]
    fn retention_uses_actual_sparse_versions_and_keeps_one_oversized_version() {
        assert_eq!(
            retained_floor(10, &[(10, 1), (2, CHANGE_RETAINED_BYTE_LIMIT)]),
            10
        );
        assert_eq!(
            retained_floor(10, &[(10, CHANGE_RETAINED_BYTE_LIMIT + 1)]),
            10
        );
    }

    fn sized_tokenized_item(value: String) -> crate::field::MergeChangeItem {
        crate::field::MergeChangeItem {
            kind: crate::field::MergeChangeKind::Set,
            version: "1".to_owned(),
            is_last: true,
            origin: crate::field::MergeChangeOrigin::Baseline {
                tag: merge::change::BaselineTag::Baseline,
            },
            container: crate::field::MergeChangeAddress {
                kind: merge::protocol::ContainerKind::Map,
                reference: None,
            },
            owners: Vec::new(),
            data: crate::field::MergeChangeData::Set {
                value: crate::field::MergeValue::String { value },
                present: true,
            },
        }
    }

    fn tokenized_page(
        items: Vec<crate::field::MergeChangeItem>,
    ) -> crate::MergeTokenizedChangePage {
        crate::MergeTokenizedChangePage {
            page: items,
            is_done: false,
            continue_cursor: "sealed".to_owned(),
        }
    }

    #[test]
    fn typed_tokenized_pages_use_the_production_serialized_byte_bound() {
        let mut low = 0_usize;
        let mut high = CHANGE_VERSION_BYTE_LIMIT + 1;
        while low < high {
            let middle = low + (high - low).div_ceil(2);
            let page = tokenized_page(vec![sized_tokenized_item("x".repeat(middle))]);
            if tokenized_change_page_bytes(&page).expect("serialize") <= CHANGE_VERSION_BYTE_LIMIT {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        let legal = sized_tokenized_item("x".repeat(low));
        let legal_page = tokenized_page(vec![legal.clone()]);
        assert!(
            tokenized_change_page_bytes(&legal_page).expect("serialize")
                <= CHANGE_VERSION_BYTE_LIMIT
        );
        let oversized_page = tokenized_page(vec![sized_tokenized_item("x".repeat(low + 1))]);
        assert!(
            tokenized_change_page_bytes(&oversized_page).expect("serialize")
                > CHANGE_VERSION_BYTE_LIMIT
        );

        let shortened = tokenized_page(vec![legal, sized_tokenized_item("x".to_owned())]);
        assert!(
            tokenized_change_page_bytes(&shortened).expect("serialize") > CHANGE_VERSION_BYTE_LIMIT
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the byte-limit regression builds a complete page from source state through serialization"
    )]
    fn public_tokenized_change_page_shortens_to_its_serialized_byte_bound() {
        let store = store();
        let value = "x".repeat(131_000);
        let before = MergeField::default();
        let mut first = before.fork();
        first
            .author(
                MergeFieldKind::Doc,
                ACTOR,
                0,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "title".to_owned(),
                    value: CanonicalValue::String {
                        value: value.clone(),
                    },
                }],
            )
            .expect("author first value");
        let mut second = first.fork();
        second
            .author(
                MergeFieldKind::Doc,
                ACTOR,
                0,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "title".to_owned(),
                    value: CanonicalValue::String { value },
                }],
            )
            .expect("author second value");
        let origin = |counter| {
            ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: OriginSource::Authoring,
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: format!("{}:{counter}", merge::bytes::hex(&ACTOR)),
            })
        };
        let first_change =
            MergeChangeVersion::derive(&before, &first, MergeFieldKind::Doc, 0, 1, origin(0))
                .expect("derive first change");
        let second_change =
            MergeChangeVersion::derive(&first, &second, MergeFieldKind::Doc, 0, 2, origin(1))
                .expect("derive second change");
        store
            .read(|txn| {
                txn.merge_change_version_write(
                    &FieldAt::new("issues", "one", "body"),
                    MergeFieldKind::Doc,
                    &first_change,
                )
            })
            .expect("write first change");
        store
            .read(|txn| {
                txn.merge_change_version_write(
                    &FieldAt::new("issues", "one", "body"),
                    MergeFieldKind::Doc,
                    &second_change,
                )
            })
            .expect("write second change");
        let manifest = crate::types::MergeFieldManifest {
            table: "issues".to_owned(),
            row_id: "one".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 0,
            version: 2,
            frontier: second.frontier(),
            accepted_frontier: second.frontier(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        };
        store
            .read(|txn| txn.atomic(|| txn.merge_manifest_write(&manifest)))
            .expect("write manifest");
        store
            .read(|txn| {
                txn.atomic(|| {
                    txn.merge_insert_provenance_write(
                        &FieldAt::new("issues", "one", "body"),
                        &InsertProvenance {
                            identity_key: [0x55; 32],
                            mutation_id: "mutation".to_owned(),
                            insert_ordinal: 0,
                        },
                    )
                })
            })
            .expect("install provenance");
        let scope = store
            .read(|txn| {
                txn.atomic(|| txn.merge_lineage_ensure(&FieldAt::new("issues", "one", "body")))
            })
            .expect("ensure lineage");
        let lineage = merge::bytes::hex(&scope.lineage_key);
        let identity_hash = Sha256::digest(store.identity_key.read().as_bytes());
        let mut replica_id = [0; 16];
        replica_id.copy_from_slice(&identity_hash[..16]);
        let cursor = merge::change::ChangeCursor {
            version: 1,
            phase: merge::change::ChangeCursorPhase::Steady { ordinal: 0 },
        }
        .encode(merge::change::ChangeCursorScope {
            lineage: &lineage,
            replica_id,
            cursor_key: store
                .lock()
                .merge_materialized_cursor_key()
                .expect("cursor key"),
        })
        .expect("encode steady cursor");

        let page = store
            .merge()
            .change()
            .list_tokenized(&FieldAt::new("issues", "one", "body"), 2, Some(&cursor))
            .expect("read bounded tokenized page");
        assert_eq!(page.page.len(), 1);
        assert!(!page.is_done);
        assert!(!page.continue_cursor.is_empty());
        assert!(
            tokenized_change_page_bytes(&page).expect("serialize page")
                <= CHANGE_VERSION_BYTE_LIMIT
        );
    }

    #[test]
    fn native_change_page_binds_origins_owners_and_scalars_to_its_scope() {
        let operation = format!("{}:0:0", merge::bytes::hex(&ACTOR));
        let scalar = format!("{operation}/0");
        let scalars: Vec<String> = (0..3)
            .map(|offset| format!("{operation}/{offset}"))
            .collect();
        let page = MergeChangePage {
            page: vec![merge::change::ChangeItem::Text(merge::change::TextChange {
                tag: merge::change::TextTag::Text,
                version: "1".to_owned(),
                is_last: true,
                origin: ChangeOrigin::Ordinary(OrdinaryOrigin {
                    source: OriginSource::Authoring,
                    group_kind: OrdinaryKindTag::Ordinary,
                    group_id: format!("{}:0", merge::bytes::hex(&ACTOR)),
                }),
                container: merge::change::ChangeAddress {
                    kind: merge::protocol::ContainerKind::Text,
                    reference: Some(operation.clone()),
                },
                owners: vec![merge::change::ChangeAddress {
                    kind: merge::protocol::ContainerKind::Map,
                    reference: Some(operation),
                }],
                left: Some(scalar.clone()),
                right: None,
                removed: merge::change::ScalarRun::coalesce([scalar.as_str()]).expect("scalar"),
                values: vec![merge::change::TextRun {
                    text: "xyz".to_owned(),
                    scalars: merge::change::ScalarRun::coalesce(scalars.iter().map(String::as_str))
                        .expect("scalars"),
                }],
            })],
            is_done: true,
            continue_cursor: String::new(),
        };
        let encoded = native_change_page(
            merge::checkpoint::CausalScope {
                lineage_key: [0x77; 32],
                epoch: 3,
            },
            page,
        )
        .expect("tokenize page");
        let item = serde_json::to_value(encoded).expect("page JSON");
        let width = |value: &serde_json::Value| {
            base64::decode(value.as_str().expect("identity bytes are base64 text"))
                .expect("identity bytes decode")
                .len()
        };
        assert_eq!(width(&item["page"][0]["origin"]["groupId"]["bytes"]), 68);
        assert_eq!(
            width(&item["page"][0]["owners"][0]["ref"]["id"]["bytes"]),
            66
        );
        assert_eq!(item["page"][0]["owners"][0]["ref"]["kind"], "map");
        assert_eq!(width(&item["page"][0]["left"]["bytes"]), 68);
        assert_eq!(item["page"][0]["removed"][0]["count"], 1);
        let run = &item["page"][0]["values"][0]["scalars"];
        assert_eq!(run.as_array().expect("runs").len(), 1);
        assert_eq!(width(&run[0]["operationId"]["bytes"]), 66);
        assert_eq!(run[0]["scalarOffset"], 0);
        assert_eq!(
            run[0]["count"], 3,
            "consecutive scalars of one insertion are one run"
        );
    }
}
