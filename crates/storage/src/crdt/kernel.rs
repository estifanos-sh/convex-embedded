//! A CRDT field's local state, merged by the Convex-native engine.
//!
//! A field is its applied groups and the order they arrived in. Nothing here holds a materialized
//! value: the value is derived on demand from the groups, so a replica that receives the same
//! groups in a different order still reads the same field — which is the property the whole engine
//! exists to provide, and caching a materialization would be the easiest way to lose it.
//!
//! Effect payloads are canonical `CGRP/v1` frames. A checkpoint is those frames concatenated with
//! their own lengths, so a checkpoint is exactly the groups it folds rather than a second encoding
//! that could disagree with them.

use std::fmt::Write as _;

use convex_crdt::{decode_group, encode_group, protocol::Group, AuthoredOperation, GroupHeader};
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::error::StorageError;
use crate::types::CrdtFieldKind;

/// The reserved actor for the deterministic seed group.
///
/// A field can hold a plain value written before it became collaborative. The first edit seeds that
/// value under this fixed actor so every device produces byte-identical seed bytes and the merge
/// dedups them; a per-device actor would make one seed per device, and the field would read as the
/// value repeated once per replica.
pub(crate) const SEED_ACTOR: [u8; 16] =
    [0x73, 0x65, 0x65, 0x64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// The reserved address of a field's one schema-typed root container.
const ROOT: &str = "";

#[derive(Clone, Debug, Default)]
pub(crate) struct CrdtField {
    groups: Vec<Group>,
    delivery: Vec<String>,
    /// The exact frames the groups were decoded from.
    ///
    /// Kept rather than re-encoded on demand, because a decoded group has already lost the one
    /// thing a checkpoint must preserve: the bytes a peer signed and hashed. Re-encoding would
    /// produce something that merges the same and hashes differently, which is the shape of a
    /// checkpoint nobody can verify.
    frames: Vec<Vec<u8>>,
}

impl CrdtField {
    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Admit one canonical frame.
    ///
    /// A repeat of a group already held is dropped rather than applied twice — the same group
    /// delivered twice is one contribution, and counting it twice is exactly the defect an
    /// idempotent merge exists to prevent.
    pub(crate) fn admit(&mut self, frame: &[u8]) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
        })?;
        if self.delivery.iter().any(|id| *id == group.id) {
            return Ok(());
        }
        self.delivery.push(group.id.clone());
        self.groups.push(group);
        self.frames.push(frame.to_vec());
        Ok(())
    }

    /// The next counter for one actor: one past the greatest this field has seen it use.
    ///
    /// Derived from the groups rather than stored, because the groups are what a peer can check. A
    /// counter kept beside them could disagree with them after a crash, and the disagreement would
    /// only show when two groups claimed one identity.
    fn next_counter(&self, actor: &str) -> u64 {
        self.groups
            .iter()
            .filter(|group| group.actor_id == actor)
            .filter_map(|group| group.counter.parse::<u64>().ok())
            .max()
            .map_or(0, |greatest| greatest.saturating_add(1))
    }

    /// Author one group into this field and return its canonical bytes.
    pub(crate) fn author(
        &mut self,
        actor: [u8; 16],
        epoch: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        let header = GroupHeader {
            actor,
            counter: self.next_counter(&hex(&actor)),
            epoch,
            // Root-only production commits to a causal context; a local author's context is
            // everything it has already applied, which the delivery order already records.
            context_root: [0u8; 32],
        };
        let frame = encode_group(&header, operations).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group cannot be authored: {error:?}"))
        })?;
        self.admit(&frame)?;
        Ok(frame)
    }

    /// Every group this field holds, as one self-describing byte string.
    pub(crate) fn checkpoint(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in &self.frames {
            let length = u32::try_from(frame.len()).unwrap_or(0);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(frame);
        }
        out
    }

    pub(crate) fn admit_checkpoint(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        let mut at = 0usize;
        while at < bytes.len() {
            if at + 4 > bytes.len() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint is truncated".to_owned(),
                ));
            }
            let length =
                u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
                    as usize;
            at += 4;
            let end = at.checked_add(length).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT checkpoint length overflows".to_owned())
            })?;
            if end > bytes.len() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint frame runs past its end".to_owned(),
                ));
            }
            self.admit(&bytes[at..end])?;
            at = end;
        }
        Ok(())
    }

    /// Materialize this field's one root container as the value its kind reads as.
    ///
    /// A field holding no causal state reads as its kind's empty value rather than as absent: the
    /// empty value is what the field holds, not a stand-in for what it does not.
    pub(crate) fn value(&self, kind: CrdtFieldKind) -> Result<JsonValue, StorageError> {
        if self.groups.is_empty() {
            return Ok(empty_value(kind));
        }
        let scenario = scenario(kind, self.groups.clone());
        let observed = convex_crdt::evaluate(&scenario, &self.delivery);
        let root = observed.get(ROOT).cloned().unwrap_or(JsonValue::Null);
        read_container(kind, &root)
    }
}

