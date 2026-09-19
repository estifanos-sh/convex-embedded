#[path = "support/reference.rs"]
mod reference;

use merge::hashing::domain;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use num_bigint::BigUint;
use proptest::prelude::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, ContainerOwner, DeliveryOutcome, Group, Operation,
    ValuePathIndex, ValuePathSegment,
};

#[allow(dead_code)]
#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;
#[allow(dead_code)]
#[path = "support/semantic_reference.rs"]
mod semantic_reference;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expected {
    status: String,
    #[serde(default)]
    key: Option<String>,
    #[serde(default, rename = "type")]
    operation_type: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    meter: Option<String>,
    #[serde(default)]
    allocations: Option<usize>,
    #[serde(default, rename = "utf8Hex")]
    utf8_hex: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Vector {
    name: String,
    input_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuthorString {
    name: String,
    utf16_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Equality {
    name: String,
    left_hex: String,
    right_hex: String,
    equal: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ValueCorpus {
    cases: Vec<Vector>,
    author_strings: Vec<AuthorString>,
    equality: Vec<Equality>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperationCorpus {
    cases: Vec<Vector>,
    group_cases: Vec<GroupVector>,
    semantic_cases: Vec<SemanticVector>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GroupVector {
    name: String,
    full_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SemanticVector {
    name: String,
    root_kind: ContainerKind,
    full_hex: String,
    expected: SemanticExpected,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
enum SemanticExpected {
    Valid { observation: serde_json::Value },
    Rejected { code: String, cause: String },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PushVector {
    name: String,
    members: Vec<PushMember>,
    expected_frame_sha256: String,
    expected: PushExpected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PushMember {
    field_lineage: FieldLineage,
    recipe: Vec<FrameRecipe>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FrameRecipe {
    #[serde(default)]
    hex: Option<String>,
    #[serde(default)]
    repeat_hex: Option<String>,
    #[serde(default)]
    count: Option<usize>,
    #[serde(default)]
    scalar_series: Option<ScalarSeries>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScalarSeries {
    actor_hex: String,
    start: String,
    count: usize,
    suffix_hex: String,
}

impl PushMember {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for part in &self.recipe {
            match (&part.hex, &part.repeat_hex, part.count, &part.scalar_series) {
                (Some(hex), None, None, None) => bytes.extend(decode_hex(hex)),
                (None, Some(repeat_hex), Some(count), None) => {
                    let repeated = decode_hex(repeat_hex);
                    assert_eq!(repeated.len(), 1, "repeated recipe byte");
                    bytes.extend(std::iter::repeat_n(repeated[0], count));
                }
                (None, None, None, Some(scalar_series)) => {
                    let actor = decode_hex(&scalar_series.actor_hex);
                    let suffix = decode_hex(&scalar_series.suffix_hex);
                    let start = scalar_series
                        .start
                        .parse::<u64>()
                        .expect("scalar series start");
                    assert_eq!(actor.len(), 16, "scalar series actor");
                    assert_eq!(suffix.len(), 3, "scalar series suffix");
                    for counter in start..start + u64::try_from(scalar_series.count).expect("count")
                    {
                        bytes.extend(&actor);
                        bytes.extend(counter.to_be_bytes());
                        bytes.extend(&suffix);
                    }
                }
                _ => panic!("invalid frame recipe"),
            }
        }
        bytes
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum FieldLineage {
    Final {
        table: String,
        #[serde(rename = "hostedRowId")]
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        #[serde(rename = "digestHex")]
        digest_hex: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LineageKeyVector {
    name: String,
    field_lineage: FieldLineage,
    expected_key_hex: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
enum PushExpected {
    Valid {
        #[serde(default)]
        metrics: Option<BTreeMap<String, u64>>,
    },
    Rejected {
        code: String,
        meter: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AllocationVector {
    name: String,
    kind: String,
    input_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkloadCorpus {
    lineage_key_cases: Vec<LineageKeyVector>,
    precedence: Vec<String>,
    push_cases: Vec<PushVector>,
    allocation_cases: Vec<AllocationVector>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Code {
    DeclaredLengthMismatch,
    EmptyGroup,
    InvalidUnicode,
    InvalidUtf8,
    LimitExceeded,
    NonCanonical,
    ScalarOffsetOverflow,
    TrailingBytes,
    Truncated,
    UnknownTag,
    ZeroActor,
}

impl Code {
    const fn name(self) -> &'static str {
        match self {
            Self::DeclaredLengthMismatch => "declaredLengthMismatch",
            Self::EmptyGroup => "emptyGroup",
            Self::InvalidUnicode => "invalidUnicode",
            Self::InvalidUtf8 => "invalidUtf8",
            Self::LimitExceeded => "limitExceeded",
            Self::NonCanonical => "nonCanonical",
            Self::ScalarOffsetOverflow => "scalarOffsetOverflow",
            Self::TrailingBytes => "trailingBytes",
            Self::Truncated => "truncated",
            Self::UnknownTag => "unknownTag",
            Self::ZeroActor => "zeroActor",
        }
    }
}

#[derive(Debug)]
struct Failure {
    code: Code,
    meter: Option<&'static str>,
}

type Result<T> = std::result::Result<T, Failure>;

fn failed(code: Code) -> Failure {
    Failure { code, meter: None }
}

fn limit(meter: &'static str) -> Failure {
    Failure {
        code: Code::LimitExceeded,
        meter: Some(meter),
    }
}

struct Reader<'a> {
    bytes: merge::bytes::Reader<'a>,
    allocations: usize,
    canonical_value_nodes: usize,
    referenced_ids: usize,
    text_scalars: usize,
    value_refs: usize,
    owner_publications: usize,
    touched_containers: BTreeSet<Vec<u8>>,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes: merge::bytes::Reader::new(bytes),
            allocations: 0,
            canonical_value_nodes: 0,
            referenced_ids: 0,
            text_scalars: 0,
            value_refs: 0,
            owner_publications: 0,
            touched_containers: BTreeSet::new(),
        }
    }

    fn byte(&mut self) -> Result<u8> {
        self.bytes.byte().ok_or_else(|| failed(Code::Truncated))
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        self.bytes
            .take(length)
            .ok_or_else(|| failed(Code::Truncated))
    }

    fn vu32(&mut self) -> Result<u32> {
        self.bytes.vu32().map_err(|error| match error {
            merge::bytes::VarintError::Truncated => failed(Code::Truncated),
            merge::bytes::VarintError::NonCanonical | merge::bytes::VarintError::Overflow => {
                failed(Code::NonCanonical)
            }
        })
    }

    fn count(&mut self, maximum: u32, meter: &'static str, minimum_bytes: usize) -> Result<usize> {
        let count = self.vu32()?;
        if count > maximum {
            return Err(limit(meter));
        }
        let count = count as usize;
        if count.saturating_mul(minimum_bytes) > self.bytes.remaining() {
            return Err(failed(Code::Truncated));
        }
        Ok(count)
    }

    fn string(&mut self, maximum: Option<(&'static str, u32)>) -> Result<(&'a [u8], &'a str)> {
        let length = self.vu32()?;
        if let Some((meter, maximum)) = maximum {
            if length > maximum {
                return Err(limit(meter));
            }
        }
        let bytes = self.take(length as usize)?;
        let value = std::str::from_utf8(bytes).map_err(|_| failed(Code::InvalidUtf8))?;
        Ok((bytes, value))
    }

    fn fixed(&mut self, width: usize) -> Result<&'a [u8]> {
        let bytes = self.take(width)?;
        if bytes[..16].iter().all(|byte| *byte == 0) {
            return Err(failed(Code::ZeroActor));
        }
        if width == 27 && u16::from_be_bytes([bytes[25], bytes[26]]) >= 32768 {
            return Err(failed(Code::ScalarOffsetOverflow));
        }
        Ok(bytes)
    }

    fn nullable(&mut self, width: usize) -> Result<()> {
        match self.byte()? {
            0 => Ok(()),
            1 => self.fixed(width).map(|_| ()),
            _ => Err(failed(Code::NonCanonical)),
        }
    }

    fn address(&mut self) -> Result<()> {
        match self.byte()? {
            0 => self.touch_container(vec![0]),
            1 => {
                let id = self.fixed(25)?.to_vec();
                self.touch_container(id)
            }
            _ => Err(failed(Code::UnknownTag)),
        }
    }

    fn touch_container(&mut self, id: Vec<u8>) -> Result<()> {
        self.touched_containers.insert(id);
        if self.touched_containers.len() > 64 {
            return Err(limit("containersTouchedPerGroup"));
        }
        Ok(())
    }

    fn integer(&mut self) -> Result<String> {
        let descriptor = self.byte()?;
        if descriptor == 0 {
            return Ok("0".to_owned());
        }
        if descriptor == 0x80 || (descriptor > 0x20 && !(0x81..=0xa0).contains(&descriptor)) {
            return Err(failed(Code::NonCanonical));
        }
        let negative = descriptor >= 0x81;
        let length = if negative {
            descriptor - 0x80
        } else {
            descriptor
        };
        let magnitude = self.take(usize::from(length))?;
        if magnitude[0] == 0 {
            return Err(failed(Code::NonCanonical));
        }
        let value = BigUint::from_bytes_be(magnitude);
        Ok(if negative {
            format!("-{value}")
        } else {
            value.to_string()
        })
    }

    fn value(&mut self, depth: usize) -> Result<String> {
        let start = self.bytes.position();
        let tag = self.byte()?;
        if tag > 9 {
            return Err(failed(Code::UnknownTag));
        }
        self.canonical_value_nodes += 1;
        if self.canonical_value_nodes > 8193 {
            return Err(limit("canonicalValueNodesPerGroup"));
        }
        let key = match tag {
            0 => "null".to_owned(),
            1 => "boolean:false".to_owned(),
            2 => "boolean:true".to_owned(),
            3 => {
                let length = self.vu32()? as usize;
                if self.bytes.position() - start + length > 196_608 {
                    return Err(limit("encodedValueBytesPerValue"));
                }
                let bytes = self.take(length)?;
                let value = std::str::from_utf8(bytes).map_err(|_| failed(Code::InvalidUtf8))?;
                format!("string:{value}")
            }
            4 => format!("bigint:{}", self.integer()?),
            5 => {
                if self.bytes.position() - start + 8 > 196_608 {
                    return Err(limit("encodedValueBytesPerValue"));
                }
                let bytes = self.take(8)?;
                let raw = u64::from_be_bytes(bytes.try_into().expect("eight bytes"));
                let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                    && raw & 0x000f_ffff_ffff_ffff != 0;
                if is_nan && raw != 0x7ff8_0000_0000_0000 {
                    return Err(failed(Code::NonCanonical));
                }
                format!("number:{raw:016x}")
            }
            6 => {
                let length = self.vu32()? as usize;
                if self.bytes.position() - start + length > 196_608 {
                    return Err(limit("encodedValueBytesPerValue"));
                }
                format!("bytes:{}", hex(self.take(length)?))
            }
            7 => {
                if self.bytes.position() - start + 25 > 196_608 {
                    return Err(limit("encodedValueBytesPerValue"));
                }
                let id = self.fixed(25)?.to_vec();
                self.touch_container(id.clone())?;
                self.value_refs += 1;
                format!("container:{}", hex(&id))
            }
            8 => {
                if depth >= 16 {
                    return Err(limit("valueNesting"));
                }
                let count = self.count(8192, "arrayItems", 1)?;
                self.allocations += 1;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(self.value(depth + 1)?);
                    if self.bytes.position() - start > 196_608 {
                        return Err(limit("encodedValueBytesPerValue"));
                    }
                }
                format!("array:[{}]", items.join(","))
            }
            9 => {
                if depth >= 16 {
                    return Err(limit("valueNesting"));
                }
                let count = self.count(1024, "objectEntries", 2)?;
                self.allocations += 1;
                let mut prior: Option<&[u8]> = None;
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let (bytes, key) = self.string(Some(("mapAndObjectKeyUtf8Bytes", 1024)))?;
                    if prior.is_some_and(|prior| prior >= bytes) {
                        return Err(failed(Code::NonCanonical));
                    }
                    prior = Some(bytes);
                    entries.push(format!("{key}={}", self.value(depth + 1)?));
                    if self.bytes.position() - start > 196_608 {
                        return Err(limit("encodedValueBytesPerValue"));
                    }
                }
                format!("object:{{{}}}", entries.join(","))
            }
            _ => return Err(failed(Code::UnknownTag)),
        };
        if self.bytes.position() - start > 196_608 {
            return Err(limit("encodedValueBytesPerValue"));
        }
        Ok(key)
    }

    fn scalar_list(&mut self) -> Result<usize> {
        let count = self.count(4096, "referencedIdsPerOperation", 27)?;
        if self.referenced_ids.saturating_add(count) > 8192 {
            return Err(limit("referencedIdsPerGroup"));
        }
        self.referenced_ids += count;
        self.allocations += 1;
        let mut prior: Option<&[u8]> = None;
        for _ in 0..count {
            let value = self.fixed(27)?;
            if prior.is_some_and(|prior| prior >= value) {
                return Err(failed(Code::NonCanonical));
            }
            prior = Some(value);
        }
        Ok(count)
    }

    #[expect(clippy::too_many_lines)]
    fn operation(&mut self) -> Result<&'static str> {
        let tag = self.byte()?;
        if tag == 0 {
            if self.byte()? > 6 {
                return Err(failed(Code::UnknownTag));
            }
            return Ok("containerCreate");
        }
        if tag == 0x11 {
            self.fixed(24)?;
            if self.byte()? > 1 {
                return Err(failed(Code::NonCanonical));
            }
            return Ok("groupVisibilityAssign");
        }
        if tag > 0x11 {
            return Err(failed(Code::UnknownTag));
        }
        self.address()?;
        match tag {
            1 => {
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                Ok("registerAssign")
            }
            2 => self.integer().map(|_| "countAdd"),
            3 => {
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                Ok("setAdd")
            }
            4 => self.value(0).map(|_| "setRetract"),
            5 => {
                self.string(Some(("mapAndObjectKeyUtf8Bytes", 1024)))?;
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                Ok("mapAssign")
            }
            6 => self
                .string(Some(("mapAndObjectKeyUtf8Bytes", 1024)))
                .map(|_| "mapRetract"),
            7 => {
                self.nullable(25)?;
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                Ok("sequenceInsert")
            }
            8 => {
                self.fixed(25)?;
                self.nullable(25)?;
                Ok("sequenceMove")
            }
            9 => self.fixed(25).map(|_| "sequenceRetract"),
            10 => {
                self.nullable(27)?;
                let text = self.string(None)?.1;
                if text.is_empty() {
                    return Err(failed(Code::NonCanonical));
                }
                let scalars = text.chars().count();
                if scalars > 32768 {
                    return Err(limit("textScalarsPerOperation"));
                }
                if self.text_scalars.saturating_add(scalars) > 32768 {
                    return Err(limit("textScalarsPerGroup"));
                }
                self.text_scalars += scalars;
                Ok("textInsert")
            }
            11 => self.scalar_list().map(|_| "textRetract"),
            12 => {
                if self.scalar_list()? == 0 {
                    return Err(failed(Code::NonCanonical));
                }
                self.string(Some(("mapAndObjectKeyUtf8Bytes", 1024)))?;
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                if self.byte()? > 3 {
                    return Err(failed(Code::UnknownTag));
                }
                Ok("textMarkAssign")
            }
            13 => {
                if self.scalar_list()? == 0 {
                    return Err(failed(Code::NonCanonical));
                }
                self.string(Some(("mapAndObjectKeyUtf8Bytes", 1024)))?;
                if self.byte()? > 3 {
                    return Err(failed(Code::UnknownTag));
                }
                Ok("textMarkRetract")
            }
            14 => {
                self.nullable(25)?;
                self.nullable(25)?;
                let before = self.value_refs;
                self.value(0)?;
                self.owner_publications += self.value_refs - before;
                Ok("treeInsert")
            }
            15 => {
                self.fixed(25)?;
                self.nullable(25)?;
                self.nullable(25)?;
                Ok("treeMove")
            }
            16 => self.fixed(25).map(|_| "treeRetract"),
            _ => Err(failed(Code::UnknownTag)),
        }
    }
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge/production-codec")
}

fn read<T: for<'de> Deserialize<'de>>(path: &str) -> T {
    serde_json::from_slice(
        &fs::read(corpus().join(path))
            .unwrap_or_else(|error| panic!("cannot read {path}: {error}")),
    )
    .unwrap_or_else(|error| panic!("invalid JSON {path}: {error}"))
}

fn decode_hex(value: &str) -> Vec<u8> {
    merge::bytes::decode_hex(value).expect("fixture hex is canonical lowercase")
}

fn hex(bytes: &[u8]) -> String {
    merge::bytes::hex(bytes)
}

fn expected_matches(
    expected: &Expected,
    result: Result<String>,
    allocations: Option<usize>,
    name: &str,
) {
    match result {
        Ok(value) => {
            assert_eq!(expected.status, "valid", "{name}");
            assert_eq!(
                expected
                    .key
                    .as_deref()
                    .or(expected.operation_type.as_deref()),
                Some(value.as_str()),
                "{name}"
            );
        }
        Err(error) => {
            assert_eq!(expected.status, "rejected", "{name}");
            assert_eq!(expected.code.as_deref(), Some(error.code.name()), "{name}");
            assert_eq!(expected.meter.as_deref(), error.meter, "{name}");
            if expected.allocations.is_some() {
                assert_eq!(expected.allocations, allocations, "{name}");
            }
        }
    }
}

fn read_value(value: &str) -> (Result<String>, usize) {
    let bytes = decode_hex(value);
    let mut reader = Reader::new(&bytes);
    let mut result = reader.value(0);
    if result.is_ok() && !reader.bytes.done() {
        result = Err(failed(Code::TrailingBytes));
    }
    (result, reader.allocations)
}

fn read_operation(value: &str) -> (Result<String>, usize) {
    let bytes = decode_hex(value);
    let mut reader = Reader::new(&bytes);
    let mut result = reader.operation().map(str::to_owned);
    if result.is_ok() && !reader.bytes.done() {
        result = Err(failed(Code::TrailingBytes));
    }
    (result, reader.allocations)
}

fn read_complete_group_bytes(bytes: &[u8]) -> (Result<()>, usize) {
    let mut reader = Reader::new(bytes);
    let result = (|| {
        let declared = u32::from_be_bytes(
            reader
                .take(4)?
                .try_into()
                .expect("declared length has four bytes"),
        ) as usize;
        let group_id = reader.fixed(24)?.to_vec();
        reader.take(8)?;
        reader.take(32)?;
        let operation_count = usize::from(u16::from_be_bytes(
            reader
                .take(2)?
                .try_into()
                .expect("operation count has two bytes"),
        ));

        if declared < 70 || declared != bytes.len() {
            return Err(failed(Code::DeclaredLengthMismatch));
        }
        if operation_count == 0 {
            return Err(failed(Code::EmptyGroup));
        }
        if operation_count > 256 {
            return Err(limit("operationsPerGroup"));
        }
        if bytes.len() > 262_144 {
            return Err(limit("rawGroupBytes"));
        }
        if operation_count > reader.bytes.remaining() {
            return Err(failed(Code::Truncated));
        }

        reader.allocations += 1;
        for ordinal in 0..operation_count {
            if reader.operation()? == "containerCreate" {
                let mut id = group_id.clone();
                id.push(u8::try_from(ordinal).expect("operation ordinal fits u8"));
                reader.touch_container(id)?;
            }
        }
        if !reader.bytes.done() {
            return Err(failed(Code::TrailingBytes));
        }
        Ok(())
    })();
    (result, reader.allocations)
}

fn read_complete_group(value: &str) -> (Result<()>, usize) {
    read_complete_group_bytes(&decode_hex(value))
}

fn field_lineage_key(lineage: &FieldLineage) -> Result<[u8; 32]> {
    let (kind, body) = match lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            if table.is_empty() || hosted_row_id.is_empty() || field.is_empty() {
                return Err(failed(Code::NonCanonical));
            }
            let mut body = Vec::new();
            for component in [table, hosted_row_id, field] {
                body.extend_from_slice(
                    &u32::try_from(component.len())
                        .map_err(|_| failed(Code::NonCanonical))?
                        .to_be_bytes(),
                );
                body.extend_from_slice(component.as_bytes());
            }
            (0_u8, body)
        }
        FieldLineage::Provisional { digest_hex } => {
            let body = decode_hex(digest_hex);
            if body.len() != 32 || hex(&body) != *digest_hex {
                return Err(failed(Code::NonCanonical));
            }
            (1_u8, body)
        }
    };
    let mut hasher = Sha256::new();
    hasher.update(domain::FIELD_LINEAGE_KEY);
    hasher.update([kind]);
    hasher.update(
        u32::try_from(body.len())
            .map_err(|_| failed(Code::NonCanonical))?
            .to_be_bytes(),
    );
    hasher.update(body);
    Ok(hasher.finalize().into())
}

fn lineage_body_for_mutant(lineage: &FieldLineage, utf16_lengths: bool) -> (u8, Vec<u8>) {
    match lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            let mut body = Vec::new();
            for component in [table, hosted_row_id, field] {
                let length = if utf16_lengths {
                    component.encode_utf16().count()
                } else {
                    component.len()
                };
                body.extend_from_slice(
                    &u32::try_from(length)
                        .expect("fixture lineage component fits u32")
                        .to_be_bytes(),
                );
                body.extend_from_slice(component.as_bytes());
            }
            (0, body)
        }
        FieldLineage::Provisional { digest_hex } => (1, decode_hex(digest_hex)),
    }
}

fn lineage_mutant_hash(parts: &[&[u8]]) -> String {
    hex(&merge::hashing::sha256(parts))
}

#[expect(clippy::too_many_lines)]
fn measure_push(members: &[PushMember]) -> Result<BTreeMap<String, u64>> {
    let decoded: Vec<_> = members
        .iter()
        .map(|member| (&member.field_lineage, member.bytes()))
        .collect();
    let raw_bytes = decoded.iter().map(|(_, bytes)| bytes.len() as u64).sum();
    if raw_bytes > 1_048_576 {
        return Err(limit("rawPushMergeBytes"));
    }
    if decoded.len() > 256 {
        return Err(limit("groupsPerPush"));
    }
    let mut metrics = BTreeMap::from([
        ("rawPushMergeBytes".to_owned(), raw_bytes),
        ("groupsPerPush".to_owned(), decoded.len() as u64),
        ("operationsPerPush".to_owned(), 0),
        ("distinctFieldsPerPush".to_owned(), 0),
        ("distinctContainersPerPush".to_owned(), 0),
        ("canonicalValueNodesPerPush".to_owned(), 0),
        ("referencedIdsPerPush".to_owned(), 0),
        ("textScalarsPerPush".to_owned(), 0),
        ("mergeWorkUnitsPerPush".to_owned(), 0),
    ]);
    let mut fields = BTreeSet::new();
    let mut containers = BTreeSet::new();
    let mut owner_publications = 0_u64;
    let mut tree_placements = 0_u64;
    for (field_lineage, bytes) in decoded {
        let lineage_key = field_lineage_key(field_lineage)?;
        fields.insert(lineage_key);
        let mut reader = Reader::new(&bytes);
        let declared = u32::from_be_bytes(
            reader
                .take(4)?
                .try_into()
                .expect("declared length has four bytes"),
        ) as usize;
        let group_id = reader.fixed(24)?.to_vec();
        let epoch: [u8; 8] = reader.take(8)?.try_into().expect("epoch has eight bytes");
        reader.take(32)?;
        let operation_count = usize::from(u16::from_be_bytes(
            reader
                .take(2)?
                .try_into()
                .expect("operation count has two bytes"),
        ));
        if declared < 70 || declared != bytes.len() {
            return Err(failed(Code::DeclaredLengthMismatch));
        }
        if operation_count == 0 {
            return Err(failed(Code::EmptyGroup));
        }
        if operation_count > 256 {
            return Err(limit("operationsPerGroup"));
        }
        if bytes.len() > 262_144 {
            return Err(limit("rawGroupBytes"));
        }
        if operation_count > reader.bytes.remaining() {
            return Err(failed(Code::Truncated));
        }
        *metrics.get_mut("operationsPerPush").unwrap() += operation_count as u64;
        for ordinal in 0..operation_count {
            let operation_type = reader.operation()?;
            if operation_type == "containerCreate" {
                let mut id = group_id.clone();
                id.push(u8::try_from(ordinal).expect("operation ordinal fits u8"));
                reader.touch_container(id)?;
            }
            if matches!(operation_type, "treeInsert" | "treeMove") {
                tree_placements += 1;
            }
        }
        if !reader.bytes.done() {
            return Err(failed(Code::TrailingBytes));
        }
        *metrics.get_mut("canonicalValueNodesPerPush").unwrap() +=
            reader.canonical_value_nodes as u64;
        *metrics.get_mut("referencedIdsPerPush").unwrap() += reader.referenced_ids as u64;
        *metrics.get_mut("textScalarsPerPush").unwrap() += reader.text_scalars as u64;
        owner_publications += reader.owner_publications as u64;
        for id in reader.touched_containers {
            let mut key = lineage_key.to_vec();
            key.extend_from_slice(&epoch);
            if id == [0] {
                key.push(0);
            } else {
                key.push(1);
                key.extend_from_slice(&id);
            }
            containers.insert(key);
        }
    }
    metrics.insert("distinctFieldsPerPush".to_owned(), fields.len() as u64);
    metrics.insert(
        "distinctContainersPerPush".to_owned(),
        containers.len() as u64,
    );
    let work = metrics["groupsPerPush"]
        + metrics["operationsPerPush"]
        + metrics["canonicalValueNodesPerPush"]
        + metrics["referencedIdsPerPush"]
        + metrics["textScalarsPerPush"]
        + owner_publications
        + tree_placements;
    metrics.insert("mergeWorkUnitsPerPush".to_owned(), work);
    let limits = BTreeMap::from([
        ("operationsPerPush", 1024),
        ("distinctFieldsPerPush", 64),
        ("distinctContainersPerPush", 64),
        ("canonicalValueNodesPerPush", 32_768),
        ("referencedIdsPerPush", 16_384),
        ("textScalarsPerPush", 131_072),
        ("mergeWorkUnitsPerPush", 65_536),
    ]);
    for meter in [
        "operationsPerPush",
        "distinctFieldsPerPush",
        "distinctContainersPerPush",
        "canonicalValueNodesPerPush",
        "referencedIdsPerPush",
        "textScalarsPerPush",
        "mergeWorkUnitsPerPush",
    ] {
        if metrics[meter] > limits[meter] {
            return Err(limit(meter));
        }
    }
    Ok(metrics)
}

/// A frame the review accepts at one of its exact boundaries. The shipped decoder has to accept it
/// too: a bound it enforced one lower would refuse a frame the corpus fixes as legal, and nothing
/// in the corpus would say so.
fn accepted_by_both(frame: &[u8]) -> bool {
    read_complete_group_bytes(frame).0.is_ok() && merge::decode_group(frame).is_ok()
}

fn write_vu32(bytes: &mut [u8], cursor: &mut usize, value: u32) {
    let encoded = merge::bytes::varint(u64::from(value));
    bytes[*cursor..*cursor + encoded.len()].copy_from_slice(&encoded);
    *cursor += encoded.len();
}

fn raw_boundary_group() -> Vec<u8> {
    let mut bytes = vec![0_u8; 262_144];
    let declared = u32::try_from(bytes.len()).unwrap().to_be_bytes();
    bytes[..4].copy_from_slice(&declared);
    bytes[19] = 1;
    bytes[36..68].fill(0x42);
    bytes[68..70].copy_from_slice(&2_u16.to_be_bytes());
    let mut cursor = 70;
    for length in [196_604_u32, 65_458] {
        bytes[cursor..cursor + 3].copy_from_slice(&[1, 0, 6]);
        cursor += 3;
        write_vu32(&mut bytes, &mut cursor, length);
        cursor += length as usize;
    }
    assert_eq!(cursor, bytes.len());
    bytes
}

fn push_vu32(bytes: &mut Vec<u8>, value: u32) {
    merge::bytes::write_varint(u64::from(value), bytes);
}

fn complete_group(body: &[u8], operation_count: u16) -> Vec<u8> {
    let mut bytes = vec![0_u8; 70];
    bytes[19] = 1;
    bytes[36..68].fill(0x42);
    bytes[68..70].copy_from_slice(&operation_count.to_be_bytes());
    bytes.extend_from_slice(body);
    let declared = u32::try_from(bytes.len()).unwrap().to_be_bytes();
    bytes[..4].copy_from_slice(&declared);
    bytes
}

fn fixed_id(width: usize, counter: u64) -> Vec<u8> {
    let mut bytes = vec![0_u8; width];
    bytes[15] = 1;
    bytes[16..24].copy_from_slice(&counter.to_be_bytes());
    bytes
}

fn group_expected_matches(expected: &Expected, result: Result<()>, allocations: usize, name: &str) {
    match result {
        Ok(()) => assert_eq!(expected.status, "valid", "{name}"),
        Err(error) => {
            assert_eq!(expected.status, "rejected", "{name}");
            assert_eq!(expected.code.as_deref(), Some(error.code.name()), "{name}");
            assert_eq!(expected.meter.as_deref(), error.meter, "{name}");
            if expected.allocations.is_some() {
                assert_eq!(expected.allocations, Some(allocations), "{name}");
            }
        }
    }
}

fn operation_id(bytes: &[u8]) -> String {
    let actor = hex(&bytes[..16]);
    let counter = u64::from_be_bytes(bytes[16..24].try_into().expect("eight counter bytes"));
    format!("{actor}:{counter}:{}", bytes[24])
}

#[expect(clippy::too_many_lines)]
fn decode_semantic_group(
    value: &str,
    root_kind: ContainerKind,
) -> std::result::Result<(Group, Vec<Container>), &'static str> {
    let bytes = decode_hex(value);
    assert_eq!(
        u32::from_be_bytes(bytes[..4].try_into().expect("four length bytes")) as usize,
        bytes.len()
    );
    let actor_id = hex(&bytes[4..20]);
    let counter = u64::from_be_bytes(bytes[20..28].try_into().expect("eight counter bytes"));
    let epoch = u64::from_be_bytes(bytes[28..36].try_into().expect("eight epoch bytes"));
    let operation_count = u16::from_be_bytes([bytes[68], bytes[69]]);
    let group_id = format!("{actor_id}:{counter}");
    let create_id = format!("{group_id}:0");
    let mut reader = Reader::new(&bytes[70..]);
    assert_eq!(reader.byte().expect("create tag"), 0);
    assert_eq!(reader.byte().expect("count kind"), 1);
    let mut publications = Vec::new();
    let mut trailing_operations = Vec::new();
    for ordinal in 1..operation_count {
        let id = format!("{group_id}:{ordinal}");
        match reader.byte().expect("semantic operation tag") {
            publication_tag @ (1 | 4) => {
                assert_eq!(reader.byte().expect("root address"), 0);
                let value_tag = reader.byte().expect("container value tag");
                let (path, wrap_array) = if value_tag == 7 {
                    (Vec::new(), false)
                } else {
                    assert_eq!(value_tag, 8);
                    assert_eq!(reader.vu32().expect("array item count"), 1);
                    assert_eq!(reader.byte().expect("nested container value tag"), 7);
                    (
                        vec![ValuePathSegment::Index(ValuePathIndex {
                            index: "0".to_owned(),
                        })],
                        true,
                    )
                };
                let referenced = reader.fixed(25).expect("fixed container ref");
                assert_eq!(operation_id(referenced), create_id);
                let container_value = CanonicalValue::Container {
                    container_id: create_id.clone(),
                    kind: ContainerKind::Count,
                };
                let value = if wrap_array {
                    CanonicalValue::Array {
                        items: vec![container_value],
                    }
                } else {
                    container_value
                };
                if publication_tag == 1 {
                    publications.push((id.clone(), path));
                    trailing_operations.push(Operation::RegisterAssign {
                        id,
                        container_id: "field".to_owned(),
                        value,
                    });
                } else {
                    trailing_operations.push(Operation::SetRetract {
                        id,
                        container_id: "field".to_owned(),
                        value,
                    });
                }
            }
            2 => {
                assert_eq!(reader.byte().expect("dynamic address tag"), 1);
                assert_eq!(
                    operation_id(reader.fixed(25).expect("dynamic address")),
                    create_id
                );
                let delta = reader.integer().expect("count delta");
                trailing_operations.push(Operation::CountAdd {
                    id,
                    container_id: create_id.clone(),
                    delta,
                });
            }
            tag => panic!("unsupported semantic fixture operation tag {tag}"),
        }
    }
    let owner = match publications.as_slice() {
        [] => return Err("ownerMissing"),
        [owner] => owner,
        [_, _, ..] => return Err("ownerNotUnique"),
    };
    let mut operations = vec![Operation::ContainerCreate {
        id: create_id.clone(),
        kind: ContainerKind::Count,
        owner: ContainerOwner {
            operation_id: owner.0.clone(),
            path: owner.1.clone(),
        },
    }];
    operations.extend(trailing_operations);
    assert!(reader.bytes.done());
    Ok((
        Group {
            id: group_id,
            actor_id,
            counter: counter.to_string(),
            epoch: epoch.to_string(),
            dependency_group_ids: Vec::new(),
            context_root: None,
            context: Vec::new(),
            operations,
        },
        vec![Container {
            id: "field".to_owned(),
            kind: root_kind,
        }],
    ))
}

#[test]
fn rust_independently_reviews_production_values() {
    let corpus: ValueCorpus = read("value.json");
    for vector in corpus.cases {
        let (result, allocations) = read_value(&vector.input_hex);
        expected_matches(&vector.expected, result, Some(allocations), &vector.name);
    }
    for vector in corpus.author_strings {
        let bytes = decode_hex(&vector.utf16_hex);
        let units: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        match String::from_utf16(&units) {
            Ok(value) => {
                assert_eq!(vector.expected.status, "valid", "{}", vector.name);
                assert_eq!(
                    vector.expected.utf8_hex.as_deref(),
                    Some(hex(value.as_bytes()).as_str()),
                    "{}",
                    vector.name
                );
            }
            Err(_) => assert_eq!(
                vector.expected.code.as_deref(),
                Some(Code::InvalidUnicode.name()),
                "{}",
                vector.name
            ),
        }
    }
    for vector in corpus.equality {
        read_value(&vector.left_hex).0.expect("left is valid");
        read_value(&vector.right_hex).0.expect("right is valid");
        assert_eq!(
            decode_hex(&vector.left_hex) == decode_hex(&vector.right_hex),
            vector.equal,
            "{}",
            vector.name
        );
    }
}

#[test]
fn rust_independently_reviews_production_operations() {
    let corpus: OperationCorpus = read("operation.json");
    assert_eq!(corpus.semantic_cases.len(), 7);
    for vector in corpus.cases {
        let (result, allocations) = read_operation(&vector.input_hex);
        expected_matches(&vector.expected, result, Some(allocations), &vector.name);
    }
    for vector in corpus.group_cases {
        let (result, allocations) = read_complete_group(&vector.full_hex);
        group_expected_matches(&vector.expected, result, allocations, &vector.name);
    }
    for vector in corpus.semantic_cases {
        let decoded = decode_semantic_group(&vector.full_hex, vector.root_kind);
        if let SemanticExpected::Rejected { code, cause } = &vector.expected {
            if let Err(actual) = decoded {
                assert_eq!(code, "invalidGroup", "{}", vector.name);
                assert_eq!(actual, cause, "{}", vector.name);
                continue;
            }
        }
        let (group, containers) = decoded.expect("valid production ownership derivation");
        let bytes = codec_reference::encode_group(&group).expect("readable group is canonical");
        let mut subject = semantic_reference::SemanticSubject::new(group.epoch.clone(), containers);
        match vector.expected {
            SemanticExpected::Valid { observation } => {
                assert_eq!(
                    subject.deliver(&bytes),
                    Ok(DeliveryOutcome::Applied {
                        activated: Vec::new()
                    }),
                    "{}",
                    vector.name
                );
                assert_eq!(subject.observe(), observation, "{}", vector.name);
            }
            SemanticExpected::Rejected { cause, .. } => {
                let error = subject.deliver(&bytes).expect_err("group must be rejected");
                let semantic_reference::DeliveryError::Semantic(error) = error else {
                    panic!("{} failed in the readable codec", vector.name);
                };
                assert_eq!(error.code(), cause, "{}", vector.name);
            }
        }
    }
}

#[test]
fn production_group_resolves_container_reference_kinds_recursively() {
    let corpus: serde_json::Value = read("../observation/cases.json");
    let vector = &corpus["cases"][0];
    let bytes = decode_hex(
        vector["expectedGroupHex"]
            .as_str()
            .expect("observation group hex"),
    );
    let group = merge::decode_group(&bytes).expect("observation group decodes");
    let root_reference = group
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::MapAssign { value, .. } => Some(value),
            _ => None,
        })
        .expect("root tree reference");
    assert!(matches!(
        root_reference,
        CanonicalValue::Container {
            kind: ContainerKind::Tree,
            ..
        }
    ));
    let nested_reference = group
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::TreeInsert {
                value: CanonicalValue::Object { entries },
                ..
            } => entries.first().map(|entry| &entry.value),
            _ => None,
        })
        .expect("nested text reference");
    assert!(matches!(
        nested_reference,
        CanonicalValue::Container {
            kind: ContainerKind::Text,
            ..
        }
    ));
}

#[test]
fn rust_accepts_exact_raw_and_value_boundaries_before_rejecting_raw_one_over() {
    let boundary = raw_boundary_group();
    assert!(accepted_by_both(&boundary));
    let mut over = boundary;
    over.push(0);
    let declared = u32::try_from(over.len()).unwrap().to_be_bytes();
    over[..4].copy_from_slice(&declared);
    let (result, allocations) = read_complete_group_bytes(&over);
    let error = result.expect_err("raw one-over must reject");
    assert_eq!(error.code, Code::LimitExceeded);
    assert_eq!(error.meter, Some("rawGroupBytes"));
    assert_eq!(allocations, 0);
}

#[test]
fn rust_enforces_every_aggregate_decoded_group_meter_at_its_exact_boundary() {
    let assert_meter = |bytes: Vec<u8>, meter: &'static str| {
        let error = read_complete_group_bytes(&bytes)
            .0
            .expect_err("one-over group meter must reject");
        assert_eq!(error.code, Code::LimitExceeded);
        assert_eq!(error.meter, Some(meter));
    };

    let mut exact_nodes = vec![1, 0, 8];
    push_vu32(&mut exact_nodes, 8192);
    for _ in 0..8192 {
        exact_nodes.extend_from_slice(&[8, 0]);
    }
    assert!(accepted_by_both(&complete_group(&exact_nodes, 1)));
    let mut one_over_nodes = exact_nodes;
    *one_over_nodes.last_mut().expect("last empty array count") = 1;
    one_over_nodes.push(0);
    assert_meter(
        complete_group(&one_over_nodes, 1),
        "canonicalValueNodesPerGroup",
    );

    let mut retract = vec![11, 0];
    push_vu32(&mut retract, 4096);
    for counter in 1..=4096 {
        retract.extend_from_slice(&fixed_id(27, counter));
    }
    let mut exact_references = retract.clone();
    exact_references.extend_from_slice(&retract);
    assert!(accepted_by_both(&complete_group(&exact_references, 2)));
    let mut one_over_references = exact_references;
    one_over_references.extend_from_slice(&[11, 0, 1]);
    one_over_references.extend_from_slice(&fixed_id(27, 1));
    assert_meter(
        complete_group(&one_over_references, 3),
        "referencedIdsPerGroup",
    );

    let insert = |length: usize| {
        let mut operation = vec![10, 0, 0];
        push_vu32(
            &mut operation,
            u32::try_from(length).expect("test string length fits u32"),
        );
        operation.resize(operation.len() + length, b'a');
        operation
    };
    let half_text = insert(16_384);
    let mut exact_text = half_text.clone();
    exact_text.extend_from_slice(&half_text);
    assert!(accepted_by_both(&complete_group(&exact_text, 2)));
    let mut one_over_text = exact_text;
    one_over_text.extend_from_slice(&insert(1));
    assert_meter(complete_group(&one_over_text, 3), "textScalarsPerGroup");

    let target = |counter: u64| {
        let mut operation = vec![1, 1];
        operation.extend_from_slice(&fixed_id(25, counter));
        operation.push(0);
        operation
    };
    let mut exact_containers = Vec::new();
    for counter in 1..=64 {
        exact_containers.extend_from_slice(&target(counter));
    }
    assert!(accepted_by_both(&complete_group(&exact_containers, 64)));
    let mut one_over_containers = exact_containers;
    one_over_containers.extend_from_slice(&target(65));
    assert_meter(
        complete_group(&one_over_containers, 65),
        "containersTouchedPerGroup",
    );
}

proptest! {
    #[test]
    fn rust_complete_group_reader_never_panics_or_allocates_proportionally(
        body in proptest::collection::vec(any::<u8>(), 0..2048)
    ) {
        let mut bytes = vec![0_u8; 70 + body.len()];
        let declared = u32::try_from(bytes.len()).unwrap().to_be_bytes();
        bytes[..4].copy_from_slice(&declared);
        bytes[19] = 1;
        bytes[36..68].fill(0x42);
        bytes[68..70].copy_from_slice(&1_u16.to_be_bytes());
        bytes[70..].copy_from_slice(&body);
        let (_, allocations) = read_complete_group_bytes(&bytes);
        prop_assert!(allocations <= bytes.len());
        prop_assert!(shipped_operation_count_matches_the_prelude(&bytes));
    }

    #[test]
    fn rust_complete_group_reader_never_panics_for_arbitrary_frames(
        bytes in proptest::collection::vec(any::<u8>(), 0..2048)
    ) {
        let (_, allocations) = read_complete_group_bytes(&bytes);
        prop_assert!(allocations <= bytes.len());
        prop_assert!(shipped_operation_count_matches_the_prelude(&bytes));
    }
}

/// Runs the shipped decoder over the same arbitrary frames, which is what makes them arbitrary
/// frames for it too, and holds it to the one thing an accepted frame always says about itself: it
/// carries the operations its prelude counted.
fn shipped_operation_count_matches_the_prelude(bytes: &[u8]) -> bool {
    match merge::decode_group(bytes) {
        Ok(group) => {
            group.operations.len() == usize::from(u16::from_be_bytes([bytes[68], bytes[69]]))
        }
        Err(_) => true,
    }
}

fn assert_final_lineage_mutants(vector: &LineageKeyVector) {
    let (kind, body) = lineage_body_for_mutant(&vector.field_lineage, false);
    let (_, utf16_body) = lineage_body_for_mutant(&vector.field_lineage, true);
    let domain = domain::FIELD_LINEAGE_KEY;
    let body_length = u32::try_from(body.len())
        .expect("fixture body fits u32")
        .to_be_bytes();
    let utf16_body_length = u32::try_from(utf16_body.len())
        .expect("fixture body fits u32")
        .to_be_bytes();
    let label = match &vector.field_lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => format!("{table}:{hosted_row_id}:{field}"),
        FieldLineage::Provisional { .. } => unreachable!("selected final lineage"),
    };
    let label_length = u32::try_from(label.len())
        .expect("fixture label fits u32")
        .to_be_bytes();
    let mutants = [
        (
            "utf16ComponentLengths",
            lineage_mutant_hash(&[domain, &[kind], &utf16_body_length, &utf16_body]),
            "550fa14c7f9f56e351d66e641b35a34505f416084f1983eea25040eb98775e7c",
        ),
        (
            "omittedDomain",
            lineage_mutant_hash(&[&[kind], &body_length, &body]),
            "049839e7baaca92d0a99376c19177eb17a0968f0145be69d8b0ecfeb148a3be6",
        ),
        (
            "omittedKind",
            lineage_mutant_hash(&[domain, &body_length, &body]),
            "e287f7a96bcdf9a2c6e34b9a8115d3d4af8b4dcc622cd6930bc72da39d014b5b",
        ),
        (
            "omittedBodyLength",
            lineage_mutant_hash(&[domain, &[kind], &body]),
            "71052bd38ff41361f5e75aed2ff4317d4c8ec9df4c880efe316ae5b85ef70152",
        ),
        (
            "labelShortcut",
            lineage_mutant_hash(&[domain, &[kind], &label_length, label.as_bytes()]),
            "b226c7327856dbb88106ff606eec213d0b465354a9cf156ac54069de47e5e80e",
        ),
    ];
    for (name, actual, expected_mutant) in mutants {
        assert_eq!(actual, expected_mutant, "{name}");
        assert_ne!(actual, vector.expected_key_hex, "{name}");
    }
}

fn assert_lineage_key_vectors(corpus: &WorkloadCorpus) {
    assert_eq!(corpus.lineage_key_cases.len(), 2);
    for vector in &corpus.lineage_key_cases {
        assert_eq!(
            hex(&field_lineage_key(&vector.field_lineage).expect("valid fixture lineage")),
            vector.expected_key_hex,
            "{}",
            vector.name
        );
    }
    let final_vector = corpus
        .lineage_key_cases
        .iter()
        .find(|vector| matches!(vector.field_lineage, FieldLineage::Final { .. }))
        .expect("multilingual final lineage vector");
    assert_final_lineage_mutants(final_vector);

    let provisional_vector = corpus
        .lineage_key_cases
        .iter()
        .find(|vector| matches!(vector.field_lineage, FieldLineage::Provisional { .. }))
        .expect("provisional lineage vector");
    let (_, body) = lineage_body_for_mutant(&provisional_vector.field_lineage, false);
    let body_length = u32::try_from(body.len())
        .expect("fixture body fits u32")
        .to_be_bytes();
    assert_ne!(
        lineage_mutant_hash(&[domain::FIELD_LINEAGE_KEY, &[0], &body_length, &body,]),
        provisional_vector.expected_key_hex,
        "provisional kind tag is hash-significant"
    );
}

#[test]
fn rust_independently_reviews_workload_precedence_and_allocations() {
    let corpus: WorkloadCorpus = read("workload.json");
    assert_lineage_key_vectors(&corpus);
    assert_eq!(
        corpus.precedence,
        [
            "rawPushMergeBytes",
            "groupsPerPush",
            "operationsPerPush",
            "distinctFieldsPerPush",
            "distinctContainersPerPush",
            "canonicalValueNodesPerPush",
            "referencedIdsPerPush",
            "textScalarsPerPush",
            "mergeWorkUnitsPerPush",
        ]
    );
    for vector in corpus.push_cases {
        let mut digest = Sha256::new();
        for member in &vector.members {
            digest.update(member.bytes());
        }
        assert_eq!(
            hex(&digest.finalize()),
            vector.expected_frame_sha256,
            "{}",
            vector.name
        );
        match (measure_push(&vector.members), vector.expected) {
            (Ok(actual), PushExpected::Valid { metrics }) => {
                if let Some(metrics) = metrics {
                    assert_eq!(actual, metrics, "{}", vector.name);
                }
            }
            (Err(error), PushExpected::Rejected { code, meter }) => {
                assert_eq!(error.code.name(), code, "{}", vector.name);
                assert_eq!(error.meter, Some(meter.as_str()), "{}", vector.name);
            }
            (actual, expected) => panic!("{}: {actual:?} did not match {expected:?}", vector.name),
        }
    }
    for vector in corpus.allocation_cases {
        let (result, allocations) = if vector.kind == "value" {
            read_value(&vector.input_hex)
        } else {
            read_operation(&vector.input_hex)
        };
        expected_matches(&vector.expected, result, Some(allocations), &vector.name);
    }
}

#[test]
fn rust_push_meter_walks_the_deeply_nested_container_ref() {
    let corpus: WorkloadCorpus = read("workload.json");
    let vector = corpus
        .push_cases
        .iter()
        .find(|vector| vector.name.starts_with("deep nested ref"))
        .expect("deep nested reference case");
    let member = &vector.members[0];
    let measured = measure_push(&vector.members).expect("nested reference push is valid");
    assert_eq!(measured["canonicalValueNodesPerPush"], 17);
    assert_eq!(measured["distinctContainersPerPush"], 2);
    assert_eq!(measured["mergeWorkUnitsPerPush"], 20);

    let mut without_ref = member.bytes();
    without_ref.truncate(without_ref.len() - 25);
    *without_ref.last_mut().expect("container ref tag") = 0;
    let declared = u32::try_from(without_ref.len()).unwrap().to_be_bytes();
    without_ref[..4].copy_from_slice(&declared);
    let mutated = PushMember {
        field_lineage: member.field_lineage.clone(),
        recipe: vec![FrameRecipe {
            hex: Some(hex(&without_ref)),
            repeat_hex: None,
            count: None,
            scalar_series: None,
        }],
    };
    let measured = measure_push(&[mutated]).expect("nested null push is valid");
    assert_eq!(measured["canonicalValueNodesPerPush"], 17);
    assert_eq!(measured["distinctContainersPerPush"], 1);
    assert_eq!(measured["mergeWorkUnitsPerPush"], 19);
}

/// The shipped decoder read as a second subject over the bytes this file already reviews.
///
/// `Reader` above is an independent reading of the wire grammar, written from the corpus. It is not
/// what a replica runs: that is `merge::decode_group`. A corpus that reaches only the review
/// proves the review, so both are pointed at every frame and their answers compared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Accepted,
    Refused(Code),
}

fn reviewed_verdict(result: &Result<()>) -> Verdict {
    match result {
        Ok(()) => Verdict::Accepted,
        Err(failure) => Verdict::Refused(failure.code),
    }
}

fn shipped_verdict(result: &std::result::Result<Group, merge::WireError>) -> Verdict {
    use merge::WireError;
    match result {
        Ok(_) => Verdict::Accepted,
        Err(error) => Verdict::Refused(match error {
            WireError::Truncated => Code::Truncated,
            WireError::DeclaredLengthMismatch => Code::DeclaredLengthMismatch,
            WireError::ZeroActor => Code::ZeroActor,
            WireError::EmptyGroup => Code::EmptyGroup,
            WireError::UnknownTag => Code::UnknownTag,
            WireError::NonCanonical => Code::NonCanonical,
            WireError::ScalarOffsetOverflow => Code::ScalarOffsetOverflow,
            WireError::LimitExceeded => Code::LimitExceeded,
            WireError::TrailingBytes => Code::TrailingBytes,
        }),
    }
}

/// Where `src/wire.rs` answers something other than what this review — and
/// `packages/embedded/src/merge/value.ts`, the decoder that ships beside it — answers for the same
/// bytes.
///
/// Three of these are acceptances, and each of the three is a value with two encodings: a
/// noncanonical NaN, an unordered object, a repeated object key. A group carrying one decodes on a
/// Rust replica and is refused on a TypeScript one, which is the divergence `wire.rs` opens by
/// saying it exists to prevent. They are listed rather than absorbed by a looser assertion so that
/// closing one breaks its entry here.
#[expect(clippy::match_same_arms)]
fn shipped_divergence(name: &str) -> Option<Verdict> {
    Some(match name {
        // `wire.rs` has no `InvalidUtf8`; `read_string` folds a bad string into `NonCanonical`.
        "invalid UTF-8" => Verdict::Refused(Code::NonCanonical),
        // `value.ts` caps a bigint magnitude at thirty-two bytes. `wire.rs` reads the descriptor's
        // full seven-bit length, so a reserved descriptor is a width it tries to honour and the
        // frame runs out first. A wider magnitude with the bytes behind it is simply accepted.
        "bigint reserved descriptor" => Verdict::Refused(Code::Truncated),
        "noncanonical NaN" | "object keys out of order" | "duplicate object key" => {
            Verdict::Accepted
        }
        // `read_operation` falls through to `read_addressed`, which reads the container address
        // before it judges the tag, so a short frame runs out before the tag is refused.
        "unknown operation tag" => Verdict::Refused(Code::Truncated),
        _ => return None,
    })
}

fn assert_shipped_agrees(name: &str, frame: &[u8]) -> Option<Group> {
    let reviewed = reviewed_verdict(&read_complete_group_bytes(frame).0);
    let shipped = merge::decode_group(frame);
    assert_eq!(
        shipped_verdict(&shipped),
        shipped_divergence(name).unwrap_or(reviewed),
        "{name}"
    );
    shipped.ok()
}

/// Every prelude field the shipped decoder claims to have read, checked against the bytes it read
/// them from. Ordinals are positional rather than carried, so two decoders cannot disagree about
/// which operation is which unless one of them is counting wrong.
fn assert_frame_identity(name: &str, frame: &[u8], group: &Group) {
    assert_eq!(group.actor_id, hex(&frame[4..20]), "{name}");
    assert_eq!(
        group.counter,
        u64::from_be_bytes(frame[20..28].try_into().expect("eight counter bytes")).to_string(),
        "{name}"
    );
    assert_eq!(
        group.epoch,
        u64::from_be_bytes(frame[28..36].try_into().expect("eight epoch bytes")).to_string(),
        "{name}"
    );
    assert_eq!(
        group.id,
        format!("{}:{}", group.actor_id, group.counter),
        "{name}"
    );
    assert_eq!(
        group.context_root.map(|root| hex(&root)),
        Some(hex(&frame[36..68])),
        "{name}"
    );
    assert_eq!(
        group.operations.len(),
        usize::from(u16::from_be_bytes([frame[68], frame[69]])),
        "{name}"
    );
    for (ordinal, operation) in group.operations.iter().enumerate() {
        assert_eq!(operation.id(), format!("{}:{ordinal}", group.id), "{name}");
    }
}

/// The smallest complete frame that carries one operation body.
fn framed_operation(body: &[u8]) -> Vec<u8> {
    complete_group(body, 1)
}

/// The smallest complete frame that carries one value: a register assignment at the field root.
fn framed_value(value: &[u8]) -> Vec<u8> {
    let mut body = vec![0x01_u8, 0x00];
    body.extend_from_slice(value);
    complete_group(&body, 1)
}

impl Code {
    fn named(text: &str) -> Self {
        [
            Self::DeclaredLengthMismatch,
            Self::EmptyGroup,
            Self::InvalidUnicode,
            Self::InvalidUtf8,
            Self::LimitExceeded,
            Self::NonCanonical,
            Self::ScalarOffsetOverflow,
            Self::TrailingBytes,
            Self::Truncated,
            Self::UnknownTag,
            Self::ZeroActor,
        ]
        .into_iter()
        .find(|code| code.name() == text)
        .unwrap_or_else(|| panic!("unknown corpus code {text}"))
    }
}

fn fixture_verdict(expected: &Expected) -> Verdict {
    if expected.status == "valid" {
        return Verdict::Accepted;
    }
    Verdict::Refused(Code::named(
        expected
            .code
            .as_deref()
            .expect("a rejected vector names a code"),
    ))
}

#[test]
fn the_shipped_decoder_reads_every_complete_production_frame() {
    let operations: OperationCorpus = read("operation.json");
    for vector in &operations.group_cases {
        let frame = decode_hex(&vector.full_hex);
        if let Some(group) = assert_shipped_agrees(&vector.name, &frame) {
            assert_frame_identity(&vector.name, &frame, &group);
        }
    }
    for vector in &operations.semantic_cases {
        let frame = decode_hex(&vector.full_hex);
        let group = assert_shipped_agrees(&vector.name, &frame)
            .unwrap_or_else(|| panic!("{}: the semantic frames are complete", vector.name));
        assert_frame_identity(&vector.name, &frame, &group);
    }

    let workload: WorkloadCorpus = read("workload.json");
    let mut frames = 0_usize;
    let mut operation_count = 0_usize;
    for vector in &workload.push_cases {
        for (at, member) in vector.members.iter().enumerate() {
            let name = format!("{} member {at}", vector.name);
            let frame = member.bytes();
            if let Some(group) = assert_shipped_agrees(&name, &frame) {
                assert_frame_identity(&name, &frame, &group);
                operation_count += group.operations.len();
            }
            frames += 1;
        }
    }
    // The push corpus is the largest fixture in the protocol tree; a count that quietly fell to a
    // handful would leave this test passing on nothing.
    assert!(frames > 600, "{frames} push member frames");
    assert!(operation_count > 1_000, "{operation_count} operations");
}

/// the rule: a create takes its owner from exactly one publication of its ref in the
/// same group. The corpus fixes the cases where there are none, one, and several; both decoders
/// have to reach the same owner from the same bytes, or one replica activates a container the other
/// leaves inert.
#[test]
fn both_decoders_derive_the_same_container_owner() {
    let corpus: OperationCorpus = read("operation.json");
    let mut derived = 0_usize;
    let mut undecided = 0_usize;
    for vector in &corpus.semantic_cases {
        let group = merge::decode_group(&decode_hex(&vector.full_hex))
            .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        let Some(Operation::ContainerCreate { id, owner, .. }) = group
            .operations
            .iter()
            .find(|operation| matches!(operation, Operation::ContainerCreate { .. }))
        else {
            panic!("{}: the semantic vectors open with a create", vector.name);
        };
        if let Ok((reviewed, _)) = decode_semantic_group(&vector.full_hex, vector.root_kind) {
            let Operation::ContainerCreate {
                owner: expected, ..
            } = &reviewed.operations[0]
            else {
                panic!("{}: the reviewed group opens with a create", vector.name);
            };
            // Both decoders retain the same actor bytes, ordinal, and owner path.
            assert_eq!(
                Some(expected.operation_id.as_str()),
                Some(owner.operation_id.as_str()),
                "{}",
                vector.name
            );
            assert_eq!(&expected.path, &owner.path, "{}", vector.name);
            derived += 1;
        } else {
            assert_eq!(&owner.operation_id, id, "{}", vector.name);
            assert!(owner.path.is_empty(), "{}", vector.name);
            undecided += 1;
        }
    }
    assert!(derived >= 2 && undecided >= 2, "{derived} {undecided}");
}

#[test]
fn the_shipped_decoder_agrees_on_every_production_value_and_operation_vector() {
    let check = |name: &str, expected: &Expected, frame: &[u8]| {
        // The wrapper has to be transparent to the review before the shipped decoder's answer means
        // anything: a frame that changed the verdict would be testing the wrapper.
        assert_eq!(
            reviewed_verdict(&read_complete_group_bytes(frame).0),
            fixture_verdict(expected),
            "{name}: framing changed the reviewed verdict"
        );
        assert_shipped_agrees(name, frame);
    };

    let values: ValueCorpus = read("value.json");
    for vector in &values.cases {
        check(
            &vector.name,
            &vector.expected,
            &framed_value(&decode_hex(&vector.input_hex)),
        );
    }
    let operations: OperationCorpus = read("operation.json");
    for vector in &operations.cases {
        check(
            &vector.name,
            &vector.expected,
            &framed_operation(&decode_hex(&vector.input_hex)),
        );
    }
    let workload: WorkloadCorpus = read("workload.json");
    for vector in &workload.allocation_cases {
        let body = decode_hex(&vector.input_hex);
        let frame = if vector.kind == "value" {
            framed_value(&body)
        } else {
            framed_operation(&body)
        };
        check(&vector.name, &vector.expected, &frame);
    }
}

/// The equality pairs read as decoded values rather than as the bytes they arrived in.
///
/// `rust_independently_reviews_production_values` compares the two hex strings to each other, which
/// says something about the corpus and nothing about a decoder. What the pairs are for is the values
/// behind them: a decoder that dropped the sign of a zero, normalized a string, or read an integer
/// as a float still agrees with itself byte for byte and still fails these.
#[test]
fn the_shipped_decoder_keeps_every_production_equality_pair_apart() {
    let corpus: ValueCorpus = read("value.json");
    let decoded = |input: &str| {
        let mut group = merge::decode_group(&framed_value(&decode_hex(input)))
            .unwrap_or_else(|error| panic!("{input}: {error:?}"));
        let Operation::RegisterAssign { value, .. } = group.operations.remove(0) else {
            panic!("the wrapper is a register assignment");
        };
        value
    };
    assert_eq!(corpus.equality.len(), 5);
    for vector in &corpus.equality {
        assert_eq!(
            decoded(&vector.left_hex) == decoded(&vector.right_hex),
            vector.equal,
            "{}",
            vector.name
        );
    }
}

/// An object counts its own entries and its own depth.
///
/// Both bounds are fixed by the corpus with arrays — an exact 8,192-item array above, a
/// seventeen-level array nesting in `value.json` — so a decoder that let objects nest without
/// counting, or that refused an object holding exactly as many entries as the grammar allows,
/// passes every vector there is. An object at its entry maximum is a value a peer may legally send.
#[test]
fn the_shipped_decoder_bounds_an_object_where_it_bounds_an_array() {
    let mut exact_entries = vec![9_u8];
    push_vu32(&mut exact_entries, 1_024);
    for key in 0..1_024 {
        let key = format!("{key:04}");
        push_vu32(&mut exact_entries, u32::try_from(key.len()).unwrap());
        exact_entries.extend_from_slice(key.as_bytes());
        exact_entries.push(0);
    }
    assert!(accepted_by_both(&framed_value(&exact_entries)));

    let nested = |levels: usize| {
        let mut value = vec![0_u8];
        for _ in 0..levels {
            let mut wrapper = vec![9_u8];
            push_vu32(&mut wrapper, 1);
            push_vu32(&mut wrapper, 1);
            wrapper.push(b'k');
            wrapper.extend_from_slice(&value);
            value = wrapper;
        }
        framed_value(&value)
    };
    assert!(accepted_by_both(&nested(16)));
    let one_over = nested(17);
    let error = read_complete_group_bytes(&one_over)
        .0
        .expect_err("seventeen levels of object is one over");
    assert_eq!(error.code, Code::LimitExceeded);
    assert_eq!(error.meter, Some("valueNesting"));
    assert_eq!(
        merge::decode_group(&one_over),
        Err(merge::WireError::LimitExceeded)
    );
}

/// The shipped encoder writes back the exact bytes the corpus fixes for every value it accepts.
///
/// `encode_group` is a transcription of `decode_group`'s grammar, so decoding and re-encoding proves
/// only that the two transcribe each other. The corpus is the third party: these are the bytes the
/// TypeScript merge codec writes for the same values.
#[test]
fn the_shipped_encoder_writes_back_every_valid_production_value_vector() {
    let corpus: ValueCorpus = read("value.json");
    let expected_count = corpus
        .cases
        .iter()
        .filter(|vector| vector.expected.status == "valid")
        .count();
    let header = merge::GroupHeader {
        actor: [0x11; 16],
        counter: 7,
        epoch: 3,
        context_root: [0x22; 32],
        context: Vec::new(),
    };
    let mut written = 0_usize;
    for vector in &corpus.cases {
        if vector.expected.status != "valid" {
            continue;
        }
        let frame = framed_value(&decode_hex(&vector.input_hex));
        let group = merge::decode_group(&frame)
            .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        let Operation::RegisterAssign { value, .. } = &group.operations[0] else {
            panic!("{}: the wrapper is a register assignment", vector.name);
        };
        let authored = merge::encode_group(
            &header,
            &[merge::AuthoredOperation::RegisterAssign {
                container: None,
                value: value.clone(),
            }],
        )
        .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        // Seventy prelude bytes, then the operation tag and the root address.
        assert_eq!(hex(&authored[72..]), vector.input_hex, "{}", vector.name);
        written += 1;
    }
    assert_eq!(written, expected_count);
}

/// Both mark boundaries travel as two bits of one byte, and that byte is the last byte of the
/// operation. A decoder that read one bit for both, or read them the other way round, still
/// round-trips every frame it wrote; what it cannot do is agree with these vectors.
#[test]
fn the_shipped_decoder_reads_both_mark_boundaries_from_the_corpus_affinity_byte() {
    let corpus: OperationCorpus = read("operation.json");
    let mut marks = 0_usize;
    for vector in &corpus.cases {
        if vector.expected.status != "valid" {
            continue;
        }
        let body = decode_hex(&vector.input_hex);
        let bits = *body.last().expect("an operation has bytes");
        let mut group = merge::decode_group(&framed_operation(&body))
            .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        let (Operation::TextMarkAssign { affinity, .. }
        | Operation::TextMarkRetract { affinity, .. }) = group.operations.remove(0)
        else {
            continue;
        };
        let affinity = affinity.expect("both boundaries are always present on the wire");
        assert_eq!(
            affinity.start,
            boundary_of(bits & 0b10 != 0),
            "{}",
            vector.name
        );
        assert_eq!(
            affinity.end,
            boundary_of(bits & 0b01 != 0),
            "{}",
            vector.name
        );
        // Three of these vectors are named after their boundaries. The byte and the English have to
        // say the same thing before the byte is worth reading anything else out of.
        if let Some((start, end)) = vector
            .name
            .strip_prefix("text mark ")
            .and_then(|spelled| spelled.split_once(' '))
        {
            assert_eq!(affinity.start, named_boundary(start), "{}", vector.name);
            assert_eq!(affinity.end, named_boundary(end), "{}", vector.name);
        }
        marks += 1;
    }
    assert_eq!(marks, 5);
}

fn boundary_of(expands: bool) -> crate::protocol::MarkBoundaryAffinity {
    if expands {
        crate::protocol::MarkBoundaryAffinity::Expand
    } else {
        crate::protocol::MarkBoundaryAffinity::Fixed
    }
}

fn named_boundary(spelled: &str) -> crate::protocol::MarkBoundaryAffinity {
    match spelled {
        "fixed" => crate::protocol::MarkBoundaryAffinity::Fixed,
        "expand" => crate::protocol::MarkBoundaryAffinity::Expand,
        other => panic!("unknown boundary {other}"),
    }
}
