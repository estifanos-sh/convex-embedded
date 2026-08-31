#![expect(
    unreachable_pub,
    reason = "integration-test support is visible only to its parent test binary"
)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const POSITION_DOMAIN: &[u8] = b"convex-crdt/position/v1\0";
const GROUP_TOKEN_DOMAIN: &[u8] = b"CCGI";
const IDENTITY_TOKEN_DOMAIN: &[u8] = b"CCII";
const LINEAGE_DOMAIN: &[u8] = b"convex-crdt/change-lineage/v1\0";
const CURSOR_SEAL_DOMAIN: &[u8] = b"convex-crdt/change-cursor-seal/v1\0";
const MAX_POSITION_BYTES: usize = 160;
const MAX_CURSOR_BYTES: usize = 256;

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    const BLOCK_BYTES: usize = 64;
    let mut inner_key = [0x36_u8; BLOCK_BYTES];
    let mut outer_key = [0x5c_u8; BLOCK_BYTES];
    for (index, octet) in key.iter().enumerate() {
        inner_key[index] ^= octet;
        outer_key[index] ^= octet;
    }
    let mut inner = Sha256::new();
    inner.update(inner_key);
    for part in parts {
        inner.update(part);
    }
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_key);
    outer.update(inner_digest);
    outer.finalize().into()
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
    pub format: String,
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IdentityKind {
    Operation,
    Container,
    Element,
    Node,
    Position,
}

