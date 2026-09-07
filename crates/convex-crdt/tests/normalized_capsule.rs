use std::{fs, path::PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"convex-crdt/normalized-capsule/v1\0";
const NODE_DOMAIN: &[u8] = b"convex-crdt/node-content/v1\0";
const OWNER_PATH_LIMIT: usize = 65_536;
const CAPSULE_LIMIT: usize = 589_824;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Corpus {
    format: String,
    bounds: Bounds,
    derivation: Derivation,
    cases: Vec<Vector>,
    invalid_cases: Vec<Vector>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Bounds {
    owner_path_bytes_per_group: usize,
    normalized_capsule_bytes: usize,
    conservative_derived_capsule_bytes: usize,
    convex_document_bytes: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Derivation {
    #[serde(rename = "rawCompleteGroupBytes")]
    raw_group: usize,
    #[serde(rename = "frozenIdentityBytes")]
    frozen_identities: usize,
    #[serde(rename = "ownerPathBytes")]
    owner_paths: usize,
    #[serde(rename = "markBoundaryBytes")]
    mark_boundaries: usize,
    #[serde(rename = "frameOverheadBytes")]
    frame_overhead: usize,
    #[serde(rename = "maximumHeaderBytes")]
    maximum_header: usize,
    #[serde(rename = "ownerOrdinalBytes")]
    owner_ordinals: usize,
    #[serde(rename = "frozenSetCountBytes")]
    frozen_set_counts: usize,
}

impl Derivation {
    fn total(&self) -> usize {
        self.raw_group
            + self.frozen_identities
            + self.owner_paths
            + self.mark_boundaries
            + self.frame_overhead
            + self.maximum_header
            + self.owner_ordinals
            + self.frozen_set_counts
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Vector {
    name: String,
    input_hex: String,
    node_ref: NodeRef,
    expected: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeRef {
    family: String,
    codec: u16,
    canonical_length: usize,
    root_hash_hex: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Error {
    DigestMismatch,
    InvalidDomain,
    InvalidUtf8,
    LengthMismatch,
    LimitExceeded(&'static str),
    NonCanonical,
    SemanticMismatch,
    TrailingBytes,
    Truncated,
    UnknownTag,
    ZeroActor,
}

impl Error {
    fn value(&self) -> Value {
        let (code, meter) = match self {
            Self::DigestMismatch => ("digestMismatch", None),
            Self::InvalidDomain => ("invalidDomain", None),
            Self::InvalidUtf8 => ("invalidUtf8", None),
            Self::LengthMismatch => ("lengthMismatch", None),
            Self::LimitExceeded(meter) => ("limitExceeded", Some(*meter)),
            Self::NonCanonical => ("nonCanonical", None),
            Self::SemanticMismatch => ("semanticMismatch", None),
            Self::TrailingBytes => ("trailingBytes", None),
            Self::Truncated => ("truncated", None),
            Self::UnknownTag => ("unknownTag", None),
            Self::ZeroActor => ("zeroActor", None),
        };
        meter.map_or_else(
            || json!({ "status": "rejected", "code": code }),
            |meter| json!({ "status": "rejected", "code": code, "meter": meter }),
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Segment {
    Key(String),
    Index(u32),
}

#[derive(Clone, Debug)]
struct Reference {
    id: Vec<u8>,
    path: Vec<Segment>,
}

#[derive(Debug)]
struct Owner {
    ordinal: usize,
    path: Vec<Segment>,
}

#[derive(Debug)]
struct Frame {
    tag: u8,
    references: Vec<Reference>,
    owner: Option<Owner>,
    owner_path_bytes: usize,
}

struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
    referenced_ids: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            cursor: 0,
            referenced_ids: 0,
        }
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let value = *self.bytes.get(self.cursor).ok_or(Error::Truncated)?;
        self.cursor += 1;
        Ok(value)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = self.cursor.checked_add(length).ok_or(Error::Truncated)?;
        let value = self.bytes.get(self.cursor..end).ok_or(Error::Truncated)?;
        self.cursor = end;
        Ok(value)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(
            self.take(8)?.try_into().map_err(|_| Error::Truncated)?,
        ))
    }

    fn vu32(&mut self) -> Result<u32, Error> {
        let mut value = 0_u32;
        for index in 0..5 {
            let byte = self.byte()?;
            if index == 4 && byte & 0xf0 != 0 {
                return Err(Error::NonCanonical);
            }
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && byte.trailing_zeros() >= 7 {
                    return Err(Error::NonCanonical);
                }
                return Ok(value);
            }
        }
        Err(Error::NonCanonical)
    }

    fn string(&mut self, maximum: Option<usize>) -> Result<(String, Vec<u8>), Error> {
        let length = usize::try_from(self.vu32()?).map_err(|_| Error::NonCanonical)?;
        if maximum.is_some_and(|bound| length > bound) {
            return Err(Error::LimitExceeded("mapAndObjectKeyUtf8Bytes"));
        }
        let bytes = self.take(length)?.to_vec();
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| Error::InvalidUtf8)?
            .to_owned();
        Ok((text, bytes))
    }

    fn fixed(&mut self, width: usize) -> Result<Vec<u8>, Error> {
        let value = self.take(width)?.to_vec();
        if value[..16].iter().all(|byte| *byte == 0) {
            return Err(Error::ZeroActor);
        }
        if width == 27 && u16::from_be_bytes([value[25], value[26]]) >= 32_768 {
            return Err(Error::NonCanonical);
        }
        Ok(value)
    }

    fn nullable(&mut self, width: usize) -> Result<(), Error> {
        match self.byte()? {
            0 => Ok(()),
            1 => self.fixed(width).map(|_| ()),
            _ => Err(Error::NonCanonical),
        }
    }

    fn address(&mut self) -> Result<(), Error> {
        match self.byte()? {
            0 => Ok(()),
            1 => self.fixed(25).map(|_| ()),
            _ => Err(Error::UnknownTag),
        }
    }

    fn signed_magnitude(&mut self) -> Result<(), Error> {
        let descriptor = self.byte()?;
        if descriptor == 0 {
            return Ok(());
        }
        if descriptor == 0x80 || (descriptor > 0x20 && !(0x81..=0xa0).contains(&descriptor)) {
            return Err(Error::NonCanonical);
        }
        let length = if descriptor >= 0x81 {
            descriptor - 0x80
        } else {
            descriptor
        };
        if self.take(usize::from(length))?[0] == 0 {
            return Err(Error::NonCanonical);
        }
        Ok(())
    }

    fn value(&mut self, depth: usize, path: &[Segment]) -> Result<Vec<Reference>, Error> {
        match self.byte()? {
            0..=2 => Ok(Vec::new()),
            3 => self.string(None).map(|_| Vec::new()),
            4 => self.signed_magnitude().map(|()| Vec::new()),
            5 => self.take(8).map(|_| Vec::new()),
            6 => {
                let length = usize::try_from(self.vu32()?).map_err(|_| Error::NonCanonical)?;
                self.take(length).map(|_| Vec::new())
            }
            7 => Ok(vec![Reference {
                id: self.fixed(25)?,
                path: path.to_vec(),
            }]),
            8 => {
                if depth >= 16 {
                    return Err(Error::LimitExceeded("valueNesting"));
                }
                let count = usize::try_from(self.vu32()?).map_err(|_| Error::NonCanonical)?;
                if count > 8_192 {
                    return Err(Error::LimitExceeded("arrayItems"));
                }
                let mut references = Vec::new();
                for index in 0..count {
                    let mut nested = path.to_vec();
                    nested.push(Segment::Index(
                        u32::try_from(index).map_err(|_| Error::NonCanonical)?,
                    ));
                    references.extend(self.value(depth + 1, &nested)?);
                }
                Ok(references)
            }
            9 => {
                if depth >= 16 {
                    return Err(Error::LimitExceeded("valueNesting"));
                }
                let count = usize::try_from(self.vu32()?).map_err(|_| Error::NonCanonical)?;
                if count > 1_024 {
                    return Err(Error::LimitExceeded("objectEntries"));
                }
                let mut references = Vec::new();
                let mut prior: Option<Vec<u8>> = None;
                for _ in 0..count {
                    let (key, key_bytes) = self.string(Some(1_024))?;
                    if prior.as_ref().is_some_and(|value| value >= &key_bytes) {
                        return Err(Error::NonCanonical);
                    }
                    let mut nested = path.to_vec();
                    nested.push(Segment::Key(key));
                    references.extend(self.value(depth + 1, &nested)?);
                    prior = Some(key_bytes);
                }
                Ok(references)
            }
            _ => Err(Error::UnknownTag),
        }
    }

    fn id_set(&mut self, width: usize) -> Result<(), Error> {
        let count = usize::try_from(self.vu32()?).map_err(|_| Error::NonCanonical)?;
        if count > 4_096 {
            return Err(Error::LimitExceeded("referencedIdsPerOperation"));
        }
        self.referenced_ids += count;
        if self.referenced_ids > 8_192 {
            return Err(Error::LimitExceeded("referencedIdsPerGroup"));
        }
        let mut prior: Option<Vec<u8>> = None;
        for _ in 0..count {
            let value = self.fixed(width)?;
            if prior.as_ref().is_some_and(|item| item >= &value) {
                return Err(Error::NonCanonical);
            }
            prior = Some(value);
        }
        Ok(())
    }

    fn boundary(&mut self) -> Result<(), Error> {
        match self.byte()? {
            0 | 1 => Ok(()),
            2 | 3 => self.fixed(27).map(|_| ()),
            _ => Err(Error::UnknownTag),
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "a contiguous closed tag table is safer to review than distributed tag dispatch"
)]
fn read_frame(reader: &mut Reader<'_>) -> Result<Frame, Error> {
    let tag = reader.byte()?;
    if !(0x80..=0x91).contains(&tag) {
        return Err(Error::UnknownTag);
    }
    let mut frame = Frame {
        tag,
        references: Vec::new(),
        owner: None,
        owner_path_bytes: 0,
    };
    match tag {
        0x80 => {}
        0x81 => {
            if reader.byte()? > 6 {
                return Err(Error::UnknownTag);
            }
            let ordinal = usize::from(reader.byte()?);
            let path_start = reader.cursor;
            let count = usize::try_from(reader.vu32()?).map_err(|_| Error::NonCanonical)?;
            if count > 16 {
                return Err(Error::LimitExceeded("valueNesting"));
            }
            let mut path = Vec::with_capacity(count);
            for _ in 0..count {
                match reader.byte()? {
                    0 => path.push(Segment::Key(reader.string(Some(1_024))?.0)),
                    1 => path.push(Segment::Index(reader.vu32()?)),
                    _ => return Err(Error::UnknownTag),
                }
            }
            frame.owner_path_bytes = reader.cursor - path_start;
            frame.owner = Some(Owner { ordinal, path });
        }
        0x82 | 0x84 => {
            reader.address()?;
            frame.references = reader.value(0, &[])?;
        }
        0x83 => {
            reader.address()?;
            reader.signed_magnitude()?;
        }
        0x85 => {
            reader.address()?;
            reader.value(0, &[])?;
            reader.id_set(25)?;
        }
        0x86 => {
            reader.address()?;
            reader.string(Some(1_024))?;
            frame.references = reader.value(0, &[])?;
        }
        0x87 => {
            reader.address()?;
            reader.string(Some(1_024))?;
            reader.id_set(25)?;
        }
        0x88 => {
            reader.address()?;
            reader.nullable(25)?;
            frame.references = reader.value(0, &[])?;
        }
        0x89 => {
            reader.address()?;
            reader.fixed(25)?;
            reader.nullable(25)?;
        }
        0x8a | 0x91 => {
            reader.address()?;
            reader.fixed(25)?;
        }
        0x8b => {
            reader.address()?;
            reader.nullable(27)?;
            if reader.string(None)?.0.is_empty() {
                return Err(Error::NonCanonical);
            }
        }
        0x8c => {
            reader.address()?;
            reader.id_set(27)?;
        }
        0x8d | 0x8e => {
            reader.address()?;
            if reader.byte()? > 3 {
                return Err(Error::UnknownTag);
            }
            reader.boundary()?;
            reader.boundary()?;
            reader.id_set(27)?;
            reader.string(Some(1_024))?;
            if tag == 0x8d {
                frame.references = reader.value(0, &[])?;
            }
        }
        0x8f => {
            reader.address()?;
            reader.nullable(25)?;
            reader.nullable(25)?;
            frame.references = reader.value(0, &[])?;
        }
        0x90 => {
            reader.address()?;
            reader.fixed(25)?;
            reader.nullable(25)?;
            reader.nullable(25)?;
        }
        _ => unreachable!("closed tag range was checked"),
    }
    if reader.cursor != reader.bytes.len() {
        return Err(Error::TrailingBytes);
    }
    Ok(frame)
}

fn node_hash(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(NODE_DOMAIN);
    hash.update([5, 0, 1]);
    hash.update(
        u32::try_from(bytes.len())
            .expect("fixture capsule fits u32")
            .to_be_bytes(),
    );
    hash.update(bytes);
    hex(&hash.finalize())
}

fn read_capsule(bytes: &[u8], expected_ref: &NodeRef) -> Result<Value, Error> {
    if bytes.len() > CAPSULE_LIMIT {
        return Err(Error::LimitExceeded("normalizedCapsuleBytes"));
    }
    if expected_ref.family != "capsule" || expected_ref.codec != 1 {
        return Err(Error::SemanticMismatch);
    }
    if expected_ref.canonical_length != bytes.len() {
        return Err(Error::LengthMismatch);
    }
    let root_hash = node_hash(bytes);
    if expected_ref.root_hash_hex != root_hash {
        return Err(Error::DigestMismatch);
    }
    let mut reader = Reader::new(bytes);
    if reader.take(DOMAIN.len())? != DOMAIN {
        return Err(Error::InvalidDomain);
    }
    let field_lineage_key_hex = hex(reader.take(32)?);
    let epoch = reader.u64()?.to_string();
    let group_id = reader.fixed(24)?;
    let group_id_hex = hex(&group_id);
    let (delta, frames, owner_path_bytes) = match reader.byte()? {
        0 => ("none", Vec::new(), 0),
        2 => {
            reader.fixed(24)?;
            if reader.byte()? > 1 {
                return Err(Error::NonCanonical);
            }
            ("visibility", Vec::new(), 0)
        }
        1 => {
            let count = usize::try_from(reader.vu32()?).map_err(|_| Error::NonCanonical)?;
            if count == 0 {
                return Err(Error::NonCanonical);
            }
            if count > 256 {
                return Err(Error::LimitExceeded("operationsPerGroup"));
            }
            let mut frames = Vec::with_capacity(count);
            let mut owner_path_bytes = 0_usize;
            for _ in 0..count {
                let length = usize::try_from(reader.vu32()?).map_err(|_| Error::NonCanonical)?;
                if length == 0 {
                    return Err(Error::NonCanonical);
                }
                let mut frame_reader = Reader::new(reader.take(length)?);
                let frame = read_frame(&mut frame_reader)?;
                owner_path_bytes += frame.owner_path_bytes;
                if owner_path_bytes > OWNER_PATH_LIMIT {
                    return Err(Error::LimitExceeded("ownerPathBytesPerGroup"));
                }
                frames.push(frame);
            }
            for (ordinal, frame) in frames.iter().enumerate() {
                let Some(owner) = &frame.owner else {
                    continue;
                };
                if owner.ordinal <= ordinal || owner.ordinal >= frames.len() {
                    return Err(Error::SemanticMismatch);
                }
                let mut created_id = group_id.clone();
                created_id.push(u8::try_from(ordinal).map_err(|_| Error::SemanticMismatch)?);
                let publications = frames[owner.ordinal]
                    .references
                    .iter()
                    .filter(|reference| reference.id == created_id && reference.path == owner.path)
                    .count();
                if publications != 1 {
                    return Err(Error::SemanticMismatch);
                }
            }
            ("ordinary", frames, owner_path_bytes)
        }
        _ => return Err(Error::UnknownTag),
    };
    if reader.cursor != reader.bytes.len() {
        return Err(Error::TrailingBytes);
    }
    Ok(json!({
        "status": "valid",
        "fieldLineageKeyHex": field_lineage_key_hex,
        "epoch": epoch,
        "groupIdHex": group_id_hex,
        "delta": delta,
        "recordTags": frames.iter().map(|frame| format!("0x{:x}", frame.tag)).collect::<Vec<_>>(),
        "ownerPathBytes": owner_path_bytes,
        "canonicalLength": bytes.len(),
        "rootHashHex": root_hash,
    }))
}

fn outcome(input_hex: &str, expected_ref: &NodeRef) -> Value {
    let bytes = decode_hex(input_hex);
    read_capsule(&bytes, expected_ref).unwrap_or_else(|error| error.value())
}

fn corpus_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/crdt/v1/maintenance/normalized-capsule-v1.json")
}

fn corpus() -> Corpus {
    serde_json::from_slice(&fs::read(corpus_path()).expect("normalized capsule fixture exists"))
        .expect("normalized capsule fixture is strict")
}

fn decode_hex(value: &str) -> Vec<u8> {
    assert!(value.len().is_multiple_of(2), "fixture hex has even width");
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("fixture hex is UTF-8");
            assert!(
                text.bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
                "fixture hex is canonical lowercase"
            );
            u8::from_str_radix(text, 16).expect("fixture hex contains bytes")
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            use std::fmt::Write as _;
            write!(text, "{byte:02x}").expect("writing to a String cannot fail");
            text
        })
}

fn vu32(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).expect("seven bits fit u8");
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        bytes.push(byte);
        if value == 0 {
            return bytes;
        }
    }
}

fn group() -> Vec<u8> {
    let mut bytes = vec![1; 16];
    bytes.extend_from_slice(&1_u64.to_be_bytes());
    bytes
}

fn operation(ordinal: u8) -> Vec<u8> {
    let mut bytes = group();
    bytes.push(ordinal);
    bytes
}

fn string_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut result = vu32(bytes.len());
    result.extend_from_slice(bytes);
    result
}

fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![tag];
    body.extend_from_slice(payload);
    let mut result = vu32(body.len());
    result.extend(body);
    result
}

fn owner_bound_capsule(last_key_bytes: usize) -> Vec<u8> {
    let full = vec![b'a'; 1_024];
    let paths: Vec<Vec<Vec<u8>>> = (0..4)
        .map(|owner| {
            (0..16)
                .map(|segment| {
                    if owner == 3 && segment == 15 {
                        vec![b'b'; last_key_bytes]
                    } else {
                        full.clone()
                    }
                })
                .collect()
        })
        .collect();
    let mut records = Vec::new();
    for (owner, path) in paths.iter().enumerate() {
        let mut payload = vec![0, u8::try_from(4 + owner).expect("owner ordinal fits u8")];
        payload.extend(vu32(path.len()));
        for key in path {
            payload.push(0);
            payload.extend(string_bytes(key));
        }
        records.push(frame(0x81, &payload));
    }
    for (owner, path) in paths.iter().enumerate() {
        let mut value = {
            let mut value = vec![7];
            value.extend(operation(
                u8::try_from(owner).expect("owner ordinal fits u8"),
            ));
            value
        };
        for key in path.iter().rev() {
            let mut object = vec![9, 1];
            object.extend(string_bytes(key));
            object.extend(value);
            value = object;
        }
        let mut payload = vec![0];
        payload.extend(value);
        records.push(frame(0x82, &payload));
    }
    let field_lineage_key =
        decode_hex("0a0cafd1cf2810534475fe1730bd9bdc34b24bed9499b60ca24eb02355f6fa21");
    let mut bytes = DOMAIN.to_vec();
    bytes.extend_from_slice(&field_lineage_key);
    bytes.extend_from_slice(&7_u64.to_be_bytes());
    bytes.extend(group());
    bytes.push(1);
    bytes.extend(vu32(records.len()));
    for record in records {
        bytes.extend(record);
    }
    bytes
}

