//! The shipped decoder and encoder against the production-codec corpus.
//!
//! The corpus fixes, for every value and operation body, whether the bytes are a frame a replica
//! accepts and which fault it names otherwise. TypeScript decodes the same vectors in
//! `packages/embedded/tests/unit/merge/codec.ts`, so the corpus is the third party both decoders
//! are held to.

use std::{fs, path::PathBuf};

use merge::{
    checkpoint::{CausalScope, FieldLineage},
    decode_group,
    protocol::{CanonicalValue, Container, ContainerKind, MarkBoundaryAffinity, Operation},
    Engine, WireError,
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Expected {
    status: String,
    #[serde(default)]
    code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vector {
    name: String,
    input_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Equality {
    name: String,
    left_hex: String,
    right_hex: String,
    equal: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValueCorpus {
    cases: Vec<Vector>,
    equality: Vec<Equality>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoundaryVector {
    name: String,
    frame_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct BoundaryCorpus {
    cases: Vec<BoundaryVector>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OperationCorpus {
    cases: Vec<Vector>,
    group_cases: Vec<GroupVector>,
    semantic_cases: Vec<SemanticVector>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupVector {
    name: String,
    full_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SemanticVector {
    name: String,
    root_kind: ContainerKind,
    full_hex: String,
    expected: SemanticExpected,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum SemanticExpected {
    Valid { observation: serde_json::Value },
    Rejected {},
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PushVector {
    name: String,
    members: Vec<PushMember>,
    expected: PushExpected,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum PushExpected {
    Valid {},
    Rejected {},
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PushMember {
    recipe: Vec<FrameRecipe>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameRecipe {
    /// The frame's prelude from its parts; it declares the length the whole recipe assembles.
    #[serde(default)]
    prelude: Option<PreludeSource>,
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
#[serde(rename_all = "camelCase")]
struct PreludeSource {
    group_id: String,
    epoch: String,
    context_root: String,
    operation_count: u16,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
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
            if let Some(prelude) = &part.prelude {
                bytes.extend(
                    merge::Prelude {
                        declared_bytes: 0,
                        group_id: decode_hex(&prelude.group_id).try_into().expect("group id"),
                        epoch: prelude.epoch.parse().expect("epoch"),
                        context_root: decode_hex(&prelude.context_root)
                            .try_into()
                            .expect("context root"),
                        operation_count: prelude.operation_count,
                    }
                    .encode(),
                );
                continue;
            }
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
                    assert_eq!(suffix.len(), 4, "scalar series suffix");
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
        if self
            .recipe
            .first()
            .is_some_and(|part| part.prelude.is_some())
        {
            let declared = u32::try_from(bytes.len()).expect("frame length");
            bytes[..4].copy_from_slice(&declared.to_be_bytes());
        }
        bytes
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum LineageVector {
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
#[serde(rename_all = "camelCase")]
struct LineageKeyVector {
    name: String,
    field_lineage: LineageVector,
    expected_key_hex: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AllocationVector {
    name: String,
    kind: String,
    input_hex: String,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkloadCorpus {
    #[serde(rename = "lineageKeyCases")]
    lineage_keys: Vec<LineageKeyVector>,
    #[serde(rename = "pushCases")]
    pushes: Vec<PushVector>,
    #[serde(rename = "allocationCases")]
    allocations: Vec<AllocationVector>,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge/production-codec")
}

fn read<T: for<'de> Deserialize<'de>>(path: &str) -> T {
    serde_json::from_slice(
        &fs::read(corpus().join(path))
            .unwrap_or_else(|error| panic!("cannot read {path}: {error}")),
    )
    .unwrap_or_else(|error| panic!("invalid corpus {path}: {error}"))
}

fn decode_hex(value: &str) -> Vec<u8> {
    merge::bytes::decode_hex(value).expect("corpus hex is canonical lowercase")
}

fn hex(bytes: &[u8]) -> String {
    merge::bytes::hex(bytes)
}

fn push_vu32(bytes: &mut Vec<u8>, value: u32) {
    merge::bytes::write_varint(u64::from(value), bytes);
}

/// The smallest complete frame carrying `body` as `operation_count` operations: the prelude the
/// corpus fixes for every group, then the body, with the declared length written last.
fn complete_group(body: &[u8], operation_count: u16) -> Vec<u8> {
    let mut group_id = [0x11_u8; 24];
    group_id[16..].copy_from_slice(&7_u64.to_be_bytes());
    let mut frame = merge::Prelude {
        declared_bytes: u32::try_from(merge::Prelude::BYTES + body.len())
            .expect("frame length fits"),
        group_id,
        epoch: 3,
        context_root: [0x22; 32],
        operation_count,
    }
    .encode()
    .to_vec();
    frame.extend_from_slice(body);
    frame
}

/// The byte range of one prelude part.
fn section(name: &str) -> std::ops::Range<usize> {
    let at = merge::Prelude::offset(name).expect("prelude part");
    let width = merge::Prelude::SECTIONS
        .iter()
        .find(|(part, _)| *part == name)
        .expect("prelude part")
        .1;
    at..at + width
}

fn framed_operation(body: &[u8]) -> Vec<u8> {
    complete_group(body, 1)
}

fn framed_value(value: &[u8]) -> Vec<u8> {
    let mut body = vec![0x01_u8, 0x00];
    body.extend_from_slice(value);
    complete_group(&body, 1)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Accepted,
    Refused(&'static str),
}

fn shipped_verdict(result: &Result<merge::protocol::Group, WireError>) -> Verdict {
    match result {
        Ok(_) => Verdict::Accepted,
        Err(error) => Verdict::Refused(match error {
            WireError::Truncated => "truncated",
            WireError::DeclaredLengthMismatch => "declaredLengthMismatch",
            WireError::ZeroActor => "zeroActor",
            WireError::EmptyGroup => "emptyGroup",
            WireError::UnknownTag => "unknownTag",
            WireError::NonCanonical => "nonCanonical",
            WireError::InvalidUtf8 => "invalidUtf8",
            WireError::ScalarOffsetOverflow => "scalarOffsetOverflow",
            WireError::LimitExceeded => "limitExceeded",
            WireError::TrailingBytes => "trailingBytes",
        }),
    }
}

fn fixture_verdict(expected: &Expected) -> Verdict {
    if expected.status == "valid" {
        return Verdict::Accepted;
    }
    Verdict::Refused(
        match expected
            .code
            .as_deref()
            .expect("a rejected vector names a code")
        {
            "declaredLengthMismatch" => "declaredLengthMismatch",
            "emptyGroup" => "emptyGroup",
            "invalidUnicode" => "invalidUnicode",
            "invalidUtf8" => "invalidUtf8",
            "limitExceeded" => "limitExceeded",
            "nonCanonical" => "nonCanonical",
            "scalarOffsetOverflow" => "scalarOffsetOverflow",
            "trailingBytes" => "trailingBytes",
            "truncated" => "truncated",
            "unknownTag" => "unknownTag",
            "zeroActor" => "zeroActor",
            other => panic!("unknown corpus code {other}"),
        },
    )
}

fn assert_shipped_agrees(
    name: &str,
    expected: &Expected,
    frame: &[u8],
) -> Option<merge::protocol::Group> {
    let shipped = decode_group(frame);
    assert_eq!(
        shipped_verdict(&shipped),
        fixture_verdict(expected),
        "{name}"
    );
    shipped.ok()
}

/// Every prelude field the shipped decoder claims to have read, checked against the bytes it read
/// them from. Ordinals are positional rather than carried, so two decoders cannot disagree about
/// which operation is which unless one of them is counting wrong.
fn assert_frame_identity(name: &str, frame: &[u8], group: &merge::protocol::Group) {
    assert_eq!(group.actor_id, hex(&frame[4..20]), "{name}");
    assert_eq!(
        group.counter,
        u64::from_be_bytes(frame[20..28].try_into().expect("eight counter bytes")).to_string(),
        "{name}"
    );
    assert_eq!(
        group.epoch,
        u64::from_be_bytes(
            frame[section("epoch")]
                .try_into()
                .expect("eight epoch bytes")
        )
        .to_string(),
        "{name}"
    );
    assert_eq!(
        group.id,
        format!("{}:{}", group.actor_id, group.counter),
        "{name}"
    );
    assert_eq!(
        group.context_root.map(|root| hex(&root)),
        Some(hex(&frame[section("contextRoot")])),
        "{name}"
    );
    assert_eq!(
        group.operations.len(),
        usize::from(u16::from_be_bytes(
            frame[section("operationCount")]
                .try_into()
                .expect("two count bytes")
        )),
        "{name}"
    );
    for (ordinal, operation) in group.operations.iter().enumerate() {
        assert_eq!(operation.id(), format!("{}:{ordinal}", group.id), "{name}");
    }
}

#[test]
fn the_shipped_decoder_reads_every_complete_production_frame() {
    let operations: OperationCorpus = read("operation.json");
    for vector in &operations.group_cases {
        let frame = decode_hex(&vector.full_hex);
        if let Some(group) = assert_shipped_agrees(&vector.name, &vector.expected, &frame) {
            assert_frame_identity(&vector.name, &frame, &group);
        }
    }
    assert_eq!(operations.semantic_cases.len(), 7);
    for vector in &operations.semantic_cases {
        let frame = decode_hex(&vector.full_hex);
        let group = decode_group(&frame).unwrap_or_else(|error| {
            panic!(
                "{}: the semantic frames are complete: {error:?}",
                vector.name
            )
        });
        assert_frame_identity(&vector.name, &frame, &group);
    }

    let workload: WorkloadCorpus = read("workload.json");
    let mut frames = 0_usize;
    let mut operation_count = 0_usize;
    for vector in &workload.pushes {
        for (at, member) in vector.members.iter().enumerate() {
            let name = format!("{} member {at}", vector.name);
            let frame = member.bytes();
            frames += 1;
            // A push the corpus rejects is over an aggregate meter; its members are complete
            // groups, and only one that is itself over a per-group meter is refused alone.
            let group = match (decode_group(&frame), &vector.expected) {
                (Ok(group), _) => group,
                (Err(WireError::LimitExceeded), PushExpected::Rejected {}) => continue,
                (Err(error), _) => panic!("{name}: {error:?}"),
            };
            assert_frame_identity(&name, &frame, &group);
            operation_count += group.operations.len();
        }
    }
    // The push corpus is the largest fixture in the protocol tree; a count that quietly fell to a
    // handful would leave this test passing on nothing.
    assert!(frames > 600, "{frames} push member frames");
    assert!(operation_count > 1_000, "{operation_count} operations");
}

/// The rule: a create takes its owner from exactly one publication of its ref in the same group.
/// The corpus fixes the cases where there are none, one, and several, and records the state a
/// replica observes after delivering the group to a field of the named root kind.
#[test]
fn the_engine_observes_every_semantic_production_vector() {
    let corpus: OperationCorpus = read("operation.json");
    let mut observed = 0_usize;
    let mut inert = 0_usize;
    for vector in &corpus.semantic_cases {
        let group = decode_group(&decode_hex(&vector.full_hex))
            .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        let Some(Operation::ContainerCreate { id, owner, .. }) = group
            .operations
            .iter()
            .find(|operation| matches!(operation, Operation::ContainerCreate { .. }))
        else {
            panic!("{}: the semantic vectors open with a create", vector.name);
        };
        let mut engine = Engine::new(
            &group.epoch,
            &[Container {
                id: String::new(),
                kind: vector.root_kind,
            }],
        )
        .expect("one root");
        // The corpus prelude carries a placeholder context root no clock resolves; the vectors
        // are about ownership, so the root is taken as already verified.
        engine
            .deliver_trusted(&group)
            .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        // The corpus names the root `field`; the engine addresses it as the empty container id.
        let mut observed_state = engine.observe();
        if let Some(root) = observed_state
            .as_object_mut()
            .and_then(|containers| containers.remove(""))
        {
            observed_state["field"] = root;
        }
        match &vector.expected {
            SemanticExpected::Valid { observation } => {
                assert_ne!(&owner.operation_id, id, "{}", vector.name);
                assert_eq!(&observed_state, observation, "{}", vector.name);
                observed += 1;
            }
            SemanticExpected::Rejected {} => {
                assert_eq!(&owner.operation_id, id, "{}", vector.name);
                assert!(owner.path.is_empty(), "{}", vector.name);
                assert!(
                    observed_state.get(id).is_none(),
                    "{}: a create without one owner stays inert",
                    vector.name
                );
                inert += 1;
            }
        }
    }
    assert_eq!((observed, inert), (4, 3));
}

#[test]
fn the_shipped_decoder_agrees_on_every_production_value_and_operation_vector() {
    let values: ValueCorpus = read("value.json");
    for vector in &values.cases {
        assert_shipped_agrees(
            &vector.name,
            &vector.expected,
            &framed_value(&decode_hex(&vector.input_hex)),
        );
    }
    let operations: OperationCorpus = read("operation.json");
    for vector in &operations.cases {
        assert_shipped_agrees(
            &vector.name,
            &vector.expected,
            &framed_operation(&decode_hex(&vector.input_hex)),
        );
    }
    let workload: WorkloadCorpus = read("workload.json");
    assert_eq!(workload.allocations.len(), 4);
    for vector in &workload.allocations {
        let body = decode_hex(&vector.input_hex);
        let frame = if vector.kind == "value" {
            framed_value(&body)
        } else {
            framed_operation(&body)
        };
        assert_shipped_agrees(&vector.name, &vector.expected, &frame);
    }
}

/// Each case is a frame at a codec boundary, or one on which this decoder and `frame.ts` once
/// disagreed. The first refusal in byte order is the verdict.
#[test]
fn the_shipped_decoder_agrees_on_every_boundary_frame() {
    let corpus: BoundaryCorpus = read("boundary.json");
    assert!(corpus.cases.len() > 100);
    for vector in &corpus.cases {
        assert_eq!(
            shipped_verdict(&decode_group(&decode_hex(&vector.frame_hex))),
            fixture_verdict(&vector.expected),
            "{}",
            vector.name
        );
    }
}

#[test]
fn the_shipped_lineage_key_matches_every_workload_vector() {
    let workload: WorkloadCorpus = read("workload.json");
    assert_eq!(workload.lineage_keys.len(), 2);
    for vector in &workload.lineage_keys {
        let lineage = match &vector.field_lineage {
            LineageVector::Final {
                table,
                hosted_row_id,
                field,
            } => FieldLineage::Final {
                table: table.clone(),
                hosted_row_id: hosted_row_id.clone(),
                field: field.clone(),
            },
            LineageVector::Provisional { digest_hex } => FieldLineage::Provisional {
                digest: decode_hex(digest_hex)
                    .try_into()
                    .expect("a thirty-two byte digest"),
            },
        };
        assert_eq!(
            hex(&CausalScope::new(&lineage, 0).lineage_key),
            vector.expected_key_hex,
            "{}",
            vector.name
        );
    }
}

/// The equality pairs read as decoded values rather than as the bytes they arrived in: a decoder
/// that dropped the sign of a zero, normalized a string, or read an integer as a float still
/// agrees with itself byte for byte and still fails these.
#[test]
fn the_shipped_decoder_keeps_every_production_equality_pair_apart() {
    let corpus: ValueCorpus = read("value.json");
    let decoded = |input: &str| {
        let mut group = decode_group(&framed_value(&decode_hex(input)))
            .unwrap_or_else(|error| panic!("{input}: {error:?}"));
        let Operation::CellAssign { value, .. } = group.operations.remove(0) else {
            panic!("the wrapper is a cell assignment");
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
/// Both bounds are fixed by the corpus with arrays — an exact 8,192-item array, a seventeen-level
/// array nesting in `value.json` — so a decoder that let objects nest without counting, or that
/// refused an object holding exactly as many entries as the grammar allows, passes every vector
/// there is. An object at its entry maximum is a value a peer may legally send.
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
    assert!(decode_group(&framed_value(&exact_entries)).is_ok());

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
    assert!(decode_group(&nested(16)).is_ok());
    assert_eq!(decode_group(&nested(17)), Err(WireError::LimitExceeded));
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
        let group =
            decode_group(&frame).unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        let Operation::CellAssign { value, .. } = &group.operations[0] else {
            panic!("{}: the wrapper is a cell assignment", vector.name);
        };
        let authored = merge::encode_group(
            &header,
            &[merge::AuthoredOperation::CellAssign {
                container: None,
                value: value.clone(),
            }],
        )
        .unwrap_or_else(|error| panic!("{}: {error:?}", vector.name));
        // The prelude, then the operation tag and the root address.
        assert_eq!(
            hex(&authored[merge::Prelude::BYTES + 2..]),
            vector.input_hex,
            "{}",
            vector.name
        );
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
        let mut group = decode_group(&framed_operation(&body))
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

#[test]
fn production_group_resolves_container_reference_kinds_recursively() {
    let corpus: serde_json::Value = read("../observation/cases.json");
    let vector = &corpus["cases"][0];
    let bytes = decode_hex(
        vector["expectedGroupHex"]
            .as_str()
            .expect("observation group hex"),
    );
    let group = decode_group(&bytes).expect("observation group decodes");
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

fn boundary_of(expands: bool) -> MarkBoundaryAffinity {
    if expands {
        MarkBoundaryAffinity::Expand
    } else {
        MarkBoundaryAffinity::Fixed
    }
}

fn named_boundary(spelled: &str) -> MarkBoundaryAffinity {
    match spelled {
        "fixed" => MarkBoundaryAffinity::Fixed,
        "expand" => MarkBoundaryAffinity::Expand,
        other => panic!("unknown boundary {other}"),
    }
}