impl IdentityKind {
    const fn tag(self) -> u8 {
        match self {
            Self::Operation => 1,
            Self::Container => 2,
            Self::Element => 3,
            Self::Node => 4,
            Self::Position => 5,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, String> {
        match tag {
            1 => Ok(Self::Operation),
            2 => Ok(Self::Container),
            3 => Ok(Self::Element),
            4 => Ok(Self::Node),
            5 => Ok(Self::Position),
            _ => Err("identity token has unknown kind".to_owned()),
        }
    }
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
    pub format: String,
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
    pub outcome: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetentionCase {
    pub mode: String,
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
    pub overflow_cases: Vec<OverflowCase>,
    pub retention_cases: Vec<RetentionCase>,
    pub lifecycle: Vec<String>,
    pub baseline: BaselineCase,
    pub author_result_before_callback: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PositionContainer {
    Root,
    Dynamic([u8; 25]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionKind {
    Sequence,
    Text,
    Tree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Affinity {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    End,
    Position([u8; 25]),
    Scalar([u8; 27]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionValue {
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub container: PositionContainer,
    pub kind: PositionKind,
    pub parent: Option<[u8; 25]>,
    pub affinity: Affinity,
    pub anchor: Anchor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupTokenValue {
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub raw_group_id: [u8; 24],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityTokenValue {
    pub kind: IdentityKind,
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub raw_identity: [u8; 25],
}

fn decode_hex<const N: usize>(value: &str) -> Result<[u8; N], String> {
    if value.len() != N * 2
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("hex bytes are not canonical".to_owned());
    }
    let mut output = [0_u8; N];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let text = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
        output[index] = u8::from_str_radix(text, 16).map_err(|error| error.to_string())?;
    }
    Ok(output)
}

pub fn decode_hex_bytes(value: &str) -> Result<Vec<u8>, String> {
    if !value.len().is_multiple_of(2)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("hex bytes are not canonical".to_owned());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
            u8::from_str_radix(text, 16).map_err(|error| error.to_string())
        })
        .collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("writing to String cannot fail");
    }
    output
}

fn validate_position(value: &PositionValue) -> Result<(), String> {
    if value.kind != PositionKind::Tree && value.parent.is_some() {
        return Err("non-tree position carries a parent".to_owned());
    }
    let has_actor = |identity: &[u8]| identity[..16].iter().any(|byte| *byte != 0);
    if matches!(&value.container, PositionContainer::Dynamic(identity) if !has_actor(identity))
        || value.parent.is_some_and(|identity| !has_actor(&identity))
        || matches!(&value.anchor, Anchor::Position(identity) if !has_actor(identity))
        || matches!(&value.anchor, Anchor::Scalar(identity) if !has_actor(identity))
    {
        return Err("position identity has zero actor".to_owned());
    }
    match (&value.kind, &value.anchor) {
        (PositionKind::Text, Anchor::Position(_)) => {
            return Err("text requires a scalar anchor".to_owned());
        }
        (PositionKind::Sequence | PositionKind::Tree, Anchor::Scalar(_)) => {
            return Err("non-text requires a placement anchor".to_owned());
        }
        _ => {}
    }
    if matches!(
        (&value.affinity, &value.anchor),
        (Affinity::Left, Anchor::End)
    ) || matches!(
        (&value.affinity, &value.anchor),
        (Affinity::Right, Anchor::Start)
    ) {
        return Err("absolute anchor conflicts with affinity".to_owned());
    }
    Ok(())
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
    validate_position(&value)?;
    Ok(value)
}

pub fn encode_position(value: &PositionValue) -> Result<Vec<u8>, String> {
    validate_position(value)?;
    let mut output = Vec::new();
    output.extend_from_slice(POSITION_DOMAIN);
    output.extend_from_slice(&value.field_lineage_key);
    output.extend_from_slice(&value.epoch.to_be_bytes());
    match value.container {
        PositionContainer::Root => output.push(0),
        PositionContainer::Dynamic(identity) => {
            output.push(1);
            output.extend_from_slice(&identity);
        }
    }
    output.push(match value.kind {
        PositionKind::Sequence => 4,
        PositionKind::Text => 5,
        PositionKind::Tree => 6,
    });
    if value.kind == PositionKind::Tree {
        match value.parent {
            None => output.push(0),
            Some(parent) => {
                output.push(1);
                output.extend_from_slice(&parent);
            }
        }
    }
    output.push(match value.affinity {
        Affinity::Left => 0,
        Affinity::Right => 1,
    });
    match value.anchor {
        Anchor::Start => output.push(0),
        Anchor::End => output.push(1),
        Anchor::Position(identity) => {
            output.push(2);
            output.extend_from_slice(&identity);
        }
        Anchor::Scalar(identity) => {
            output.push(3);
            output.extend_from_slice(&identity);
        }
    }
    if output.len() > MAX_POSITION_BYTES {
        return Err("position token is too long".to_owned());
    }
    Ok(output)
}

pub fn decode_position(bytes: &[u8]) -> Result<PositionValue, String> {
    if bytes.len() > MAX_POSITION_BYTES {
        return Err("position token is too long".to_owned());
    }
    let mut offset = 0_usize;
    #[expect(clippy::items_after_statements, reason = "parser-local bounded reader")]
    fn take<'a>(bytes: &'a [u8], offset: &mut usize, length: usize) -> Result<&'a [u8], String> {
        let end = offset
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "position token is truncated".to_owned())?;
        let result = &bytes[*offset..end];
        *offset = end;
        Ok(result)
    }
    if take(bytes, &mut offset, POSITION_DOMAIN.len())? != POSITION_DOMAIN {
        return Err("position token version is unsupported".to_owned());
    }
    let field_lineage_key = take(bytes, &mut offset, 32)?
        .try_into()
        .map_err(|_| "field lineage key")?;
    let epoch = u64::from_be_bytes(
        take(bytes, &mut offset, 8)?
            .try_into()
            .map_err(|_| "epoch")?,
    );
    let container = match take(bytes, &mut offset, 1)?[0] {
        0 => PositionContainer::Root,
        1 => PositionContainer::Dynamic(
            take(bytes, &mut offset, 25)?
                .try_into()
                .map_err(|_| "container")?,
        ),
        _ => return Err("position container tag is unknown".to_owned()),
    };
    let kind = match take(bytes, &mut offset, 1)?[0] {
        4 => PositionKind::Sequence,
        5 => PositionKind::Text,
        6 => PositionKind::Tree,
        _ => return Err("position kind tag is unknown".to_owned()),
    };
    let parent = if kind == PositionKind::Tree {
        match take(bytes, &mut offset, 1)?[0] {
            0 => None,
            1 => Some(
                take(bytes, &mut offset, 25)?
                    .try_into()
                    .map_err(|_| "parent")?,
            ),
            _ => return Err("position parent tag is unknown".to_owned()),
        }
    } else {
        None
    };
    let affinity = match take(bytes, &mut offset, 1)?[0] {
        0 => Affinity::Left,
        1 => Affinity::Right,
        _ => return Err("position affinity tag is unknown".to_owned()),
    };
    let anchor = match take(bytes, &mut offset, 1)?[0] {
        0 => Anchor::Start,
        1 => Anchor::End,
        2 => Anchor::Position(
            take(bytes, &mut offset, 25)?
                .try_into()
                .map_err(|_| "anchor")?,
        ),
        3 => Anchor::Scalar(
            take(bytes, &mut offset, 27)?
                .try_into()
                .map_err(|_| "anchor")?,
        ),
        _ => return Err("position anchor tag is unknown".to_owned()),
    };
    if offset != bytes.len() {
        return Err("position token has trailing bytes".to_owned());
    }
    let value = PositionValue {
        field_lineage_key,
        epoch,
        container,
        kind,
        parent,
        affinity,
        anchor,
    };
    validate_position(&value)?;
    Ok(value)
}

pub fn locate_historical_anchor(affinity: Affinity, visible_before: usize, emits: bool) -> usize {
    visible_before + usize::from(affinity == Affinity::Left && emits)
}

pub fn validate_position_scope(
    value: &PositionValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    container: &PositionContainer,
    kind: PositionKind,
    parent: Option<[u8; 25]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("position lineage differs".to_owned());
    }
    if value.epoch != epoch {
        return Err("position epoch differs".to_owned());
    }
    if &value.container != container {
        return Err("position container differs".to_owned());
    }
    if value.kind != kind {
        return Err("position kind differs".to_owned());
    }
    if value.parent != parent {
        return Err("position tree parent differs".to_owned());
    }
    Ok(())
}

pub fn encode_group_token(value: &GroupTokenValue) -> Result<[u8; 69], String> {
    if value.raw_group_id[..16].iter().all(|byte| *byte == 0) {
        return Err("group token group id has zero actor".to_owned());
    }
    let mut output = [0_u8; 69];
    output[..4].copy_from_slice(GROUP_TOKEN_DOMAIN);
    output[4] = 1;
    output[5..37].copy_from_slice(&value.field_lineage_key);
    output[37..45].copy_from_slice(&value.epoch.to_be_bytes());
    output[45..].copy_from_slice(&value.raw_group_id);
    Ok(output)
}

fn token_key(prefix: &str, bytes: &[u8]) -> String {
    format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(bytes))
}

pub fn position_token_key(bytes: &[u8]) -> String {
    token_key("cp1", bytes)
}

pub fn group_token_key(bytes: &[u8]) -> String {
    token_key("cg1", bytes)
}

pub fn decode_group_token(bytes: &[u8]) -> Result<GroupTokenValue, String> {
    if bytes.len() != 69 {
        return Err("group token has invalid width".to_owned());
    }
    if &bytes[..4] != GROUP_TOKEN_DOMAIN || bytes[4] != 1 {
        return Err("group token has unsupported version".to_owned());
    }
    let value = GroupTokenValue {
        field_lineage_key: bytes[5..37].try_into().map_err(|_| "lineage key")?,
        epoch: u64::from_be_bytes(bytes[37..45].try_into().map_err(|_| "epoch")?),
        raw_group_id: bytes[45..].try_into().map_err(|_| "group id")?,
    };
    encode_group_token(&value)?;
    Ok(value)
}

pub fn validate_group_token(
    value: &GroupTokenValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    current_ordinary_group_ids: &BTreeSet<[u8; 24]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("scopeMismatch".to_owned());
    }
    if value.epoch != epoch {
        return Err("staleEpoch".to_owned());
    }
    if !current_ordinary_group_ids.contains(&value.raw_group_id) {
        return Err("unknownGroup".to_owned());
    }
    Ok(())
}