fn scenario(kind: CrdtFieldKind, groups: Vec<Group>) -> convex_crdt::protocol::Scenario {
    use convex_crdt::protocol::{Container, ContainerKind, Scenario};
    let container_kind = match kind {
        CrdtFieldKind::Text => ContainerKind::Text,
        CrdtFieldKind::Count => ContainerKind::Count,
        CrdtFieldKind::Set => ContainerKind::Set,
        CrdtFieldKind::Loro => ContainerKind::Map,
    };
    let epoch = groups
        .first()
        .map_or_else(|| "0".to_owned(), |group| group.epoch.clone());
    Scenario::field(
        epoch,
        Container {
            id: ROOT.to_owned(),
            kind: container_kind,
        },
        groups,
    )
}

/// The value a field of each kind reads as while it holds nothing.
pub(crate) fn empty_value(kind: CrdtFieldKind) -> JsonValue {
    match kind {
        CrdtFieldKind::Text => JsonValue::String(String::new()),
        CrdtFieldKind::Count => json!(0),
        CrdtFieldKind::Set => JsonValue::Array(Vec::new()),
        CrdtFieldKind::Loro => JsonValue::Object(JsonMap::new()),
    }
}

/// Turn one observed container into the shape the application reads.
fn read_container(kind: CrdtFieldKind, observed: &JsonValue) -> Result<JsonValue, StorageError> {
    Ok(match kind {
        CrdtFieldKind::Text => JsonValue::String(
            observed
                .get("text")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_owned(),
        ),
        CrdtFieldKind::Count => {
            let exact = observed
                .get("value")
                .and_then(JsonValue::as_str)
                .unwrap_or("0");
            // An exact sum crosses into the application as a number, which is the shape the field
            // has always had; a total past the safe range is a limit the count itself must carry.
            json!(exact.parse::<f64>().unwrap_or(0.0))
        }
        CrdtFieldKind::Set => JsonValue::Array(
            observed
                .get("values")
                .and_then(JsonValue::as_array)
                .map(|values| values.iter().map(canonical_to_json).collect())
                .unwrap_or_default(),
        ),
        CrdtFieldKind::Loro => {
            let mut object = JsonMap::new();
            for entry in observed
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let Some(key) = entry.get("key").and_then(JsonValue::as_str) else {
                    continue;
                };
                object.insert(
                    key.to_owned(),
                    entry
                        .get("value")
                        .map_or(JsonValue::Null, canonical_to_json),
                );
            }
            JsonValue::Object(object)
        }
    })
}

/// One canonical value as plain JSON.
fn canonical_to_json(value: &JsonValue) -> JsonValue {
    match value.get("type").and_then(JsonValue::as_str) {
        Some("null") => JsonValue::Null,
        Some("boolean") => value.get("value").cloned().unwrap_or(JsonValue::Null),
        Some("string") => value.get("value").cloned().unwrap_or(JsonValue::Null),
        Some("integer") => value
            .get("value")
            .and_then(JsonValue::as_str)
            .and_then(|text| text.parse::<f64>().ok())
            .map_or(JsonValue::Null, |number| json!(number)),
        Some("float") => value
            .get("bits")
            .and_then(JsonValue::as_str)
            .and_then(|bits| u64::from_str_radix(bits, 16).ok())
            .map_or(JsonValue::Null, |raw| json!(f64::from_bits(raw))),
        Some("array") => JsonValue::Array(
            value
                .get("items")
                .and_then(JsonValue::as_array)
                .map(|items| items.iter().map(canonical_to_json).collect())
                .unwrap_or_default(),
        ),
        Some("object") => {
            let mut object = JsonMap::new();
            for entry in value
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                if let Some(key) = entry.get("key").and_then(JsonValue::as_str) {
                    object.insert(
                        key.to_owned(),
                        entry
                            .get("value")
                            .map_or(JsonValue::Null, canonical_to_json),
                    );
                }
            }
            JsonValue::Object(object)
        }
        _ => value.clone(),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

/// Sixteen actor bytes from the durable peer spelling.
///
/// A peer that already spells an actor is used as it stands; anything else is hashed into one, so a
/// legacy numeric peer keeps a stable identity rather than being renumbered into a collision.
pub(crate) fn actor_of(peer: &str) -> [u8; 16] {
    if peer.len() == 32 {
        if let Some(bytes) = decode_hex16(peer) {
            if bytes != [0u8; 16] {
                return bytes;
            }
        }
    }
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(format!("convex-embedded/peer/v1\0{peer}").as_bytes());
    let mut actor = [0u8; 16];
    actor.copy_from_slice(&digest[..16]);
    if actor == [0u8; 16] {
        actor[15] = 1;
    }
    actor
}

fn decode_hex16(text: &str) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}