fn reference(bytes: &[u8]) -> NodeRef {
    NodeRef {
        family: "capsule".to_owned(),
        codec: 1,
        canonical_length: bytes.len(),
        root_hash_hex: node_hash(bytes),
    }
}

#[test]
fn rust_independently_executes_every_exact_capsule_vector() {
    let corpus = corpus();
    assert_eq!(corpus.format, "convex-crdt-normalized-capsule-vectors/v1");
    for vector in corpus.cases {
        assert_eq!(
            outcome(&vector.input_hex, &vector.node_ref),
            vector.expected,
            "{}",
            vector.name
        );
    }
}

#[test]
fn rust_independently_rejects_every_capsule_mutant() {
    for vector in corpus().invalid_cases {
        assert_eq!(
            outcome(&vector.input_hex, &vector.node_ref),
            vector.expected,
            "{}",
            vector.name
        );
    }
}

#[test]
fn capsule_bound_is_derived_below_the_convex_document_limit() {
    let corpus = corpus();
    assert_eq!(corpus.derivation.total(), 564_909);
    assert_eq!(
        corpus.derivation.total(),
        corpus.bounds.conservative_derived_capsule_bytes
    );
    assert_eq!(corpus.bounds.owner_path_bytes_per_group, OWNER_PATH_LIMIT);
    assert_eq!(corpus.bounds.normalized_capsule_bytes, CAPSULE_LIMIT);
    assert!(CAPSULE_LIMIT >= corpus.bounds.conservative_derived_capsule_bytes);
    assert!(CAPSULE_LIMIT < corpus.bounds.convex_document_bytes);
}

#[test]
fn exact_owner_path_boundary_is_accepted() {
    let bytes = owner_bound_capsule(828);
    let result = read_capsule(&bytes, &reference(&bytes)).expect("64 KiB owner paths are valid");
    assert_eq!(result["ownerPathBytes"], 65_536);
}

#[test]
fn next_owner_path_byte_is_rejected_before_publication_semantics() {
    let bytes = owner_bound_capsule(829);
    assert_eq!(
        read_capsule(&bytes, &reference(&bytes)),
        Err(Error::LimitExceeded("ownerPathBytesPerGroup"))
    );
}

#[test]
fn next_capsule_byte_is_rejected_before_hashing() {
    let bytes = vec![0; CAPSULE_LIMIT + 1];
    assert_eq!(
        read_capsule(&bytes, &reference(&bytes)),
        Err(Error::LimitExceeded("normalizedCapsuleBytes"))
    );
}