pub fn encode_identity_token(value: &IdentityTokenValue) -> Result<[u8; 71], String> {
    if value.raw_identity[..16].iter().all(|byte| *byte == 0) {
        return Err("identity token has zero actor".to_owned());
    }
    let mut output = [0_u8; 71];
    output[..4].copy_from_slice(IDENTITY_TOKEN_DOMAIN);
    output[4] = 1;
    output[5] = value.kind.tag();
    output[6..38].copy_from_slice(&value.field_lineage_key);
    output[38..46].copy_from_slice(&value.epoch.to_be_bytes());
    output[46..].copy_from_slice(&value.raw_identity);
    Ok(output)
}

pub fn decode_identity_token(bytes: &[u8]) -> Result<IdentityTokenValue, String> {
    if bytes.len() != 71 {
        return Err("identity token has invalid width".to_owned());
    }
    if &bytes[..4] != IDENTITY_TOKEN_DOMAIN || bytes[4] != 1 {
        return Err("identity token has unsupported version".to_owned());
    }
    let value = IdentityTokenValue {
        kind: IdentityKind::from_tag(bytes[5])?,
        field_lineage_key: bytes[6..38].try_into().map_err(|_| "lineage key")?,
        epoch: u64::from_be_bytes(bytes[38..46].try_into().map_err(|_| "epoch")?),
        raw_identity: bytes[46..].try_into().map_err(|_| "raw identity")?,
    };
    encode_identity_token(&value)?;
    Ok(value)
}

