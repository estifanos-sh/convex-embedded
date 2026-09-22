use std::collections::BTreeMap;

use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

use crate::hashing::sha256;
use crate::protocol::{CanonicalValue, ContainerKind};

const LINEAGE_DOMAIN: &[u8] = b"convex-embedded/merge/change-lineage\0";
const CURSOR_SEAL_DOMAIN: &[u8] = b"convex-embedded/merge/change-cursor-seal\0";
const MAX_CURSOR_BYTES: usize = 256;
const MAX_VALUE_BYTES: usize = 196_608;
const MAX_VALUE_DEPTH: usize = 16;
const MAX_SCALAR_OFFSET: u64 = 32_767;
const MAX_EXACT_COUNT_MAGNITUDE_BYTES: usize = 57;
const MAX_INTEGER_MAGNITUDE_BYTES: usize = 32;

pub type ChangeActors = BTreeMap<String, String>;

macro_rules! literal_tag {
    ($name:ident, $($variant:ident => $text:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant,)+
        }
    };
}

literal_tag!(ResetTag, Reset => "reset");
literal_tag!(RegisterTag, Register => "register");
literal_tag!(CountTag, Count => "count");
literal_tag!(SetTag, Set => "set");
literal_tag!(MapTag, Map => "map");
literal_tag!(SequenceTag, Sequence => "sequence");
literal_tag!(TextTag, Text => "text");
literal_tag!(TextMarkTag, TextMark => "textMark");
literal_tag!(TreeTag, Tree => "tree");
literal_tag!(ContainerTag, Container => "container");
literal_tag!(OriginSource, Authoring => "authoring", Import => "import");
literal_tag!(OrdinaryKindTag, Ordinary => "ordinary");
literal_tag!(VisibilityKindTag, Visibility => "visibility");
literal_tag!(RecoveryTag, Recovery => "recovery");
literal_tag!(RefusalRemoveTag, RefusalRemove => "refusalRemove");
literal_tag!(RestoreTag, Restore => "restore");
literal_tag!(BaselineTag, Baseline => "baseline");
literal_tag!(ContainerStateTag, Active => "active", Dormant => "dormant");

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ChangeOrigin {
    Visibility(VisibilityOrigin),
    Ordinary(OrdinaryOrigin),
    Recovery(RecoveryOrigin),
    Restore(RestoreOrigin),
    Baseline(BaselineOrigin),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrdinaryOrigin {
    #[serde(rename = "type")]
    pub source: OriginSource,
    pub group_kind: OrdinaryKindTag,
    pub group_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VisibilityOrigin {
    #[serde(rename = "type")]
    pub source: OriginSource,
    pub group_kind: VisibilityKindTag,
    pub group_id: String,
    pub target_group_id: String,
    pub visible: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryOrigin {
    #[serde(rename = "type")]
    pub tag: RecoveryTag,
    pub group_id: String,
    pub action: RefusalRemoveTag,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreOrigin {
    #[serde(rename = "type")]
    pub tag: RestoreTag,
    pub previous_epoch: String,
    pub epoch: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BaselineOrigin {
    #[serde(rename = "type")]
    pub tag: BaselineTag,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeAddress {
    pub kind: ContainerKind,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterEntry {
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MapEntry {
    pub key: String,
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SequenceEntry {
    pub id: String,
    pub position_id: String,
    pub value: CanonicalValue,
}

/// Consecutive scalars one insertion wrote: `count` of them from `scalar_offset`. A change names
/// its scalars this way so a pasted paragraph is one run rather than one identity per character.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScalarRun {
    pub operation_id: String,
    pub scalar_offset: u16,
    pub count: u32,
}

impl ScalarRun {
    /// The runs a sequence of scalar ids — `operation/offset` — coalesces into, in order.
    pub fn coalesce<'a>(ids: impl IntoIterator<Item = &'a str>) -> Result<Vec<Self>, String> {
        let mut runs: Vec<Self> = Vec::new();
        for id in ids {
            let (operation, offset) = id
                .rsplit_once('/')
                .ok_or_else(|| format!("{id} is not a scalar id"))?;
            let offset = offset
                .parse::<u16>()
                .map_err(|_| format!("{id} has an invalid scalar offset"))?;
            match runs.last_mut() {
                Some(run)
                    if run.operation_id == operation
                        && u32::from(run.scalar_offset) + run.count == u32::from(offset) =>
                {
                    run.count += 1;
                }
                _ => runs.push(Self {
                    operation_id: operation.to_owned(),
                    scalar_offset: offset,
                    count: 1,
                }),
            }
        }
        Ok(runs)
    }

    /// The scalar ids the run covers, `operation/offset` each, in order.
    pub fn ids(&self) -> impl Iterator<Item = String> + '_ {
        (0..self.count).map(move |index| {
            format!(
                "{}/{}",
                self.operation_id,
                u32::from(self.scalar_offset) + index
            )
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextRun {
    pub text: String,
    pub scalars: Vec<ScalarRun>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextMarkEntry {
    pub key: String,
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeEntry {
    pub id: String,
    pub parent_node_id: Option<String>,
    pub position_id: String,
    pub value: CanonicalValue,
}

macro_rules! change_struct {
    ($name:ident, $tag:ident $(, $(#[$meta:meta])* $field:ident : $type:ty)*) => {
        #[derive(Clone, Debug, Deserialize, Serialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            #[serde(rename = "type")]
            pub tag: $tag,
            pub version: String,
            pub is_last: bool,
            pub origin: ChangeOrigin,
            pub container: ChangeAddress,
            pub owners: Vec<ChangeAddress>,
            $($(#[$meta])* pub $field: $type,)*
        }
    };
}

change_struct!(ResetChange, ResetTag);
change_struct!(RegisterChange, RegisterTag, value: Option<RegisterEntry>);
change_struct!(CountChange, CountTag, value: String);
change_struct!(SetChange, SetTag, value: CanonicalValue, present: bool);
change_struct!(MapChange, MapTag, key: String, value: Option<MapEntry>);
change_struct!(
    SequenceChange,
    SequenceTag,
    left: Option<String>,
    right: Option<String>,
    removed: Vec<String>,
    values: Vec<SequenceEntry>
);
change_struct!(
    TextChange,
    TextTag,
    left: Option<String>,
    right: Option<String>,
    removed: Vec<ScalarRun>,
    values: Vec<TextRun>
);
change_struct!(
    TextMarkChange,
    TextMarkTag,
    key: String,
    scalars: Vec<ScalarRun>,
    value: Option<TextMarkEntry>
);
change_struct!(
    TreeChange,
    TreeTag,
    node_id: String,
    previous: Option<TreeEntry>,
    value: Option<TreeEntry>
);
change_struct!(ContainerChange, ContainerTag, state: ContainerStateTag);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ChangeItem {
    Reset(ResetChange),
    Register(RegisterChange),
    Count(CountChange),
    Set(SetChange),
    Map(MapChange),
    Sequence(SequenceChange),
    Text(TextChange),
    TextMark(TextMarkChange),
    Tree(TreeChange),
    Container(ContainerChange),
}

impl ChangeItem {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeCursorPhase {
    Baseline { materialized_key: Vec<u8> },
    Steady { ordinal: u16 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeCursor {
    pub version: u64,
    pub phase: ChangeCursorPhase,
}

#[derive(Clone, Copy)]
pub struct ChangeCursorScope<'a> {
    pub lineage: &'a str,
    pub replica_id: [u8; 16],
    pub cursor_key: [u8; 32],
}

impl ChangeCursor {
    pub fn encode(&self, scope: ChangeCursorScope<'_>) -> Result<String, String> {
        let value = self;
        let mut payload = Vec::new();
        payload.extend_from_slice(&scope.replica_id);
        payload.extend_from_slice(
            &u32::try_from(scope.lineage.len())
                .map_err(|_| "lineage is too long".to_owned())?
                .to_be_bytes(),
        );
        payload.extend_from_slice(&lineage_hash(scope.lineage));
        match &value.phase {
            ChangeCursorPhase::Baseline { materialized_key } => {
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
            ChangeCursorPhase::Steady { ordinal } => {
                payload.push(1);
                payload.extend_from_slice(&value.version.to_be_bytes());
                payload.extend_from_slice(&ordinal.to_be_bytes());
            }
        }
        let seal = hmac_sha256(&scope.cursor_key, &[CURSOR_SEAL_DOMAIN, &payload]);
        payload.extend_from_slice(&seal);
        let encoded = URL_SAFE_NO_PAD.encode(payload);
        if encoded.len() > MAX_CURSOR_BYTES {
            return Err("change cursor is too long".to_owned());
        }
        Ok(encoded)
    }

    pub fn decode(scope: ChangeCursorScope<'_>, encoded: &str) -> Result<Self, String> {
        if encoded.is_empty() || encoded.len() > MAX_CURSOR_BYTES || encoded.contains('=') {
            return Err("change cursor encoding is invalid".to_owned());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| "change cursor encoding is invalid")?;
        if URL_SAFE_NO_PAD.encode(&bytes) != encoded || bytes.len() < 32 {
            return Err("change cursor encoding is not canonical".to_owned());
        }
        let (payload, seal) = bytes.split_at(bytes.len() - 32);
        if seal != hmac_sha256(&scope.cursor_key, &[CURSOR_SEAL_DOMAIN, payload]) {
            return Err("change cursor seal is invalid".to_owned());
        }
        let mut reader = CursorReader::new(payload);
        if reader.take(16)? != scope.replica_id {
            return Err("change cursor replica differs".to_owned());
        }
        let encoded_length =
            u32::from_be_bytes(reader.take(4)?.try_into().map_err(|_| "lineage length")?);
        if usize::try_from(encoded_length).map_err(|_| "lineage length")? != scope.lineage.len()
            || reader.take(32)? != lineage_hash(scope.lineage)
        {
            return Err("change cursor lineage differs".to_owned());
        }
        let phase = reader.take(1)?[0];
        let version = u64::from_be_bytes(reader.take(8)?.try_into().map_err(|_| "cursor version")?);
        let phase = match phase {
            0 => decode_baseline(&mut reader)?,
            1 => ChangeCursorPhase::Steady {
                ordinal: u16::from_be_bytes(
                    reader.take(2)?.try_into().map_err(|_| "cursor ordinal")?,
                ),
            },
            _ => return Err("change cursor phase is unknown".to_owned()),
        };
        if !reader.is_done() {
            return Err("change cursor has trailing bytes".to_owned());
        }
        Ok(ChangeCursor { version, phase })
    }
}

fn decode_baseline(reader: &mut CursorReader<'_>) -> Result<ChangeCursorPhase, String> {
    match reader.take(1)?[0] {
        0 => Ok(ChangeCursorPhase::Baseline {
            materialized_key: Vec::new(),
        }),
        1 => {
            let length = usize::from(reader.take(1)?[0]);
            if length == 0 || length > 64 {
                return Err("materialized key length is invalid".to_owned());
            }
            Ok(ChangeCursorPhase::Baseline {
                materialized_key: reader.take(length)?.to_vec(),
            })
        }
        _ => Err("change baseline key tag is unknown".to_owned()),
    }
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
    for (index, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let text = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
        output[index] = u8::from_str_radix(text, 16).map_err(|error| error.to_string())?;
    }
    Ok(output)
}

fn change_len(length: usize, output: &mut Vec<u8>) -> Result<(), String> {
    crate::bytes::write_varint(
        u64::from(u32::try_from(length).map_err(|_| "length exceeds vu32".to_owned())?),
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

fn change_actor(actors: &ChangeActors, name: &str) -> Result<[u8; 16], String> {
    actors.get(name).map_or_else(
        || decode_hex::<16>(name),
        |spelled| decode_hex::<16>(spelled),
    )
}

fn change_group_id(actors: &ChangeActors, spec: &str) -> Result<[u8; 24], String> {
    let (actor, counter) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("{spec} is not a group id"))?;
    let mut bytes = [0_u8; 24];
    bytes[..16].copy_from_slice(&change_actor(actors, actor)?);
    bytes[16..].copy_from_slice(&change_decimal_u64(counter)?.to_be_bytes());
    Ok(bytes)
}

fn change_operation_id(actors: &ChangeActors, spec: &str) -> Result<[u8; 25], String> {
    let (group, ordinal) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("{spec} is not an operation id"))?;
    let ordinal = change_decimal_u64(ordinal)?;
    let mut bytes = [0_u8; 25];
    bytes[..24].copy_from_slice(&change_group_id(actors, group)?);
    bytes[24] = u8::try_from(ordinal).map_err(|_| "operation ordinal exceeds u8".to_owned())?;
    Ok(bytes)
}

fn change_scalar_run(
    actors: &ChangeActors,
    run: &ScalarRun,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    if run.count == 0 || u64::from(run.scalar_offset) + u64::from(run.count) > MAX_SCALAR_OFFSET + 1
    {
        return Err("scalar run exceeds the scalar ceiling".to_owned());
    }
    output.extend_from_slice(&change_operation_id(actors, &run.operation_id)?);
    output.extend_from_slice(&run.scalar_offset.to_be_bytes());
    crate::bytes::write_varint(u64::from(run.count), output);
    Ok(())
}

fn change_text(
    change: &TextChange,
    actors: &ChangeActors,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    change_nullable(change.left.as_ref(), output, |id, output| {
        output.extend_from_slice(&change_scalar_id(actors, id)?);
        Ok(())
    })?;
    change_nullable(change.right.as_ref(), output, |id, output| {
        output.extend_from_slice(&change_scalar_id(actors, id)?);
        Ok(())
    })?;
    change_len(change.removed.len(), output)?;
    for run in &change.removed {
        change_scalar_run(actors, run, output)?;
    }
    change_len(change.values.len(), output)?;
    for run in &change.values {
        let scalars: u64 = run.scalars.iter().map(|span| u64::from(span.count)).sum();
        if u64::try_from(run.text.chars().count()).ok() != Some(scalars) {
            return Err("a text run's scalar runs must cover its Unicode scalar count".to_owned());
        }
        change_string(&run.text, output)?;
        change_len(run.scalars.len(), output)?;
        for span in &run.scalars {
            change_scalar_run(actors, span, output)?;
        }
    }
    Ok(())
}

fn change_scalar_id(actors: &ChangeActors, spec: &str) -> Result<[u8; 27], String> {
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
    actors: &ChangeActors,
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
    actors: &ChangeActors,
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
    actors: &ChangeActors,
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

impl ChangeItem {
    pub fn encode(&self, actors: &ChangeActors) -> Result<Vec<u8>, String> {
        let item = self;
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
        change_payload(item, actors, &mut output)?;
        Ok(output)
    }
}

/// The change-type payload that follows the shared prefix.
fn change_payload(
    item: &ChangeItem,
    actors: &ChangeActors,
    output: &mut Vec<u8>,
) -> Result<(), String> {
    match item {
        ChangeItem::Reset(_) => {}
        ChangeItem::Register(change) => {
            change_nullable(change.value.as_ref(), output, |entry, output| {
                output.extend_from_slice(&change_operation_id(actors, &entry.operation_id)?);
                change_value(&entry.value, actors, 0, output)
            })?;
        }
        ChangeItem::Count(change) => change_exact_count(&change.value, output)?,
        ChangeItem::Set(change) => {
            change_value(&change.value, actors, 0, output)?;
            output.push(u8::from(change.present));
        }
        ChangeItem::Map(change) => {
            change_string(&change.key, output)?;
            change_nullable(change.value.as_ref(), output, |entry, output| {
                change_string(&entry.key, output)?;
                output.extend_from_slice(&change_operation_id(actors, &entry.operation_id)?);
                change_value(&entry.value, actors, 0, output)
            })?;
        }
        ChangeItem::Sequence(change) => {
            change_nullable(change.left.as_ref(), output, |id, output| {
                output.extend_from_slice(&change_operation_id(actors, id)?);
                Ok(())
            })?;
            change_nullable(change.right.as_ref(), output, |id, output| {
                output.extend_from_slice(&change_operation_id(actors, id)?);
                Ok(())
            })?;
            change_len(change.removed.len(), output)?;
            for id in &change.removed {
                output.extend_from_slice(&change_operation_id(actors, id)?);
            }
            change_len(change.values.len(), output)?;
            for entry in &change.values {
                output.extend_from_slice(&change_operation_id(actors, &entry.id)?);
                output.extend_from_slice(&change_operation_id(actors, &entry.position_id)?);
                change_value(&entry.value, actors, 0, output)?;
            }
        }
        ChangeItem::Text(change) => change_text(change, actors, output)?,
        ChangeItem::TextMark(change) => {
            change_string(&change.key, output)?;
            change_len(change.scalars.len(), output)?;
            for run in &change.scalars {
                change_scalar_run(actors, run, output)?;
            }
            change_nullable(change.value.as_ref(), output, |entry, output| {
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
            change_nullable(change.previous.as_ref(), output, encode_entry)?;
            change_nullable(change.value.as_ref(), output, encode_entry)?;
        }
        ChangeItem::Container(change) => output.push(match change.state {
            ContainerStateTag::Active => 0,
            ContainerStateTag::Dormant => 1,
        }),
    }
    Ok(())
}

/// The encoded size of one change version's items, what its retention is measured in.
pub fn measure_change_version(
    items: &[ChangeItem],
    actors: &ChangeActors,
) -> Result<usize, String> {
    items.iter().try_fold(0_usize, |total, item| {
        total
            .checked_add(item.encode(actors)?.len())
            .ok_or_else(|| "change version byte count overflows usize".to_owned())
    })
}

struct CursorReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> CursorReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self
            .offset
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| "change cursor is truncated".to_owned())?;
        let result = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(result)
    }

    fn is_done(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

fn lineage_hash(lineage: &str) -> [u8; 32] {
    sha256(&[
        LINEAGE_DOMAIN,
        &u32::try_from(lineage.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
        lineage.as_bytes(),
    ])
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    const BLOCK_BYTES: usize = 64;
    let mut inner_key = [0x36_u8; BLOCK_BYTES];
    let mut outer_key = [0x5c_u8; BLOCK_BYTES];
    for (index, octet) in key.iter().enumerate() {
        inner_key[index] ^= octet;
        outer_key[index] ^= octet;
    }
    let inner = sha256(&[&inner_key, &parts.concat()]);
    sha256(&[&outer_key, &inner])
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Fixture {
        change: ChangeFixture,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ChangeFixture {
        field_lineage: String,
        replica_id: String,
        cursor_key: String,
        cursor_vectors: Vec<CursorVector>,
        item_encoding: ItemEncoding,
    }

    #[derive(Deserialize)]
    struct ItemEncoding {
        actors: ChangeActors,
        vectors: Vec<ItemVector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ItemVector {
        name: String,
        item: ChangeItem,
        bytes_hex: String,
        byte_length: usize,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CursorVector {
        phase: String,
        version: String,
        ordinal: u16,
        materialized_key: String,
        cursor: String,
    }

    fn fixture() -> ChangeFixture {
        serde_json::from_str::<Fixture>(include_str!(
            "../../../protocol/merge/binding/behavior.json"
        ))
        .expect("binding fixture")
        .change
    }

    fn fixed<const N: usize>(value: &str) -> [u8; N] {
        crate::bytes::decode_hex(value)
            .expect("canonical fixture hex")
            .try_into()
            .expect("fixed fixture width")
    }

    #[test]
    fn production_change_cursor_matches_every_registered_vector() {
        let fixture = fixture();
        let scope = ChangeCursorScope {
            lineage: &fixture.field_lineage,
            replica_id: fixed(&fixture.replica_id),
            cursor_key: fixed(&fixture.cursor_key),
        };
        for vector in fixture.cursor_vectors {
            let phase = match vector.phase.as_str() {
                "baseline" => ChangeCursorPhase::Baseline {
                    materialized_key: crate::bytes::decode_hex(&vector.materialized_key)
                        .expect("materialized key"),
                },
                "steady" => ChangeCursorPhase::Steady {
                    ordinal: vector.ordinal,
                },
                other => panic!("unknown cursor phase {other}"),
            };
            let value = ChangeCursor {
                version: vector.version.parse().expect("cursor version"),
                phase,
            };
            assert_eq!(value.encode(scope).unwrap(), vector.cursor);
            assert_eq!(ChangeCursor::decode(scope, &vector.cursor).unwrap(), value);
        }
    }

    /// Consecutive scalars of one insertion are one run; a skipped scalar or another insertion
    /// starts the next, and the runs expand back to exactly the ids they were built from.
    #[test]
    fn scalar_runs_coalesce_consecutive_scalars_of_one_insertion() {
        let ids = [
            "alice:1:0/0",
            "alice:1:0/1",
            "alice:1:0/2",
            "alice:1:0/4",
            "bob:2:0/0",
            "bob:2:0/1",
        ];
        let runs = ScalarRun::coalesce(ids).expect("well-formed ids");
        assert_eq!(
            runs.iter()
                .map(|run| (run.operation_id.as_str(), run.scalar_offset, run.count))
                .collect::<Vec<_>>(),
            [("alice:1:0", 0, 3), ("alice:1:0", 4, 1), ("bob:2:0", 0, 2)]
        );
        assert_eq!(
            runs.iter().flat_map(ScalarRun::ids).collect::<Vec<_>>(),
            ids
        );
        assert!(ScalarRun::coalesce(["alice:1:0"]).is_err());
        assert!(ScalarRun::coalesce(["alice:1:0/x"]).is_err());
    }

    #[test]
    fn production_change_item_matches_every_registered_vector() {
        let fixture = fixture();
        for vector in fixture.item_encoding.vectors {
            let encoded = vector
                .item
                .encode(&fixture.item_encoding.actors)
                .unwrap_or_else(|error| panic!("{}: {error}", vector.name));
            assert_eq!(encoded.len(), vector.byte_length, "{}", vector.name);
            assert_eq!(
                crate::bytes::hex(&encoded),
                vector.bytes_hex,
                "{}",
                vector.name
            );
        }
    }

    #[test]
    fn production_change_cursor_rejects_forgery_and_scope_mismatch() {
        let fixture = fixture();
        let valid = &fixture.cursor_vectors[0].cursor;
        let scope = ChangeCursorScope {
            lineage: &fixture.field_lineage,
            replica_id: fixed(&fixture.replica_id),
            cursor_key: fixed(&fixture.cursor_key),
        };
        assert!(ChangeCursor::decode(scope, &format!("{valid}=")).is_err());
        assert!(ChangeCursor::decode(
            ChangeCursorScope {
                replica_id: [0x55; 16],
                ..scope
            },
            valid,
        )
        .is_err());
        assert!(ChangeCursor::decode(
            ChangeCursorScope {
                lineage: "another-lineage",
                ..scope
            },
            valid,
        )
        .is_err());
        assert!(ChangeCursor::decode(
            ChangeCursorScope {
                cursor_key: [0x66; 32],
                ..scope
            },
            valid,
        )
        .is_err());
    }
}
