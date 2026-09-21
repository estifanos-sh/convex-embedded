#![expect(
    unreachable_pub,
    reason = "integration-test support is visible only to its parent test binary"
)]

use merge::hashing::domain;
pub use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionAffinity as Affinity,
    PositionAnchor as Anchor, PositionContainer, PositionKind, PositionTokenValue as PositionValue,
};
use std::collections::{BTreeMap, BTreeSet};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::protocol_model::{CanonicalValue, ContainerKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionTreeParentValidity {
    pub encoded: Option<[u8; 25]>,
    pub historical: Option<[u8; 25]>,
}

pub fn validate_anchor(
    known: bool,
    collected: bool,
    scalar: Option<(usize, usize)>,
    tree_parents: Option<PositionTreeParentValidity>,
) -> Result<(), String> {
    if !known {
        return Err("position anchor is unknown".to_owned());
    }
    if collected {
        return Err("position anchor was collected".to_owned());
    }
    if scalar.is_some_and(|(offset, count)| offset >= count) {
        return Err("position scalar is out of range".to_owned());
    }
    if tree_parents.is_some_and(|parents| parents.encoded != parents.historical) {
        return Err("position tree parent differs".to_owned());
    }
    Ok(())
}

pub fn validate_capture(
    visible_length: usize,
    position: usize,
    affinity: &str,
) -> Result<(), String> {
    if position > visible_length {
        return Err("position capture index is invalid".to_owned());
    }
    if affinity != "left" && affinity != "right" {
        return Err("position capture affinity is invalid".to_owned());
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositionVector {
    pub name: String,
    pub container: String,
    pub kind: String,
    pub parent: Option<String>,
    pub affinity: String,
    pub anchor: String,
    pub anchor_id: Option<String>,
    pub bytes_hex: String,
    pub key: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoricalAnchor {
    pub state: String,
    pub visible_before: usize,
    pub emits: bool,
    pub left: usize,
    pub right: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SameTokenTwice {
    pub captured_left: String,
    pub first_inserted: String,
    pub left_predecessors: Vec<String>,
    pub right_predecessors: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewportFixture {
    pub visible_length: String,
    pub start_index: String,
    pub page_items: usize,
    pub first_page_indexes: Vec<String>,
    pub continuation_first_index: String,
    pub prefix_items_read: usize,
    pub exact_index_above_js_safe: String,
    pub invalid_cases: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupCaptureFresh {
    pub kind: ContainerKind,
    pub index: String,
    pub affinity: String,
    pub parent: Option<String>,
    pub expected_anchor: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupCaptureRepeated {
    pub source: String,
    pub affinity: String,
    pub captured: Vec<String>,
    pub insertions: Vec<String>,
    pub expected_predecessors: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupCaptureFixture {
    pub fresh: Vec<GroupCaptureFresh>,
    pub repeated: Vec<GroupCaptureRepeated>,
    pub laws: Vec<String>,
    pub invalid_cases: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositionFixture {
    pub field_lineage_key_hex: String,
    pub epoch: String,
    pub operation_a: String,
    pub operation_b: String,
    pub vectors: Vec<PositionVector>,
    pub gap_lengths: Vec<usize>,
    pub historical_anchors: Vec<HistoricalAnchor>,
    pub same_token_twice: SameTokenTwice,
    pub viewport: ViewportFixture,
    pub group_capture: GroupCaptureFixture,
    pub persistence: Vec<String>,
    pub invalid_cases: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupTokenExpected {
    pub structured_clone: String,
    pub reopen: String,
    pub cross_scope: String,
    pub forged: String,
    pub stale_after_restore: String,
    pub fresh_read_after_restore: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupTokenFixture {
    pub public_properties: Vec<String>,
    pub field_lineage_key_hex: String,
    pub other_lineage_key_hex: String,
    pub source_epoch: String,
    pub restored_epoch: String,
    pub raw_group_id_hex: String,
    pub unknown_group_id_hex: String,
    pub source_bytes_hex: String,
    pub restored_bytes_hex: String,
    pub source_key: String,
    pub restored_key: String,
    pub restored_identity_kinds: Vec<String>,
    pub restored_uses: Vec<RestoredIdentityUse>,
    pub expected: GroupTokenExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentityTokenVector {
    pub kind: IdentityKind,
    pub tag: u8,
    pub bytes_hex: String,
    pub key: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentityTokenExpected {
    pub structured_clone: String,
    pub cross_scope: String,
    pub wrong_kind: String,
    pub forged: String,
    pub stale_after_restore: String,
    pub fresh_read_after_restore: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentityTokenFixture {
    pub public_properties: Vec<String>,
    pub field_lineage_key_hex: String,
    pub other_lineage_key_hex: String,
    pub source_epoch: String,
    pub restored_epoch: String,
    pub raw_identity_hex: String,
    pub unknown_identity_hex: String,
    pub vectors: Vec<IdentityTokenVector>,
    pub restored_operation_bytes_hex: String,
    pub restored_operation_key: String,
    pub scalar_offset: u16,
    pub scalar_bytes_hex: String,
    pub scalar_key: String,
    pub expected: IdentityTokenExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrderSetEntry {
    pub name: String,
    pub value_digest_hex: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrderSet {
    pub entries: Vec<ListOrderSetEntry>,
    pub expected_pages: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrderKeys {
    pub keys: Vec<String>,
    pub expected_pages: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrderFixture {
    pub container_id_hex: String,
    pub page_items: usize,
    pub set: ListOrderSet,
    pub map: ListOrderKeys,
    pub text_mark: ListOrderKeys,
    pub mutants: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListOrderPages {
    pub set: Vec<Vec<String>>,
    pub map: Vec<Vec<String>>,
    pub text_mark: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageEncodingCase {
    pub name: String,
    pub item_count: usize,
    pub item_byte: u8,
    pub item_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_item_bytes: Option<usize>,
    pub expected_items: usize,
    pub expected_bytes: usize,
    pub continuation: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextRunPage {
    pub text: String,
    pub page_scalars: usize,
    pub expected_scalars: usize,
    pub expected_utf8_bytes: usize,
    pub continuation: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageEncodingFixture {
    pub maximum_bytes: usize,
    pub maximum_value_bytes: usize,
    pub cases: Vec<PageEncodingCase>,
    pub text_run: TextRunPage,
    pub mutants: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoredIdentityUse {
    pub kind: String,
    pub action: String,
    pub raw_identity_hex: String,
    pub expected: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CursorVector {
    pub name: String,
    pub phase: String,
    pub version: String,
    pub ordinal: u16,
    pub materialized_key: String,
    pub cursor: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeLimits {
    pub page_items: usize,
    pub version_items: usize,
    pub version_bytes: usize,
    pub retained_versions: usize,
    pub retained_bytes: usize,
    pub owner_depth: usize,
    pub cursor_bytes: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeAction {
    pub name: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_epoch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
    pub operation: String,
    pub wins: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerDepthCase {
    pub depth: usize,
    pub outcome: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverflowCase {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<usize>,
    pub outcome: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetentionCase {
    pub mode: String,
    pub versions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<usize>,
    pub floor: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BaselineCase {
    pub high_water: String,
    pub stable_keys: usize,
    pub writes_during_scan: usize,
    pub page_items: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeFixture {
    pub field_lineage: String,
    pub replica_id: String,
    pub cursor_key: String,
    pub lineage_hash: String,
    pub cursor_vectors: Vec<CursorVector>,
    pub limits: ChangeLimits,
    pub actions: Vec<ChangeAction>,
    pub owner_depth_cases: Vec<OwnerDepthCase>,
    pub item_encoding: ItemEncodingFixture,
    pub overflow_cases: Vec<OverflowCase>,
    pub retention_cases: Vec<RetentionCase>,
    pub lifecycle: Vec<String>,
    pub baseline: BaselineCase,
    pub author_result_before_callback: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemEncodingFixture {
    pub actors: BTreeMap<String, String>,
    pub vectors: Vec<ItemVector>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemVector {
    pub name: String,
    pub item: ChangeItem,
    pub bytes_hex: String,
    pub byte_length: usize,
}

pub use merge::change::{
    BaselineOrigin, BaselineTag, ChangeAddress, ChangeItem, ChangeOrigin, ContainerStateTag,
    OriginSource, ResetChange, ResetTag, SetChange, SetTag, TreeEntry,
};

fn decode_hex<const N: usize>(value: &str) -> Result<[u8; N], String> {
    if value.len() != N * 2
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("hex bytes are not canonical".to_owned());
    }
    let mut output = [0_u8; N];
    for (index, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let text = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
        output[index] = u8::from_str_radix(text, 16).map_err(|error| error.to_string())?;
    }
    Ok(output)
}

pub fn decode_hex_bytes(value: &str) -> Result<Vec<u8>, String> {
    merge::bytes::decode_hex(value).map_err(|_| "hex bytes are not canonical".to_owned())
}

pub fn encode_hex(bytes: &[u8]) -> String {
    merge::bytes::hex(bytes)
}

pub fn position_from_vector(
    fixture: &PositionFixture,
    vector: &PositionVector,
) -> Result<PositionValue, String> {
    let operation_a = decode_hex::<25>(&fixture.operation_a)?;
    let operation_b = decode_hex::<25>(&fixture.operation_b)?;
    let anchor = match (vector.anchor.as_str(), vector.anchor_id.as_deref()) {
        ("start", None) => Anchor::Start,
        ("end", None) => Anchor::End,
        ("position", Some("operationA")) => Anchor::Position(operation_a),
        ("position", Some("operationB")) => Anchor::Position(operation_b),
        ("scalar", Some("operationA/1")) => {
            let mut scalar = [0_u8; 27];
            scalar[..25].copy_from_slice(&operation_a);
            scalar[25..].copy_from_slice(&1_u16.to_be_bytes());
            Anchor::Scalar(scalar)
        }
        _ => return Err("position vector anchor is invalid".to_owned()),
    };
    let value = PositionValue {
        field_lineage_key: decode_hex::<32>(&fixture.field_lineage_key_hex)?,
        epoch: fixture.epoch.parse().map_err(|_| "epoch is invalid")?,
        container: match vector.container.as_str() {
            "root" => PositionContainer::Root,
            "operationA" => PositionContainer::Dynamic(operation_a),
            _ => return Err("position vector container is invalid".to_owned()),
        },
        kind: match vector.kind.as_str() {
            "sequence" => PositionKind::Sequence,
            "text" => PositionKind::Text,
            "tree" => PositionKind::Tree,
            _ => return Err("position vector kind is invalid".to_owned()),
        },
        parent: match vector.parent.as_deref() {
            None => None,
            Some("operationB") => Some(operation_b),
            _ => return Err("position vector parent is invalid".to_owned()),
        },
        affinity: match vector.affinity.as_str() {
            "left" => Affinity::Left,
            "right" => Affinity::Right,
            _ => return Err("position vector affinity is invalid".to_owned()),
        },
        anchor,
    };
    value.encode()?;
    Ok(value)
}

pub fn locate_historical_anchor(affinity: Affinity, visible_before: usize, emits: bool) -> usize {
    visible_before + usize::from(affinity == Affinity::Left && emits)
}

pub fn derive_list_order_pages(
    fixture: &ListOrderFixture,
    mutant: Option<&str>,
) -> Result<ListOrderPages, String> {
    let container = decode_hex::<25>(&fixture.container_id_hex)?;
    let route = |family: u8, semantic: &[u8]| hash(&[domain::PAGE_ROUTE, &[family], semantic]);
    let routed = |family: u8, mut entries: Vec<(String, Vec<u8>)>| {
        if mutant == Some("insertionOrder") {
            return entries.into_iter().map(|(value, _)| value).collect();
        }
        if mutant == Some("javascriptUtf16") {
            entries.sort_by(|left, right| left.0.encode_utf16().cmp(right.0.encode_utf16()));
        } else {
            entries.sort_by(|left, right| {
                route(family, &left.1)
                    .cmp(&route(family, &right.1))
                    .then_with(|| left.1.cmp(&right.1))
            });
        }
        entries.into_iter().map(|(value, _)| value).collect()
    };
    let set = routed(
        9,
        fixture
            .set
            .entries
            .iter()
            .map(|entry| {
                let mut semantic = container.to_vec();
                semantic.extend_from_slice(&decode_hex::<32>(&entry.value_digest_hex)?);
                Ok((entry.name.clone(), semantic))
            })
            .collect::<Result<_, String>>()?,
    );
    let map = routed(
        10,
        fixture
            .map
            .keys
            .iter()
            .map(|key| {
                let mut semantic = container.to_vec();
                semantic.extend_from_slice(
                    &u32::try_from(key.len())
                        .map_err(|error| error.to_string())?
                        .to_be_bytes(),
                );
                semantic.extend_from_slice(key.as_bytes());
                Ok((key.clone(), semantic))
            })
            .collect::<Result<_, String>>()?,
    );
    let mut text_mark = fixture.text_mark.keys.clone();
    if mutant == Some("javascriptUtf16") {
        text_mark.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    } else if mutant != Some("insertionOrder") {
        text_mark.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    }
    let pages = |values: Vec<String>| {
        values
            .chunks(fixture.page_items)
            .map(<[String]>::to_vec)
            .collect()
    };
    Ok(ListOrderPages {
        set: pages(set),
        map: pages(map),
        text_mark: pages(text_mark),
    })
}

pub fn validate_list_continuation_selector(
    expected: &str,
    received: &str,
    mutant: Option<&str>,
) -> Result<(), String> {
    if mutant != Some("cursorWithoutSelector") && expected != received {
        return Err("cursorSelectorMismatch".to_owned());
    }
    Ok(())
}

pub fn wrap_restored_identity(
    lineage_key: [u8; 32],
    epoch: u64,
    raw_identity: String,
    known_in_restored_state: bool,
) -> Result<([u8; 32], u64, String), String> {
    if !known_in_restored_state {
        return Err("unknown restored identity".to_owned());
    }
    Ok((lineage_key, epoch, raw_identity))
}

pub fn use_restored_identity(
    value: &([u8; 32], u64, String),
    kind: &str,
    action: &str,
    lineage_key: &[u8; 32],
    epoch: u64,
    current_raw_identities: &BTreeSet<String>,
) -> Result<&'static str, String> {
    if &value.0 != lineage_key {
        return Err("scopeMismatch".to_owned());
    }
    if value.1 != epoch {
        return Err("staleEpoch".to_owned());
    }
    if !current_raw_identities.contains(&value.2) {
        return Err("unknown restored identity".to_owned());
    }
    let allowed = matches!(
        (kind, action),
        ("sequence" | "tree", "move" | "retract") | ("text", "retract") | ("container", "get")
    );
    if !allowed {
        return Err("restored identity used on wrong surface".to_owned());
    }
    Ok("accepted")
}

pub fn resolve_same_token_twice<'a>(
    affinity: Affinity,
    captured_left: &'a str,
    first_inserted: &'a str,
) -> [&'a str; 2] {
    match affinity {
        Affinity::Left => [captured_left, captured_left],
        Affinity::Right => [captured_left, first_inserted],
    }
}

pub fn list_viewport_indexes(
    visible_length: u64,
    start_index: u64,
    num_items: usize,
) -> Result<(Vec<u64>, Option<u64>, usize), String> {
    if start_index > visible_length {
        return Err("position index is outside the visible length".to_owned());
    }
    if !(1..=64).contains(&num_items) {
        return Err("page size is invalid".to_owned());
    }
    let indexes: Vec<u64> = (start_index..visible_length).take(num_items).collect();
    let continuation = indexes
        .last()
        .and_then(|last| last.checked_add(1))
        .filter(|next| *next < visible_length && indexes.len() == num_items);
    Ok((indexes, continuation, 0))
}

pub fn build_encoded_read_page(
    test_case: &PageEncodingCase,
    maximum_bytes: usize,
    mutant: Option<&str>,
) -> (usize, usize, bool, bool) {
    let mut committed = Vec::<Vec<u8>>::new();
    let mut bytes_written = 0_usize;
    let mut overfull_write = false;
    for index in 0..test_case.item_count {
        let length = if index + 1 == test_case.item_count {
            test_case.last_item_bytes.unwrap_or(test_case.item_bytes)
        } else {
            test_case.item_bytes
        };
        let value = vec![test_case.item_byte; length];
        match mutant {
            Some("itemCountOnly") => {
                bytes_written += value.len();
                committed.push(value);
            }
            Some("postWriteOverfull") => {
                bytes_written += value.len();
                committed.push(value);
                if bytes_written > maximum_bytes {
                    overfull_write = true;
                    break;
                }
            }
            _ if bytes_written + value.len() > maximum_bytes => break,
            _ => {
                bytes_written += value.len();
                committed.push(value);
            }
        }
    }
    (
        committed.len(),
        bytes_written,
        committed.len() < test_case.item_count,
        overfull_write,
    )
}

pub fn split_text_read_page(value: &str, maximum_scalars: usize) -> (String, usize, usize, bool) {
    let scalar_count = value.chars().count();
    let selected: String = value.chars().take(maximum_scalars).collect();
    (
        selected.clone(),
        selected.chars().count(),
        selected.len(),
        scalar_count > maximum_scalars,
    )
}

pub use merge::change::{ChangeCursor as CursorValue, ChangeCursorPhase as CursorPhase};

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    merge::hashing::sha256(parts)
}

pub fn cursor_from_vector(vector: &CursorVector) -> Result<CursorValue, String> {
    let version = vector
        .version
        .parse()
        .map_err(|_| "cursor version is invalid")?;
    let phase = match vector.phase.as_str() {
        "baseline" => CursorPhase::Baseline {
            materialized_key: decode_hex_bytes(&vector.materialized_key)?,
        },
        "steady" if vector.materialized_key.is_empty() => CursorPhase::Steady {
            ordinal: vector.ordinal,
        },
        _ => return Err("cursor vector phase is invalid".to_owned()),
    };
    Ok(CursorValue { version, phase })
}

pub fn encode_cursor(
    lineage: &str,
    replica_hex: &str,
    cursor_key_hex: &str,
    value: &CursorValue,
) -> Result<String, String> {
    merge::change::encode_change_cursor(
        merge::change::ChangeCursorScope {
            lineage,
            replica_id: decode_hex(replica_hex)?,
            cursor_key: decode_hex(cursor_key_hex)?,
        },
        value,
    )
}

pub fn decode_cursor(
    lineage: &str,
    replica_hex: &str,
    cursor_key_hex: &str,
    encoded: &str,
) -> Result<CursorValue, String> {
    merge::change::decode_change_cursor(
        merge::change::ChangeCursorScope {
            lineage,
            replica_id: decode_hex(replica_hex)?,
            cursor_key: decode_hex(cursor_key_hex)?,
        },
        encoded,
    )
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedChange {
    pub version: u64,
    pub is_last: bool,
    pub origin: Value,
    pub container: Value,
    pub owners: Vec<Value>,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: Value,
}

pub fn derive_owner_path(depth: usize, maximum: usize) -> Result<Vec<Value>, String> {
    if depth > maximum {
        return Err("limitExceeded".to_owned());
    }
    let mut owners = vec![json!({"kind":"doc","ref":null})];
    owners.extend((0..depth).map(|index| json!({"kind":"map","ref":format!("owner:{index}")})));
    Ok(owners)
}

#[expect(clippy::too_many_lines, reason = "exhaustive fixture operation matrix")]
pub fn derive_changes(action: &ChangeAction, version: u64) -> Vec<DerivedChange> {
    if !action.wins {
        return Vec::new();
    }
    let group = action.group_id.as_deref().unwrap_or("restore");
    let origin = match action.source.as_str() {
        "restore" => {
            json!({"type":"restore","previousEpoch":action.previous_epoch,"epoch":action.epoch})
        }
        "recovery" => json!({"type":"recovery","groupId":action.group_id,"action":"refusalRemove"}),
        source if action.group_kind.as_deref() == Some("visibility") => json!({
            "type":source,"groupId":action.group_id,"groupKind":"visibility",
            "targetGroupId":action.target_group_id,"visible":action.visible
        }),
        source => json!({"type":source,"groupId":action.group_id,"groupKind":"ordinary"}),
    };
    let operation_id = format!("{group}:0");
    let mut descriptions: Vec<(&str, Value)> = match action.operation.as_str() {
        "register" => vec![(
            "register",
            json!({"value": if action.visible == Some(false) { Value::Null } else { json!({"operationId":operation_id,"value":group}) }}),
        )],
        "count" => vec![("count", json!({"value":"1"}))],
        "set" => vec![("set", json!({"value":group,"present":true}))],
        "map" => vec![(
            "map",
            json!({"key":"title","value":{"operationId":operation_id,"value":group}}),
        )],
        "sequenceInsert" => vec![(
            "sequence",
            json!({"left":null,"right":null,"removed":[],"values":[{"id":operation_id,"positionId":operation_id,"value":group}]}),
        )],
        "sequenceMove" => vec![(
            "sequence",
            json!({"left":null,"right":null,"removed":[],"values":[{"id":"alice:3:0","positionId":operation_id,"value":"alice:3"}]}),
        )],
        "sequenceRetract" => vec![(
            "sequence",
            json!({"left":null,"right":null,"removed":["alice:3:0"],"values":[]}),
        )],
        "textAndMark" => vec![
            (
                "text",
                json!({"left":null,"right":null,"removed":[],"values":[{"text":"🧪","scalarIds":[format!("{operation_id}/0")]}]}),
            ),
            (
                "textMark",
                json!({"key":"bold","scalarIds":[format!("{operation_id}/0")],"value":{"key":"bold","operationId":format!("{group}:1"),"value":true}}),
            ),
        ],
        "textRetract" => vec![(
            "text",
            json!({"left":null,"right":null,"removed":["bob:4:0/0"],"values":[]}),
        )],
        "markRetract" => vec![(
            "textMark",
            json!({"key":"bold","scalarIds":["bob:4:0/0"],"value":null}),
        )],
        "treeInsert" => vec![(
            "tree",
            json!({"nodeId":"bob:5:0","previous":null,"value":{"id":"bob:5:0","parentNodeId":null,"positionId":operation_id,"value":"node"}}),
        )],
        "treeMove" => vec![(
            "tree",
            json!({"nodeId":"bob:5:0","previous":{"id":"bob:5:0","parentNodeId":null,"positionId":"bob:5:0","value":"node"},"value":{"id":"bob:5:0","parentNodeId":null,"positionId":operation_id,"value":"node"}}),
        )],
        "treeRetract" => vec![(
            "tree",
            json!({"nodeId":"bob:5:0","previous":{"id":"bob:5:0","parentNodeId":null,"positionId":"bob:5:0","value":"node"},"value":null}),
        )],
        "containerActivate" => vec![("container", json!({"state":"active"}))],
        "containerDeactivate" => vec![("container", json!({"state":"dormant"}))],
        "reset" => vec![("reset", json!({}))],
        _ => Vec::new(),
    };
    let length = descriptions.len();
    descriptions
        .drain(..)
        .enumerate()
        .map(|(index, (kind, payload))| {
            let dynamic = matches!(
                action.operation.as_str(),
                "containerActivate" | "containerDeactivate"
            );
            DerivedChange {
                version,
                is_last: index + 1 == length,
                origin: origin.clone(),
                container: if dynamic {
                    json!({"kind":"text","ref":operation_id})
                } else {
                    json!({"kind": if kind == "tree" { "tree" } else { "doc" }, "ref":null})
                },
                owners: if dynamic {
                    derive_owner_path(2, 64).expect("fixed owner path")
                } else {
                    vec![json!({"kind":"doc","ref":null})]
                },
                kind: kind.to_owned(),
                payload,
            }
        })
        .collect()
}

pub fn change_kinds(actions: &[ChangeAction]) -> BTreeSet<String> {
    actions
        .iter()
        .enumerate()
        .flat_map(|(index, action)| {
            derive_changes(action, u64::try_from(index + 1).unwrap_or(u64::MAX))
        })
        .map(|change| change.kind)
        .collect()
}

const MAX_VALUE_BYTES: usize = 196_608;
const MAX_VALUE_DEPTH: usize = 16;
const MAX_SCALAR_OFFSET: u64 = 32_767;
const MAX_EXACT_COUNT_MAGNITUDE_BYTES: usize = 57;
const MAX_INTEGER_MAGNITUDE_BYTES: usize = 32;

pub type Actors = BTreeMap<String, String>;

fn change_vu32(value: u32, output: &mut Vec<u8>) {
    merge::bytes::write_varint(u64::from(value), output);
}

fn change_len(length: usize, output: &mut Vec<u8>) -> Result<(), String> {
    change_vu32(
        u32::try_from(length).map_err(|_| "length exceeds vu32".to_owned())?,
        output,
    );
    Ok(())
}

fn change_string(value: &str, output: &mut Vec<u8>) -> Result<(), String> {
    change_len(value.len(), output)?;
    output.extend_from_slice(value.as_bytes());
    Ok(())
}

fn change_decimal_u64(value: &str) -> Result<u64, String> {
    let parsed = value
        .parse::<u64>()
        .map_err(|_| format!("{value} is not a u64"))?;
    if parsed.to_string() != value {
        return Err(format!("{value} is not canonical decimal"));
    }
    Ok(parsed)
}

fn change_actor(actors: &Actors, name: &str) -> Result<[u8; 16], String> {
    let spelled = actors
        .get(name)
        .ok_or_else(|| format!("unknown actor {name}"))?;
    decode_hex::<16>(spelled)
}

fn change_group_id(actors: &Actors, spec: &str) -> Result<[u8; 24], String> {
    let (actor, counter) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("{spec} is not a group id"))?;
    let mut bytes = [0_u8; 24];
    bytes[..16].copy_from_slice(&change_actor(actors, actor)?);
    bytes[16..].copy_from_slice(&change_decimal_u64(counter)?.to_be_bytes());
    Ok(bytes)
}

fn change_operation_id(actors: &Actors, spec: &str) -> Result<[u8; 25], String> {
    let (group, ordinal) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("{spec} is not an operation id"))?;
    let ordinal = change_decimal_u64(ordinal)?;
    let mut bytes = [0_u8; 25];
    bytes[..24].copy_from_slice(&change_group_id(actors, group)?);
    bytes[24] = u8::try_from(ordinal).map_err(|_| "operation ordinal exceeds u8".to_owned())?;
    Ok(bytes)
}

fn change_scalar_id(actors: &Actors, spec: &str) -> Result<[u8; 27], String> {
    let (operation, offset) = spec
        .rsplit_once('/')
        .ok_or_else(|| format!("{spec} is not a scalar id"))?;
    let offset = change_decimal_u64(offset)?;
    if offset > MAX_SCALAR_OFFSET {
        return Err("scalar offset exceeds the scalar ceiling".to_owned());
    }
    let mut bytes = [0_u8; 27];
    bytes[..25].copy_from_slice(&change_operation_id(actors, operation)?);
    bytes[25..].copy_from_slice(
        &u16::try_from(offset)
            .map_err(|_| "scalar offset exceeds u16".to_owned())?
            .to_be_bytes(),
    );
    Ok(bytes)
}

const fn change_kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Register => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

fn change_address(
    address: &ChangeAddress,
    actors: &Actors,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    match &address.reference {
        None => output.push(0),
        Some(operation) => {
            output.push(1);
            output.extend_from_slice(&change_operation_id(actors, operation)?);
        }
    }
    output.push(change_kind_tag(address.kind));
    Ok(())
}

fn change_origin(
    origin: &ChangeOrigin,
    actors: &Actors,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    match origin {
        ChangeOrigin::Ordinary(origin) => {
            output.push(match origin.source {
                OriginSource::Authoring => 0x00,
                OriginSource::Import => 0x02,
            });
            output.extend_from_slice(&change_group_id(actors, &origin.group_id)?);
        }
        ChangeOrigin::Visibility(origin) => {
            output.push(match origin.source {
                OriginSource::Authoring => 0x01,
                OriginSource::Import => 0x03,
            });
            output.extend_from_slice(&change_group_id(actors, &origin.group_id)?);
            output.extend_from_slice(&change_group_id(actors, &origin.target_group_id)?);
            output.push(u8::from(origin.visible));
        }
        ChangeOrigin::Recovery(origin) => {
            output.push(0x04);
            output.extend_from_slice(&change_group_id(actors, &origin.group_id)?);
        }
        ChangeOrigin::Restore(origin) => {
            output.push(0x05);
            output.extend_from_slice(&change_decimal_u64(&origin.previous_epoch)?.to_be_bytes());
            output.extend_from_slice(&change_decimal_u64(&origin.epoch)?.to_be_bytes());
        }
        ChangeOrigin::Baseline(_) => output.push(0x06),
    }
    Ok(())
}

fn change_integer(value: &str, output: &mut Vec<u8>) -> Result<(), String> {
    let (negative, magnitude) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    if magnitude.is_empty()
        || magnitude.bytes().any(|byte| !byte.is_ascii_digit())
        || (magnitude.len() > 1 && magnitude.starts_with('0'))
        || (negative && magnitude == "0")
    {
        return Err(format!("{value} is not a canonical integer"));
    }
    if magnitude == "0" {
        output.push(0);
        return Ok(());
    }
    let bytes = BigUint::parse_bytes(magnitude.as_bytes(), 10)
        .ok_or_else(|| format!("{value} is not an integer"))?
        .to_bytes_be();
    if bytes.len() > MAX_INTEGER_MAGNITUDE_BYTES {
        return Err("integer magnitude exceeds 32 bytes".to_owned());
    }
    let descriptor = u8::try_from(bytes.len()).expect("magnitude fits u8");
    output.push(if negative {
        descriptor | 0x80
    } else {
        descriptor
    });
    output.extend_from_slice(&bytes);
    Ok(())
}

fn change_exact_count(value: &str, output: &mut Vec<u8>) -> Result<(), String> {
    let (sign, magnitude) = match value.strip_prefix('-') {
        Some(rest) => (2_u8, rest),
        None => (1_u8, value),
    };
    if magnitude.is_empty()
        || magnitude.bytes().any(|byte| !byte.is_ascii_digit())
        || (magnitude.len() > 1 && magnitude.starts_with('0'))
        || (sign == 2 && magnitude == "0")
    {
        return Err(format!("{value} is not a canonical count"));
    }
    if magnitude == "0" {
        output.extend_from_slice(&[0, 0]);
        return Ok(());
    }
    let bytes = BigUint::parse_bytes(magnitude.as_bytes(), 10)
        .ok_or_else(|| format!("{value} is not a count"))?
        .to_bytes_be();
    if bytes.len() > MAX_EXACT_COUNT_MAGNITUDE_BYTES {
        return Err("count magnitude exceeds 57 bytes".to_owned());
    }
    output.push(sign);
    change_len(bytes.len(), output)?;
    output.extend_from_slice(&bytes);
    Ok(())
}

fn change_value(
    value: &CanonicalValue,
    actors: &Actors,
    depth: usize,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    let start = output.len();
    match value {
        CanonicalValue::Null => output.push(0),
        CanonicalValue::Boolean { value: false } => output.push(1),
        CanonicalValue::Boolean { value: true } => output.push(2),
        CanonicalValue::String { value } => {
            output.push(3);
            change_string(value, output)?;
        }
        CanonicalValue::Integer { value } => {
            output.push(4);
            change_integer(value, output)?;
        }
        CanonicalValue::Float { bits } => {
            if bits.len() != 16
                || bits
                    .bytes()
                    .any(|byte| !matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err("float bits are not lowercase binary64 hex".to_owned());
            }
            let raw = u64::from_str_radix(bits, 16).map_err(|error| error.to_string())?;
            let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                && raw & 0x000f_ffff_ffff_ffff != 0;
            if is_nan && raw != 0x7ff8_0000_0000_0000 {
                return Err("float bits do not use the canonical NaN".to_owned());
            }
            output.push(5);
            output.extend_from_slice(&raw.to_be_bytes());
        }
        CanonicalValue::Bytes { base64 } => {
            let bytes = STANDARD.decode(base64).map_err(|error| error.to_string())?;
            if STANDARD.encode(&bytes) != *base64 {
                return Err("bytes are not canonical base64".to_owned());
            }
            output.push(6);
            change_len(bytes.len(), output)?;
            output.extend_from_slice(&bytes);
        }
        CanonicalValue::Container { container_id, .. } => {
            output.push(7);
            output.extend_from_slice(&change_operation_id(actors, container_id)?);
        }
        CanonicalValue::Array { items } => {
            if depth >= MAX_VALUE_DEPTH {
                return Err("value nesting exceeds 16 levels".to_owned());
            }
            if items.len() > 8192 {
                return Err("array exceeds its item bound".to_owned());
            }
            output.push(8);
            change_len(items.len(), output)?;
            for item in items {
                change_value(item, actors, depth + 1, output)?;
            }
        }
        CanonicalValue::Object { entries } => {
            if depth >= MAX_VALUE_DEPTH {
                return Err("value nesting exceeds 16 levels".to_owned());
            }
            if entries.len() > 1024 {
                return Err("object exceeds its entry bound".to_owned());
            }
            if !entries
                .windows(2)
                .all(|pair| pair[0].key.as_bytes() < pair[1].key.as_bytes())
            {
                return Err("object keys are duplicated or not sorted by UTF-8 bytes".to_owned());
            }
            output.push(9);
            change_len(entries.len(), output)?;
            for entry in entries {
                if entry.key.len() > 1024 {
                    return Err("object key exceeds 1024 UTF-8 bytes".to_owned());
                }
                change_string(&entry.key, output)?;
                change_value(&entry.value, actors, depth + 1, output)?;
            }
        }
    }
    if output.len() - start > MAX_VALUE_BYTES {
        return Err("encoded value exceeds its canonical maximum".to_owned());
    }
    Ok(())
}

fn change_nullable<T>(
    value: Option<&T>,
    output: &mut Vec<u8>,
    encode: impl FnOnce(&T, &mut Vec<u8>) -> Result<(), String>,
) -> Result<(), String> {
    match value {
        None => {
            output.push(0);
            Ok(())
        }
        Some(value) => {
            output.push(1);
            encode(value, output)
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive change-type payload matrix"
)]
fn encode_change_item_oracle(item: &ChangeItem, actors: &Actors) -> Result<Vec<u8>, String> {
    macro_rules! common {
        ($change:expr, $tag:expr) => {
            (
                $tag,
                $change.version.as_str(),
                $change.is_last,
                &$change.origin,
                &$change.container,
                $change.owners.as_slice(),
            )
        };
    }
    let (tag, version, is_last, origin, container, owners) = match item {
        ChangeItem::Reset(change) => common!(change, 0_u8),
        ChangeItem::Register(change) => common!(change, 1),
        ChangeItem::Count(change) => common!(change, 2),
        ChangeItem::Set(change) => common!(change, 3),
        ChangeItem::Map(change) => common!(change, 4),
        ChangeItem::Sequence(change) => common!(change, 5),
        ChangeItem::Text(change) => common!(change, 6),
        ChangeItem::TextMark(change) => common!(change, 7),
        ChangeItem::Tree(change) => common!(change, 8),
        ChangeItem::Container(change) => common!(change, 9),
    };
    let mut output = Vec::new();
    output.push(tag);
    output.extend_from_slice(&change_decimal_u64(version)?.to_be_bytes());
    output.push(u8::from(is_last));
    change_origin(origin, actors, &mut output)?;
    change_address(container, actors, &mut output)?;
    output.push(u8::try_from(owners.len()).map_err(|_| "owner count exceeds u8".to_owned())?);
    for owner in owners {
        change_address(owner, actors, &mut output)?;
    }
    match item {
        ChangeItem::Reset(_) => {}
        ChangeItem::Register(change) => {
            change_nullable(change.value.as_ref(), &mut output, |entry, output| {
                output.extend_from_slice(&change_operation_id(actors, &entry.operation_id)?);
                change_value(&entry.value, actors, 0, output)
            })?;
        }
        ChangeItem::Count(change) => change_exact_count(&change.value, &mut output)?,
        ChangeItem::Set(change) => {
            change_value(&change.value, actors, 0, &mut output)?;
            output.push(u8::from(change.present));
        }
        ChangeItem::Map(change) => {
            change_string(&change.key, &mut output)?;
            change_nullable(change.value.as_ref(), &mut output, |entry, output| {
                change_string(&entry.key, output)?;
                output.extend_from_slice(&change_operation_id(actors, &entry.operation_id)?);
                change_value(&entry.value, actors, 0, output)
            })?;
        }
        ChangeItem::Sequence(change) => {
            change_nullable(change.left.as_ref(), &mut output, |id, output| {
                output.extend_from_slice(&change_operation_id(actors, id)?);
                Ok(())
            })?;
            change_nullable(change.right.as_ref(), &mut output, |id, output| {
                output.extend_from_slice(&change_operation_id(actors, id)?);
                Ok(())
            })?;
            change_len(change.removed.len(), &mut output)?;
            for id in &change.removed {
                output.extend_from_slice(&change_operation_id(actors, id)?);
            }
            change_len(change.values.len(), &mut output)?;
            for entry in &change.values {
                output.extend_from_slice(&change_operation_id(actors, &entry.id)?);
                output.extend_from_slice(&change_operation_id(actors, &entry.position_id)?);
                change_value(&entry.value, actors, 0, &mut output)?;
            }
        }
        ChangeItem::Text(change) => {
            change_nullable(change.left.as_ref(), &mut output, |id, output| {
                output.extend_from_slice(&change_scalar_id(actors, id)?);
                Ok(())
            })?;
            change_nullable(change.right.as_ref(), &mut output, |id, output| {
                output.extend_from_slice(&change_scalar_id(actors, id)?);
                Ok(())
            })?;
            change_len(change.removed.len(), &mut output)?;
            for id in &change.removed {
                output.extend_from_slice(&change_scalar_id(actors, id)?);
            }
            change_len(change.values.len(), &mut output)?;
            for run in &change.values {
                if run.text.chars().count() != run.scalar_ids.len() {
                    return Err(
                        "a text run's scalar ids must match its Unicode scalar count".to_owned(),
                    );
                }
                change_string(&run.text, &mut output)?;
                change_len(run.scalar_ids.len(), &mut output)?;
                for id in &run.scalar_ids {
                    output.extend_from_slice(&change_scalar_id(actors, id)?);
                }
            }
        }
        ChangeItem::TextMark(change) => {
            change_string(&change.key, &mut output)?;
            change_len(change.scalar_ids.len(), &mut output)?;
            for id in &change.scalar_ids {
                output.extend_from_slice(&change_scalar_id(actors, id)?);
            }
            change_nullable(change.value.as_ref(), &mut output, |entry, output| {
                change_string(&entry.key, output)?;
                output.extend_from_slice(&change_operation_id(actors, &entry.operation_id)?);
                change_value(&entry.value, actors, 0, output)
            })?;
        }
        ChangeItem::Tree(change) => {
            let encode_entry = |entry: &TreeEntry, output: &mut Vec<u8>| -> Result<(), String> {
                output.extend_from_slice(&change_operation_id(actors, &entry.id)?);
                change_nullable(entry.parent_node_id.as_ref(), output, |id, output| {
                    output.extend_from_slice(&change_operation_id(actors, id)?);
                    Ok(())
                })?;
                output.extend_from_slice(&change_operation_id(actors, &entry.position_id)?);
                change_value(&entry.value, actors, 0, output)
            };
            output.extend_from_slice(&change_operation_id(actors, &change.node_id)?);
            change_nullable(change.previous.as_ref(), &mut output, encode_entry)?;
            change_nullable(change.value.as_ref(), &mut output, encode_entry)?;
        }
        ChangeItem::Container(change) => output.push(match change.state {
            ContainerStateTag::Active => 0,
            ContainerStateTag::Dormant => 1,
        }),
    }
    Ok(output)
}

pub fn encode_change_item(item: &ChangeItem, actors: &Actors) -> Result<Vec<u8>, String> {
    let encoded = merge::change::encode_change_item(item, actors)?;
    debug_assert_eq!(encoded, encode_change_item_oracle(item, actors)?);
    Ok(encoded)
}

pub fn measure_change_version(items: &[ChangeItem], actors: &Actors) -> Result<usize, String> {
    items.iter().try_fold(0_usize, |total, item| {
        Ok(total + encode_change_item(item, actors)?.len())
    })
}

pub fn overflow_disposition(
    items: &[ChangeItem],
    actors: &Actors,
    limits: &ChangeLimits,
) -> Result<&'static str, String> {
    let bytes = measure_change_version(items, actors)?;
    Ok(
        if items.len() > limits.version_items || bytes > limits.version_bytes {
            "reset"
        } else {
            "items"
        },
    )
}

pub fn retention_floor(
    versions: &[Vec<ChangeItem>],
    actors: &Actors,
    limits: &ChangeLimits,
) -> Result<u64, String> {
    let sizes = versions
        .iter()
        .map(|version| measure_change_version(version, actors))
        .collect::<Result<Vec<_>, _>>()?;
    merge::change::retained_version_floor(
        1,
        &sizes,
        merge::change::ChangeRetentionLimits {
            versions: limits.retained_versions,
            bytes: limits.retained_bytes,
        },
    )
}

pub fn small_change_item() -> ChangeItem {
    ChangeItem::Reset(ResetChange {
        tag: ResetTag::Reset,
        version: "1".to_owned(),
        is_last: true,
        origin: ChangeOrigin::Baseline(BaselineOrigin {
            tag: BaselineTag::Baseline,
        }),
        container: ChangeAddress {
            kind: ContainerKind::Map,
            reference: None,
        },
        owners: Vec::new(),
    })
}

fn change_pad_item(padding: usize) -> ChangeItem {
    ChangeItem::Set(SetChange {
        tag: SetTag::Set,
        version: "1".to_owned(),
        is_last: true,
        origin: ChangeOrigin::Baseline(BaselineOrigin {
            tag: BaselineTag::Baseline,
        }),
        container: ChangeAddress {
            kind: ContainerKind::Set,
            reference: None,
        },
        owners: Vec::new(),
        value: CanonicalValue::String {
            value: "x".repeat(padding),
        },
        present: true,
    })
}

pub fn change_items_totaling(total: usize, actors: &Actors) -> Result<Vec<ChangeItem>, String> {
    const CHUNK_PADDING: usize = 150_000;
    let chunk_bytes = measure_change_version(&[change_pad_item(CHUNK_PADDING)], actors)?;
    let mut items = Vec::new();
    let mut remaining = total;
    loop {
        if remaining > chunk_bytes + 256 {
            items.push(change_pad_item(CHUNK_PADDING));
            remaining -= chunk_bytes;
            continue;
        }
        let solved = (17..=19).rev().find_map(|framing| {
            let padding = remaining.checked_sub(framing)?;
            let item = change_pad_item(padding);
            (encode_change_item(&item, actors).ok()?.len() == remaining).then_some(item)
        });
        if let Some(item) = solved {
            items.push(item);
            let measured = measure_change_version(&items, actors)?;
            if measured != total {
                return Err(format!("padded to {measured}, wanted {total}"));
            }
            return Ok(items);
        }
        let filler = small_change_item();
        let filler_bytes = encode_change_item(&filler, actors)?.len();
        remaining = remaining
            .checked_sub(filler_bytes)
            .ok_or_else(|| format!("cannot reach {total} bytes exactly"))?;
        items.push(filler);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MvccRecord {
    key: String,
    birth_version: u64,
    version: u64,
    value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MvccChange {
    pub kind: &'static str,
    pub version: u64,
    pub origin: &'static str,
    pub key: String,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MvccPage {
    pub page: Vec<MvccChange>,
    pub is_done: bool,
    pub continue_cursor: String,
}

pub struct MvccFeed {
    lineage: String,
    replica: String,
    cursor_key: String,
    version: u64,
    floor: u64,
    history: BTreeMap<String, Vec<MvccRecord>>,
    journal: Vec<MvccRecord>,
}

impl MvccFeed {
    pub fn new(fixture: &ChangeFixture) -> Self {
        let version = fixture
            .baseline
            .high_water
            .parse()
            .expect("fixture high water");
        let history = (0..fixture.baseline.stable_keys)
            .map(|index| {
                let key = format!("{index:04x}");
                (
                    key.clone(),
                    vec![MvccRecord {
                        key,
                        birth_version: 1,
                        version,
                        value: Some(format!("base:{index}")),
                    }],
                )
            })
            .collect();
        Self {
            lineage: fixture.field_lineage.clone(),
            replica: fixture.replica_id.clone(),
            cursor_key: fixture.cursor_key.clone(),
            version,
            floor: 1,
            history,
            journal: Vec::new(),
        }
    }

    pub fn write(&mut self, key: &str, value: Option<&str>) -> u64 {
        self.version = self.version.saturating_add(1);
        let versions = self.history.entry(key.to_owned()).or_default();
        let birth_version = versions
            .first()
            .map_or(self.version, |record| record.birth_version);
        let record = MvccRecord {
            key: key.to_owned(),
            birth_version,
            version: self.version,
            value: value.map(str::to_owned),
        };
        versions.push(record.clone());
        self.journal.push(record);
        self.version
    }

    pub fn trim(&mut self, floor: u64) {
        if floor <= self.floor {
            return;
        }
        self.floor = floor;
        for versions in self.history.values_mut() {
            let prior = versions
                .iter()
                .rev()
                .find(|record| record.version <= floor)
                .cloned();
            let mut retained: Vec<_> = versions
                .iter()
                .filter(|record| record.version > floor)
                .cloned()
                .collect();
            if let Some(prior) = prior {
                retained.insert(0, prior);
            }
            *versions = retained;
        }
        self.journal.retain(|record| record.version >= floor);
    }

    pub fn direct(&self) -> BTreeMap<String, String> {
        self.history
            .iter()
            .filter_map(|(key, versions)| {
                versions
                    .last()
                    .and_then(|record| record.value.as_ref())
                    .map(|value| (key.clone(), value.clone()))
            })
            .collect()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "baseline and steady cursor paths stay adjacent"
    )]
    pub fn list(&self, cursor: Option<&str>, num_items: usize) -> Result<MvccPage, String> {
        if num_items == 0 || num_items > 64 {
            return Err("change page size is invalid".to_owned());
        }
        let mut decoded = match cursor {
            None => CursorValue {
                version: self.version,
                phase: CursorPhase::Baseline {
                    materialized_key: Vec::new(),
                },
            },
            Some(cursor) => decode_cursor(&self.lineage, &self.replica, &self.cursor_key, cursor)?,
        };
        if decoded.version < self.floor {
            decoded = CursorValue {
                version: self.version,
                phase: CursorPhase::Baseline {
                    materialized_key: Vec::new(),
                },
            };
        }
        match decoded.phase {
            CursorPhase::Baseline { materialized_key } => {
                let after_key = encode_hex(&materialized_key);
                let mut page = if materialized_key.is_empty() {
                    vec![MvccChange {
                        kind: "reset",
                        version: decoded.version,
                        origin: "baseline",
                        key: String::new(),
                        value: None,
                    }]
                } else {
                    Vec::new()
                };
                let capacity = num_items - page.len();
                let keys: Vec<_> = self
                    .history
                    .iter()
                    .filter(|(key, versions)| {
                        key.as_str() > after_key.as_str()
                            && versions
                                .first()
                                .is_some_and(|record| record.birth_version <= decoded.version)
                    })
                    .collect();
                let selected = keys.iter().take(capacity).copied().collect::<Vec<_>>();
                page.extend(selected.iter().filter_map(|(key, versions)| {
                    versions
                        .iter()
                        .rev()
                        .find(|record| record.version <= decoded.version)
                        .map(|record| MvccChange {
                            kind: "value",
                            version: decoded.version,
                            origin: "baseline",
                            key: (*key).clone(),
                            value: record.value.clone(),
                        })
                }));
                let next = if keys.len() > selected.len() {
                    CursorValue {
                        version: decoded.version,
                        phase: CursorPhase::Baseline {
                            materialized_key: decode_hex_bytes(selected.last().expect("key").0)?,
                        },
                    }
                } else {
                    CursorValue {
                        version: decoded.version,
                        phase: CursorPhase::Steady { ordinal: 0 },
                    }
                };
                Ok(MvccPage {
                    page,
                    is_done: false,
                    continue_cursor: encode_cursor(
                        &self.lineage,
                        &self.replica,
                        &self.cursor_key,
                        &next,
                    )?,
                })
            }
            CursorPhase::Steady { .. } => {
                let candidates: Vec<_> = self
                    .journal
                    .iter()
                    .filter(|record| record.version > decoded.version)
                    .collect();
                let selected = candidates
                    .iter()
                    .take(num_items)
                    .copied()
                    .collect::<Vec<_>>();
                let version = selected
                    .last()
                    .map_or(decoded.version, |record| record.version);
                Ok(MvccPage {
                    page: selected
                        .iter()
                        .map(|record| MvccChange {
                            kind: "value",
                            version: record.version,
                            origin: "steady",
                            key: record.key.clone(),
                            value: record.value.clone(),
                        })
                        .collect(),
                    is_done: candidates.len() <= selected.len(),
                    continue_cursor: encode_cursor(
                        &self.lineage,
                        &self.replica,
                        &self.cursor_key,
                        &CursorValue {
                            version,
                            phase: CursorPhase::Steady { ordinal: 0 },
                        },
                    )?,
                })
            }
        }
    }
}

pub fn consume_mvcc(cache: &mut BTreeMap<String, String>, changes: &[MvccChange]) {
    for change in changes {
        if change.kind == "reset" {
            cache.clear();
        } else if let Some(value) = &change.value {
            cache.insert(change.key.clone(), value.clone());
        } else {
            cache.remove(&change.key);
        }
    }
}

#[derive(Default)]
pub struct ChangeJournal {
    version: u64,
    pending: bool,
    subscribed: bool,
    pub callbacks: usize,
    pub versions: Vec<Vec<DerivedChange>>,
}

impl ChangeJournal {
    pub fn subscribe(&mut self) {
        self.subscribed = true;
    }

    pub fn unsubscribe(&mut self) {
        self.subscribed = false;
    }

    pub fn author<'a>(&mut self, action: &'a ChangeAction) -> Option<&'a str> {
        self.version = self.version.saturating_add(1);
        let changes = derive_changes(action, self.version);
        if !changes.is_empty() {
            self.pending = true;
            self.versions.push(changes);
        }
        action.group_id.as_deref()
    }

    pub fn deliver(&mut self) {
        if self.pending && self.subscribed {
            self.callbacks = self.callbacks.saturating_add(1);
        }
        self.pending = false;
    }
}