pub fn identity_token_key(bytes: &[u8]) -> String {
    token_key("ci1", bytes)
}

pub fn scalar_identity_bytes(
    operation_token: &[u8],
    scalar_offset: u16,
) -> Result<Vec<u8>, String> {
    let operation = decode_identity_token(operation_token)?;
    if operation.kind != IdentityKind::Operation {
        return Err("scalar identity requires operation token".to_owned());
    }
    let mut bytes = operation_token.to_vec();
    bytes.extend_from_slice(&scalar_offset.to_be_bytes());
    Ok(bytes)
}

pub fn scalar_identity_key(operation_token: &[u8], scalar_offset: u16) -> Result<String, String> {
    Ok(token_key(
        "cs1",
        &scalar_identity_bytes(operation_token, scalar_offset)?,
    ))
}

pub fn validate_identity_token(
    value: &IdentityTokenValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    kind: IdentityKind,
    current_raw_identities: &BTreeSet<[u8; 25]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("scopeMismatch".to_owned());
    }
    if value.epoch != epoch {
        return Err("staleEpoch".to_owned());
    }
    if value.kind != kind {
        return Err("wrongIdentityKind".to_owned());
    }
    if !current_raw_identities.contains(&value.raw_identity) {
        return Err("unknownIdentity".to_owned());
    }
    Ok(())
}

