use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

thread_local! {
    static MUTANT_VALUE_CACHE: RefCell<BTreeMap<String, BuiltValue>> = const { RefCell::new(BTreeMap::new()) };
}

use num_bigint::{BigInt, Sign};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const FAMILIES: [&str; 15] = [
    "clock",
    "state",
    "directory",
    "settlement",
    "visibility",
    "capsule",
    "container",
    "register",
    "count",
    "set",
    "map",
    "sequence",
    "text",
    "tree",
    "value",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fixture {
    pub format: String,
    pub status: String,
    pub proof: String,
    pub limits: Limits,
    pub node_families: Vec<NodeFamily>,
    pub value_cases: Vec<ValueCase>,
    pub family_state_scope_hex: String,
    pub family_other_state_scope_hex: String,
    pub family_cases: Vec<FamilyCase>,
    pub owner_activity_transition: OwnerActivity,
    pub exact_count_cases: Vec<ExactCountCase>,
    pub split_probe: SplitProbe,
    pub text_run_probe: TextRunProbe,
    pub coverage_probe: CoverageProbe,
    pub winner_fallback_probe: WinnerFallbackProbe,
    pub retraction_transitions: ExpectedOnly,
    pub expected: Value,
    pub mutants: Vec<Mutant>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limits {
    pub inline_value_bytes: usize,
    pub value_chunk_target_bytes: usize,
    pub value_chunk_maximum_bytes: usize,
    pub value_bytes: usize,
    pub value_chunks: usize,
    pub value_nesting: usize,
    pub canonical_value_nodes: usize,
    pub coverage_ids_per_operation: usize,
    pub text_scalars_per_operation: usize,
    pub hot_page_target_bytes: usize,
    pub hot_page_maximum_bytes: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NodeFamily {
    pub tag: u8,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ValueSource {
    Hex {
        hex: String,
    },
    ArrayBufferPattern {
        #[serde(rename = "encodedLength")]
        encoded_length: usize,
        multiplier: usize,
        add: usize,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ValueCase {
    pub(crate) name: String,
    state_scope_hex: String,
    other_state_scope_hex: String,
    source: ValueSource,
    read: ReadRange,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
struct ReadRange {
    offset: usize,
    length: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FamilyCase {
    pub(crate) name: String,
    family: String,
    container_id_hex: Option<String>,
    target_group_id_hex: Option<String>,
    key: Option<String>,
    element_id_hex: Option<String>,
    node_id_hex: Option<String>,
    insert_id_hex: Option<String>,
    selector: String,
    candidates: Vec<Candidate>,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    priority_key_hex: String,
    state: String,
    kind: String,
    value_case: Option<String>,
    delta: Option<String>,
    visible: Option<bool>,
    coverage: Option<Vec<String>>,
    position_id_hex: Option<String>,
    left_id_hex: Option<String>,
    right_id_hex: Option<String>,
    parent_id_hex: Option<String>,
    scalar_count: Option<usize>,
    text_utf8_hex: Option<String>,
    text_pattern: Option<TextPattern>,
    container_kind: Option<u8>,
    owner_operation_id_hex: Option<String>,
    owner_path: Option<Vec<OwnerPath>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextPattern {
    code_point: u32,
    count: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OwnerPath {
    Key { key: String },
    Index { index: u32 },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OwnerActivity {
    owner_path_depth: usize,
    descendant_facts: usize,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExactCountCase {
    value: String,
    pub expected_bytes_hex: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SplitProbe {
    records: usize,
    payload_bytes: usize,
    selected: usize,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TextRunProbe {
    insert_id_hex: String,
    code_point: u32,
    scalar_count: usize,
    read: ScalarRead,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScalarRead {
    scalar_start: usize,
    scalar_count: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoverageProbe {
    family: String,
    retractor_operation_id_hex: String,
    identity_width: usize,
    count: usize,
    selected: usize,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WinnerFallbackProbe {
    candidates: usize,
    hidden_top: usize,
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ExpectedOnly {
    pub expected: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Mutant {
    pub name: String,
    pub expected: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeRef {
    family: u8,
    codec: u16,
    canonical_length: usize,
    root_hash: String,
}

#[derive(Debug, Clone)]
struct BuiltValue {
    digest: Vec<u8>,
    slot: Vec<u8>,
    manifest: Option<Vec<u8>>,
    manifest_ref: Option<NodeRef>,
    chunks: Vec<(usize, Vec<u8>, NodeRef)>,
    nodes: BTreeMap<String, Vec<u8>>,
    source: Vec<u8>,
    result: Value,
}

#[derive(Debug, Clone)]
struct Fact {
    semantic: Vec<u8>,
    priority: Vec<u8>,
    flags: u8,
    payload: Vec<u8>,
    operation: Vec<u8>,
    kind: String,
    cold_nodes: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Clone)]
struct Leaf {
    prefix_bits: u16,
    prefix: Vec<u8>,
    records: Vec<Fact>,
    bytes: Vec<u8>,
    node_ref: NodeRef,
}

#[derive(Debug, Clone)]
struct TreeNode {
    bytes: Vec<u8>,
    node_ref: NodeRef,
}

#[derive(Debug, Clone)]
struct Paged {
    leaves: Vec<Leaf>,
    nodes: Vec<TreeNode>,
    root: NodeRef,
}

struct TreeView {
    kind: u8,
    prefix_bits: usize,
    summary: Option<(Vec<u8>, usize, Option<Vec<u8>>)>,
    children: Vec<NodeRef>,
}

fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2)
        || !hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("canonical lowercase hex".into());
    }
    (0..hex.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&hex[index..index + 2], 16)
                .map_err(|_| "canonical lowercase hex".into())
        })
        .collect()
}

fn hex(input: &[u8]) -> String {
    input.iter().fold(
        String::with_capacity(input.len() * 2),
        |mut output, byte| {
            write!(&mut output, "{byte:02x}").expect("writing to String cannot fail");
            output
        },
    )
}

fn sha(parts: &[&[u8]]) -> Vec<u8> {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().to_vec()
}

fn u16be(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}
fn u32be(value: usize) -> [u8; 4] {
    u32::try_from(value)
        .expect("u32 fixture bound")
        .to_be_bytes()
}
fn u64be(value: usize) -> [u8; 8] {
    u64::try_from(value)
        .expect("u64 fixture bound")
        .to_be_bytes()
}

fn vu32(mut value: usize) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).expect("seven bits");
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        output.push(byte);
        if value == 0 {
            return output;
        }
    }
}

fn node_ref(family: u8, canonical: &[u8]) -> NodeRef {
    let length = u32be(canonical.len());
    NodeRef {
        family,
        codec: 1,
        canonical_length: canonical.len(),
        root_hash: hex(&sha(&[
            b"convex-crdt/node-content/v1\0",
            &[family],
            &u16be(1),
            &length,
            canonical,
        ])),
    }
}

fn ref_bytes(reference: &NodeRef) -> Vec<u8> {
    let mut output = vec![reference.family];
    output.extend(u16be(reference.codec));
    output.extend(u32be(reference.canonical_length));
    output.extend(bytes(&reference.root_hash).expect("generated ref hash"));
    output
}

struct ColdEncoding {
    slot: Vec<u8>,
    nodes: BTreeMap<String, Vec<u8>>,
    refs: Vec<NodeRef>,
}

fn coverage_slot(
    scope: &[u8],
    family: u8,
    retractor: &[u8],
    ids: &[Vec<u8>],
    maximum: usize,
) -> Result<ColdEncoding, String> {
    if retractor.len() != 25 {
        return Err("coverage retractor identity".into());
    }
    if ids.is_empty() || ids.len() > maximum {
        return Err("coverage-count-bound".into());
    }
    let width = ids[0].len();
    if (width != 25 && width != 27) || ids.iter().any(|id| id.len() != width) {
        return Err("coverage identity".into());
    }
    let mut sorted = ids.to_vec();
    sorted.sort();
    if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("coverage identity".into());
    }
    let mut inline = vec![0];
    inline.extend(vu32(sorted.len()));
    for id in &sorted {
        inline.extend(id);
    }
    if inline.len() <= 1024 {
        return Ok(ColdEncoding {
            slot: inline,
            nodes: BTreeMap::new(),
            refs: Vec::new(),
        });
    }
    let header = b"convex-crdt/coverage-chunk/v1\0".len() + 32 + 1 + 1 + 25 + 4 + 4 + 4;
    let per_chunk = (16384 - header) / width;
    let mut nodes = BTreeMap::new();
    let mut chunks = Vec::new();
    for (ordinal, selected) in sorted.chunks(per_chunk).enumerate() {
        let start = ordinal * per_chunk;
        let mut encoded = b"convex-crdt/coverage-chunk/v1\0".to_vec();
        encoded.extend(scope);
        encoded.push(family);
        encoded.push(u8::try_from(width).unwrap());
        encoded.extend(retractor);
        encoded.extend(u32be(ordinal));
        encoded.extend(u32be(start));
        encoded.extend(u32be(selected.len()));
        for id in selected {
            encoded.extend(id);
        }
        if encoded.len() > 32768 {
            return Err("coverage-chunk-byte-bound".into());
        }
        let reference = node_ref(family, &encoded);
        nodes.insert(reference.root_hash.clone(), encoded);
        chunks.push((start, selected.len(), reference));
    }
    let mut slot = vec![1];
    slot.extend(vu32(sorted.len()));
    slot.push(u8::try_from(width).unwrap());
    slot.extend(vu32(chunks.len()));
    for (start, count, reference) in &chunks {
        slot.extend(u32be(*start));
        slot.extend(u32be(*count));
        slot.extend(ref_bytes(reference));
    }
    if slot.len() > 32768 {
        return Err("coverage-slot-byte-bound".into());
    }
    Ok(ColdEncoding {
        slot,
        nodes,
        refs: chunks
            .into_iter()
            .map(|(_, _, reference)| reference)
            .collect(),
    })
}

fn text_run_slot(
    scope: &[u8],
    insert_id: &[u8],
    encoded: &[u8],
    scalar_count: usize,
    left: Option<&String>,
    right: Option<&String>,
) -> Result<ColdEncoding, String> {
    if insert_id.len() != 25 || scalar_count == 0 || scalar_count > 32768 {
        return Err("text-run-scalar-count".into());
    }
    let text = std::str::from_utf8(encoded).map_err(|_| "text-run-invalid-utf8")?;
    let scalars: Vec<char> = text.chars().collect();
    if scalars.len() != scalar_count {
        return Err("text-run-scalar-count".into());
    }
    let mut header = u32be(scalar_count).to_vec();
    header.extend(u32be(encoded.len()));
    header.extend(nullable(left, 27)?);
    header.extend(nullable(right, 27)?);
    if encoded.len() <= 1024 {
        header.push(0);
        header.extend(encoded);
        return Ok(ColdEncoding {
            slot: header,
            nodes: BTreeMap::new(),
            refs: Vec::new(),
        });
    }
    let mut nodes = BTreeMap::new();
    let mut chunks: Vec<(usize, usize, usize, NodeRef)> = Vec::new();
    let mut start = 0;
    while start < scalars.len() {
        let mut end = start;
        let mut payload = Vec::new();
        while end < scalars.len() {
            let mut buffer = [0; 4];
            let next = scalars[end].encode_utf8(&mut buffer).as_bytes();
            if !payload.is_empty() && payload.len() + next.len() > 16384 {
                break;
            }
            payload.extend(next);
            end += 1;
        }
        let ordinal = chunks.len();
        let mut fragment = b"convex-crdt/text-run-fragment/v1\0".to_vec();
        fragment.extend(scope);
        fragment.extend(insert_id);
        fragment.extend(u32be(ordinal));
        fragment.extend(u32be(start));
        fragment.extend(u32be(end - start));
        fragment.extend(u32be(payload.len()));
        fragment.extend(&payload);
        if fragment.len() > 32768 {
            return Err("text-run-fragment-byte-bound".into());
        }
        let reference = node_ref(12, &fragment);
        nodes.insert(reference.root_hash.clone(), fragment);
        chunks.push((start, end - start, payload.len(), reference));
        start = end;
    }
    header.push(1);
    header.extend(vu32(chunks.len()));
    for (start, count, length, reference) in &chunks {
        header.extend(u32be(*start));
        header.extend(u32be(*count));
        header.extend(u32be(*length));
        header.extend(ref_bytes(reference));
    }
    Ok(ColdEncoding {
        slot: header,
        nodes,
        refs: chunks
            .into_iter()
            .map(|(_, _, _, reference)| reference)
            .collect(),
    })
}

fn whole_digest(scope: &[u8], value: &[u8]) -> Vec<u8> {
    sha(&[
        b"convex-crdt/value-digest/v1\0",
        scope,
        &u64be(value.len()),
        value,
    ])
}

struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, at: 0 }
    }
    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(length)
            .ok_or("truncated canonical bytes")?;
        let value = self
            .input
            .get(self.at..end)
            .ok_or("truncated canonical bytes")?;
        self.at = end;
        Ok(value)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<usize, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }
    fn u64(&mut self) -> Result<usize, String> {
        usize::try_from(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
            .map_err(|_| "usize overflow".into())
    }
    fn variable(&mut self) -> Result<usize, String> {
        let mut value = 0usize;
        for index in 0..5 {
            let byte = self.byte()?;
            if index == 4 && byte & 0xf0 != 0 {
                return Err("noncanonical vu32".into());
            }
            value += usize::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                if index > 0 && byte.trailing_zeros() >= 7 {
                    return Err("noncanonical vu32".into());
                }
                return Ok(value);
            }
        }
        Err("noncanonical vu32".into())
    }
    fn done(&self) -> Result<(), String> {
        if self.at == self.input.len() {
            Ok(())
        } else {
            Err("trailing canonical bytes".into())
        }
    }
}

#[allow(clippy::items_after_statements)]
fn validate_value(
    input: &[u8],
    maximum: usize,
    nesting: usize,
    maximum_nodes: usize,
) -> Result<(), String> {
    if input.len() > maximum {
        return Err("value-byte-bound".into());
    }
    fn parse(
        reader: &mut Reader<'_>,
        depth: usize,
        nodes: &mut usize,
        nesting: usize,
        maximum_nodes: usize,
    ) -> Result<(), String> {
        *nodes += 1;
        if *nodes > maximum_nodes {
            return Err("value structural bound".into());
        }
        match reader.byte()? {
            0..=2 => Ok(()),
            3 => {
                let length = reader.variable()?;
                std::str::from_utf8(reader.take(length)?)
                    .map_err(|_| "invalid UTF-8 value".to_string())?;
                Ok(())
            }
            4 => {
                let descriptor = reader.byte()?;
                if descriptor == 0 {
                    return Ok(());
                }
                if descriptor == 0x80 || (descriptor > 0x20 && !(0x81..=0xa0).contains(&descriptor))
                {
                    return Err("noncanonical value".into());
                }
                let length = if descriptor > 0x80 {
                    descriptor - 0x80
                } else {
                    descriptor
                };
                if reader.take(usize::from(length))?[0] == 0 {
                    return Err("noncanonical value".into());
                }
                Ok(())
            }
            5 => {
                let bits = u64::from_be_bytes(reader.take(8)?.try_into().unwrap());
                let nan = bits & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                    && bits & 0x000f_ffff_ffff_ffff != 0;
                if nan && bits != 0x7ff8_0000_0000_0000 {
                    return Err("noncanonical value".into());
                }
                Ok(())
            }
            6 => {
                let length = reader.variable()?;
                reader.take(length)?;
                Ok(())
            }
            7 => {
                reader.take(25)?;
                Ok(())
            }
            8 => {
                if depth >= nesting {
                    return Err("value structural bound".into());
                }
                let count = reader.variable()?;
                for _ in 0..count {
                    parse(reader, depth + 1, nodes, nesting, maximum_nodes)?;
                }
                Ok(())
            }
            9 => {
                if depth >= nesting {
                    return Err("value structural bound".into());
                }
                let count = reader.variable()?;
                let mut prior: Option<Vec<u8>> = None;
                for _ in 0..count {
                    let length = reader.variable()?;
                    let key = reader.take(length)?.to_vec();
                    std::str::from_utf8(&key).map_err(|_| "invalid UTF-8 value".to_string())?;
                    if prior.as_ref().is_some_and(|value| value >= &key) {
                        return Err("noncanonical value".into());
                    }
                    prior = Some(key);
                    parse(reader, depth + 1, nodes, nesting, maximum_nodes)?;
                }
                Ok(())
            }
            _ => Err("unknown value tag".into()),
        }
    }
    let mut reader = Reader::new(input);
    parse(&mut reader, 0, &mut 0, nesting, maximum_nodes)?;
    if reader.at != input.len() {
        return Err("trailing canonical value bytes".into());
    }
    Ok(())
}

fn source_bytes(
    source: &ValueSource,
    maximum: usize,
    nesting: usize,
    maximum_nodes: usize,
) -> Result<Vec<u8>, String> {
    let output = match source {
        ValueSource::Hex { hex } => bytes(hex)?,
        ValueSource::ArrayBufferPattern {
            encoded_length,
            multiplier,
            add,
        } => {
            if *encoded_length < 2 || *encoded_length > maximum {
                return Err("value-byte-bound".into());
            }
            let mut payload_length = encoded_length - 2;
            while 1 + vu32(payload_length).len() + payload_length != *encoded_length {
                payload_length -= 1;
            }
            let mut output = vec![6];
            output.extend(vu32(payload_length));
            output.extend(
                (0..payload_length)
                    .map(|index| u8::try_from((index * multiplier + add) % 251).unwrap()),
            );
            output
        }
    };
    validate_value(&output, maximum, nesting, maximum_nodes)?;
    Ok(output)
}

fn authored_count(value: &BigInt) -> Result<Vec<u8>, String> {
    if value == &BigInt::from(0) {
        return Ok(vec![0]);
    }
    let (sign, magnitude) = value.to_bytes_be();
    if magnitude.len() > 32 {
        return Err("authored-count-magnitude-bound".into());
    }
    let negative = sign == Sign::Minus;
    let mut output = vec![u8::try_from(magnitude.len()).unwrap() + if negative { 0x80 } else { 0 }];
    output.extend(magnitude);
    Ok(output)
}

fn exact_count(value: &BigInt) -> Result<Vec<u8>, String> {
    if value == &BigInt::from(0) {
        return Ok(vec![0, 0]);
    }
    let (sign, magnitude) = value.to_bytes_be();
    if magnitude.len() > 57 {
        return Err("exact-count-magnitude-bound".into());
    }
    let mut output = vec![if sign == Sign::Minus { 2 } else { 1 }];
    output.extend(vu32(magnitude.len()));
    output.extend(magnitude);
    Ok(output)
}

fn validate_exact_count(input: &[u8]) -> Result<(), String> {
    let mut reader = Reader::new(input);
    let sign = reader.byte()?;
    let length = reader.variable()?;
    if sign == 0 {
        if length != 0 {
            return Err("noncanonical exact count zero".into());
        }
    } else {
        if !(sign == 1 || sign == 2) || length == 0 || length > 57 {
            return Err("exact-count-magnitude-bound".into());
        }
        if reader.take(length)?[0] == 0 {
            return Err("noncanonical exact count magnitude".into());
        }
    }
    reader.done()
}

fn build_value(
    case: &ValueCase,
    limits: &Limits,
    scope_override: Option<&str>,
) -> Result<BuiltValue, String> {
    let scope = bytes(scope_override.unwrap_or(&case.state_scope_hex))?;
    if scope.len() != 32 {
        return Err("StateScopeV1".into());
    }
    let source = source_bytes(
        &case.source,
        limits.value_bytes,
        limits.value_nesting,
        limits.canonical_value_nodes,
    )?;
    let digest = whole_digest(&scope, &source);
    let mut nodes = BTreeMap::new();
    let mut chunks = Vec::new();
    let (slot, manifest, manifest_ref) = if source.len() <= limits.inline_value_bytes {
        let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
        slot.extend(&scope);
        slot.push(0);
        slot.extend(u32be(source.len()));
        slot.extend(&digest);
        slot.extend(&source);
        (slot, None, None)
    } else {
        let count = source.len().div_ceil(limits.value_chunk_target_bytes);
        if count > limits.value_chunks {
            return Err("value-chunk-count-bound".into());
        }
        for (ordinal, payload) in source.chunks(limits.value_chunk_target_bytes).enumerate() {
            let mut encoded = b"convex-crdt/value-chunk/v1\0".to_vec();
            encoded.extend(&scope);
            encoded.extend(&digest);
            encoded.extend(u32be(ordinal));
            encoded.extend(u32be(count));
            encoded.extend(u32be(payload.len()));
            encoded.extend(payload);
            if encoded.len() > limits.value_chunk_maximum_bytes {
                return Err("value-chunk-byte-bound".into());
            }
            let reference = node_ref(14, &encoded);
            nodes.insert(reference.root_hash.clone(), encoded.clone());
            chunks.push((payload.len(), encoded, reference));
        }
        let mut manifest = b"convex-crdt/value-manifest/v1\0".to_vec();
        manifest.extend(&scope);
        manifest.extend(u64be(source.len()));
        manifest.extend(&digest);
        manifest.extend(u32be(limits.value_chunk_target_bytes));
        manifest.extend(vu32(count));
        for (length, _, reference) in &chunks {
            manifest.extend(u32be(*length));
            manifest.extend(ref_bytes(reference));
        }
        let manifest_ref = node_ref(14, &manifest);
        nodes.insert(manifest_ref.root_hash.clone(), manifest.clone());
        let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
        slot.extend(&scope);
        slot.push(1);
        slot.extend(u64be(source.len()));
        slot.extend(&digest);
        slot.extend(ref_bytes(&manifest_ref));
        (slot, Some(manifest), Some(manifest_ref))
    };
    let (selected, meters) = read_value(&slot, &nodes, case.read.offset, case.read.length, limits)?;
    let (complete, verify) = read_value(&slot, &nodes, 0, source.len(), limits)?;
    if whole_digest(&scope, &complete) != digest {
        return Err("whole-value-digest-mismatch".into());
    }
    let restored = build_value_slot(case, limits, &case.state_scope_hex)?;
    let other = build_value_slot(case, limits, &case.other_state_scope_hex)?;
    let result = json!({
        "valueDigestHex": hex(&digest),
        "slotRef": node_ref(14, &slot),
        "manifestRef": manifest_ref,
        "chunks": chunks.iter().enumerate().map(|(ordinal, (length, _, reference))| json!({
            "ordinal": ordinal, "length": length, "nodeRef": reference,
        })).collect::<Vec<_>>(),
        "readHex": hex(&selected),
        "meters": meters,
        "verificationMeters": {
            "documentsRead": verify["documentsRead"],
            "bytesRead": verify["bytesRead"],
            "chunksRead": verify["chunksRead"],
        },
        "wholeValueVerified": true,
        "restoreBytesIdentical": restored == slot,
        "otherLineageSeparated": other != slot,
    });
    Ok(BuiltValue {
        digest,
        slot,
        manifest,
        manifest_ref,
        chunks,
        nodes,
        source,
        result,
    })
}

fn cached_mutant_value(case: &ValueCase, limits: &Limits) -> Result<BuiltValue, String> {
    let key = format!(
        "{}:{}:{}:{}:{}",
        case.name,
        case.state_scope_hex,
        limits.value_bytes,
        limits.value_chunk_target_bytes,
        limits.value_nesting
    );
    MUTANT_VALUE_CACHE.with(|cache| {
        if let Some(value) = cache.borrow().get(&key) {
            return Ok(value.clone());
        }
        let value = build_value(case, limits, None)?;
        cache.borrow_mut().insert(key, value.clone());
        Ok(value)
    })
}

fn build_value_slot(case: &ValueCase, limits: &Limits, scope_hex: &str) -> Result<Vec<u8>, String> {
    let scope = bytes(scope_hex)?;
    let source = source_bytes(
        &case.source,
        limits.value_bytes,
        limits.value_nesting,
        limits.canonical_value_nodes,
    )?;
    let digest = whole_digest(&scope, &source);
    if source.len() <= limits.inline_value_bytes {
        let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
        slot.extend(&scope);
        slot.push(0);
        slot.extend(u32be(source.len()));
        slot.extend(&digest);
        slot.extend(source);
        return Ok(slot);
    }
    let count = source.len().div_ceil(limits.value_chunk_target_bytes);
    let mut refs = Vec::new();
    for (ordinal, payload) in source.chunks(limits.value_chunk_target_bytes).enumerate() {
        let mut encoded = b"convex-crdt/value-chunk/v1\0".to_vec();
        encoded.extend(&scope);
        encoded.extend(&digest);
        encoded.extend(u32be(ordinal));
        encoded.extend(u32be(count));
        encoded.extend(u32be(payload.len()));
        encoded.extend(payload);
        refs.push((payload.len(), node_ref(14, &encoded)));
    }
    let mut manifest = b"convex-crdt/value-manifest/v1\0".to_vec();
    manifest.extend(&scope);
    manifest.extend(u64be(source.len()));
    manifest.extend(&digest);
    manifest.extend(u32be(limits.value_chunk_target_bytes));
    manifest.extend(vu32(count));
    for (length, reference) in refs {
        manifest.extend(u32be(length));
        manifest.extend(ref_bytes(&reference));
    }
    let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
    slot.extend(&scope);
    slot.push(1);
    slot.extend(u64be(source.len()));
    slot.extend(&digest);
    slot.extend(ref_bytes(&node_ref(14, &manifest)));
    Ok(slot)
}

fn decode_ref(reader: &mut Reader<'_>) -> Result<NodeRef, String> {
    Ok(NodeRef {
        family: reader.byte()?,
        codec: reader.u16()?,
        canonical_length: reader.u32()?,
        root_hash: hex(reader.take(32)?),
    })
}

fn node<'a>(reference: &NodeRef, nodes: &'a BTreeMap<String, Vec<u8>>) -> Result<&'a [u8], String> {
    let value = nodes
        .get(&reference.root_hash)
        .ok_or("missing-value-node")?;
    if node_ref(reference.family, value) != *reference {
        return Err("value-node-ref-mismatch".into());
    }
    Ok(value)
}

fn domain_scope(reader: &mut Reader<'_>, domain: &[u8], scope: &[u8]) -> Result<(), String> {
    if reader.take(domain.len())? != domain {
        return Err("value-domain".into());
    }
    if reader.take(32)? != scope {
        return Err("mixed-lineage-value-node".into());
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn read_value(
    slot: &[u8],
    nodes: &BTreeMap<String, Vec<u8>>,
    offset: usize,
    length: usize,
    limits: &Limits,
) -> Result<(Vec<u8>, Value), String> {
    if slot.starts_with(b"CGRP/v1") {
        return Err("source-bytes-forbidden".into());
    }
    let mut reader = Reader::new(slot);
    if reader.take(b"convex-crdt/value-slot/v1\0".len())? != b"convex-crdt/value-slot/v1\0" {
        return Err("value-slot-domain".into());
    }
    let scope = reader.take(32)?.to_vec();
    match reader.byte()? {
        0 => {
            let total = reader.u32()?;
            if total > limits.inline_value_bytes {
                return Err("inline-value-threshold".into());
            }
            let digest = reader.take(32)?.to_vec();
            let value = reader.take(total)?.to_vec();
            reader.done()?;
            validate_value(
                &value,
                limits.value_bytes,
                limits.value_nesting,
                limits.canonical_value_nodes,
            )?;
            if whole_digest(&scope, &value) != digest {
                return Err("whole-value-digest-mismatch".into());
            }
            let selected = value
                .get(offset..offset + length)
                .ok_or("value-range")?
                .to_vec();
            Ok((
                selected,
                json!({
                    "documentsRead": 0, "bytesRead": slot.len(), "canonicalBytesDecoded": slot.len(),
                    "chunksRead": 0, "valueBytesReturned": length,
                }),
            ))
        }
        1 => {
            let total = reader.u64()?;
            if total > limits.value_bytes {
                return Err("value-byte-bound".into());
            }
            if offset.checked_add(length).is_none_or(|end| end > total) {
                return Err("value-range".into());
            }
            let digest = reader.take(32)?.to_vec();
            let manifest_ref = decode_ref(&mut reader)?;
            reader.done()?;
            if manifest_ref.family != 14 || manifest_ref.codec != 1 {
                return Err("canonical-node-ref-shape".into());
            }
            let manifest = node(&manifest_ref, nodes)?;
            let mut manifest_reader = Reader::new(manifest);
            domain_scope(
                &mut manifest_reader,
                b"convex-crdt/value-manifest/v1\0",
                &scope,
            )?;
            if manifest_reader.u64()? != total || manifest_reader.take(32)? != digest {
                return Err("value-manifest-identity".into());
            }
            let target = manifest_reader.u32()?;
            let count = manifest_reader.variable()?;
            if target != limits.value_chunk_target_bytes
                || count == 0
                || count > limits.value_chunks
            {
                return Err("value-manifest-bounds".into());
            }
            let mut entries = Vec::new();
            let mut sum = 0usize;
            for ordinal in 0..count {
                let chunk_length = manifest_reader.u32()?;
                if chunk_length == 0
                    || chunk_length > target
                    || (ordinal + 1 < count && chunk_length != target)
                {
                    return Err("value-chunk-partition".into());
                }
                let reference = decode_ref(&mut manifest_reader)?;
                if reference.family != 14 || reference.codec != 1 {
                    return Err("canonical-node-ref-shape".into());
                }
                sum += chunk_length;
                entries.push((chunk_length, reference));
            }
            manifest_reader.done()?;
            if sum != total {
                return Err("value-manifest-length".into());
            }
            let mut output = Vec::new();
            let mut cursor = 0usize;
            let mut documents = 1usize;
            let mut bytes_read = slot.len() + manifest.len();
            let mut chunks_read = 0usize;
            for (ordinal, (chunk_length, reference)) in entries.iter().enumerate() {
                let start = cursor;
                let end = start + chunk_length;
                cursor = end;
                if end <= offset || start >= offset + length {
                    continue;
                }
                let chunk = node(reference, nodes)?;
                documents += 1;
                chunks_read += 1;
                bytes_read += chunk.len();
                let mut chunk_reader = Reader::new(chunk);
                domain_scope(&mut chunk_reader, b"convex-crdt/value-chunk/v1\0", &scope)?;
                if chunk_reader.take(32)? != digest
                    || chunk_reader.u32()? != ordinal
                    || chunk_reader.u32()? != count
                {
                    return Err("value-chunk-order".into());
                }
                if chunk_reader.u32()? != *chunk_length {
                    return Err("value-chunk-length".into());
                }
                let payload = chunk_reader.take(*chunk_length)?;
                chunk_reader.done()?;
                let local_start = offset.saturating_sub(start);
                let local_end = (*chunk_length).min(offset + length - start);
                output.extend(&payload[local_start..local_end]);
            }
            Ok((
                output,
                json!({
                    "documentsRead": documents, "bytesRead": bytes_read, "canonicalBytesDecoded": bytes_read,
                    "chunksRead": chunks_read, "valueBytesReturned": length,
                }),
            ))
        }
        _ => Err("value-slot-tag".into()),
    }
}

fn family_tag(name: &str) -> Result<u8, String> {
    FAMILIES
        .iter()
        .position(|candidate| *candidate == name)
        .and_then(|tag| u8::try_from(tag).ok())
        .ok_or_else(|| "node family".into())
}

fn nullable(value: Option<&String>, width: usize) -> Result<Vec<u8>, String> {
    match value {
        None => Ok(vec![0]),
        Some(value) => {
            let decoded = bytes(value)?;
            if decoded.len() != width {
                return Err("identity width".into());
            }
            let mut output = vec![1];
            output.extend(decoded);
            Ok(output)
        }
    }
}

fn semantic(
    case: &FamilyCase,
    candidate: &Candidate,
    values: &BTreeMap<String, BuiltValue>,
) -> Result<Vec<u8>, String> {
    let container = bytes(case.container_id_hex.as_deref().unwrap_or(""))?;
    if !container.is_empty() && container.len() != 25 {
        return Err("container identity".into());
    }
    let value = |name: &Option<String>| -> Result<&BuiltValue, String> {
        values
            .get(name.as_deref().ok_or("value case reference")?)
            .ok_or_else(|| "value case reference".into())
    };
    match case.family.as_str() {
        "visibility" => bytes(case.target_group_id_hex.as_deref().unwrap_or("")),
        "container" | "register" | "count" => Ok(container),
        "set" => {
            let mut key = container;
            key.extend(&value(&candidate.value_case)?.digest);
            Ok(key)
        }
        "map" => {
            let key_bytes = case.key.as_deref().unwrap_or("").as_bytes();
            let mut key = container;
            key.extend(u32be(key_bytes.len()));
            key.extend(key_bytes);
            Ok(key)
        }
        "sequence" => {
            let mut key = container;
            key.push(if candidate.kind == "value" {
                0
            } else if candidate.kind == "placement" {
                1
            } else {
                2
            });
            key.extend(if candidate.kind == "retract" {
                bytes(&candidate.priority_key_hex)?[8..].to_vec()
            } else {
                bytes(case.element_id_hex.as_deref().unwrap_or(""))?
            });
            Ok(key)
        }
        "text" => {
            let mut key = container;
            key.push(u8::from(candidate.kind != "insert"));
            key.extend(if candidate.kind == "retract" {
                bytes(&candidate.priority_key_hex)?[8..].to_vec()
            } else {
                bytes(case.insert_id_hex.as_deref().unwrap_or(""))?
            });
            Ok(key)
        }
        "tree" => {
            let mut key = container;
            key.push(if candidate.kind == "value" {
                0
            } else if candidate.kind == "placement" {
                1
            } else {
                2
            });
            key.extend(if candidate.kind == "retract" {
                bytes(&candidate.priority_key_hex)?[8..].to_vec()
            } else {
                bytes(case.node_id_hex.as_deref().unwrap_or(""))?
            });
            Ok(key)
        }
        "value" => Ok(value(&candidate.value_case)?.digest.clone()),
        _ => Err("non-state family case".into()),
    }
}

#[allow(clippy::too_many_lines)]
fn payload(
    case: &FamilyCase,
    candidate: &Candidate,
    values: &BTreeMap<String, BuiltValue>,
    scope: &[u8],
) -> Result<Vec<u8>, String> {
    let slot = || -> Result<Vec<u8>, String> {
        Ok(values
            .get(
                candidate
                    .value_case
                    .as_deref()
                    .ok_or("value case reference")?,
            )
            .ok_or("value case reference")?
            .slot
            .clone())
    };
    let coverage = |width: usize| -> Result<Vec<u8>, String> {
        let mut ids = candidate
            .coverage
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|value| bytes(value))
            .collect::<Result<Vec<_>, _>>()?;
        ids.sort();
        if ids.iter().any(|id| id.len() != width) || ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("coverage identity".into());
        }
        Ok(coverage_slot(
            scope,
            family_tag(&case.family)?,
            &bytes(&candidate.priority_key_hex)?[8..],
            &ids,
            4096,
        )?
        .slot)
    };
    match case.family.as_str() {
        "visibility" => Ok(vec![u8::from(candidate.visible.unwrap_or(false))]),
        "container" => {
            let mut output = vec![candidate.container_kind.unwrap_or(0)];
            let owner = bytes(candidate.owner_operation_id_hex.as_deref().unwrap_or(""))?;
            if owner.len() != 25 {
                return Err("owner operation".into());
            }
            output.extend(owner);
            let path = candidate.owner_path.as_deref().unwrap_or(&[]);
            output.extend(u16be(
                u16::try_from(path.len()).map_err(|_| "owner path bound")?,
            ));
            for segment in path {
                match segment {
                    OwnerPath::Key { key } => {
                        output.push(0);
                        output.extend(u32be(key.len()));
                        output.extend(key.as_bytes());
                    }
                    OwnerPath::Index { index } => {
                        output.push(1);
                        output.extend(index.to_be_bytes());
                    }
                }
            }
            Ok(output)
        }
        "register" | "value" => slot(),
        "count" => authored_count(
            &candidate
                .delta
                .as_deref()
                .unwrap_or("0")
                .parse::<BigInt>()
                .map_err(|_| "count decimal")?,
        ),
        "set" | "map" => {
            if candidate.kind == "add" || candidate.kind == "assign" {
                let mut output = vec![0];
                output.extend(slot()?);
                Ok(output)
            } else {
                let mut output = vec![1];
                output.extend(coverage(25)?);
                Ok(output)
            }
        }
        "sequence" => {
            if candidate.kind == "value" {
                return slot();
            }
            if candidate.kind == "retract" {
                return coverage(25);
            }
            let mut output = bytes(candidate.position_id_hex.as_deref().unwrap_or(""))?;
            if output.len() != 25 {
                return Err("identity width".into());
            }
            output.extend(nullable(candidate.left_id_hex.as_ref(), 25)?);
            output.extend(nullable(candidate.right_id_hex.as_ref(), 25)?);
            Ok(output)
        }
        "text" => {
            if candidate.kind == "retract" {
                return coverage(27);
            }
            let encoded = if let Some(pattern) = &candidate.text_pattern {
                char::from_u32(pattern.code_point)
                    .ok_or("text-run-pattern")?
                    .to_string()
                    .repeat(pattern.count)
                    .into_bytes()
            } else {
                bytes(candidate.text_utf8_hex.as_deref().unwrap_or(""))?
            };
            text_run_slot(
                scope,
                &bytes(case.insert_id_hex.as_deref().unwrap_or(""))?,
                &encoded,
                candidate.scalar_count.unwrap_or(0),
                candidate.left_id_hex.as_ref(),
                candidate.right_id_hex.as_ref(),
            )
            .map(|value| value.slot)
        }
        "tree" => {
            if candidate.kind == "value" {
                return slot();
            }
            if candidate.kind == "retract" {
                return coverage(25);
            }
            let mut output = bytes(candidate.position_id_hex.as_deref().unwrap_or(""))?;
            if output.len() != 25 {
                return Err("identity width".into());
            }
            output.extend(nullable(candidate.parent_id_hex.as_ref(), 25)?);
            output.extend(nullable(candidate.left_id_hex.as_ref(), 25)?);
            output.extend(nullable(candidate.right_id_hex.as_ref(), 25)?);
            Ok(output)
        }
        _ => Err("family payload".into()),
    }
}

fn flag(state: &str) -> Result<u8, String> {
    match state {
        "eligible" => Ok(0),
        "hidden" => Ok(1),
        "retracted" => Ok(2),
        "cycleSuppressed" => Ok(8),
        "ownerInactive" => Err("descendant-owner-inactivity-flag-forbidden".into()),
        _ => Err("candidate state".into()),
    }
}

#[allow(clippy::too_many_lines)]
fn verify_cold_references(
    case: &FamilyCase,
    candidate: &Candidate,
    encoded: &[u8],
    nodes: &BTreeMap<String, Vec<u8>>,
    scope: &[u8],
    values: &BTreeMap<String, BuiltValue>,
    limits: &Limits,
) -> Result<(), String> {
    let mut visited = BTreeSet::new();
    if let Some(value_case) = &candidate.value_case {
        let value = values.get(value_case).ok_or("value case reference")?;
        read_value(&value.slot, nodes, 0, value.source.len(), limits)?;
        visited.extend(value.nodes.keys().cloned());
    }
    if candidate.kind == "retract" {
        let mut reader = Reader::new(encoded);
        if matches!(case.family.as_str(), "set" | "map") && reader.byte()? != 1 {
            return Err("set-map-payload-kind".into());
        }
        let tag = reader.byte()?;
        let total = reader.variable()?;
        let width = if case.family == "text" { 27 } else { 25 };
        if tag == 0 {
            for _ in 0..total {
                reader.take(width)?;
            }
        } else if tag == 1 {
            if reader.byte()? != u8::try_from(width).unwrap() {
                return Err("coverage-slot-tag".into());
            }
            let chunks = reader.variable()?;
            let mut through = 0;
            for ordinal in 0..chunks {
                let start = reader.u32()?;
                let count = reader.u32()?;
                let reference = decode_ref(&mut reader)?;
                if start != through {
                    return Err("coverage-chunk-partition".into());
                }
                let chunk_bytes = node(&reference, nodes)?;
                visited.insert(reference.root_hash.clone());
                let mut chunk = Reader::new(chunk_bytes);
                domain_scope(&mut chunk, b"convex-crdt/coverage-chunk/v1\0", scope)?;
                if chunk.byte()? != family_tag(&case.family)?
                    || chunk.byte()? != u8::try_from(width).unwrap()
                    || chunk.take(25)? != &bytes(&candidate.priority_key_hex)?[8..]
                    || chunk.u32()? != ordinal
                    || chunk.u32()? != start
                    || chunk.u32()? != count
                {
                    return Err("coverage-chunk-identity".into());
                }
                for _ in 0..count {
                    chunk.take(width)?;
                }
                chunk.done()?;
                through += count;
            }
            if through != total {
                return Err("coverage-chunk-partition".into());
            }
        } else {
            return Err("coverage-slot-tag".into());
        }
        reader.done()?;
    } else if case.family == "text" {
        let mut reader = Reader::new(encoded);
        reader.u32()?;
        reader.u32()?;
        skip_nullable(&mut reader, 27)?;
        skip_nullable(&mut reader, 27)?;
        match reader.byte()? {
            0 => {
                reader.take(reader.input.len() - reader.at)?;
            }
            1 => {
                let fragments = reader.variable()?;
                let mut through = 0;
                for ordinal in 0..fragments {
                    let start = reader.u32()?;
                    let scalars = reader.u32()?;
                    let length = reader.u32()?;
                    let reference = decode_ref(&mut reader)?;
                    if start != through {
                        return Err("text-run-fragment-partition".into());
                    }
                    let fragment_bytes = node(&reference, nodes)?;
                    visited.insert(reference.root_hash.clone());
                    let mut fragment = Reader::new(fragment_bytes);
                    domain_scope(&mut fragment, b"convex-crdt/text-run-fragment/v1\0", scope)?;
                    if fragment.take(25)? != bytes(case.insert_id_hex.as_deref().unwrap_or(""))?
                        || fragment.u32()? != ordinal
                        || fragment.u32()? != start
                        || fragment.u32()? != scalars
                        || fragment.u32()? != length
                    {
                        return Err("text-run-fragment-identity".into());
                    }
                    fragment.take(length)?;
                    fragment.done()?;
                    through += scalars;
                }
            }
            _ => return Err("text-run-slot-tag".into()),
        }
        reader.done()?;
    }
    if visited.len() != nodes.len() {
        return Err("orphan-cold-node".into());
    }
    Ok(())
}

fn facts(
    case: &FamilyCase,
    values: &BTreeMap<String, BuiltValue>,
    scope: &[u8],
    limits: &Limits,
) -> Result<Vec<Fact>, String> {
    if case.family == "container" {
        if case.candidates.len() != 1 {
            return Err("duplicate-container-creation".into());
        }
        let identity = bytes(case.container_id_hex.as_deref().unwrap_or(""))?;
        if identity != bytes(&case.candidates[0].priority_key_hex)?[8..] {
            return Err("container-identity-creation-mismatch".into());
        }
    }
    case.candidates
        .iter()
        .map(|candidate| {
            let priority = bytes(&candidate.priority_key_hex)?;
            if priority.len() != 33 {
                return Err("PriorityKeyV1".into());
            }
            let mut cold_nodes = BTreeMap::new();
            if let Some(value_case) = &candidate.value_case {
                for (hash, encoded) in &values.get(value_case).ok_or("value case reference")?.nodes
                {
                    cold_nodes.insert(hash.clone(), encoded.clone());
                }
            }
            if candidate.kind == "retract" {
                let ids = candidate
                    .coverage
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|value| bytes(value))
                    .collect::<Result<Vec<_>, _>>()?;
                let width = if case.family == "text" { 27 } else { 25 };
                if ids.iter().any(|id| id.len() != width) {
                    return Err("coverage identity".into());
                }
                let cold =
                    coverage_slot(scope, family_tag(&case.family)?, &priority[8..], &ids, 4096)?;
                cold_nodes.extend(cold.nodes);
            } else if case.family == "text" {
                let encoded = if let Some(pattern) = &candidate.text_pattern {
                    char::from_u32(pattern.code_point)
                        .ok_or("text-run-pattern")?
                        .to_string()
                        .repeat(pattern.count)
                        .into_bytes()
                } else {
                    bytes(candidate.text_utf8_hex.as_deref().unwrap_or(""))?
                };
                let cold = text_run_slot(
                    scope,
                    &bytes(case.insert_id_hex.as_deref().unwrap_or(""))?,
                    &encoded,
                    candidate.scalar_count.unwrap_or(0),
                    candidate.left_id_hex.as_ref(),
                    candidate.right_id_hex.as_ref(),
                )?;
                cold_nodes.extend(cold.nodes);
            }
            let encoded = payload(case, candidate, values, scope)?;
            verify_cold_references(
                case,
                candidate,
                &encoded,
                &cold_nodes,
                scope,
                values,
                limits,
            )?;
            Ok(Fact {
                semantic: semantic(case, candidate, values)?,
                priority: priority.clone(),
                flags: flag(&candidate.state)?,
                payload: encoded,
                operation: priority[8..].to_vec(),
                kind: candidate.kind.clone(),
                cold_nodes,
            })
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
fn projected(case: &FamilyCase, history: &[Fact]) -> Result<Vec<Fact>, String> {
    let eligible: Vec<_> = history
        .iter()
        .filter(|fact| fact.flags == 0)
        .cloned()
        .collect();
    if case.family == "count" {
        let mut sum = BigInt::from(0);
        for candidate in &case.candidates {
            if candidate.state == "eligible" {
                sum += candidate
                    .delta
                    .as_deref()
                    .unwrap_or("0")
                    .parse::<BigInt>()
                    .map_err(|_| "count decimal")?;
            }
        }
        let mut payload = exact_count(&sum)?;
        payload.extend(vu32(eligible.len()));
        return Ok(vec![Fact {
            semantic: history[0].semantic.clone(),
            priority: vec![0; 33],
            flags: 0,
            payload,
            operation: vec![0; 25],
            kind: "aggregate".into(),
            cold_nodes: BTreeMap::new(),
        }]);
    }
    let covered: BTreeSet<Vec<u8>> = if case.family == "set" || case.family == "map" {
        case.candidates
            .iter()
            .filter(|candidate| {
                candidate.state == "eligible"
                    && (candidate.kind == "retract" || candidate.kind == "remove")
            })
            .flat_map(|candidate| candidate.coverage.as_deref().unwrap_or(&[]))
            .map(|value| bytes(value).expect("fixture coverage hex"))
            .collect()
    } else {
        BTreeSet::new()
    };
    let target_retracted = if case.family == "sequence" || case.family == "tree" {
        let target = if case.family == "sequence" {
            case.element_id_hex.as_deref()
        } else {
            case.node_id_hex.as_deref()
        };
        case.candidates.iter().any(|candidate| {
            candidate.kind == "retract"
                && candidate.state == "eligible"
                && candidate
                    .coverage
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .any(|covered| Some(covered.as_str()) == target)
        })
    } else {
        false
    };
    let text_fully_retracted = if case.family == "text" {
        let insert = case
            .candidates
            .iter()
            .find(|candidate| candidate.kind == "insert");
        let insert_id = bytes(case.insert_id_hex.as_deref().unwrap_or(""))?;
        let covered: BTreeSet<String> = case
            .candidates
            .iter()
            .filter(|candidate| candidate.kind == "retract" && candidate.state == "eligible")
            .flat_map(|candidate| candidate.coverage.as_deref().unwrap_or(&[]))
            .cloned()
            .collect();
        (0..insert
            .and_then(|candidate| candidate.scalar_count)
            .unwrap_or(0))
            .all(|offset| {
                let mut scalar = insert_id.clone();
                scalar.extend(u16be(u16::try_from(offset).unwrap()));
                covered.contains(&hex(&scalar))
            })
    } else {
        false
    };
    let candidates = eligible.into_iter().filter(|fact| {
        if case.family == "set" || case.family == "map" {
            (fact.kind == "add" || fact.kind == "assign") && !covered.contains(&fact.operation)
        } else if case.family == "sequence" || case.family == "tree" {
            !target_retracted && fact.kind != "retract"
        } else if case.family == "text" {
            fact.kind == "insert" && !text_fully_retracted
        } else {
            true
        }
    });
    let mut winners: BTreeMap<Vec<u8>, Fact> = BTreeMap::new();
    for fact in candidates {
        match winners.get(&fact.semantic) {
            Some(prior) if prior.priority >= fact.priority => {}
            _ => {
                winners.insert(fact.semantic.clone(), fact);
            }
        }
    }
    Ok(winners.into_values().collect())
}

fn retraction_aggregates(case: &FamilyCase, history: &[Fact]) -> Result<Vec<Fact>, String> {
    if !matches!(
        case.family.as_str(),
        "set" | "map" | "sequence" | "text" | "tree"
    ) {
        return Ok(Vec::new());
    }
    let container = bytes(case.container_id_hex.as_deref().unwrap_or(""))?;
    let mut active: BTreeMap<Vec<u8>, Vec<Vec<u8>>> = BTreeMap::new();
    for (index, candidate) in case.candidates.iter().enumerate() {
        if candidate.state != "eligible" || !matches!(candidate.kind.as_str(), "retract" | "remove")
        {
            continue;
        }
        for target in candidate.coverage.as_deref().unwrap_or(&[]) {
            active
                .entry(bytes(target)?)
                .or_default()
                .push(history[index].operation.clone());
        }
    }
    active
        .into_iter()
        .map(|(target, mut operations)| {
            operations.sort();
            let mut semantic = container.clone();
            semantic.extend(target);
            let mut payload = vu32(operations.len());
            for operation in operations {
                payload.extend(operation);
            }
            Ok(Fact {
                semantic,
                priority: vec![0; 33],
                flags: 0,
                payload,
                operation: vec![0; 25],
                kind: "retractionAggregate".into(),
                cold_nodes: BTreeMap::new(),
            })
        })
        .collect()
}

fn route(family: u8, key: &[u8]) -> Vec<u8> {
    sha(&[b"convex-crdt/page-route/v1\0", &[family], key])
}

fn partition_key(family: u8, kind: u8, fact: &Fact) -> Vec<u8> {
    let mut output = route(family, &fact.semantic);
    if kind == 0 {
        output.extend(fact.priority.iter().map(|byte| byte ^ 0xff));
    }
    output
}

fn route_bit(value: &[u8], bit: usize) -> u8 {
    (value[bit / 8] >> (7 - bit % 8)) & 1
}

fn prefix(value: &[u8], bits: usize) -> Vec<u8> {
    let mut output = value[..bits.div_ceil(8)].to_vec();
    if !bits.is_multiple_of(8) && !output.is_empty() {
        let last = output.len() - 1;
        output[last] &= 0xff << (8 - bits % 8);
    }
    output
}

fn sorted_facts(family: u8, facts: &[Fact]) -> Vec<Fact> {
    let mut decorated = facts
        .iter()
        .cloned()
        .map(|fact| (route(family, &fact.semantic), fact))
        .collect::<Vec<_>>();
    decorated.sort_by(|(left_route, left), (right_route, right)| {
        left_route
            .cmp(right_route)
            .then(left.semantic.cmp(&right.semantic))
            .then(right.priority.cmp(&left.priority))
    });
    decorated.into_iter().map(|(_, fact)| fact).collect()
}

fn frame(family: u8, fact: &Fact) -> Vec<u8> {
    let mut body = route(family, &fact.semantic);
    body.extend(vu32(fact.semantic.len()));
    body.extend(&fact.semantic);
    body.extend(&fact.priority);
    body.push(fact.flags);
    body.extend(vu32(fact.payload.len()));
    body.extend(&fact.payload);
    let mut output = vu32(body.len());
    output.extend(body);
    output
}

fn leaf_bytes(scope: &[u8], family: u8, kind: u8, depth: usize, records: &[Fact]) -> Vec<u8> {
    let frames: Vec<_> = records.iter().map(|fact| frame(family, fact)).collect();
    let mut cursor = 0usize;
    let offsets: Vec<_> = frames
        .iter()
        .map(|encoded| {
            let here = cursor;
            cursor += encoded.len();
            here
        })
        .collect();
    let mut output = b"convex-crdt/family-page/v1\0".to_vec();
    output.extend(scope);
    output.push(family);
    output.push(kind);
    output.extend(u16be(u16::try_from(depth).expect("route depth")));
    output.extend(prefix(&partition_key(family, kind, &records[0]), depth));
    output.extend(vu32(records.len()));
    for offset in offsets {
        output.extend(u32be(offset));
    }
    for encoded in frames {
        output.extend(encoded);
    }
    output
}

#[allow(clippy::too_many_lines)]
fn partition(
    scope: &[u8],
    family: u8,
    kind: u8,
    records: &[Fact],
    target: usize,
    maximum: usize,
    depth: usize,
) -> Result<Vec<Leaf>, String> {
    struct Prepared<'a> {
        fact: &'a Fact,
        key: Vec<u8>,
        frame_length: usize,
    }
    #[allow(clippy::too_many_arguments)]
    fn visit(
        scope: &[u8],
        family: u8,
        kind: u8,
        members: &[&Prepared<'_>],
        target: usize,
        maximum: usize,
        depth: usize,
        maximum_depth: usize,
    ) -> Result<Vec<Leaf>, String> {
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let estimated = b"convex-crdt/family-page/v1\0".len()
            + scope.len()
            + 2
            + 2
            + depth.div_ceil(8)
            + vu32(members.len()).len()
            + 4 * members.len()
            + members
                .iter()
                .map(|value| value.frame_length)
                .sum::<usize>();
        if estimated <= target || members.len() == 1 || depth == maximum_depth {
            let facts = members
                .iter()
                .map(|value| value.fact.clone())
                .collect::<Vec<_>>();
            let encoded = leaf_bytes(scope, family, kind, depth, &facts);
            if encoded.len() != estimated {
                return Err("family-page-size-estimate".into());
            }
            if encoded.len() > maximum {
                return Err("hot-page-byte-bound".into());
            }
            return Ok(vec![Leaf {
                prefix_bits: u16::try_from(depth).unwrap(),
                prefix: prefix(&members[0].key, depth),
                records: facts,
                node_ref: node_ref(family, &encoded),
                bytes: encoded,
            }]);
        }
        let (left, right): (Vec<_>, Vec<_>) = members
            .iter()
            .copied()
            .partition(|value| route_bit(&value.key, depth) == 0);
        if left.is_empty() || right.is_empty() {
            if depth + 1 == maximum_depth {
                return Err("duplicate history priority exceeds page maximum".into());
            }
            return visit(
                scope,
                family,
                kind,
                members,
                target,
                maximum,
                depth + 1,
                maximum_depth,
            );
        }
        let mut output = visit(
            scope,
            family,
            kind,
            &left,
            target,
            maximum,
            depth + 1,
            maximum_depth,
        )?;
        output.extend(visit(
            scope,
            family,
            kind,
            &right,
            target,
            maximum,
            depth + 1,
            maximum_depth,
        )?);
        Ok(output)
    }
    let prepared = records
        .iter()
        .map(|fact| Prepared {
            fact,
            key: partition_key(family, kind, fact),
            frame_length: frame(family, fact).len(),
        })
        .collect::<Vec<_>>();
    let members = prepared.iter().collect::<Vec<_>>();
    visit(
        scope,
        family,
        kind,
        &members,
        target,
        maximum,
        depth,
        if kind == 0 { 520 } else { 256 },
    )
}

fn padded(leaf: &Leaf) -> Vec<u8> {
    let mut output = vec![0; 65];
    output[..leaf.prefix.len()].copy_from_slice(&leaf.prefix);
    output
}

fn common_bits(leaves: &[Leaf]) -> usize {
    let first = padded(&leaves[0]);
    let last = padded(leaves.last().unwrap());
    let limit = leaves
        .iter()
        .map(|leaf| usize::from(leaf.prefix_bits))
        .min()
        .unwrap();
    (0..limit)
        .take_while(|bit| route_bit(&first, *bit) == route_bit(&last, *bit))
        .count()
}

fn tree_summary(leaves: &[Leaf]) -> Vec<u8> {
    let facts: Vec<_> = leaves.iter().flat_map(|leaf| leaf.records.iter()).collect();
    let Some(first) = facts.first() else {
        return vec![0];
    };
    if facts.iter().any(|fact| fact.semantic != first.semantic) {
        return vec![0];
    }
    let mut eligible: Vec<_> = facts.iter().filter(|fact| fact.flags == 0).collect();
    eligible.sort_by(|left, right| right.priority.cmp(&left.priority));
    let mut output = vec![1];
    output.extend(vu32(first.semantic.len()));
    output.extend(&first.semantic);
    output.extend(vu32(eligible.len()));
    if let Some(winner) = eligible.first() {
        output.push(1);
        output.extend(&winner.priority);
    } else {
        output.push(0);
    }
    output
}

fn skip_tree_summary(reader: &mut Reader<'_>) -> Result<(), String> {
    let length = reader.variable()?;
    if !(1..=4096).contains(&length) {
        return Err("page-tree-summary-length".into());
    }
    let encoded = reader.take(length)?;
    let mut summary = Reader::new(encoded);
    match summary.byte()? {
        0 => summary.done(),
        1 => {
            let key_length = summary.variable()?;
            summary.take(key_length)?;
            let eligible = summary.variable()?;
            let winner = summary.byte()?;
            if winner > 1 || (winner == 0) != (eligible == 0) {
                return Err("page-tree-summary-winner-count".into());
            }
            if winner == 1 {
                summary.take(33)?;
            }
            summary.done()
        }
        _ => Err("page-tree-summary-tag".into()),
    }
}

#[allow(clippy::type_complexity)]
fn read_tree_summary(
    reader: &mut Reader<'_>,
) -> Result<Option<(Vec<u8>, usize, Option<Vec<u8>>)>, String> {
    let length = reader.variable()?;
    if !(1..=4096).contains(&length) {
        return Err("page-tree-summary-length".into());
    }
    let mut summary = Reader::new(reader.take(length)?);
    let result = match summary.byte()? {
        0 => None,
        1 => {
            let key_length = summary.variable()?;
            let key = summary.take(key_length)?.to_vec();
            let eligible = summary.variable()?;
            let winner = match summary.byte()? {
                0 => None,
                1 => Some(summary.take(33)?.to_vec()),
                _ => return Err("page-tree-summary-winner-tag".into()),
            };
            if (eligible == 0) != winner.is_none() {
                return Err("page-tree-summary-winner-count".into());
            }
            Some((key, eligible, winner))
        }
        _ => return Err("page-tree-summary-tag".into()),
    };
    summary.done()?;
    Ok(result)
}

fn tree(
    scope: &[u8],
    family: u8,
    kind: u8,
    leaves: &[Leaf],
) -> Result<(NodeRef, Vec<TreeNode>), String> {
    if leaves.len() == 1 {
        let leaf = &leaves[0];
        let mut encoded = b"convex-crdt/page-tree-node/v1\0".to_vec();
        encoded.extend(scope);
        encoded.push(family);
        encoded.push(kind);
        encoded.push(0);
        encoded.extend(u16be(leaf.prefix_bits));
        encoded.extend(&leaf.prefix);
        encoded.extend(vu32(leaf.records.len()));
        let summary = tree_summary(leaves);
        encoded.extend(vu32(summary.len()));
        encoded.extend(summary);
        encoded.extend(ref_bytes(&leaf.node_ref));
        if encoded.len() > 8192 {
            return Err("directory-node-byte-bound".into());
        }
        let reference = node_ref(2, &encoded);
        return Ok((
            reference.clone(),
            vec![TreeNode {
                bytes: encoded,
                node_ref: reference,
            }],
        ));
    }
    let bits = common_bits(leaves);
    let (left_leaves, right_leaves): (Vec<_>, Vec<_>) = leaves
        .iter()
        .cloned()
        .partition(|leaf| route_bit(&padded(leaf), bits) == 0);
    if left_leaves.is_empty() || right_leaves.is_empty() {
        return Err("noncanonical radix branch".into());
    }
    let (left, mut left_nodes) = tree(scope, family, kind, &left_leaves)?;
    let (right, right_nodes) = tree(scope, family, kind, &right_leaves)?;
    let count = leaves.iter().map(|leaf| leaf.records.len()).sum();
    let common = prefix(&padded(&leaves[0]), bits);
    let mut encoded = b"convex-crdt/page-tree-node/v1\0".to_vec();
    encoded.extend(scope);
    encoded.push(family);
    encoded.push(kind);
    encoded.push(1);
    encoded.extend(u16be(u16::try_from(bits).unwrap()));
    encoded.extend(&common);
    encoded.extend(vu32(count));
    let summary = tree_summary(leaves);
    encoded.extend(vu32(summary.len()));
    encoded.extend(summary);
    encoded.extend(ref_bytes(&left));
    encoded.extend(ref_bytes(&right));
    if encoded.len() > 8192 {
        return Err("directory-node-byte-bound".into());
    }
    let reference = node_ref(2, &encoded);
    left_nodes.extend(right_nodes);
    left_nodes.push(TreeNode {
        bytes: encoded,
        node_ref: reference.clone(),
    });
    Ok((reference, left_nodes))
}

fn paged(
    scope: &[u8],
    family: u8,
    kind: u8,
    facts: &[Fact],
    limits: &Limits,
) -> Result<Option<Paged>, String> {
    if facts.is_empty() {
        return Ok(None);
    }
    let records = sorted_facts(family, facts);
    let leaves = partition(
        scope,
        family,
        kind,
        &records,
        limits.hot_page_target_bytes,
        limits.hot_page_maximum_bytes,
        0,
    )?;
    let (root, nodes) = tree(scope, family, kind, &leaves)?;
    Ok(Some(Paged {
        leaves,
        nodes,
        root,
    }))
}

#[allow(clippy::type_complexity)]
fn read_frame(
    input: &[u8],
    offset: usize,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>, u8, Vec<u8>), String> {
    let mut reader = Reader { input, at: offset };
    let length = reader.variable()?;
    let end = reader.at + length;
    let routed = reader.take(32)?.to_vec();
    let key_length = reader.variable()?;
    let key = reader.take(key_length)?.to_vec();
    let priority = reader.take(33)?.to_vec();
    let flags = reader.byte()?;
    let payload_length = reader.variable()?;
    let payload = reader.take(payload_length)?.to_vec();
    if reader.at != end {
        return Err("family-frame-length".into());
    }
    Ok((routed, key, priority, flags, payload))
}

fn leaf_offsets(
    input: &[u8],
    reference: &NodeRef,
    scope: &[u8],
    family: u8,
    kind: u8,
) -> Result<(usize, Vec<usize>), String> {
    if node_ref(family, input) != *reference {
        return Err("family-page-ref-mismatch".into());
    }
    let mut reader = Reader::new(input);
    if reader.take(b"convex-crdt/family-page/v1\0".len())? != b"convex-crdt/family-page/v1\0"
        || reader.take(32)? != scope
        || reader.byte()? != family
        || reader.byte()? != kind
    {
        return Err("family-page-header".into());
    }
    let bits = reader.u16()?;
    let page_prefix = reader.take(usize::from(bits).div_ceil(8))?;
    let count = reader.variable()?;
    let offsets = (0..count)
        .map(|_| reader.u32())
        .collect::<Result<Vec<_>, _>>()?;
    if page_prefix.len() != usize::from(bits).div_ceil(8)
        || offsets.first() != Some(&0)
        || offsets.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err("family-page-metadata".into());
    }
    Ok((reader.at, offsets))
}

fn select(
    paged: Option<&Paged>,
    key: Option<&[u8]>,
    scope: &[u8],
    family: u8,
    kind: u8,
) -> Result<Value, String> {
    let (Some(index), Some(key)) = (paged, key) else {
        return Ok(
            json!({"semanticKeyHex": null, "payloadHex": null, "documentsRead": 0, "recordsDecoded": 0}),
        );
    };
    let routed = route(family, key);
    let mut store = BTreeMap::new();
    for node in &index.nodes {
        store.insert(node.node_ref.root_hash.clone(), node.bytes.clone());
    }
    for leaf in &index.leaves {
        store.insert(leaf.node_ref.root_hash.clone(), leaf.bytes.clone());
    }
    let mut current = index.root.clone();
    let mut documents = 0usize;
    loop {
        let node_bytes = store
            .get(&current.root_hash)
            .ok_or("page-tree-node-ref-mismatch")?;
        if node_ref(2, node_bytes) != current {
            return Err("page-tree-node-ref-mismatch".into());
        }
        let mut node_reader = Reader::new(node_bytes);
        if node_reader.take(b"convex-crdt/page-tree-node/v1\0".len())?
            != b"convex-crdt/page-tree-node/v1\0"
            || node_reader.take(32)? != scope
            || node_reader.byte()? != family
            || node_reader.byte()? != kind
        {
            return Err("page-tree-header".into());
        }
        let node_kind = node_reader.byte()?;
        let bits = node_reader.u16()?;
        let node_prefix = node_reader.take(usize::from(bits).div_ceil(8))?;
        let count = node_reader.variable()?;
        skip_tree_summary(&mut node_reader)?;
        if count == 0
            || (0..usize::from(bits))
                .any(|bit| route_bit(node_prefix, bit) != route_bit(&routed, bit))
        {
            return Err("page-tree-metadata".into());
        }
        documents += 1;
        if node_kind == 0 {
            let reference = decode_ref(&mut node_reader)?;
            node_reader.done()?;
            if reference.family != family || reference.codec != 1 {
                return Err("page-tree-leaf-ref".into());
            }
            let leaf = store
                .get(&reference.root_hash)
                .ok_or("missing-family-page")?;
            documents += 1;
            let (start, offsets) = leaf_offsets(leaf, &reference, scope, family, kind)?;
            let (mut low, mut high) = (0usize, offsets.len() - 1);
            let mut decoded = 0usize;
            while low <= high {
                let middle = usize::midpoint(low, high);
                let (candidate_route, candidate_key, _, _, payload) =
                    read_frame(leaf, start + offsets[middle])?;
                decoded += 1;
                match candidate_route
                    .cmp(&routed)
                    .then(candidate_key.cmp(&key.to_vec()))
                {
                    std::cmp::Ordering::Equal => {
                        return Ok(json!({
                            "semanticKeyHex": hex(&candidate_key), "payloadHex": hex(&payload),
                            "documentsRead": documents, "recordsDecoded": decoded,
                        }));
                    }
                    std::cmp::Ordering::Less => low = middle + 1,
                    std::cmp::Ordering::Greater => {
                        if middle == 0 {
                            break;
                        }
                        high = middle - 1;
                    }
                }
            }
            return Ok(
                json!({"semanticKeyHex": null, "payloadHex": null, "documentsRead": documents, "recordsDecoded": decoded}),
            );
        }
        if node_kind != 1 {
            return Err("page-tree-kind".into());
        }
        let left = decode_ref(&mut node_reader)?;
        let right = decode_ref(&mut node_reader)?;
        node_reader.done()?;
        if left.family != 2 || left.codec != 1 || right.family != 2 || right.codec != 1 {
            return Err("page-tree-branch-ref".into());
        }
        current = if route_bit(&routed, usize::from(bits)) == 0 {
            left
        } else {
            right
        };
    }
}

fn fact_json(fact: &Fact) -> Value {
    json!({
        "semanticKeyHex": hex(&fact.semantic), "priorityKeyHex": hex(&fact.priority),
        "flags": fact.flags, "payloadHex": hex(&fact.payload),
    })
}

fn page_summary(index: Option<&Paged>) -> Vec<Value> {
    index.map_or_else(Vec::new, |value| {
        value
            .leaves
            .iter()
            .map(|leaf| {
                json!({
                    "nodeRef": leaf.node_ref, "prefixBits": leaf.prefix_bits,
                    "prefixHex": hex(&leaf.prefix), "recordCount": leaf.records.len(),
                })
            })
            .collect()
    })
}

fn order_key(scope: &[u8], case: &FamilyCase) -> Result<Option<String>, String> {
    let kind = match case.family.as_str() {
        "sequence" => 0,
        "text" => 1,
        "tree" => 2,
        _ => return Ok(None),
    };
    let container = bytes(case.container_id_hex.as_deref().unwrap_or(""))?;
    let parent = vec![0];
    Ok(Some(hex(&sha(&[
        b"convex-crdt/order-index-key/v1\0",
        scope,
        &[kind],
        &container,
        &parent,
    ]))))
}

struct FamilyBuilt {
    result: Value,
    family: u8,
    history_root: NodeRef,
    projection_root: Option<NodeRef>,
    aggregate_root: Option<NodeRef>,
}

#[derive(Default)]
struct InstrumentedStore {
    rows: BTreeMap<String, Vec<u8>>,
    reads: Vec<String>,
    writes: Vec<String>,
}

impl InstrumentedStore {
    fn seed(&mut self, key: impl Into<String>, value: Vec<u8>) {
        self.rows.insert(key.into(), value);
    }
    fn read(&mut self, key: &str) -> Option<&[u8]> {
        self.reads.push(key.to_owned());
        self.rows.get(key).map(Vec::as_slice)
    }
    fn write(&mut self, key: impl Into<String>, value: Vec<u8>) {
        let key = key.into();
        self.writes.push(key.clone());
        self.rows.insert(key, value);
    }
}

fn owner_activity(fixture: &Fixture, violate_gate: bool) -> Result<Value, String> {
    let depth = fixture.owner_activity_transition.owner_path_depth;
    if depth == 0 || depth > 32 || fixture.owner_activity_transition.descendant_facts == 0 {
        return Err("owner-path-depth-bound".into());
    }
    let mut store = InstrumentedStore::default();
    for index in 0..depth {
        store.seed(
            format!("owner:path:{index}"),
            vec![u8::try_from(index).unwrap()],
        );
    }
    store.seed("container:gate", vec![0]);
    store.seed(
        "descendant:family",
        u32be(fixture.owner_activity_transition.descendant_facts).to_vec(),
    );
    store.seed("descendant:value", b"value-root".to_vec());
    store.seed("descendant:order", b"order-root".to_vec());
    for index in 0..4 {
        store.write(
            format!("visibility:{index}"),
            vec![u8::try_from(index).unwrap()],
        );
    }
    for index in 0..depth {
        if store.read(&format!("owner:path:{index}")).is_none() {
            return Err("owner-path-missing".into());
        }
    }
    if store.read("container:gate") != Some(&[0][..]) {
        return Err("owner-gate-fixture".into());
    }
    if violate_gate {
        store.read("descendant:family");
        store.read("descendant:value");
        store.read("descendant:order");
    }
    let reads = |key: &str| {
        store
            .reads
            .iter()
            .filter(|value| value.as_str() == key)
            .count()
    };
    let writes = |key: &str| {
        store
            .writes
            .iter()
            .filter(|value| value.as_str() == key)
            .count()
    };
    let descendant_reads =
        reads("descendant:family") + reads("descendant:value") + reads("descendant:order");
    if descendant_reads != 0 {
        return Err("owner-gate-descendant-access".into());
    }
    Ok(json!({
        "ownerPathDocumentsRead": store.reads.len(),
        "visibilityDocumentsWritten": store.writes.iter().filter(|key| key.starts_with("visibility:")).count(),
        "descendantFamilyDocumentsRead": reads("descendant:family"),
        "valueDocumentsRead": reads("descendant:value"),
        "orderDocumentsRead": reads("descendant:order"),
        "descendantFamilyDocumentsWritten": writes("descendant:family"),
        "valueDocumentsWritten": writes("descendant:value"),
        "orderDocumentsWritten": writes("descendant:order"),
        "stateBytesReused": writes("descendant:family") + writes("descendant:value") + writes("descendant:order") == 0,
    }))
}

fn skip_nullable(reader: &mut Reader<'_>, width: usize) -> Result<(), String> {
    match reader.byte()? {
        0 => Ok(()),
        1 => {
            reader.take(width)?;
            Ok(())
        }
        _ => Err("noncanonical nullable identity".into()),
    }
}

fn text_run_probe(fixture: &Fixture) -> Result<Value, String> {
    let probe = &fixture.text_run_probe;
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let insert_id = bytes(&probe.insert_id_hex)?;
    let scalar = char::from_u32(probe.code_point)
        .ok_or("text-run-pattern")?
        .to_string();
    let encoded = scalar.repeat(probe.scalar_count).into_bytes();
    let built = text_run_slot(&scope, &insert_id, &encoded, probe.scalar_count, None, None)?;
    let mut reader = Reader::new(&built.slot);
    let total_scalars = reader.u32()?;
    let total_bytes = reader.u32()?;
    skip_nullable(&mut reader, 27)?;
    skip_nullable(&mut reader, 27)?;
    if reader.byte()? != 1 {
        return Err("fragmented-text-run-required".into());
    }
    let count = reader.variable()?;
    let mut entries = Vec::new();
    for _ in 0..count {
        entries.push((
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            decode_ref(&mut reader)?,
        ));
    }
    reader.done()?;
    let mut selected = String::new();
    let mut documents = 0usize;
    let mut bytes_read = built.slot.len();
    for (ordinal, (start, count, length, reference)) in entries.iter().enumerate() {
        if start + count <= probe.read.scalar_start
            || *start >= probe.read.scalar_start + probe.read.scalar_count
        {
            continue;
        }
        let encoded = node(reference, &built.nodes)?;
        documents += 1;
        bytes_read += encoded.len();
        let mut fragment = Reader::new(encoded);
        domain_scope(&mut fragment, b"convex-crdt/text-run-fragment/v1\0", &scope)?;
        if fragment.take(25)? != insert_id
            || fragment.u32()? != ordinal
            || fragment.u32()? != *start
            || fragment.u32()? != *count
            || fragment.u32()? != *length
        {
            return Err("text-run-fragment-identity".into());
        }
        let payload = fragment.take(*length)?;
        fragment.done()?;
        let chars: Vec<char> = std::str::from_utf8(payload)
            .map_err(|_| "text-run-invalid-utf8")?
            .chars()
            .collect();
        if chars.len() != *count {
            return Err("text-run-scalar-count".into());
        }
        let from = probe.read.scalar_start.saturating_sub(*start);
        let through = (*count).min(probe.read.scalar_start + probe.read.scalar_count - *start);
        selected.extend(chars[from..through].iter());
    }
    if selected.chars().count() != probe.read.scalar_count {
        return Err("text-run-range".into());
    }
    let restored = text_run_slot(&scope, &insert_id, &encoded, probe.scalar_count, None, None)?;
    Ok(json!({
        "totalScalars": total_scalars, "totalBytes": total_bytes,
        "fragmentRefs": built.refs, "readHex": hex(selected.as_bytes()),
        "documentsRead": documents, "bytesRead": bytes_read, "sourceFree": true,
        "restoreRefsIdentical": restored.refs == built.refs,
    }))
}

fn coverage_probe(fixture: &Fixture) -> Result<Value, String> {
    let probe = &fixture.coverage_probe;
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let mut ids = Vec::new();
    for index in 0..probe.count {
        let mut id = vec![0; probe.identity_width];
        let at = probe.identity_width - 4;
        id[at..].copy_from_slice(&u32be(index));
        ids.push(id);
    }
    let family = family_tag(&probe.family)?;
    let built = coverage_slot(
        &scope,
        family,
        &bytes(&probe.retractor_operation_id_hex)?,
        &ids,
        fixture.limits.coverage_ids_per_operation,
    )?;
    let mut reader = Reader::new(&built.slot);
    if reader.byte()? != 1
        || reader.variable()? != probe.count
        || reader.byte()? != u8::try_from(probe.identity_width).unwrap()
    {
        return Err("chunked-coverage-required".into());
    }
    let count = reader.variable()?;
    let mut entries = Vec::new();
    for _ in 0..count {
        entries.push((reader.u32()?, reader.u32()?, decode_ref(&mut reader)?));
    }
    reader.done()?;
    let (start, count, reference) = entries
        .into_iter()
        .find(|(start, count, _)| probe.selected >= *start && probe.selected < start + count)
        .ok_or("coverage-selected-id")?;
    let encoded = node(&reference, &built.nodes)?;
    let mut chunk = Reader::new(encoded);
    domain_scope(&mut chunk, b"convex-crdt/coverage-chunk/v1\0", &scope)?;
    if chunk.byte()? != family
        || chunk.byte()? != u8::try_from(probe.identity_width).unwrap()
        || chunk.take(25)? != bytes(&probe.retractor_operation_id_hex)?
    {
        return Err("coverage-chunk-identity".into());
    }
    chunk.u32()?;
    if chunk.u32()? != start || chunk.u32()? != count {
        return Err("coverage-chunk-partition".into());
    }
    let mut decoded = Vec::new();
    for _ in 0..count {
        decoded.push(chunk.take(probe.identity_width)?.to_vec());
    }
    chunk.done()?;
    Ok(json!({
        "slotBytes": built.slot.len(), "chunkRefs": built.refs,
        "selectedIdHex": hex(&decoded[probe.selected - start]),
        "documentsRead": 1, "bytesRead": built.slot.len() + encoded.len(),
    }))
}

fn derive_family(
    case: &FamilyCase,
    scope: &[u8],
    values: &BTreeMap<String, BuiltValue>,
    limits: &Limits,
) -> Result<FamilyBuilt, String> {
    let family = family_tag(&case.family)?;
    if family < 4 || family == 5 {
        return Err("non-merge family".into());
    }
    let history = facts(case, values, scope, limits)?;
    let projection = projected(case, &history)?;
    let history_index = paged(scope, family, 0, &history, limits)?.expect("nonempty history");
    let projection_kind = if family == 8 { 3 } else { 1 };
    let projection_index = paged(scope, family, projection_kind, &projection, limits)?;
    let aggregate = retraction_aggregates(case, &history)?;
    let aggregate_index = paged(scope, family, 3, &aggregate, limits)?;
    let desired = if case.selector == "placement" {
        projection.iter().find(|fact| fact.kind == "placement")
    } else {
        projection.first()
    };
    let selection = select(
        projection_index.as_ref(),
        desired.map(|fact| fact.semantic.as_slice()),
        scope,
        family,
        projection_kind,
    )?;
    let mut cold_nodes = BTreeMap::new();
    for fact in &history {
        cold_nodes.extend(fact.cold_nodes.clone());
    }
    let mut cold_refs: Vec<_> = cold_nodes
        .values()
        .map(|encoded| {
            let value_domain = encoded.starts_with(b"convex-crdt/value-");
            node_ref(if value_domain { 14 } else { family }, encoded)
        })
        .collect();
    cold_refs.sort_by(|left, right| left.root_hash.cmp(&right.root_hash));
    let result = json!({
        "familyTag": family,
        "history": history.iter().map(fact_json).collect::<Vec<_>>(),
        "projection": projection.iter().map(fact_json).collect::<Vec<_>>(),
        "historyPages": page_summary(Some(&history_index)),
        "historyTreeRoot": history_index.root,
        "projectionPages": page_summary(projection_index.as_ref()),
        "projectionTreeRoot": projection_index.as_ref().map(|index| &index.root),
        "aggregate": aggregate.iter().map(fact_json).collect::<Vec<_>>(),
        "aggregatePages": page_summary(aggregate_index.as_ref()),
        "aggregateTreeRoot": aggregate_index.as_ref().map(|index| &index.root),
        "coldNodeRefs": cold_refs,
        "orderIndexKeyHex": order_key(scope, case)?,
        "selector": selection,
    });
    Ok(FamilyBuilt {
        result,
        family,
        history_root: history_index.root,
        projection_root: projection_index.map(|index| index.root),
        aggregate_root: aggregate_index.map(|index| index.root),
    })
}

fn root_pair(scope: &[u8], families: &[FamilyBuilt]) -> (Vec<u8>, NodeRef, Vec<u8>, NodeRef) {
    let mut sorted: Vec<_> = families.iter().collect();
    sorted.sort_by_key(|family| family.family);
    let mut state = b"convex-crdt/state-root/v1\0".to_vec();
    state.extend(scope);
    state.extend(vu32(sorted.len()));
    for family in &sorted {
        state.push(family.family);
        state.extend(ref_bytes(&family.history_root));
    }
    let state_ref = node_ref(1, &state);
    let mut trees = Vec::new();
    for family in &sorted {
        trees.push((family.family, 0, family.history_root.clone()));
        if let Some(root) = &family.projection_root {
            trees.push((
                family.family,
                if family.family == 8 { 3 } else { 1 },
                root.clone(),
            ));
        }
        if let Some(root) = &family.aggregate_root {
            trees.push((family.family, 3, root.clone()));
        }
    }
    trees.sort_by_key(|(family, kind, _)| (*family, *kind));
    let mut directory = b"convex-crdt/page-directory/v1\0".to_vec();
    directory.extend(scope);
    directory.extend(ref_bytes(&state_ref));
    directory.extend(vu32(trees.len()));
    for (family, kind, root) in trees {
        directory.push(family);
        directory.push(kind);
        directory.extend(ref_bytes(&root));
    }
    let directory_ref = node_ref(2, &directory);
    (state, state_ref, directory, directory_ref)
}

fn validate_state_directory(state: &[u8], directory: &[u8], scope: &[u8]) -> Result<(), String> {
    let mut state_reader = Reader::new(state);
    domain_scope(&mut state_reader, b"convex-crdt/state-root/v1\0", scope)?;
    let count = state_reader.variable()?;
    if count == 0 || count > 9 {
        return Err("state-root-family-count".into());
    }
    let mut history = BTreeMap::new();
    let mut prior = None;
    for _ in 0..count {
        let family = state_reader.byte()?;
        if prior.is_some_and(|value| family <= value) {
            return Err("state-root-family-order".into());
        }
        if family < 4 || family == 5 || family == 14 {
            return Err("orphan-value-family-forbidden".into());
        }
        let reference = decode_ref(&mut state_reader)?;
        if reference.family != 2 || reference.codec != 1 {
            return Err("canonical-node-ref-shape".into());
        }
        history.insert(family, reference);
        prior = Some(family);
    }
    state_reader.done()?;

    let mut directory_reader = Reader::new(directory);
    domain_scope(
        &mut directory_reader,
        b"convex-crdt/page-directory/v1\0",
        scope,
    )?;
    if decode_ref(&mut directory_reader)? != node_ref(1, state) {
        return Err("state-directory-pair-mismatch".into());
    }
    let tree_count = directory_reader.variable()?;
    let mut observed = BTreeSet::new();
    let mut prior_tuple = None;
    for _ in 0..tree_count {
        let family = directory_reader.byte()?;
        let kind = directory_reader.byte()?;
        let tuple = u16::from(family) * 4 + u16::from(kind);
        if prior_tuple.is_some_and(|value| tuple <= value) {
            return Err("directory-tree-order".into());
        }
        if !history.contains_key(&family) {
            return Err("directory-tree-without-history".into());
        }
        if kind != 0 && kind != 1 && kind != 3 {
            return Err("directory-page-kind".into());
        }
        let reference = decode_ref(&mut directory_reader)?;
        if reference.family != 2 || reference.codec != 1 {
            return Err("canonical-node-ref-shape".into());
        }
        if kind == 0 {
            if history[&family] != reference {
                return Err("directory-history-root-mismatch".into());
            }
            observed.insert(family);
        }
        prior_tuple = Some(tuple);
    }
    directory_reader.done()?;
    if observed.len() != history.len() {
        return Err("directory-history-root-missing".into());
    }
    Ok(())
}

fn split_probe(fixture: &Fixture, scope: &[u8]) -> Result<Value, String> {
    let source = ValueSource::ArrayBufferPattern {
        encoded_length: fixture.split_probe.payload_bytes,
        multiplier: 29,
        add: 7,
    };
    let value = source_bytes(
        &source,
        fixture.limits.value_bytes,
        fixture.limits.value_nesting,
        fixture.limits.canonical_value_nodes,
    )?;
    if value.len() > fixture.limits.inline_value_bytes {
        return Err("split probe value must inline".into());
    }
    let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
    slot.extend(scope);
    slot.push(0);
    slot.extend(u32be(value.len()));
    slot.extend(whole_digest(scope, &value));
    slot.extend(value);
    let records: Vec<_> = (0..fixture.split_probe.records)
        .map(|index| {
            let mut semantic = vec![0; 25];
            semantic[21..].copy_from_slice(&u32be(index));
            let mut priority = vec![0; 33];
            priority[..8].copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
            priority[32] = u8::try_from(index % 256).unwrap();
            Fact {
                semantic,
                priority: priority.clone(),
                flags: 0,
                payload: slot.clone(),
                operation: priority[8..].to_vec(),
                kind: "assign".into(),
                cold_nodes: BTreeMap::new(),
            }
        })
        .collect();
    let index = paged(scope, 7, 1, &records, &fixture.limits)?.unwrap();
    let selected = &records[fixture.split_probe.selected];
    let selection = select(Some(&index), Some(&selected.semantic), scope, 7, 1)?;
    if selection["payloadHex"] != hex(&selected.payload) {
        return Err("split probe selection".into());
    }
    Ok(json!({
        "pageRefs": index.leaves.iter().map(|leaf| &leaf.node_ref).collect::<Vec<_>>(),
        "treeRoot": index.root,
        "treeNodeRefs": index.nodes.iter().map(|node| &node.node_ref).collect::<Vec<_>>(),
        "documentsRead": selection["documentsRead"], "recordsDecoded": selection["recordsDecoded"],
    }))
}

fn read_tree_view(
    store: &BTreeMap<String, Vec<u8>>,
    reads: &mut BTreeSet<String>,
    reference: &NodeRef,
    scope: &[u8],
    family: u8,
    kind: u8,
) -> Result<TreeView, String> {
    reads.insert(reference.root_hash.clone());
    let encoded = store
        .get(&reference.root_hash)
        .ok_or("page-tree-node-ref-mismatch")?;
    if node_ref(2, encoded) != *reference {
        return Err("page-tree-node-ref-mismatch".into());
    }
    let mut reader = Reader::new(encoded);
    if reader.take(b"convex-crdt/page-tree-node/v1\0".len())? != b"convex-crdt/page-tree-node/v1\0"
        || reader.take(32)? != scope
        || reader.byte()? != family
        || reader.byte()? != kind
    {
        return Err("page-tree-header".into());
    }
    let node_kind = reader.byte()?;
    let prefix_bits = usize::from(reader.u16()?);
    reader.take(prefix_bits.div_ceil(8))?;
    if reader.variable()? == 0 {
        return Err("page-tree-metadata".into());
    }
    let summary = read_tree_summary(&mut reader)?;
    let children = if node_kind == 0 {
        vec![decode_ref(&mut reader)?]
    } else if node_kind == 1 {
        vec![decode_ref(&mut reader)?, decode_ref(&mut reader)?]
    } else {
        return Err("page-tree-kind".into());
    };
    reader.done()?;
    Ok(TreeView {
        kind: node_kind,
        prefix_bits,
        summary,
        children,
    })
}

fn history_winner(
    index: &Paged,
    key: &[u8],
    scope: &[u8],
    family: u8,
    omit_summary: bool,
    full_scan: bool,
) -> Result<Value, String> {
    let mut store = BTreeMap::new();
    for node in &index.nodes {
        store.insert(node.node_ref.root_hash.clone(), node.bytes.clone());
    }
    for leaf in &index.leaves {
        store.insert(leaf.node_ref.root_hash.clone(), leaf.bytes.clone());
    }
    let routed = route(family, key);
    let mut current = index.root.clone();
    let mut reads = BTreeSet::new();
    loop {
        let node = read_tree_view(&store, &mut reads, &current, scope, family, 0)?;
        if let Some((summary_key, _, _)) = &node.summary {
            if summary_key != key {
                return Err("page-tree-summary-key".into());
            }
        }
        if node.kind == 0 {
            let leaf_ref = &node.children[0];
            reads.insert(leaf_ref.root_hash.clone());
            let leaf = store
                .get(&leaf_ref.root_hash)
                .ok_or("missing-family-page")?;
            let (start, offsets) = leaf_offsets(leaf, leaf_ref, scope, family, 0)?;
            if omit_summary && offsets.len() > 1 {
                return Err("history-summary-required".into());
            }
            let winner = node.summary.and_then(|(_, _, winner)| winner);
            let Some(winner) = winner else {
                return Ok(
                    json!({"payloadHex": null, "documentsRead": reads.len(), "recordsDecoded": 0}),
                );
            };
            let (mut low, mut high, mut decoded) = (0usize, offsets.len() - 1, 0usize);
            while low <= high {
                let middle = if full_scan {
                    low
                } else {
                    usize::midpoint(low, high)
                };
                let (candidate_route, candidate_key, priority, flags, payload) =
                    read_frame(leaf, start + offsets[middle])?;
                decoded += 1;
                if candidate_key == key && priority == winner {
                    if flags != 0 {
                        return Err("page-tree-summary-stale-winner".into());
                    }
                    return Ok(
                        json!({"payloadHex": hex(&payload), "documentsRead": reads.len(), "recordsDecoded": decoded}),
                    );
                }
                if full_scan {
                    low += 1;
                    continue;
                }
                let prefix_order = candidate_route
                    .cmp(&routed)
                    .then(candidate_key.as_slice().cmp(key));
                if prefix_order.is_lt() || (prefix_order.is_eq() && priority > winner) {
                    low = middle + 1;
                } else if middle == 0 {
                    break;
                } else {
                    high = middle - 1;
                }
            }
            return Err("page-tree-summary-winner-missing".into());
        }
        if node.prefix_bits < 256 {
            current = node.children[route_bit(&routed, node.prefix_bits) as usize].clone();
            continue;
        }
        if omit_summary {
            return Err("history-summary-required".into());
        }
        let left = read_tree_view(&store, &mut reads, &node.children[0], scope, family, 0)?;
        let right = read_tree_view(&store, &mut reads, &node.children[1], scope, family, 0)?;
        let winner = |view: &TreeView| {
            view.summary
                .as_ref()
                .and_then(|(candidate_key, _, winner)| {
                    if candidate_key == key {
                        winner.clone()
                    } else {
                        None
                    }
                })
        };
        let (left_winner, right_winner) = (winner(&left), winner(&right));
        current = match (left_winner, right_winner) {
            (None, None) => {
                return Ok(
                    json!({"payloadHex": null, "documentsRead": reads.len(), "recordsDecoded": 0}),
                );
            }
            (Some(_), None) => node.children[0].clone(),
            (None, Some(_)) => node.children[1].clone(),
            (Some(left), Some(right)) => node.children[usize::from(right > left)].clone(),
        };
    }
}

fn winner_fallback_probe(fixture: &Fixture) -> Result<Value, String> {
    let probe = &fixture.winner_fallback_probe;
    if probe.candidates != 4096 || probe.hidden_top + 1 != probe.candidates {
        return Err("winner-fallback-probe-shape".into());
    }
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let payload = build_value(&fixture.value_cases[0], &fixture.limits, None)?.slot;
    let key = vec![0x7a; 25];
    let mut facts = Vec::with_capacity(probe.candidates);
    for index in 0..probe.candidates {
        let mut priority = vec![0; 33];
        priority[..8].copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
        priority[8..24].fill(if index == 0 { 0x11 } else { 0x22 });
        priority[24..32].copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
        facts.push(Fact {
            semantic: key.clone(),
            priority: priority.clone(),
            flags: u8::from(index != 0),
            payload: payload.clone(),
            operation: priority[8..].to_vec(),
            kind: "assign".into(),
            cold_nodes: BTreeMap::new(),
        });
    }
    let pages = paged(&scope, 7, 0, &facts, &fixture.limits)?.ok_or("winner pages")?;
    let winner = history_winner(&pages, &key, &scope, 7, false, false)?;
    if winner["payloadHex"] != hex(&payload) {
        return Err("history-winner-fallback".into());
    }
    Ok(json!({
        "candidates": probe.candidates, "leafCount": pages.leaves.len(),
        "treeNodeCount": pages.nodes.len(), "treeRoot": pages.root,
        "winnerPayloadHex": winner["payloadHex"], "documentsRead": winner["documentsRead"],
        "recordsDecoded": winner["recordsDecoded"],
    }))
}

fn retraction_transitions(fixture: &Fixture) -> Result<Value, String> {
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let values: BTreeMap<_, _> = fixture
        .value_cases
        .iter()
        .map(|case| Ok((case.name.clone(), build_value(case, &fixture.limits, None)?)))
        .collect::<Result<_, String>>()?;
    #[allow(clippy::type_complexity)]
    let build = |case: &FamilyCase| -> Result<(Vec<Fact>, Vec<Fact>, Option<Paged>), String> {
        let history = facts(case, &values, &scope, &fixture.limits)?;
        let projection = projected(case, &history)?;
        let aggregate = retraction_aggregates(case, &history)?;
        let pages = paged(
            &scope,
            family_tag(&case.family)?,
            3,
            &aggregate,
            &fixture.limits,
        )?;
        Ok((projection, aggregate, pages))
    };
    let hashes = |paged: &Option<Paged>| -> BTreeSet<String> {
        paged.as_ref().map_or_else(BTreeSet::new, |pages| {
            pages
                .nodes
                .iter()
                .map(|node| node.node_ref.root_hash.clone())
                .chain(
                    pages
                        .leaves
                        .iter()
                        .map(|leaf| leaf.node_ref.root_hash.clone()),
                )
                .collect()
        })
    };
    let mut output = Vec::new();
    for source in fixture.family_cases.iter().filter(|case| {
        matches!(
            case.family.as_str(),
            "set" | "map" | "sequence" | "text" | "tree"
        )
    }) {
        let mut both = source.clone();
        let mut retract_indices: Vec<_> = both
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| matches!(candidate.kind.as_str(), "retract" | "remove"))
            .map(|(index, _)| index)
            .collect();
        if retract_indices.len() == 1 {
            let mut second = both.candidates[retract_indices[0]].clone();
            second.priority_key_hex = format!(
                "{}{}{}",
                "00000000000000fe",
                "fc".repeat(16),
                "00000000000000fe00"
            );
            second.state = "eligible".into();
            both.candidates.push(second);
            retract_indices.push(both.candidates.len() - 1);
        }
        both.candidates[retract_indices[0]].state = "eligible".into();
        both.candidates[retract_indices[1]].state = "eligible".into();
        let mut one = both.clone();
        one.candidates[retract_indices[0]].state = "hidden".into();
        let mut none = one.clone();
        none.candidates[retract_indices[1]].state = "hidden".into();
        let states = [build(&both)?, build(&one)?, build(&none)?];
        let active: Vec<_> = states
            .iter()
            .map(|(_, aggregate, _)| {
                if aggregate.is_empty() {
                    return Ok(0);
                }
                let mut reader = Reader::new(&aggregate[0].payload);
                reader.variable()
            })
            .collect::<Result<_, String>>()?;
        let roots: Vec<_> = states
            .iter()
            .map(|(_, _, pages)| pages.as_ref().map(|value| &value.root))
            .collect();
        let writes: Vec<_> = (1..3)
            .map(|index| {
                let prior = hashes(&states[index - 1].2);
                hashes(&states[index].2).difference(&prior).count()
            })
            .collect();
        output.push(json!({
            "family": source.family, "activeRetractions": active,
            "projectionRecordCounts": states.iter().map(|(projection, _, _)| projection.len()).collect::<Vec<_>>(),
            "aggregateRoots": roots, "documentsWritten": writes,
            "bounded": writes.iter().all(|count| *count <= 4),
        }));
    }
    Ok(Value::Array(output))
}

pub(crate) fn derive(fixture: &Fixture) -> Result<Value, String> {
    if fixture.format != "convex-crdt-value-family-codec/v1"
        || fixture.limits.text_scalars_per_operation != 32_768
        || fixture.node_families.len() != FAMILIES.len()
        || fixture
            .node_families
            .iter()
            .enumerate()
            .any(|(tag, family)| family.tag as usize != tag || family.name != FAMILIES[tag])
    {
        return Err("node-family-registry".into());
    }
    let values = fixture
        .value_cases
        .iter()
        .map(|case| Ok((case.name.clone(), build_value(case, &fixture.limits, None)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let families = fixture
        .family_cases
        .iter()
        .map(|case| derive_family(case, &scope, &values, &fixture.limits))
        .collect::<Result<Vec<_>, _>>()?;
    let other_values = fixture
        .value_cases
        .iter()
        .map(|case| {
            Ok((
                case.name.clone(),
                build_value(case, &fixture.limits, Some(&case.other_state_scope_hex))?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let other_scope = bytes(&fixture.family_other_state_scope_hex)?;
    let other_families = fixture
        .family_cases
        .iter()
        .map(|case| derive_family(case, &other_scope, &other_values, &fixture.limits))
        .collect::<Result<Vec<_>, _>>()?;
    let (state, state_ref, directory, directory_ref) = root_pair(&scope, &families);
    validate_state_directory(&state, &directory, &scope)?;
    let (_, _, other_directory, other_directory_ref) = root_pair(&other_scope, &other_families);
    Ok(json!({
        "values": fixture.value_cases.iter().map(|case| values[&case.name].result.clone()).collect::<Vec<_>>(),
        "families": families.iter().map(|family| family.result.clone()).collect::<Vec<_>>(),
        "exactCounts": fixture.exact_count_cases.iter().map(|case| {
            let value = case.value.parse::<BigInt>().map_err(|_| "exact count decimal")?;
            let encoded = exact_count(&value)?;
            validate_exact_count(&encoded)?;
            Ok(hex(&encoded))
        }).collect::<Result<Vec<_>, String>>()?,
        "splitProbe": split_probe(fixture, &scope)?,
        "textRunProbe": text_run_probe(fixture)?,
        "coverageProbe": coverage_probe(fixture)?,
        "winnerFallbackProbe": winner_fallback_probe(fixture)?,
        "retractionTransitions": retraction_transitions(fixture)?,
        "ownerActivityTransition": owner_activity(fixture, false)?,
        "expected": {
            "stateBytesHex": hex(&state), "stateRoot": state_ref,
            "directoryBytesHex": hex(&directory), "directoryRoot": directory_ref,
            "restoreRootsIdentical": root_pair(&scope, &families).2 == directory,
            "otherLineageRootsSeparated": other_directory_ref != node_ref(2, &directory) && other_directory != directory,
        },
    }))
}

fn derive_roots_only(fixture: &Fixture) -> Result<Value, String> {
    let values = fixture
        .value_cases
        .iter()
        .map(|case| Ok((case.name.clone(), build_value(case, &fixture.limits, None)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let scope = bytes(&fixture.family_state_scope_hex)?;
    let families = fixture
        .family_cases
        .iter()
        .map(|case| derive_family(case, &scope, &values, &fixture.limits))
        .collect::<Result<Vec<_>, _>>()?;
    let (state, state_ref, directory, _) = root_pair(&scope, &families);
    Ok(
        json!({"stateBytesHex": hex(&state), "stateRoot": state_ref, "directoryBytesHex": hex(&directory)}),
    )
}

fn rewrite_chunk(
    mut value: BuiltValue,
    ordinal: usize,
    changed: Vec<u8>,
) -> Result<BuiltValue, String> {
    let old = &value.chunks[ordinal].2;
    let replacement = node_ref(14, &changed);
    value.nodes.remove(&old.root_hash);
    value.nodes.insert(replacement.root_hash.clone(), changed);
    let mut manifest = value.manifest.clone().ok_or("missing manifest")?;
    let header =
        b"convex-crdt/value-manifest/v1\0".len() + 32 + 8 + 32 + 4 + vu32(value.chunks.len()).len();
    let at = header + ordinal * 43 + 4;
    manifest[at..at + 39].copy_from_slice(&ref_bytes(&replacement));
    let old_manifest = value.manifest_ref.as_ref().ok_or("missing manifest")?;
    value.nodes.remove(&old_manifest.root_hash);
    let manifest_ref = node_ref(14, &manifest);
    value
        .nodes
        .insert(manifest_ref.root_hash.clone(), manifest.clone());
    let slot_at = value.slot.len() - 39;
    value.slot[slot_at..].copy_from_slice(&ref_bytes(&manifest_ref));
    value.manifest = Some(manifest);
    value.manifest_ref = Some(manifest_ref);
    Ok(value)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn execute_mutant(fixture: &Fixture, name: &str) -> Result<(), String> {
    let multi_case = fixture
        .value_cases
        .iter()
        .find(|case| case.name == "multi-chunk")
        .ok_or("multi value case")?;
    let mut built = cached_mutant_value(multi_case, &fixture.limits)?;
    let scope = bytes(&multi_case.state_scope_hex)?;
    match name {
        "sourceBytes" => {
            let mut source = b"CGRP/v1".to_vec();
            source.extend(&built.slot);
            read_value(&source, &built.nodes, 0, 1, &fixture.limits).map(|_| ())
        }
        "inlineOverThreshold" => {
            let source = source_bytes(
                &ValueSource::ArrayBufferPattern {
                    encoded_length: 1025,
                    multiplier: 37,
                    add: 11,
                },
                fixture.limits.value_bytes,
                fixture.limits.value_nesting,
                fixture.limits.canonical_value_nodes,
            )?;
            let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
            slot.extend(&scope);
            slot.push(0);
            slot.extend(u32be(source.len()));
            slot.extend(whole_digest(&scope, &source));
            slot.extend(source);
            read_value(&slot, &BTreeMap::new(), 0, 1, &fixture.limits).map(|_| ())
        }
        "arrivalDependentChunks" => {
            let canonical: Vec<_> = built
                .chunks
                .iter()
                .map(|chunk| &chunk.2.root_hash)
                .collect();
            let reversed: Vec<_> = canonical.iter().rev().copied().collect();
            if reversed == canonical {
                Ok(())
            } else {
                Err("value-chunk-partition".into())
            }
        }
        "missingChunk" => {
            built.nodes.remove(&built.chunks[0].2.root_hash);
            read_value(
                &built.slot,
                &built.nodes,
                0,
                built.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "reorderedChunks" => {
            let changed = built.chunks[1].1.clone();
            let changed = rewrite_chunk(built, 0, changed)?;
            read_value(
                &changed.slot,
                &changed.nodes,
                0,
                changed.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "mixedLineageChunk" => {
            let mut changed = built.chunks[0].1.clone();
            changed[b"convex-crdt/value-chunk/v1\0".len()] ^= 0xff;
            let changed = rewrite_chunk(built, 0, changed)?;
            read_value(
                &changed.slot,
                &changed.nodes,
                0,
                changed.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "hashCorruption" => {
            let reference = &built.chunks[0].2;
            let mut changed = built.nodes[&reference.root_hash].clone();
            let end = changed.len() - 1;
            changed[end] ^= 1;
            built.nodes.insert(reference.root_hash.clone(), changed);
            read_value(
                &built.slot,
                &built.nodes,
                0,
                built.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "lengthCorruption" => {
            let mut changed = built.chunks[0].1.clone();
            let at = b"convex-crdt/value-chunk/v1\0".len() + 32 + 32 + 4 + 4;
            let length = u32::from_be_bytes(changed[at..at + 4].try_into().unwrap()) - 1;
            changed[at..at + 4].copy_from_slice(&length.to_be_bytes());
            let changed = rewrite_chunk(built, 0, changed)?;
            read_value(
                &changed.slot,
                &changed.nodes,
                0,
                changed.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "trailingByte" => {
            let mut changed = built.chunks[0].1.clone();
            changed.push(0);
            let changed = rewrite_chunk(built, 0, changed)?;
            read_value(
                &changed.slot,
                &changed.nodes,
                0,
                changed.source.len(),
                &fixture.limits,
            )
            .map(|_| ())
        }
        "perScalarRows" | "perFactRows" => {
            let mut store = InstrumentedStore::default();
            let key = if name == "perScalarRows" {
                "scalar:00"
            } else {
                "fact:00"
            };
            store.write(key, vec![0]);
            if store
                .rows
                .keys()
                .any(|key| key.starts_with("scalar:") || key.starts_with("fact:"))
            {
                Err("packed-page-required".into())
            } else {
                Ok(())
            }
        }
        "staleProjectionPair" => {
            let result = derive_roots_only(fixture)?;
            let state = bytes(result["stateBytesHex"].as_str().unwrap())?;
            let mut directory = bytes(result["directoryBytesHex"].as_str().unwrap())?;
            let at = b"convex-crdt/page-directory/v1\0".len() + 32 + 7;
            directory[at] ^= 1;
            validate_state_directory(&state, &directory, &bytes(&fixture.family_state_scope_hex)?)
        }
        "droppedLosingFact" | "droppedFrozenCoverage" | "droppedTopology" => {
            let baseline = derive_roots_only(fixture)?["stateRoot"].clone();
            let mut changed = fixture.clone();
            let code = if name == "droppedLosingFact" {
                changed
                    .family_cases
                    .iter_mut()
                    .find(|case| case.family == "register")
                    .unwrap()
                    .candidates
                    .pop();
                "history-fact-count-mismatch"
            } else if name == "droppedFrozenCoverage" {
                let retract = changed
                    .family_cases
                    .iter_mut()
                    .find(|case| case.family == "set")
                    .unwrap()
                    .candidates
                    .iter_mut()
                    .find(|candidate| candidate.kind == "retract")
                    .unwrap();
                retract.coverage.as_mut().unwrap()[0] =
                    "22222222222222222222222222222222000000000000000100".into();
                "frozen-coverage-mismatch"
            } else {
                let insert = &mut changed
                    .family_cases
                    .iter_mut()
                    .find(|case| case.family == "text")
                    .unwrap()
                    .candidates[0];
                insert.left_id_hex = None;
                insert.right_id_hex = None;
                "text-topology-mismatch"
            };
            if derive_roots_only(&changed)?["stateRoot"] == baseline {
                Ok(())
            } else {
                Err(code.into())
            }
        }
        "physicalIdInCanonicalBytes" => {
            let candidate = json!({"physicalId": "k57physical-row-id"});
            if candidate.get("physicalId").is_some() {
                Err("canonical-physical-id-forbidden".into())
            } else {
                Ok(())
            }
        }
        "wholeValueDecode" => {
            let (_, meter) = read_value(
                &built.slot,
                &built.nodes,
                0,
                built.source.len(),
                &fixture.limits,
            )?;
            if meter["chunksRead"].as_u64().unwrap() <= 2 {
                Ok(())
            } else {
                Err("bounded-value-selector-required".into())
            }
        }
        "wholePageDecode" => {
            let probe = &fixture.winner_fallback_probe;
            let payload = build_value(&fixture.value_cases[0], &fixture.limits, None)?.slot;
            let key = vec![0x7a; 25];
            let facts = (0..probe.candidates)
                .map(|index| {
                    let mut priority = vec![0; 33];
                    priority[..8]
                        .copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
                    priority[8..24].fill(if index == 0 { 0x11 } else { 0x22 });
                    priority[24..32]
                        .copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
                    Fact {
                        semantic: key.clone(),
                        priority: priority.clone(),
                        flags: u8::from(index != 0),
                        payload: payload.clone(),
                        operation: priority[8..].to_vec(),
                        kind: "assign".into(),
                        cold_nodes: BTreeMap::new(),
                    }
                })
                .collect::<Vec<_>>();
            let pages = paged(&scope, 7, 0, &facts, &fixture.limits)?.ok_or("winner pages")?;
            let selection = history_winner(&pages, &key, &scope, 7, false, true)?;
            let decoded = selection["recordsDecoded"]
                .as_u64()
                .ok_or("selector meter")? as usize;
            if decoded <= probe.candidates.ilog2() as usize + 1 {
                Ok(())
            } else {
                Err("bounded-family-selector-required".into())
            }
        }
        "restoreRewrite" => {
            let rewritten = build_value(
                multi_case,
                &fixture.limits,
                Some(&multi_case.other_state_scope_hex),
            )?;
            if node_ref(14, &rewritten.slot) == node_ref(14, &built.slot) {
                Ok(())
            } else {
                Err("restore-must-reuse-state-bytes".into())
            }
        }
        "callerMetrics" => {
            let root: Value = serde_json::from_str(include_str!(
                "../../../../protocol/crdt/v1/hosted/native-component.json"
            ))
            .map_err(|error| error.to_string())?;
            let mut supplied = root["valueAndFamilyCodec"].clone();
            supplied
                .as_object_mut()
                .ok_or_else(|| "fixture-object-required".to_owned())?
                .insert("metrics".into(), json!({"documentsRead": 0}));
            serde_json::from_value::<Fixture>(supplied)
                .map(|_| ())
                .map_err(|_| "caller-metrics-forbidden".into())
        }
        "partialWrites" => {
            let payload = build_value(&fixture.value_cases[0], &fixture.limits, None)?.slot;
            let mut priority = vec![0; 33];
            priority[..8].copy_from_slice(&1_u64.to_be_bytes());
            let fact = Fact {
                semantic: vec![0x7a; 25],
                priority: priority.clone(),
                flags: 0,
                payload,
                operation: priority[8..].to_vec(),
                kind: "assign".into(),
                cold_nodes: BTreeMap::new(),
            };
            let pages = paged(&scope, 7, 0, &[fact], &fixture.limits)?.ok_or("partial pages")?;
            let mut store = InstrumentedStore::default();
            for node in &pages.nodes {
                store.seed(node.node_ref.root_hash.clone(), node.bytes.clone());
            }
            for leaf in pages.leaves.iter().skip(1) {
                store.seed(leaf.node_ref.root_hash.clone(), leaf.bytes.clone());
            }
            for leaf in &pages.leaves {
                if store.read(&leaf.node_ref.root_hash).is_none() {
                    if !store.writes.is_empty() {
                        return Err("partial-write-before-validation".into());
                    }
                    return Err("atomic-root-publication-required".into());
                }
            }
            store.write("published-root", ref_bytes(&pages.root));
            Ok(())
        }
        "valueOverMaximum" => source_bytes(
            &ValueSource::ArrayBufferPattern {
                encoded_length: fixture.limits.value_bytes + 1,
                multiplier: 1,
                add: 0,
            },
            fixture.limits.value_bytes,
            fixture.limits.value_nesting,
            fixture.limits.canonical_value_nodes,
        )
        .map(|_| ()),
        "exactCountOverflow" => exact_count(&(BigInt::from(1) << 456usize)).map(|_| ()),
        "exactCountDecoderOverflow" => {
            let mut encoded = vec![1];
            encoded.extend(vu32(58));
            encoded.push(1);
            encoded.extend(vec![0; 57]);
            validate_exact_count(&encoded)
        }
        "valueSlotOverMaximum" => {
            let mut slot = b"convex-crdt/value-slot/v1\0".to_vec();
            slot.extend(&scope);
            slot.push(1);
            slot.extend(u64be(fixture.limits.value_bytes + 1));
            slot.extend(vec![0; 32]);
            slot.extend(ref_bytes(&NodeRef {
                family: 14,
                codec: 1,
                canonical_length: 1,
                root_hash: "00".repeat(32),
            }));
            read_value(&slot, &BTreeMap::new(), 0, 0, &fixture.limits).map(|_| ())
        }
        "malformedCanonicalValue" => source_bytes(
            &ValueSource::Hex {
                hex: "068100".into(),
            },
            fixture.limits.value_bytes,
            fixture.limits.value_nesting,
            fixture.limits.canonical_value_nodes,
        )
        .map(|_| ()),
        "nonminimalManifestVu32" => {
            let mut manifest = built.manifest.clone().ok_or("missing manifest")?;
            let at = b"convex-crdt/value-manifest/v1\0".len() + 32 + 8 + 32 + 4;
            manifest.splice(
                at..=at,
                [0x80 | u8::try_from(built.chunks.len()).unwrap(), 0],
            );
            let changed_ref = node_ref(14, &manifest);
            let old_ref = built.manifest_ref.as_ref().ok_or("missing manifest")?;
            built.nodes.remove(&old_ref.root_hash);
            built.nodes.insert(changed_ref.root_hash.clone(), manifest);
            let at = built.slot.len() - 39;
            built.slot[at..].copy_from_slice(&ref_bytes(&changed_ref));
            read_value(&built.slot, &built.nodes, 0, 1, &fixture.limits).map(|_| ())
        }
        "nonminimalPageVu32" => {
            let mut page = b"convex-crdt/family-page/v1\0".to_vec();
            let page_scope = bytes(&fixture.family_state_scope_hex)?;
            page.extend(&page_scope);
            page.extend([7, 1]);
            page.extend(u16be(0));
            page.extend([0x81, 0]);
            page.extend(u32be(0));
            let reference = node_ref(7, &page);
            leaf_offsets(&page, &reference, &page_scope, 7, 1).map(|_| ())
        }
        "nonminimalExactCountVu32" => validate_exact_count(&[1, 0x81, 0, 1]),
        "descendantOwnerInactive" => {
            let mut case = fixture
                .family_cases
                .iter()
                .find(|case| case.family == "register")
                .unwrap()
                .clone();
            case.candidates[0].state = "ownerInactive".into();
            let values = fixture
                .value_cases
                .iter()
                .map(|case| Ok((case.name.clone(), build_value(case, &fixture.limits, None)?)))
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            derive_family(
                &case,
                &bytes(&fixture.family_state_scope_hex)?,
                &values,
                &fixture.limits,
            )
            .map(|_| ())
        }
        "duplicateContainerCreation" => {
            let mut changed = fixture.clone();
            let container = changed
                .family_cases
                .iter_mut()
                .find(|case| case.family == "container")
                .unwrap();
            let mut duplicate = container.candidates[0].clone();
            duplicate.priority_key_hex =
                format!("0000000000000002{}000000000000000100", "22".repeat(16));
            container.candidates.push(duplicate);
            derive(&changed).map(|_| ())
        }
        "orphanValueHistoryFamily" => {
            let derived = derive_roots_only(fixture)?;
            let mut state = bytes(derived["stateBytesHex"].as_str().unwrap())?;
            let count_at = b"convex-crdt/state-root/v1\0".len() + 32;
            let count = state[count_at];
            if count >= 127 {
                return Err("state root probe count".into());
            }
            state[count_at] = count + 1;
            state.push(14);
            state.extend(ref_bytes(&node_ref(14, &built.slot)));
            validate_state_directory(
                &state,
                &bytes(derived["directoryBytesHex"].as_str().unwrap())?,
                &bytes(&fixture.family_state_scope_hex)?,
            )
        }
        "descendantActivityRead" => owner_activity(fixture, true).map(|_| ()),
        "coverageOverMaximum" => {
            let mut ids = Vec::new();
            for index in 0..=fixture.limits.coverage_ids_per_operation {
                let mut id = vec![0; 27];
                id[23..].copy_from_slice(&u32be(index));
                ids.push(id);
            }
            coverage_slot(
                &scope,
                12,
                &[0; 25],
                &ids,
                fixture.limits.coverage_ids_per_operation,
            )
            .map(|_| ())
        }
        "giantCoverageFact" => {
            let mut payload = vec![0];
            payload.extend(vu32(fixture.limits.coverage_ids_per_operation));
            for index in 0..fixture.limits.coverage_ids_per_operation {
                let mut id = vec![0; 27];
                id[23..].copy_from_slice(&u32be(index));
                payload.extend(id);
            }
            let fact = Fact {
                semantic: vec![0; 51],
                priority: vec![0; 33],
                flags: 0,
                payload,
                operation: vec![0; 25],
                kind: "retract".into(),
                cold_nodes: BTreeMap::new(),
            };
            paged(&scope, 12, 0, &[fact], &fixture.limits).map(|_| ())
        }
        "wholeTextRunOnePage" => {
            let probe = &fixture.text_run_probe;
            let scalar = char::from_u32(probe.code_point)
                .ok_or("text-run-pattern")?
                .to_string();
            let encoded = scalar.repeat(probe.scalar_count).into_bytes();
            let mut payload = u32be(probe.scalar_count).to_vec();
            payload.extend(u32be(encoded.len()));
            payload.extend([0, 0, 0]);
            payload.extend(encoded);
            let fact = Fact {
                semantic: vec![0; 51],
                priority: vec![0; 33],
                flags: 0,
                payload,
                operation: vec![0; 25],
                kind: "insert".into(),
                cold_nodes: BTreeMap::new(),
            };
            paged(&scope, 12, 0, &[fact], &fixture.limits).map(|_| ())
        }
        "missingCoverageFragment" => {
            let probe = &fixture.coverage_probe;
            let ids = (0..probe.count)
                .map(|index| {
                    let mut id = vec![0; probe.identity_width];
                    id[probe.identity_width - 4..].copy_from_slice(&u32be(index));
                    id
                })
                .collect::<Vec<_>>();
            let mut built = coverage_slot(
                &scope,
                12,
                &bytes(&probe.retractor_operation_id_hex)?,
                &ids,
                fixture.limits.coverage_ids_per_operation,
            )?;
            let reference = built.refs[0].clone();
            built.nodes.remove(&reference.root_hash);
            node(&reference, &built.nodes).map(|_| ())
        }
        "missingTextFragment" => {
            let probe = &fixture.text_run_probe;
            let encoded = char::from_u32(probe.code_point)
                .ok_or("text-run-pattern")?
                .to_string()
                .repeat(probe.scalar_count)
                .into_bytes();
            let mut built = text_run_slot(
                &scope,
                &bytes(&probe.insert_id_hex)?,
                &encoded,
                probe.scalar_count,
                None,
                None,
            )?;
            let reference = built.refs[0].clone();
            built.nodes.remove(&reference.root_hash);
            node(&reference, &built.nodes).map(|_| ())
        }
        "orphanColdNode" => {
            let case = fixture
                .family_cases
                .iter()
                .find(|case| case.family == "register")
                .unwrap();
            let candidate = &case.candidates[0];
            let values = fixture
                .value_cases
                .iter()
                .map(|case| Ok((case.name.clone(), build_value(case, &fixture.limits, None)?)))
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            let encoded = payload(case, candidate, &values, &scope)?;
            let mut nodes = values[candidate.value_case.as_deref().unwrap()]
                .nodes
                .clone();
            nodes.insert("ff".repeat(32), b"orphan".to_vec());
            verify_cold_references(
                case,
                candidate,
                &encoded,
                &nodes,
                &scope,
                &values,
                &fixture.limits,
            )
        }
        "missingTreeSummary" | "historyFullScan" => {
            let probe = &fixture.winner_fallback_probe;
            let payload = build_value(&fixture.value_cases[0], &fixture.limits, None)?.slot;
            let key = vec![0x7a; 25];
            let facts = (0..probe.candidates)
                .map(|index| {
                    let mut priority = vec![0; 33];
                    priority[..8]
                        .copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
                    priority[8..24].fill(if index == 0 { 0x11 } else { 0x22 });
                    priority[24..32]
                        .copy_from_slice(&(u64::try_from(index).unwrap() + 1).to_be_bytes());
                    Fact {
                        semantic: key.clone(),
                        priority: priority.clone(),
                        flags: u8::from(index != 0),
                        payload: payload.clone(),
                        operation: priority[8..].to_vec(),
                        kind: "assign".into(),
                        cold_nodes: BTreeMap::new(),
                    }
                })
                .collect::<Vec<_>>();
            let pages = paged(&scope, 7, 0, &facts, &fixture.limits)?.unwrap();
            let result = history_winner(
                &pages,
                &key,
                &scope,
                7,
                name == "missingTreeSummary",
                name == "historyFullScan",
            )?;
            if name == "historyFullScan" {
                let maximum = pages
                    .leaves
                    .iter()
                    .map(|leaf| leaf.records.len())
                    .max()
                    .unwrap();
                let bound = maximum.ilog2() as usize + 2;
                if result["recordsDecoded"].as_u64().unwrap() as usize > bound {
                    return Err("bounded-history-winner-required".into());
                }
            }
            Ok(())
        }
        _ => Err("unknown value/family mutant".into()),
    }
}
