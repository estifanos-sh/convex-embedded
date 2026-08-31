#![expect(
    unreachable_pub,
    reason = "integration-test support is public only within this test crate"
)]
#![allow(
    clippy::format_collect,
    clippy::manual_is_multiple_of,
    clippy::needless_range_loop,
    clippy::similar_names,
    clippy::type_complexity,
    reason = "the independent exact page decoder mirrors frozen wire names and offset-oriented codec structure"
)]

use std::collections::BTreeMap;

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageCodec {
    pub lineage: FieldLineage,
    pub epoch: String,
    pub family: String,
    pub target_bytes: usize,
    pub maximum_bytes: usize,
    pub boundary_targets: Vec<usize>,
    pub records: Vec<Fact>,
    pub expected: PageResult,
    pub mutants: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FieldLineage {
    Final {
        table: String,
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        digest_hex: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fact {
    pub semantic_key_hex: String,
    pub priority_key_hex: String,
    pub flags: u8,
    pub payload_hex: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRef {
    pub family: String,
    pub codec: u16,
    pub canonical_length: usize,
    pub root_hash: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Leaf {
    pub kind: String,
    pub prefix_bits: usize,
    pub prefix_hex: String,
    pub record_count: usize,
    pub bytes_hex: String,
    pub node_ref: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageTreeNode {
    pub kind: String,
    pub page_kind: String,
    pub prefix_bits: usize,
    pub prefix_hex: String,
    pub record_count: usize,
    pub bytes_hex: String,
    pub node_ref: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selector {
    pub semantic_key_hex: String,
    pub payload_hex: String,
    pub records_decoded: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageResult {
    pub history: Vec<Leaf>,
    pub projection: Vec<Leaf>,
    pub directory_nodes: Vec<PageTreeNode>,
    pub history_tree_root: NodeRef,
    pub projection_tree_root: NodeRef,
    pub state_root: NodeRef,
    pub state_bytes_hex: String,
    pub directory_root: NodeRef,
    pub directory_bytes_hex: String,
    pub selector: Selector,
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    digest.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|value| format!("{value:02x}")).collect()
}

fn raw(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect()
}

fn vu32(mut value: usize) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).unwrap();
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

fn state_scope(config: &PageCodec) -> Vec<u8> {
    let mut body = Vec::new();
    let kind = match &config.lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            for part in [table, hosted_row_id, field] {
                body.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
                body.extend_from_slice(part.as_bytes());
            }
            0
        }
        FieldLineage::Provisional { digest_hex } => {
            let digest = raw(digest_hex);
            assert_eq!(digest.len(), 32);
            body.extend_from_slice(&digest);
            1
        }
    };
    let lineage_key = hash(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[kind],
        &u32::try_from(body.len()).unwrap().to_be_bytes(),
        &body,
    ]);
    lineage_key.to_vec()
}

fn route(fact: &Fact) -> [u8; 32] {
    hash(&[
        b"convex-crdt/page-route/v1\0",
        &[7],
        &raw(&fact.semantic_key_hex),
    ])
}

fn prefix_bytes(route: &[u8; 32], bits: usize) -> Vec<u8> {
    let mut output = route[..bits.div_ceil(8)].to_vec();
    if bits % 8 != 0 {
        let last = output.last_mut().unwrap();
        *last &= 0xff << (8 - bits % 8);
    }
    output
}

fn frame(fact: &Fact) -> Vec<u8> {
    let key = raw(&fact.semantic_key_hex);
    let payload = raw(&fact.payload_hex);
    let mut body = route(fact).to_vec();
    body.extend_from_slice(&vu32(key.len()));
    body.extend_from_slice(&key);
    body.extend_from_slice(&raw(&fact.priority_key_hex));
    body.push(fact.flags);
    body.extend_from_slice(&vu32(payload.len()));
    body.extend_from_slice(&payload);
    let mut output = vu32(body.len());
    output.extend_from_slice(&body);
    output
}

fn leaf_bytes(config: &PageCodec, kind: &str, bits: usize, facts: &[Fact]) -> Vec<u8> {
    let frames = facts.iter().map(frame).collect::<Vec<_>>();
    let mut output = b"convex-crdt/family-page/v1\0".to_vec();
    output.extend_from_slice(&state_scope(config));
    output.push(7);
    output.push(usize::from(kind == "projection") as u8);
    output.extend_from_slice(&u16::try_from(bits).unwrap().to_be_bytes());
    output.extend_from_slice(&prefix_bytes(&route(&facts[0]), bits));
    output.extend_from_slice(&vu32(facts.len()));
    let mut offset = 0_u32;
    for encoded in &frames {
        output.extend_from_slice(&offset.to_be_bytes());
        offset = offset
            .checked_add(u32::try_from(encoded.len()).unwrap())
            .unwrap();
    }
    for encoded in &frames {
        output.extend_from_slice(encoded);
    }
    output
}

fn node_ref(family: &str, tag: u8, bytes: &[u8]) -> NodeRef {
    NodeRef {
        family: family.to_owned(),
        codec: 1,
        canonical_length: bytes.len(),
        root_hash: hex(&hash(&[
            b"convex-crdt/node-content/v1\0",
            &[tag],
            &1u16.to_be_bytes(),
            &u32::try_from(bytes.len()).unwrap().to_be_bytes(),
            bytes,
        ])),
    }
}

fn encode_ref(value: &NodeRef) -> Vec<u8> {
    let tag = match value.family.as_str() {
        "state" => 1,
        "directory" => 2,
        "register" => 7,
        _ => panic!("unsupported family"),
    };
    let mut output = vec![tag];
    output.extend_from_slice(&value.codec.to_be_bytes());
    output.extend_from_slice(&u32::try_from(value.canonical_length).unwrap().to_be_bytes());
    output.extend_from_slice(&raw(&value.root_hash));
    output
}

fn canonical(mut records: Vec<Fact>) -> Vec<Fact> {
    records.sort_by(|left, right| {
        route(left)
            .cmp(&route(right))
            .then_with(|| raw(&left.semantic_key_hex).cmp(&raw(&right.semantic_key_hex)))
            .then_with(|| raw(&right.priority_key_hex).cmp(&raw(&left.priority_key_hex)))
    });
    records
}

fn partition(
    config: &PageCodec,
    kind: &str,
    facts: &[Fact],
    depth: usize,
) -> Result<Vec<Leaf>, String> {
    if facts.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = leaf_bytes(config, kind, depth, facts);
    if bytes.len() <= config.target_bytes || facts.len() == 1 || depth == 256 {
        if bytes.len() > config.maximum_bytes {
            return Err("page exceeds hard maximum".to_owned());
        }
        return Ok(vec![Leaf {
            kind: kind.to_owned(),
            prefix_bits: depth,
            prefix_hex: hex(&prefix_bytes(&route(&facts[0]), depth)),
            record_count: facts.len(),
            bytes_hex: hex(&bytes),
            node_ref: node_ref("register", 7, &bytes),
        }]);
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    for fact in facts {
        let routed = route(fact);
        if (routed[depth / 8] >> (7 - depth % 8)) & 1 == 0 {
            left.push(fact.clone());
        } else {
            right.push(fact.clone());
        }
    }
    let mut output = partition(config, kind, &left, depth + 1)?;
    output.extend(partition(config, kind, &right, depth + 1)?);
    Ok(output)
}

fn winners(records: &[Fact], mutant: Option<&str>) -> Vec<Fact> {
    let mut by_key = BTreeMap::<String, Vec<Fact>>::new();
    for fact in records {
        by_key
            .entry(fact.semantic_key_hex.clone())
            .or_default()
            .push(fact.clone());
    }
    by_key
        .into_values()
        .filter_map(|values| {
            canonical(
                values
                    .into_iter()
                    .filter(|value| mutant == Some("firstPriorityFalseWinner") || value.flags == 0)
                    .collect(),
            )
            .into_iter()
            .next()
        })
        .collect()
}

fn padded_prefix(leaf: &Leaf) -> [u8; 32] {
    let prefix = raw(&leaf.prefix_hex);
    let mut output = [0_u8; 32];
    output[..prefix.len()].copy_from_slice(&prefix);
    output
}

fn common_prefix_bits(leaves: &[Leaf]) -> usize {
    if leaves.len() == 1 {
        return leaves[0].prefix_bits;
    }
    let first = padded_prefix(&leaves[0]);
    let last = padded_prefix(leaves.last().unwrap());
    let limit = leaves.iter().map(|leaf| leaf.prefix_bits).min().unwrap();
    (0..limit)
        .take_while(|depth| {
            ((first[*depth / 8] >> (7 - *depth % 8)) & 1)
                == ((last[*depth / 8] >> (7 - *depth % 8)) & 1)
        })
        .count()
}

fn tree_node_bytes(
    config: &PageCodec,
    page_kind: &str,
    node_kind: u8,
    prefix_bits: usize,
    prefix: &[u8],
    record_count: usize,
    refs: &[NodeRef],
) -> Vec<u8> {
    let mut output = b"convex-crdt/page-tree-node/v1\0".to_vec();
    output.extend_from_slice(&state_scope(config));
    output.extend_from_slice(&[7, u8::from(page_kind == "projection"), node_kind]);
    output.extend_from_slice(&u16::try_from(prefix_bits).unwrap().to_be_bytes());
    output.extend_from_slice(prefix);
    output.extend_from_slice(&vu32(record_count));
    for reference in refs {
        output.extend_from_slice(&encode_ref(reference));
    }
    output
}

fn build_page_tree(
    config: &PageCodec,
    leaves: &[Leaf],
) -> Result<(NodeRef, Vec<PageTreeNode>), String> {
    if leaves.is_empty() {
        return Err("page tree cannot be empty".to_owned());
    }
    if leaves.len() == 1 {
        let leaf = &leaves[0];
        let bytes = tree_node_bytes(
            config,
            &leaf.kind,
            0,
            leaf.prefix_bits,
            &raw(&leaf.prefix_hex),
            leaf.record_count,
            std::slice::from_ref(&leaf.node_ref),
        );
        let reference = node_ref("directory", 2, &bytes);
        return Ok((
            reference.clone(),
            vec![PageTreeNode {
                kind: "leaf".to_owned(),
                page_kind: leaf.kind.clone(),
                prefix_bits: leaf.prefix_bits,
                prefix_hex: leaf.prefix_hex.clone(),
                record_count: leaf.record_count,
                bytes_hex: hex(&bytes),
                node_ref: reference,
            }],
        ));
    }
    let bits = common_prefix_bits(leaves);
    let (left_leaves, right_leaves): (Vec<_>, Vec<_>) = leaves.iter().cloned().partition(|leaf| {
        let key = padded_prefix(leaf);
        ((key[bits / 8] >> (7 - bits % 8)) & 1) == 0
    });
    if left_leaves.is_empty() || right_leaves.is_empty() {
        return Err("page tree branch is not radix-canonical".to_owned());
    }
    let (left_root, mut nodes) = build_page_tree(config, &left_leaves)?;
    let (right_root, right_nodes) = build_page_tree(config, &right_leaves)?;
    nodes.extend(right_nodes);
    let prefix = prefix_bytes(&padded_prefix(&leaves[0]), bits);
    let count = leaves.iter().map(|leaf| leaf.record_count).sum();
    let bytes = tree_node_bytes(
        config,
        &leaves[0].kind,
        1,
        bits,
        &prefix,
        count,
        &[left_root, right_root],
    );
    let reference = node_ref("directory", 2, &bytes);
    nodes.push(PageTreeNode {
        kind: "branch".to_owned(),
        page_kind: leaves[0].kind.clone(),
        prefix_bits: bits,
        prefix_hex: hex(&prefix),
        record_count: count,
        bytes_hex: hex(&bytes),
        node_ref: reference.clone(),
    });
    Ok((reference, nodes))
}

fn state_bytes(config: &PageCodec, history_tree_root: &NodeRef) -> Vec<u8> {
    let mut output = b"convex-crdt/state-root/v1\0".to_vec();
    output.extend_from_slice(&state_scope(config));
    output.extend_from_slice(&vu32(1));
    output.push(7);
    output.extend_from_slice(&encode_ref(history_tree_root));
    output
}

fn directory_bytes(
    config: &PageCodec,
    state: &NodeRef,
    history_tree_root: &NodeRef,
    projection_tree_root: &NodeRef,
) -> Vec<u8> {
    let mut output = b"convex-crdt/page-directory/v1\0".to_vec();
    output.extend_from_slice(&state_scope(config));
    output.extend_from_slice(&encode_ref(state));
    output.extend_from_slice(&vu32(2));
    output.extend_from_slice(&[7, 0]);
    output.extend_from_slice(&encode_ref(history_tree_root));
    output.extend_from_slice(&[7, 1]);
    output.extend_from_slice(&encode_ref(projection_tree_root));
    output
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or("page length overflow")?;
        let result = self.bytes.get(self.offset..end).ok_or("truncated page")?;
        self.offset = end;
        Ok(result)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn varint(&mut self) -> Result<usize, String> {
        let mut result = 0usize;
        for index in 0..5 {
            let byte = self.byte()?;
            result |= usize::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && byte == 0 {
                    return Err("noncanonical page varint".to_owned());
                }
                return Ok(result);
            }
        }
        Err("page varint overflow".to_owned())
    }

    fn finish(self) -> Result<(), String> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err("page trailing bytes".to_owned())
        }
    }
}

fn decode_ref(reader: &mut Reader<'_>) -> Result<NodeRef, String> {
    let family = match reader.byte()? {
        1 => "state",
        2 => "directory",
        7 => "register",
        _ => return Err("unregistered page reference family".to_owned()),
    };
    Ok(NodeRef {
        family: family.to_owned(),
        codec: reader.u16()?,
        canonical_length: usize::try_from(reader.u32()?).unwrap(),
        root_hash: hex(reader.take(32)?),
    })
}

fn decode_state_root(config: &PageCodec, bytes: &[u8], tree_root: &NodeRef) -> Result<(), String> {
    let mut reader = Reader { bytes, offset: 0 };
    if reader.take(b"convex-crdt/state-root/v1\0".len())? != b"convex-crdt/state-root/v1\0"
        || reader.take(state_scope(config).len())? != state_scope(config)
        || reader.varint()? != 1
        || reader.byte()? != 7
    {
        return Err("state-root envelope mismatch".to_owned());
    }
    if decode_ref(&mut reader)? != *tree_root {
        return Err("state-root history tree reference mismatch".to_owned());
    }
    reader.finish()
}

fn decode_directory(
    config: &PageCodec,
    bytes: &[u8],
    state: &NodeRef,
    history_tree_root: &NodeRef,
    projection_tree_root: &NodeRef,
) -> Result<(), String> {
    if bytes.len() > 8_192 {
        return Err("directory root exceeds codec-one maximum".to_owned());
    }
    let mut reader = Reader { bytes, offset: 0 };
    if reader.take(b"convex-crdt/page-directory/v1\0".len())? != b"convex-crdt/page-directory/v1\0"
        || reader.take(state_scope(config).len())? != state_scope(config)
        || decode_ref(&mut reader)? != *state
    {
        return Err("stale state/directory pair".to_owned());
    }
    if reader.varint()? != 2
        || reader.byte()? != 7
        || reader.byte()? != 0
        || decode_ref(&mut reader)? != *history_tree_root
        || reader.byte()? != 7
        || reader.byte()? != 1
        || decode_ref(&mut reader)? != *projection_tree_root
    {
        return Err("directory tree-root catalog mismatch".to_owned());
    }
    reader.finish()
}

fn decode_tree_nodes(config: &PageCodec, nodes: &[PageTreeNode]) -> Result<(), String> {
    let known = nodes
        .iter()
        .map(|node| node.node_ref.root_hash.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for node in nodes {
        let bytes = raw(&node.bytes_hex);
        if bytes.len() > 8_192 {
            return Err("directory node exceeds codec-one maximum".to_owned());
        }
        let mut reader = Reader {
            bytes: &bytes,
            offset: 0,
        };
        if reader.take(b"convex-crdt/page-tree-node/v1\0".len())?
            != b"convex-crdt/page-tree-node/v1\0"
            || reader.take(state_scope(config).len())? != state_scope(config)
            || reader.byte()? != 7
            || reader.byte()? != u8::from(node.page_kind == "projection")
            || reader.byte()? != u8::from(node.kind == "branch")
        {
            return Err("page-tree header mismatch".to_owned());
        }
        let bits = usize::from(reader.u16()?);
        let prefix_value = reader.take(bits.div_ceil(8))?;
        if bits != node.prefix_bits
            || hex(prefix_value) != node.prefix_hex
            || reader.varint()? != node.record_count
        {
            return Err("page-tree route commitment mismatch".to_owned());
        }
        if node.kind == "leaf" {
            if decode_ref(&mut reader)?.family != "register" {
                return Err("page-tree leaf family".to_owned());
            }
        } else {
            let left = decode_ref(&mut reader)?;
            let right = decode_ref(&mut reader)?;
            if left.family != "directory"
                || right.family != "directory"
                || !known.contains(left.root_hash.as_str())
                || !known.contains(right.root_hash.as_str())
            {
                return Err("page-tree branch child unavailable".to_owned());
            }
        }
        reader.finish()?;
        if node_ref("directory", 2, &bytes) != node.node_ref {
            return Err("page-tree NodeRef mismatch".to_owned());
        }
    }
    Ok(())
}

fn decode_leaf(config: &PageCodec, leaf: &Leaf) -> Result<Vec<Fact>, String> {
    let bytes = raw(&leaf.bytes_hex);
    if bytes.len() > config.maximum_bytes {
        return Err("page exceeds maximum before allocation".to_owned());
    }
    let mut reader = Reader {
        bytes: &bytes,
        offset: 0,
    };
    if reader.take(b"convex-crdt/family-page/v1\0".len())? != b"convex-crdt/family-page/v1\0"
        || reader.take(state_scope(config).len())? != state_scope(config)
        || reader.byte()? != 7
        || reader.byte()? != u8::from(leaf.kind == "projection")
    {
        return Err("page envelope mismatch".to_owned());
    }
    let prefix_bits = u16::from_be_bytes(reader.take(2)?.try_into().unwrap()) as usize;
    let prefix = reader.take(prefix_bits.div_ceil(8))?.to_vec();
    let count = reader.varint()?;
    if count > 4_096 {
        return Err("page count exceeds decode bound".to_owned());
    }
    let offsets = (0..count)
        .map(|_| {
            reader
                .u32()
                .map(usize::try_from)
                .and_then(|value| value.map_err(|error| error.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if offsets.first().copied() != Some(0) || offsets.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err("page frame offsets are not canonical".to_owned());
    }
    let frames_start = reader.offset;
    let mut facts = Vec::with_capacity(count);
    for index in 0..count {
        let frame_start = reader.offset - frames_start;
        if frame_start != offsets[index] {
            return Err("page frame offset mismatch".to_owned());
        }
        let frame_length = reader.varint()?;
        let frame = reader.take(frame_length)?;
        let mut inner = Reader {
            bytes: frame,
            offset: 0,
        };
        let routed: [u8; 32] = inner.take(32)?.try_into().unwrap();
        let key_length = inner.varint()?;
        let key = inner.take(key_length)?.to_vec();
        let priority = inner.take(33)?.to_vec();
        let flags = inner.byte()?;
        let payload_length = inner.varint()?;
        let payload = inner.take(payload_length)?.to_vec();
        inner.finish()?;
        let fact = Fact {
            semantic_key_hex: hex(&key),
            priority_key_hex: hex(&priority),
            flags,
            payload_hex: hex(&payload),
        };
        if flags & 0xf0 != 0 || (leaf.kind == "projection" && flags != 0) {
            return Err("page eligibility flags".to_owned());
        }
        if routed != route(&fact) {
            return Err("page route mismatch".to_owned());
        }
        for bit in 0..prefix_bits {
            if ((routed[bit / 8] >> (7 - bit % 8)) & 1) != ((prefix[bit / 8] >> (7 - bit % 8)) & 1)
            {
                return Err("record outside page prefix".to_owned());
            }
        }
        facts.push(fact);
    }
    reader.finish()?;
    if facts != canonical(facts.clone())
        || prefix_bits != leaf.prefix_bits
        || hex(&prefix) != leaf.prefix_hex
    {
        return Err("noncanonical page ordering or prefix".to_owned());
    }
    Ok(facts)
}

fn lookup_projection_leaf(
    config: &PageCodec,
    leaf: &Leaf,
    semantic_key_hex: &str,
) -> Result<Fact, String> {
    let bytes = raw(&leaf.bytes_hex);
    if bytes.len() > config.maximum_bytes || node_ref("register", 7, &bytes) != leaf.node_ref {
        return Err("projection leaf bytes or NodeRef mismatch".to_owned());
    }
    let mut reader = Reader {
        bytes: &bytes,
        offset: 0,
    };
    if reader.take(b"convex-crdt/family-page/v1\0".len())? != b"convex-crdt/family-page/v1\0"
        || reader.take(state_scope(config).len())? != state_scope(config)
        || reader.byte()? != 7
        || reader.byte()? != 1
    {
        return Err("projection page envelope mismatch".to_owned());
    }
    let bits = usize::from(reader.u16()?);
    let prefix_value = reader.take(bits.div_ceil(8))?.to_vec();
    let count = reader.varint()?;
    if count > 4_096 {
        return Err("projection page count exceeds lookup bound".to_owned());
    }
    let mut offsets = Vec::with_capacity(count);
    for _ in 0..count {
        offsets.push(usize::try_from(reader.u32()?).unwrap());
    }
    if offsets.first().copied() != Some(0) || offsets.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err("projection frame offsets are not canonical".to_owned());
    }
    let frames_start = reader.offset;
    let wanted_key = raw(semantic_key_hex);
    let wanted_route = hash(&[b"convex-crdt/page-route/v1\0", &[7], &wanted_key]);
    let mut lower = 0;
    let mut upper = count;
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        let mut frame = Reader {
            bytes: &bytes[frames_start + offsets[middle]..],
            offset: 0,
        };
        let frame_length = frame.varint()?;
        let mut body = Reader {
            bytes: frame.take(frame_length)?,
            offset: 0,
        };
        let routed = body.take(32)?.to_vec();
        let key_length = body.varint()?;
        let key = body.take(key_length)?.to_vec();
        let priority = body.take(33)?.to_vec();
        let flags = body.byte()?;
        let payload_length = body.varint()?;
        match routed
            .as_slice()
            .cmp(&wanted_route)
            .then_with(|| key.cmp(&wanted_key))
        {
            std::cmp::Ordering::Less => {
                lower = middle + 1;
            }
            std::cmp::Ordering::Greater => {
                upper = middle;
            }
            std::cmp::Ordering::Equal => {
                let payload = body.take(payload_length)?.to_vec();
                body.finish()?;
                if flags != 0 {
                    return Err("projection fact is ineligible".to_owned());
                }
                for bit in 0..bits {
                    if ((routed[bit / 8] >> (7 - bit % 8)) & 1)
                        != ((prefix_value[bit / 8] >> (7 - bit % 8)) & 1)
                    {
                        return Err("projection fact outside leaf prefix".to_owned());
                    }
                }
                return Ok(Fact {
                    semantic_key_hex: semantic_key_hex.to_owned(),
                    priority_key_hex: hex(&priority),
                    flags,
                    payload_hex: hex(&payload),
                });
            }
        }
    }
    Err("selector key absent from routed leaf".to_owned())
}

fn select_from_tree(
    config: &PageCodec,
    root: &NodeRef,
    nodes: &[PageTreeNode],
    leaves: &[Leaf],
    semantic_key_hex: &str,
) -> Result<(Fact, usize, usize), String> {
    let routed = hash(&[b"convex-crdt/page-route/v1\0", &[7], &raw(semantic_key_hex)]);
    let mut current = root.clone();
    let mut path_nodes_read = 0;
    loop {
        let node = nodes
            .iter()
            .find(|node| node.node_ref == current)
            .ok_or("page-tree node unavailable")?;
        path_nodes_read += 1;
        let bytes = raw(&node.bytes_hex);
        let mut reader = Reader {
            bytes: &bytes,
            offset: 0,
        };
        reader.take(b"convex-crdt/page-tree-node/v1\0".len())?;
        reader.take(state_scope(config).len())?;
        reader.byte()?;
        reader.byte()?;
        let node_kind = reader.byte()?;
        let bits = usize::from(reader.u16()?);
        reader.take(bits.div_ceil(8))?;
        reader.varint()?;
        if node_kind == 0 {
            let leaf_ref = decode_ref(&mut reader)?;
            reader.finish()?;
            let leaf = leaves
                .iter()
                .find(|leaf| leaf.node_ref == leaf_ref)
                .ok_or("page-tree leaf unavailable")?;
            let fact = lookup_projection_leaf(config, leaf, semantic_key_hex)?;
            return Ok((fact, path_nodes_read, 1));
        }
        let left = decode_ref(&mut reader)?;
        let right = decode_ref(&mut reader)?;
        reader.finish()?;
        current = if ((routed[bits / 8] >> (7 - bits % 8)) & 1) == 0 {
            left
        } else {
            right
        };
    }
}

pub fn execute_page_codec(config: &PageCodec, mutant: Option<&str>) -> Result<PageResult, String> {
    if config.family != "register" {
        return Err("unsupported fixture family".to_owned());
    }
    let records = if mutant == Some("arrivalDependentSplit") {
        config.records.iter().rev().cloned().collect()
    } else {
        canonical(config.records.clone())
    };
    let history = partition(config, "history", &records, 0)?;
    let projection_records = canonical(winners(&records, mutant));
    let projection = partition(config, "projection", &projection_records, 0)?;
    let decoded_history = history
        .iter()
        .map(|leaf| decode_leaf(config, leaf))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let (history_tree_root, history_nodes) = build_page_tree(config, &history)?;
    let (projection_tree_root, projection_nodes) = build_page_tree(config, &projection)?;
    let directory_nodes = history_nodes
        .into_iter()
        .chain(projection_nodes)
        .collect::<Vec<_>>();
    decode_tree_nodes(config, &directory_nodes)?;
    let state_bytes = state_bytes(config, &history_tree_root);
    let state_root = node_ref("state", 1, &state_bytes);
    decode_state_root(config, &state_bytes, &history_tree_root)?;
    let paired_state = if mutant == Some("staleStateDirectory") {
        NodeRef {
            root_hash: "00".repeat(32),
            ..state_root.clone()
        }
    } else {
        state_root.clone()
    };
    let directory_bytes = directory_bytes(
        config,
        &paired_state,
        &history_tree_root,
        &projection_tree_root,
    );
    let directory_root = node_ref("directory", 2, &directory_bytes);
    decode_directory(
        config,
        &directory_bytes,
        &state_root,
        &history_tree_root,
        &projection_tree_root,
    )?;
    let selector_key = config
        .records
        .iter()
        .find(|record| record.flags == 0)
        .ok_or("no eligible record")?
        .semantic_key_hex
        .clone();
    let (selected, _path_nodes_read, selected_records_decoded) = select_from_tree(
        config,
        &projection_tree_root,
        &directory_nodes,
        &projection,
        &selector_key,
    )?;
    Ok(PageResult {
        history,
        projection,
        directory_nodes,
        history_tree_root,
        projection_tree_root,
        state_root,
        state_bytes_hex: hex(&state_bytes),
        directory_root,
        directory_bytes_hex: hex(&directory_bytes),
        selector: Selector {
            semantic_key_hex: selector_key,
            payload_hex: selected.payload_hex,
            records_decoded: if mutant == Some("wholeHistoryDecode") {
                decoded_history.len()
            } else {
                selected_records_decoded
            },
        },
    })
}

pub fn derive_register_state(
    lineage: FieldLineage,
    epoch: String,
    records: Vec<Fact>,
) -> Result<PageResult, String> {
    let empty_ref = NodeRef {
        family: "state".to_owned(),
        codec: 1,
        canonical_length: 1,
        root_hash: "00".repeat(32),
    };
    let empty_result = PageResult {
        history: Vec::new(),
        projection: Vec::new(),
        directory_nodes: Vec::new(),
        history_tree_root: empty_ref.clone(),
        projection_tree_root: empty_ref.clone(),
        state_root: empty_ref.clone(),
        state_bytes_hex: String::new(),
        directory_root: empty_ref,
        directory_bytes_hex: String::new(),
        selector: Selector {
            semantic_key_hex: String::new(),
            payload_hex: String::new(),
            records_decoded: 0,
        },
    };
    execute_page_codec(
        &PageCodec {
            lineage,
            epoch,
            family: "register".to_owned(),
            target_bytes: 16_384,
            maximum_bytes: 32_768,
            boundary_targets: vec![16_384, 32_768, 65_536, 131_072],
            records,
            expected: empty_result,
            mutants: Vec::new(),
        },
        None,
    )
}

pub fn execute_selector_probe(config: &PageCodec) -> Result<(usize, usize, usize, usize), String> {
    let records = canonical(winners(&canonical(config.records.clone()), None));
    let leaves = partition(config, "projection", &records, 0)?;
    let (root, nodes) = build_page_tree(config, &leaves)?;
    decode_tree_nodes(config, &nodes)?;
    let key = config
        .records
        .iter()
        .find(|record| record.flags == 0)
        .ok_or("no probe key")?;
    let (_, path, decoded) =
        select_from_tree(config, &root, &nodes, &leaves, &key.semantic_key_hex)?;
    Ok((leaves.len(), nodes.len(), path, decoded))
}

pub fn execute_boundary_matrix(
    config: &PageCodec,
) -> Result<Vec<(usize, usize, usize, bool, bool)>, String> {
    fn sized(config: &PageCodec, target: usize) -> Result<usize, String> {
        for payload_length in target.saturating_sub(256)..=target {
            let record = Fact {
                semantic_key_hex: "00".to_owned(),
                priority_key_hex: "00".repeat(33),
                flags: 0,
                payload_hex: "00".repeat(payload_length),
            };
            let size = leaf_bytes(config, "history", 0, &[record]).len();
            if size == target {
                return Ok(size);
            }
        }
        Err(format!("cannot construct {target}-byte normalized page"))
    }
    if config.boundary_targets != [16_384, 32_768, 65_536, 131_072] {
        return Err("boundary targets changed".to_owned());
    }
    config
        .boundary_targets
        .iter()
        .map(|target| {
            let exact = sized(config, *target)?;
            let one_over = sized(config, target + 1)?;
            Ok((
                *target,
                exact,
                one_over,
                exact <= 32_768,
                one_over <= 32_768,
            ))
        })
        .collect()
}
