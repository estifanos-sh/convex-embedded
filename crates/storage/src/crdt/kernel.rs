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

use std::collections::BTreeMap;
use std::fmt::Write as _;

use convex_crdt::{
    decode_group, encode_group, protocol::Group, AuthoredOperation, Engine, GroupHeader,
};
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

/// The seed actor as a durable peer spells it.
///
/// `actor_of` returns the seed actor for exactly this spelling and hashes everything else, so a
/// device peer cannot reach the reserved actor however it is numbered.
pub const SEED_PEER_TEXT: &str = "73656564000000000000000000000001";

/// The reserved address of a field's one schema-typed root container.
const ROOT: &str = "";

#[derive(Clone, Default)]
pub struct CrdtField {
    groups: Vec<Group>,
    delivery: Vec<String>,
    /// The exact frames the groups were decoded from.
    ///
    /// Kept rather than re-encoded on demand, because a decoded group has already lost the one
    /// thing a checkpoint must preserve: the bytes a peer signed and hashed. Re-encoding would
    /// produce something that merges the same and hashes differently, which is the shape of a
    /// checkpoint nobody can verify.
    frames: Vec<Vec<u8>>,
    /// The materialized engine for the kind this field was last read as.
    ///
    /// A read used to rebuild the whole value from every group through the reference evaluator, so
    /// a field cost more to read the longer it had been edited — and text is read on every
    /// index-addressed edit, to turn the index into a causal anchor. The engine is extended one
    /// group at a time instead. It is keyed by kind because `deep_value` and `text_scalars` read
    /// the same groups as a map and as text; a read of a different kind rebuilds rather than
    /// mixing two materializations.
    engine: std::cell::RefCell<Option<(CrdtFieldKind, Engine)>>,
}