pub fn derive_list_order_pages(
    fixture: &ListOrderFixture,
    mutant: Option<&str>,
) -> Result<ListOrderPages, String> {
    let container = decode_hex::<25>(&fixture.container_id_hex)?;
    let route =
        |family: u8, semantic: &[u8]| hash(&[b"convex-crdt/page-route/v1\0", &[family], semantic]);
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

pub fn validate_anchor(
    known: bool,
    collected: bool,
    scalar: Option<(usize, usize)>,
    parents: Option<(Option<&str>, Option<&str>)>,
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
    if parents.is_some_and(|(encoded, historical)| encoded != historical) {
        return Err("position tree parent differs".to_owned());
    }
    Ok(())
}

pub fn validate_capture(length: usize, position: usize, affinity: &str) -> Result<(), String> {
    if position > length {
        return Err("position capture index is invalid".to_owned());
    }
    if affinity != "left" && affinity != "right" {
        return Err("position capture affinity is invalid".to_owned());
    }
    Ok(())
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorPhase {
    Baseline { materialized_key: Vec<u8> },
    Steady { ordinal: u16 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorValue {
    pub version: u64,
    pub phase: CursorPhase,
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn lineage_hash(lineage: &str) -> [u8; 32] {
    hash(&[
        LINEAGE_DOMAIN,
        &u32::try_from(lineage.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
        lineage.as_bytes(),
    ])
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
    let replica = decode_hex::<16>(replica_hex)?;
    let cursor_key = decode_hex::<32>(cursor_key_hex)?;
    let mut payload = Vec::new();
    payload.extend_from_slice(b"CCCH");
    payload.push(1);
    payload.extend_from_slice(&replica);
    payload.extend_from_slice(
        &u32::try_from(lineage.len())
            .map_err(|_| "lineage is too long".to_owned())?
            .to_be_bytes(),
    );
    payload.extend_from_slice(&lineage_hash(lineage));
    match &value.phase {
        CursorPhase::Baseline { materialized_key } => {
            if materialized_key.len() > 64 {
                return Err("materialized key is too long".to_owned());
            }
            payload.push(0);
            payload.extend_from_slice(&value.version.to_be_bytes());
            if materialized_key.is_empty() {
                payload.push(0);
            } else {
                payload.push(1);
                payload.push(
                    u8::try_from(materialized_key.len())
                        .map_err(|_| "materialized key is too long")?,
                );
                payload.extend_from_slice(materialized_key);
            }
        }
        CursorPhase::Steady { ordinal } => {
            payload.push(1);
            payload.extend_from_slice(&value.version.to_be_bytes());
            payload.extend_from_slice(&ordinal.to_be_bytes());
        }
    }
    let seal = hmac_sha256(&cursor_key, &[CURSOR_SEAL_DOMAIN, &payload]);
    payload.extend_from_slice(&seal);
    let encoded = URL_SAFE_NO_PAD.encode(payload);
    if encoded.len() > MAX_CURSOR_BYTES {
        return Err("change cursor is too long".to_owned());
    }
    Ok(encoded)
}

pub fn decode_cursor(
    lineage: &str,
    replica_hex: &str,
    cursor_key_hex: &str,
    encoded: &str,
) -> Result<CursorValue, String> {
    if encoded.len() > MAX_CURSOR_BYTES || encoded.is_empty() || encoded.contains('=') {
        return Err("change cursor encoding is invalid".to_owned());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| "change cursor encoding is invalid")?;
    if URL_SAFE_NO_PAD.encode(&bytes) != encoded || bytes.len() < 32 {
        return Err("change cursor encoding is not canonical".to_owned());
    }
    let (payload, seal) = bytes.split_at(bytes.len() - 32);
    let key = decode_hex::<32>(cursor_key_hex)?;
    if seal != hmac_sha256(&key, &[CURSOR_SEAL_DOMAIN, payload]) {
        return Err("change cursor seal is invalid".to_owned());
    }
    let mut offset = 0_usize;
    #[expect(clippy::items_after_statements, reason = "parser-local bounded reader")]
    fn take<'a>(bytes: &'a [u8], offset: &mut usize, length: usize) -> Result<&'a [u8], String> {
        let end = offset
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "change cursor is truncated".to_owned())?;
        let result = &bytes[*offset..end];
        *offset = end;
        Ok(result)
    }
    if take(payload, &mut offset, 4)? != b"CCCH" || take(payload, &mut offset, 1)? != [1] {
        return Err("change cursor version is unsupported".to_owned());
    }
    if take(payload, &mut offset, 16)? != decode_hex::<16>(replica_hex)? {
        return Err("change cursor replica differs".to_owned());
    }
    let encoded_length = u32::from_be_bytes(
        take(payload, &mut offset, 4)?
            .try_into()
            .map_err(|_| "lineage length")?,
    );
    if usize::try_from(encoded_length).map_err(|_| "lineage length")? != lineage.len()
        || take(payload, &mut offset, 32)? != lineage_hash(lineage)
    {
        return Err("change cursor lineage differs".to_owned());
    }
    let phase = take(payload, &mut offset, 1)?[0];
    let version = u64::from_be_bytes(
        take(payload, &mut offset, 8)?
            .try_into()
            .map_err(|_| "cursor version")?,
    );
    let phase = match phase {
        0 => match take(payload, &mut offset, 1)?[0] {
            0 => CursorPhase::Baseline {
                materialized_key: Vec::new(),
            },
            1 => {
                let length = usize::from(take(payload, &mut offset, 1)?[0]);
                if length == 0 || length > 64 {
                    return Err("materialized key length is invalid".to_owned());
                }
                CursorPhase::Baseline {
                    materialized_key: take(payload, &mut offset, length)?.to_vec(),
                }
            }
            _ => return Err("change baseline key tag is unknown".to_owned()),
        },
        1 => CursorPhase::Steady {
            ordinal: u16::from_be_bytes(
                take(payload, &mut offset, 2)?
                    .try_into()
                    .map_err(|_| "cursor ordinal")?,
            ),
        },
        _ => return Err("change cursor phase is unknown".to_owned()),
    };
    if offset != payload.len() {
        return Err("change cursor has trailing bytes".to_owned());
    }
    Ok(CursorValue { version, phase })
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

pub fn overflow_disposition(items: usize, bytes: usize, limits: &ChangeLimits) -> &'static str {
    if items > limits.version_items || bytes > limits.version_bytes {
        "reset"
    } else {
        "items"
    }
}

pub fn retention_floor(versions: usize, bytes: usize, limits: &ChangeLimits) -> u64 {
    if versions <= 1 {
        1
    } else if versions > limits.retained_versions || bytes > limits.retained_bytes {
        2
    } else {
        1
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