impl std::fmt::Debug for CrdtField {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CrdtField")
            .field("groups", &self.groups)
            .field("delivery", &self.delivery)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

impl CrdtField {
    /// A copy for the cache. `Clone` already gives one; the name says what it is for.
    pub fn fork(&self) -> Self {
        self.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Admit one canonical frame.
    ///
    /// A repeat of a group already held is dropped rather than applied twice — the same group
    /// delivered twice is one contribution, and counting it twice is exactly the defect an
    /// idempotent merge exists to prevent.
    /// Admit one canonical frame, or a container of them.
    ///
    /// A frame opens with `CGRP`; a container opens with a `u32` length, whose first byte would have
    /// to be `C` for the two to be confusable — a frame past a gigabyte, well beyond every bound
    /// here. One intent can therefore author more than one group and still travel as one effect,
    /// which is what a seeded operation needs: its seed is a separate group under the reserved
    /// actor, and the operation that follows anchors to a scalar that group created.
    pub fn admit(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        if bytes.starts_with(b"CGRP") {
            return self.admit_frame(bytes);
        }
        self.admit_container(bytes)
    }

    fn admit_frame(&mut self, frame: &[u8]) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
        })?;
        if self.delivery.contains(&group.id) {
            return Ok(());
        }
        let cache = self.engine.get_mut();
        if let Some((_, engine)) = cache.as_mut() {
            // A group the engine refuses leaves it half-extended, so the cache is dropped and the
            // next read rebuilds from the groups, which stay the record of what this field holds.
            if engine.deliver(&group).is_err() {
                *cache = None;
            }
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

    /// The causal context this field would author against: the clock over what it has applied.
    ///
    /// Read off the merge engine rather than kept beside it, because the engine is what resolves
    /// the root again on the receiving side, and a second derivation could disagree with it —
    /// including about which groups are applied at all, since the engine withholds a group whose
    /// own context it cannot resolve. Any kind's engine answers the same: a group's causal
    /// placement is derived from group identities and roots, never from what its operations touch.
    fn context_root(&self, kind: CrdtFieldKind) -> [u8; 32] {
        self.materialized(kind).ok();
        self.engine
            .borrow()
            .as_ref()
            .and_then(|(_, engine)| engine.context_root())
            .unwrap_or([0u8; 32])
    }

    /// Author one group into this field and return its canonical bytes.
    pub fn author(
        &mut self,
        kind: CrdtFieldKind,
        actor: [u8; 16],
        epoch: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        let header = GroupHeader {
            actor,
            counter: self.next_counter(&hex(&actor)),
            epoch,
            // Root-only production commits to one engine-derived causal-context root rather than a
            // dependency-head list, per `protocol/crdt/v1/AUTHORING.md`. It is what carries this
            // author's view across the wire: delivery order is a property of one transport, and a
            // receiver replaying the same groups in another order has to reach the same text.
            context_root: self.context_root(kind),
        };
        let frame = encode_group(&header, operations).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group cannot be authored: {error:?}"))
        })?;
        self.admit(&frame)?;
        Ok(frame)
    }

    /// What this field has applied, as a comparable byte string.
    ///
    /// Per actor, the contiguous runs of counters held, so two replicas holding the same groups
    /// produce the same frontier whatever order they arrived in. Arrival order is not a property of
    /// the state, and a frontier that depended on it would make identical replicas look divergent.
    ///
    /// Runs rather than one id per group: a group carries no dependency edges — a local author's
    /// context is everything it has already applied — so there are no causal heads to collapse to,
    /// and listing every id made a row's manifest grow with its edit count. Ten thousand sequential
    /// edits measured 408,928 bytes of frontier against 38 at the start; as one run they are a
    /// single pair. Runs rather than a highest-counter-per-actor vector, because a replica missing
    /// a group in the middle would otherwise claim the same frontier as one holding it.
    pub fn frontier(&self) -> Vec<u8> {
        let mut runs: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for group in &self.groups {
            let Ok(counter) = group.counter.parse::<u64>() else {
                return self.frontier_by_id();
            };
            runs.entry(group.actor_id.as_str())
                .or_default()
                .push(counter);
        }
        let mut out = Vec::new();
        for (actor, mut counters) in runs {
            counters.sort_unstable();
            counters.dedup();
            let mut pairs: Vec<(u64, u64)> = Vec::new();
            for counter in counters {
                match pairs.last_mut() {
                    Some(last) if counter == last.1 + 1 => last.1 = counter,
                    _ => pairs.push((counter, counter)),
                }
            }
            let length = u32::try_from(actor.len()).unwrap_or(0);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(actor.as_bytes());
            out.extend_from_slice(&u32::try_from(pairs.len()).unwrap_or(0).to_be_bytes());
            for (first, last) in pairs {
                out.extend_from_slice(&first.to_be_bytes());
                out.extend_from_slice(&last.to_be_bytes());
            }
        }
        out
    }

    /// The frontier a non-numeric counter forces: every id, sorted. Exact but not compact.
    fn frontier_by_id(&self) -> Vec<u8> {
        let mut ids: Vec<&str> = self.delivery.iter().map(String::as_str).collect();
        ids.sort_unstable();
        let mut out = Vec::new();
        for id in ids {
            let length = u32::try_from(id.len()).unwrap_or(0);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(id.as_bytes());
        }
        out
    }

    /// Every group this field holds, as one self-describing byte string.
    pub fn checkpoint_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in &self.frames {
            let length = u32::try_from(frame.len()).unwrap_or(0);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(frame);
        }
        out
    }

    pub fn admit_checkpoint(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.admit_container(bytes)
    }

    fn admit_container(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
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
            self.admit_frame(&bytes[at..end])?;
            at = end;
        }
        Ok(())
    }

    /// This field read as one container kind, through the engine it keeps materialized.
    ///
    /// Only ever called with groups held: a field holding nothing reads as its kind's empty value
    /// without an engine at all.
    fn observe(&self, kind: CrdtFieldKind) -> Result<JsonValue, StorageError> {
        self.materialized(kind)?;
        let slot = self.engine.borrow();
        let (_, engine) = slot.as_ref().expect("engine installed above");
        Ok(engine.observe())
    }

    /// Install the engine for this kind, without rendering anything through it.
    ///
    /// Separate from [`Self::observe`] because a caller that only needs the merge state — the
    /// causal context an author commits to — would otherwise pay to materialize the whole value,
    /// which for text grows with the document and turns an edit into a linear read.
    fn materialized(&self, kind: CrdtFieldKind) -> Result<(), StorageError> {
        let mut slot = self.engine.borrow_mut();
        if matches!(slot.as_ref(), Some((cached, _)) if *cached == kind) {
            return Ok(());
        }
        let epoch = self
            .groups
            .first()
            .map_or_else(|| "0".to_owned(), |group| group.epoch.clone());
        let mut engine = Engine::new(&epoch, &[root_container(kind)]).map_err(engine_error)?;
        for group in &self.groups {
            engine.deliver(group).map_err(engine_error)?;
        }
        *slot = Some((kind, engine));
        Ok(())
    }

    /// Everything this field holds, as one comparable value.
    ///
    /// A field's whole state rather than one container's reading, so two fields can be compared
    /// without first agreeing on which kind to read them as. Derived from the groups like every
    /// other observation: there is no stored snapshot that could answer differently.
    pub fn deep_value(&self) -> JsonValue {
        if self.groups.is_empty() {
            return JsonValue::Null;
        }
        self.observe(CrdtFieldKind::Doc).unwrap_or(JsonValue::Null)
    }

    /// The scalar identities of this field's text, in visible order.
    ///
    /// An index-addressed edit — "splice at 3" — has to become a causal anchor before it can be
    /// authored, because an index means something different on every replica within one round trip.
    /// This is where that translation gets its input.
    pub fn text_scalars(&self) -> Vec<String> {
        if self.groups.is_empty() {
            return Vec::new();
        }
        let Ok(observed) = self.observe(CrdtFieldKind::Text) else {
            return Vec::new();
        };
        observed
            .get(ROOT)
            .and_then(|root| root.get("scalars"))
            .and_then(JsonValue::as_array)
            .map(|scalars| {
                scalars
                    .iter()
                    .filter_map(|scalar| scalar.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Materialize this field's one root container as the value its kind reads as.
    ///
    /// A field holding no causal state reads as its kind's empty value rather than as absent: the
    /// empty value is what the field holds, not a stand-in for what it does not.
    pub fn value(&self, kind: CrdtFieldKind) -> Result<JsonValue, StorageError> {
        if self.groups.is_empty() {
            return Ok(empty_value(kind));
        }
        let observed = self.observe(kind)?;
        let root = observed.get(ROOT).cloned().unwrap_or(JsonValue::Null);
        read_container(kind, &root)
    }
}

fn root_container(kind: CrdtFieldKind) -> convex_crdt::protocol::Container {
    use convex_crdt::protocol::{Container, ContainerKind};
    Container {
        id: ROOT.to_owned(),
        kind: match kind {
            CrdtFieldKind::Text => ContainerKind::Text,
            CrdtFieldKind::Count => ContainerKind::Count,
            CrdtFieldKind::Set => ContainerKind::Set,
            CrdtFieldKind::Doc => ContainerKind::Map,
        },
    }
}

fn engine_error(error: convex_crdt::EngineError) -> StorageError {
    StorageError::Unsatisfiable(format!("CRDT field does not merge: {error:?}"))
}

/// The value a field of each kind reads as while it holds nothing.
pub(crate) fn empty_value(kind: CrdtFieldKind) -> JsonValue {
    match kind {
        CrdtFieldKind::Text => JsonValue::String(String::new()),
        CrdtFieldKind::Count => json!(0),
        CrdtFieldKind::Set => JsonValue::Array(Vec::new()),
        CrdtFieldKind::Doc => JsonValue::Object(JsonMap::new()),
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
        CrdtFieldKind::Doc => {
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

/// A scalar identity's twenty-seven bytes from its `actor:counter:ordinal/offset` spelling.
pub(crate) fn scalar_bytes(text: &str) -> Option<[u8; 27]> {
    let (operation, offset) = text.rsplit_once('/')?;
    let mut parts = operation.split(':');
    let actor = decode_hex16(parts.next()?)?;
    let counter: u64 = parts.next()?.parse().ok()?;
    let ordinal: u8 = parts.next()?.parse().ok()?;
    let offset: u16 = offset.parse().ok()?;
    let mut out = [0u8; 27];
    out[..16].copy_from_slice(&actor);
    out[16..24].copy_from_slice(&counter.to_be_bytes());
    out[24] = ordinal;
    out[25..27].copy_from_slice(&offset.to_be_bytes());
    Some(out)
}

fn decode_hex16(text: &str) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}
