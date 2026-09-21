//! A CRDT field's local state, merged by the merge engine.
//!
//! A field retains canonical group frames and incrementally materializes the merge engine that
//! reads them. The frames remain authoritative, so identical groups converge regardless of their
//! arrival order.
//!
//! Effect payloads are canonical group frames. A checkpoint is those frames concatenated with
//! their own lengths, so a checkpoint is exactly the groups it folds rather than a second encoding
//! that could disagree with them.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use merge::{
    decode_group, encode_group,
    protocol::{ContainerKind, Group, Operation as ProtocolOperation},
    AuthoredOperation, Engine, GroupHeader,
};
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::error::StorageError;
use crate::field::project::project_container;
use crate::types::MergeFieldKind;

/// The reserved actor for the deterministic seed group.
///
/// A field can hold a plain value written before it became collaborative. The first edit seeds that
/// value under this fixed actor so every device produces byte-identical seed bytes and the merge
/// dedups them; a per-device actor would make one seed per device, and the field would read as the
/// value repeated once per replica.
pub(crate) const SEED_ACTOR: [u8; 16] =
    [0x73, 0x65, 0x65, 0x64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

pub const SEED_ACTOR_ID: &str = "73656564000000000000000000000001";

/// The reserved address of a field's one schema-typed root container.
const ROOT: &str = "";

#[derive(Clone)]
pub struct MergeField {
    groups: Vec<Group>,
    delivery: Vec<String>,
    /// The index in `delivery` of each held group, so a repeated frame is recognized without a
    /// scan of everything held.
    delivered: std::collections::HashMap<String, usize>,
    /// The exact frames the groups were decoded from.
    ///
    /// Kept rather than re-encoded on demand, because a decoded group has already lost the one
    /// thing a checkpoint must preserve: the bytes a peer signed and hashed. Re-encoding would
    /// produce something that merges the same and hashes differently, which is the shape of a
    /// checkpoint nobody can verify.
    frames: Vec<Vec<u8>>,
    /// The engine is keyed by root kind so map and text reads cannot share incompatible state.
    engine: RefCell<Option<(MergeFieldKind, Engine)>>,
    /// What an author sees of this field: every container and the order of everything ever
    /// placed in it, kept beside the groups and extended as they arrive. Built on first use, so a
    /// field nobody writes to never pays for it; shared with an open author, so a group arriving
    /// while it works copies rather than moves under it.
    history: std::cell::RefCell<Option<std::sync::Arc<AuthorHistory>>>,
    /// The counters held per actor, sorted, kept as groups arrive so the frontier is read off
    /// them rather than off every group; `None` once a counter is not numeric.
    counters: Option<BTreeMap<String, Vec<u64>>>,
    /// Groups no engine has verified: admitted while none was materialized, or withheld by the
    /// one that was. A rebuild verifies these and trusts the rest — every other group was
    /// either applied live or hydrated from frames this replica or the deployment verified.
    unverified: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl Default for MergeField {
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            delivery: Vec::new(),
            delivered: std::collections::HashMap::new(),
            frames: Vec::new(),
            engine: RefCell::new(None),
            history: std::cell::RefCell::new(None),
            counters: Some(BTreeMap::new()),
            unverified: std::cell::RefCell::new(std::collections::HashSet::new()),
        }
    }
}

impl std::fmt::Debug for MergeField {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MergeField")
            .field("groups", &self.groups)
            .field("delivery", &self.delivery)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

impl MergeField {
    #[must_use]
    pub fn fork(&self) -> Self {
        self.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Whether this field already holds `frame`'s group with these exact bytes; a repeat of a
    /// held group is a delivery to skip, not a change.
    pub fn holds(&self, frame: &[u8]) -> Result<bool, StorageError> {
        let Ok(group) = decode_group(frame) else {
            return Ok(false);
        };
        self.held_frame_matches(&group.id, frame)
    }

    /// Admit one canonical frame.
    ///
    /// A repeat of a group already held is dropped rather than applied twice — the same group
    /// delivered twice is one contribution, and counting it twice is exactly the defect an
    /// idempotent merge exists to prevent.
    /// Admit one canonical frame, or a container of them.
    pub fn admit(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        if decode_group(bytes).is_ok() {
            return self.admit_frame(bytes, false);
        }
        self.admit_container(bytes, false)
    }

    /// Admit frames this replica already held — a hydration from its own store — whose context
    /// roots were verified when they were first admitted or by the deployment that folded them.
    pub(crate) fn admit_hydrated(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        if decode_group(bytes).is_ok() {
            return self.admit_frame(bytes, true);
        }
        self.admit_container(bytes, true)
    }

    fn established_epoch(&self) -> Option<&str> {
        self.groups.first().map(|group| group.epoch.as_str())
    }

    fn validate_epoch(&self, group: &Group) -> Result<(), StorageError> {
        if let Some(epoch) = self.established_epoch() {
            if group.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group wire epoch does not match the field wire epoch".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn held_frame_matches(&self, id: &str, frame: &[u8]) -> Result<bool, StorageError> {
        let Some(&index) = self.delivered.get(id) else {
            return Ok(false);
        };
        if self.frames.get(index).is_some_and(|held| held == frame) {
            return Ok(true);
        }
        Err(StorageError::Unsatisfiable(
            "CRDT group ID was reused with different canonical bytes".to_owned(),
        ))
    }

    pub(crate) fn authoring_epoch(&self, fallback: u64) -> Result<u64, StorageError> {
        self.established_epoch().map_or(Ok(fallback), |epoch| {
            epoch.parse::<u64>().map_err(|_| {
                StorageError::Unsatisfiable("CRDT field wire epoch is invalid".to_owned())
            })
        })
    }

    fn admit_frame(&mut self, frame: &[u8], trusted: bool) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
        })?;
        self.validate_epoch(&group)?;
        if self.held_frame_matches(&group.id, frame)? {
            return Ok(());
        }
        let cache = self.engine.get_mut();
        let mut verified = trusted;
        if self.groups.is_empty() {
            *cache = None;
        } else if let Some((_, engine)) = cache.as_mut() {
            // A group the engine refuses leaves it half-extended, so the cache is dropped and the
            // next read rebuilds from the groups, which stay the record of what this field holds.
            let delivered = if trusted {
                engine.deliver_trusted(&group)
            } else {
                engine.deliver(&group)
            };
            if delivered.is_err() {
                *cache = None;
            } else {
                verified |= engine.applied(&group.id);
            }
        }
        if !verified {
            self.unverified.get_mut().insert(group.id.clone());
        }
        if let Some(history) = self.history.get_mut().as_mut() {
            let history = std::sync::Arc::make_mut(history);
            for operation in &group.operations {
                history.record(operation);
            }
        }
        self.delivered.insert(group.id.clone(), self.delivery.len());
        self.delivery.push(group.id.clone());
        match (&mut self.counters, group.counter.parse::<u64>()) {
            (Some(counters), Ok(counter)) => {
                let held = counters.entry(group.actor_id.clone()).or_default();
                if let Err(at) = held.binary_search(&counter) {
                    held.insert(at, counter);
                }
            }
            (counters, Err(_)) => *counters = None,
            (None, Ok(_)) => {}
        }
        self.groups.push(group);
        self.frames.push(frame.to_vec());
        Ok(())
    }

    /// This field as an author reads it, container by container.
    pub(crate) fn author_source(&self) -> std::sync::Arc<AuthorHistory> {
        let mut slot = self.history.borrow_mut();
        std::sync::Arc::clone(
            slot.get_or_insert_with(|| {
                std::sync::Arc::new(AuthorHistory::from_groups(&self.groups))
            }),
        )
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

    /// The causal context this field would author against: the clock over what it has applied,
    /// which for an empty field is the empty clock of `epoch`.
    ///
    /// Read off the merge engine rather than kept beside it, because the engine is what resolves
    /// the root again on the receiving side, and a second derivation could disagree with it —
    /// including about which groups are applied at all, since the engine withholds a group whose
    /// own context it cannot resolve. Any kind's engine answers the same: a group's causal
    /// placement is derived from group identities and roots, never from what its operations touch.
    pub(crate) fn author_context(
        &self,
        kind: MergeFieldKind,
        epoch: u64,
    ) -> Result<([u8; 32], Vec<merge::checkpoint::ActorClockLeaf>), StorageError> {
        if self.groups.is_empty() {
            return Ok((merge::engine::empty_context_root(epoch), Vec::new()));
        }
        self.materialized(kind)?;
        let engine = self.engine.borrow();
        let (_, engine) = engine.as_ref().ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT field has no engine to author against".to_owned())
        })?;
        match (engine.context_root(), engine.context_leaves()) {
            (Some(root), Some(leaves)) => Ok((root, leaves)),
            _ => Err(StorageError::Unsatisfiable(
                "CRDT field holds a group its clock cannot represent".to_owned(),
            )),
        }
    }

    /// Author one group into this field and return its canonical bytes.
    pub fn author(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        epoch: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        self.author_reserved(
            kind,
            actor,
            self.next_counter(&hex(&actor)),
            epoch,
            operations,
        )
    }

    pub(crate) fn author_reserved(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        counter: u64,
        epoch: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        let epoch = self.authoring_epoch(epoch)?;
        let (context_root, context) = self.author_context(kind, epoch)?;
        let header = GroupHeader {
            actor,
            counter,
            epoch,
            // The author's view crosses the wire as the clock it held: delivery order is a property
            // of one transport, and a receiver replaying the same groups in another order has to
            // reach the same text.
            context_root,
            context,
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
    /// Runs preserve gaps that a highest-counter-per-actor vector would hide.
    pub fn frontier(&self) -> Vec<u8> {
        self.frontier_without(&std::collections::HashSet::new())
    }

    /// The frontier over every held group except `excluded` — the accepted frontier, when the
    /// excluded groups are the ones still pending hosted acceptance.
    pub fn frontier_without(&self, excluded: &std::collections::HashSet<String>) -> Vec<u8> {
        let Some(held) = &self.counters else {
            return self.frontier_by_id(excluded);
        };
        let mut out = Vec::new();
        for (actor, counters) in held {
            let mut pairs: Vec<(u64, u64)> = Vec::new();
            for &counter in counters {
                if !excluded.is_empty() && excluded.contains(&format!("{actor}:{counter}")) {
                    continue;
                }
                match pairs.last_mut() {
                    Some(last) if counter == last.1 + 1 => last.1 = counter,
                    _ => pairs.push((counter, counter)),
                }
            }
            if pairs.is_empty() {
                continue;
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
    fn frontier_by_id(&self, excluded: &std::collections::HashSet<String>) -> Vec<u8> {
        let mut ids: Vec<&str> = self
            .delivery
            .iter()
            .filter(|id| !excluded.contains(*id))
            .map(String::as_str)
            .collect();
        ids.sort_unstable();
        let mut out = Vec::new();
        for id in ids {
            let length = u32::try_from(id.len()).unwrap_or(0);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(id.as_bytes());
        }
        out
    }

    /// The bytes of every frame this field holds: what a hydration of it would have read.
    pub fn frame_bytes(&self) -> usize {
        self.frames.iter().map(Vec::len).sum()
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

    /// Admit a checkpoint: frames the deployment folded and verified.
    pub fn admit_checkpoint(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.admit_container(bytes, true)
    }

    fn admit_container(&mut self, bytes: &[u8], trusted: bool) -> Result<(), StorageError> {
        let mut at = 0usize;
        let mut frames = Vec::new();
        let mut by_id = BTreeMap::new();
        let mut epoch = self.established_epoch().map(str::to_owned);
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
            let frame = &bytes[at..end];
            let group = decode_group(frame).map_err(|error| {
                StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
            })?;
            match &epoch {
                Some(held) if held != &group.epoch => {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT group wire epoch does not match the field wire epoch".to_owned(),
                    ));
                }
                Some(_) => {}
                None => epoch = Some(group.epoch),
            }
            self.held_frame_matches(&group.id, frame)?;
            if let Some(held) = by_id.insert(group.id, frame) {
                if held != frame {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT group ID was reused with different canonical bytes".to_owned(),
                    ));
                }
            }
            frames.push(frame);
            at = end;
        }
        for frame in frames {
            self.admit_frame(frame, trusted)?;
        }
        Ok(())
    }

    /// This field read as one container kind, through the engine it keeps materialized.
    ///
    /// Only ever called with groups held: a field holding nothing reads as its kind's empty value
    /// without an engine at all.
    pub(crate) fn observation(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        Ok(self.materialized(kind)?.observe())
    }

    pub(crate) fn author_observation(
        &self,
        kind: MergeFieldKind,
    ) -> Result<JsonValue, StorageError> {
        let mut observation = self.observation(kind)?;
        let Some(containers) = observation.as_object_mut() else {
            return Err(StorageError::Unsatisfiable(
                "CRDT author observation is not an object".to_owned(),
            ));
        };
        AuthorHistory::from_groups(&self.groups).write_into(containers);
        Ok(observation)
    }

    /// Install the engine for this kind, without rendering anything through it.
    ///
    /// Separate from [`Self::observation`] because a caller that only needs the merge state — the
    /// causal context an author commits to — would otherwise pay to materialize the whole value,
    /// which for text grows with the document and turns an edit into a linear read.
    fn materialized(&self, kind: MergeFieldKind) -> Result<Ref<'_, Engine>, StorageError> {
        if !matches!(self.engine.borrow().as_ref(), Some((cached, _)) if *cached == kind) {
            self.install(kind)?;
        }
        Ref::filter_map(self.engine.borrow(), |slot| {
            slot.as_ref()
                .filter(|(cached, _)| *cached == kind)
                .map(|(_, engine)| engine)
        })
        .map_err(|_| StorageError::Unsatisfiable("merge field engine is not installed".to_owned()))
    }

    fn install(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        let epoch = self
            .groups
            .first()
            .map_or("0", |group| group.epoch.as_str());
        let mut engine =
            Engine::new(epoch, &[root_container(kind)]).map_err(|error| engine_error(&error))?;
        for group in &self.groups {
            if self.unverified.borrow().contains(&group.id) {
                engine.deliver(group)
            } else {
                engine.deliver_trusted(group)
            }
            .map_err(|error| engine_error(&error))?;
        }
        self.unverified
            .borrow_mut()
            .retain(|id| !engine.applied(id));
        *self.engine.borrow_mut() = Some((kind, engine));
        Ok(())
    }

    /// Install the engine for `kind` on this field so every fork taken from it carries the
    /// engine along instead of replaying the groups; the cache calls this once per hydration.
    pub(crate) fn materialize(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        self.materialized(kind).map(drop)
    }

    /// A copy of this field's engine alone, for comparing against after a change whose update is
    /// not known ahead of admitting it. The groups and frames behind it are not what a change is
    /// derived from, and copying them is what made a keystroke's commit grow with the document.
    pub(crate) fn engine_snapshot(&self, kind: MergeFieldKind) -> Result<Engine, StorageError> {
        self.with_materialized_engine(kind, |engine| Ok(engine.clone()))
    }

    /// What deriving the change of admitting `update` reads of this field, kept before it is
    /// admitted: the containers the update touches, not the field.
    pub(crate) fn change_baseline(
        &self,
        kind: MergeFieldKind,
        update: &[u8],
    ) -> Result<merge::engine::ChangeBaseline, StorageError> {
        let groups = super::change::update_groups(update)?;
        self.with_materialized_engine(kind, |engine| Ok(engine.change_baseline(&groups)))
    }

    pub(crate) fn with_materialized_engine<T>(
        &self,
        kind: MergeFieldKind,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let engine = self.materialized(kind)?;
        read(&engine)
    }

    pub(crate) fn validate_group(
        &self,
        kind: MergeFieldKind,
        frame: &[u8],
    ) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
        })?;
        self.validate_epoch(&group)?;
        if self.held_frame_matches(&group.id, frame)? {
            return Ok(());
        }
        if self.groups.is_empty() {
            let mut candidate = Engine::new(&group.epoch, &[root_container(kind)])
                .map_err(|error| engine_error(&error))?;
            return candidate
                .deliver(&group)
                .map_err(|error| engine_error(&error));
        }
        self.with_materialized_engine(kind, |engine| {
            let mut candidate = engine.clone();
            candidate
                .deliver(&group)
                .map_err(|error| engine_error(&error))?;
            Ok(())
        })
    }

    /// Admit an update authored elsewhere, as a field of `kind`. The root check runs before any
    /// frame is admitted; a refused frame leaves this field half-extended, so a caller that may
    /// keep the field on failure admits a fork.
    pub(crate) fn admit_update(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let root = root_container(kind).kind;
        for frame in crate::field::update_frames(bytes)? {
            let group = decode_group(frame).map_err(|error| {
                StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
            })?;
            if group.operations.iter().any(|operation| {
                operation.container_id() == Some(ROOT) && operation.target_kind() != Some(root)
            }) {
                return Err(StorageError::Unsatisfiable(
                    "CRDT update root does not match the field kind".to_owned(),
                ));
            }
        }
        self.admit(bytes)?;
        self.materialize(kind)
    }

    /// Everything this field holds, as one comparable value.
    ///
    /// A field's whole state rather than one container's reading, so two fields can be compared
    /// without first agreeing on which kind to read them as. Derived from the groups like every
    /// other observation: there is no stored snapshot that could answer differently.
    pub fn deep_value(&self) -> crate::types::MergeProjectedValue {
        if self.groups.is_empty() {
            return crate::types::MergeProjectedValue::from_json(JsonValue::Null);
        }
        crate::types::MergeProjectedValue::from_json(
            self.observation(MergeFieldKind::Doc)
                .unwrap_or(JsonValue::Null),
        )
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
        let Ok(observed) = self.observation(MergeFieldKind::Text) else {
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
    /// empty value is what the field holds, not a stand-in for what it does not. A `doc` field's
    /// nested containers sit beside the root in the observation, so the whole table is handed to
    /// the projection rather than the root's entry alone.
    pub fn value(
        &self,
        kind: MergeFieldKind,
    ) -> Result<crate::types::MergeProjectedValue, StorageError> {
        self.value_json(kind)
            .map(crate::types::MergeProjectedValue::from_json)
    }

    pub(crate) fn value_json(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        if self.groups.is_empty() {
            return Ok(empty_value(kind));
        }
        let observed = self.observation(kind)?;
        if observed.get(ROOT).is_none() {
            return Ok(empty_value(kind));
        }
        let projected = project_container(&observed, ROOT);
        super::project::drop_json_iteratively(observed);
        projected
    }
}

#[derive(Clone)]
pub(crate) struct AuthorHistory {
    kinds: BTreeMap<String, ContainerKind>,
    sequences: BTreeMap<String, Vec<String>>,
    scalars: BTreeMap<String, Vec<merge::RawScalar>>,
    tree_nodes: BTreeMap<String, BTreeSet<String>>,
    tree_orders: BTreeMap<(String, Option<String>), Vec<String>>,
}

impl AuthorHistory {
    fn from_groups(groups: &[Group]) -> Self {
        let mut history = Self {
            kinds: BTreeMap::new(),
            sequences: BTreeMap::new(),
            scalars: BTreeMap::new(),
            tree_nodes: BTreeMap::new(),
            tree_orders: BTreeMap::new(),
        };
        for group in groups {
            for operation in &group.operations {
                history.record(operation);
            }
        }
        history
    }

    fn record(&mut self, operation: &ProtocolOperation) {
        match operation {
            ProtocolOperation::ContainerCreate { id, kind, .. } => {
                self.kinds.insert(id.clone(), *kind);
            }
            ProtocolOperation::SequenceInsert {
                container_id,
                element_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::SequenceMove {
                container_id,
                element_id,
                after_position_id,
                ..
            } => historical_place(
                self.sequences.entry(container_id.clone()).or_default(),
                element_id,
                after_position_id.as_deref(),
            ),
            ProtocolOperation::TextInsert {
                id,
                container_id,
                after_scalar_id,
                text,
            } => {
                let Some(operation) = merge::raw_position(id) else {
                    return;
                };
                let entry = self.scalars.entry(container_id.clone()).or_default();
                let index = after_scalar_id
                    .as_deref()
                    .and_then(merge::raw_scalar)
                    .and_then(|anchor| entry.iter().position(|scalar| *scalar == anchor))
                    .map_or(0, |index| index + 1);
                let inserted = text
                    .chars()
                    .enumerate()
                    .filter_map(|(offset, _)| merge::raw_scalar_at(&operation, offset));
                entry.splice(index..index, inserted);
            }
            ProtocolOperation::TreeInsert {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            }
            | ProtocolOperation::TreeMove {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                self.tree_nodes
                    .entry(container_id.clone())
                    .or_default()
                    .insert(node_id.clone());
                for ((candidate_container, _), order) in &mut self.tree_orders {
                    if candidate_container == container_id {
                        order.retain(|candidate| candidate != node_id);
                    }
                }
                historical_place(
                    self.tree_orders
                        .entry((container_id.clone(), parent_node_id.clone()))
                        .or_default(),
                    node_id,
                    after_position_id.as_deref(),
                );
                self.tree_orders
                    .entry((container_id.clone(), Some(node_id.clone())))
                    .or_default();
            }
            _ => {}
        }
    }

    fn write_into(self, containers: &mut JsonMap<String, JsonValue>) {
        for (container, kind) in self.kinds {
            containers
                .entry(container)
                .or_insert_with(|| author_container(kind));
        }
        for (container, elements) in self.sequences {
            if let Some(value) = containers.get_mut(&container) {
                value["elements"] =
                    JsonValue::Array(elements.into_iter().map(|id| json!({ "id": id })).collect());
            }
        }
        for (container, scalars) in self.scalars {
            if let Some(value) = containers.get_mut(&container) {
                value["scalars"] = JsonValue::Array(
                    scalars
                        .iter()
                        .filter_map(merge::scalar_text)
                        .map(JsonValue::String)
                        .collect(),
                );
            }
        }
        for (container, nodes) in self.tree_nodes {
            if let Some(value) = containers.get_mut(&container) {
                value["roots"] = JsonValue::Array(historical_tree(
                    &container,
                    None,
                    &nodes,
                    &self.tree_orders,
                    &mut BTreeSet::new(),
                ));
            }
        }
    }
}

impl merge::AuthorSource for AuthorHistory {
    fn container_kind(&self, container: &str) -> Option<ContainerKind> {
        self.kinds.get(container).copied()
    }

    fn scalars(&self, container: &str) -> Option<Vec<merge::RawScalar>> {
        self.scalars.get(container).cloned()
    }

    fn sequence(&self, container: &str) -> Option<Vec<merge::RawPosition>> {
        let elements = self.sequences.get(container)?;
        Some(
            elements
                .iter()
                .filter_map(|element| merge::raw_position(element))
                .collect(),
        )
    }

    fn tree(&self, container: &str) -> Option<merge::AuthorTree> {
        let nodes = self.tree_nodes.get(container)?;
        let children = self
            .tree_orders
            .iter()
            .filter(|((candidate, _), _)| candidate == container)
            .map(|((_, parent), order)| {
                (
                    parent.as_deref().and_then(merge::raw_position),
                    order
                        .iter()
                        .filter_map(|node| merge::raw_position(node))
                        .collect(),
                )
            })
            .collect();
        Some(merge::AuthorTree {
            nodes: nodes
                .iter()
                .filter_map(|node| merge::raw_position(node))
                .collect(),
            children,
        })
    }
}

fn historical_place(order: &mut Vec<String>, id: &str, after: Option<&str>) {
    order.retain(|candidate| candidate != id);
    let index = after
        .and_then(|anchor| order.iter().position(|candidate| candidate == anchor))
        .map_or(0, |index| index + 1);
    order.insert(index, id.to_owned());
}

fn historical_tree(
    container: &str,
    parent: Option<&str>,
    nodes: &BTreeSet<String>,
    orders: &BTreeMap<(String, Option<String>), Vec<String>>,
    seen: &mut BTreeSet<String>,
) -> Vec<JsonValue> {
    let mut entries = orders
        .get(&(container.to_owned(), parent.map(str::to_owned)))
        .into_iter()
        .flatten()
        .filter(|node| nodes.contains(*node))
        .filter_map(|node| {
            if !seen.insert(node.clone()) {
                return None;
            }
            let children = historical_tree(container, Some(node), nodes, orders, seen);
            Some(json!({ "id": node, "children": children }))
        })
        .collect::<Vec<_>>();
    if parent.is_none() {
        for node in nodes {
            if seen.insert(node.clone()) {
                let children = historical_tree(container, Some(node), nodes, orders, seen);
                entries.push(json!({ "id": node, "children": children }));
            }
        }
    }
    entries
}

fn author_container(kind: ContainerKind) -> JsonValue {
    match kind {
        ContainerKind::Register => json!({ "kind": "register", "value": null }),
        ContainerKind::Count => json!({ "kind": "count", "value": "0" }),
        ContainerKind::Set => json!({ "kind": "set", "values": [] }),
        ContainerKind::Map => json!({ "kind": "map", "entries": [] }),
        ContainerKind::Sequence => json!({ "kind": "sequence", "elements": [] }),
        ContainerKind::Text => json!({ "kind": "text", "scalars": [] }),
        ContainerKind::Tree => json!({ "kind": "tree", "roots": [] }),
    }
}

fn root_container(kind: MergeFieldKind) -> merge::protocol::Container {
    use merge::protocol::{Container, ContainerKind};
    Container {
        id: ROOT.to_owned(),
        kind: match kind {
            MergeFieldKind::Text => ContainerKind::Text,
            MergeFieldKind::Count => ContainerKind::Count,
            MergeFieldKind::Set => ContainerKind::Set,
            MergeFieldKind::Doc => ContainerKind::Map,
        },
    }
}

fn engine_error(error: &merge::EngineError) -> StorageError {
    StorageError::Unsatisfiable(format!("CRDT field does not merge: {error:?}"))
}

/// The value a field of each kind reads as while it holds nothing.
pub(crate) fn empty_value(kind: MergeFieldKind) -> JsonValue {
    match kind {
        MergeFieldKind::Text => JsonValue::String(String::new()),
        MergeFieldKind::Count => json!(0),
        MergeFieldKind::Set => JsonValue::Array(Vec::new()),
        MergeFieldKind::Doc => JsonValue::Object(JsonMap::new()),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

pub(crate) fn actor_id_bytes(actor_id: &str) -> Option<[u8; 16]> {
    if actor_id.len() != 32
        || !actor_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    let actor = decode_hex16(actor_id)?;
    (actor != [0; 16]).then_some(actor)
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

#[cfg(test)]
mod tests {
    use super::{actor_id_bytes, MergeField};
    use crate::types::MergeFieldKind;
    use merge::{encode_group, AuthoredOperation, GroupHeader};

    fn group(header: &GroupHeader, text: &str) -> Vec<u8> {
        encode_group(
            header,
            &[AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: text.to_owned(),
            }],
        )
        .expect("encode group")
    }

    #[test]
    fn actor_id_requires_nonzero_lowercase_hex() {
        assert!(actor_id_bytes("00000000000000000000000000000001").is_some());
        for actor_id in [
            "7",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "00000000000000000000000000000000",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa0",
        ] {
            assert!(actor_id_bytes(actor_id).is_none(), "{actor_id}");
        }
    }

    #[test]
    fn mixed_epoch_checkpoint_is_rejected_without_admitting_its_prefix() {
        let operation = AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "x".to_owned(),
        };
        let mut first = MergeField::default();
        first
            .author(
                MergeFieldKind::Text,
                [1; 16],
                7,
                std::slice::from_ref(&operation),
            )
            .expect("author first frame");
        let mut foreign = MergeField::default();
        foreign
            .author(MergeFieldKind::Text, [2; 16], 8, &[operation])
            .expect("author foreign frame");
        let mut checkpoint = first.checkpoint_bytes();
        checkpoint.extend(foreign.checkpoint_bytes());

        let mut target = MergeField::default();
        assert!(target.admit_checkpoint(&checkpoint).is_err());
        assert!(target.is_empty());
    }

    #[test]
    fn first_nonzero_epoch_group_validates_after_an_empty_read() {
        let operation = AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "x".to_owned(),
        };
        let mut source = MergeField::default();
        let frame = source
            .author(MergeFieldKind::Text, [1; 16], 7, &[operation])
            .expect("author source frame");

        let mut target = MergeField::default();
        target
            .observation(MergeFieldKind::Text)
            .expect("materialize empty field");
        target
            .validate_group(MergeFieldKind::Text, &frame)
            .expect("validate first frame");
        target.admit(&frame).expect("admit first frame");
        assert_eq!(
            target
                .value(MergeFieldKind::Text)
                .expect("read first frame"),
            serde_json::json!("x")
        );
    }

    #[test]
    fn conflicting_group_id_after_checkpoint_is_rejected() {
        let header = GroupHeader {
            actor: [1; 16],
            counter: 0,
            epoch: 7,
            context_root: merge::engine::empty_context_root(7),
            context: Vec::new(),
        };
        let first = group(&header, "x");
        let conflicting = group(&header, "y");
        let mut source = MergeField::default();
        source.admit(&first).expect("admit first frame");

        let mut target = MergeField::default();
        target
            .admit_checkpoint(&source.checkpoint_bytes())
            .expect("hydrate checkpoint");
        target
            .validate_group(MergeFieldKind::Text, &conflicting)
            .expect_err("reject conflicting group validation");
        target
            .admit(&conflicting)
            .expect_err("reject conflicting group admission");
        assert_eq!(
            target.value(MergeFieldKind::Text).expect("read held group"),
            serde_json::json!("x")
        );
    }

    #[test]
    fn conflicting_group_id_checkpoint_is_rejected_without_admitting_its_prefix() {
        let header = GroupHeader {
            actor: [1; 16],
            counter: 0,
            epoch: 7,
            context_root: merge::engine::empty_context_root(7),
            context: Vec::new(),
        };
        let first = group(&header, "x");
        let conflicting = group(&header, "y");
        let mut checkpoint = Vec::new();
        for frame in [&first, &conflicting] {
            checkpoint.extend_from_slice(
                &u32::try_from(frame.len())
                    .expect("frame length")
                    .to_be_bytes(),
            );
            checkpoint.extend_from_slice(frame);
        }

        let mut target = MergeField::default();
        target
            .admit_checkpoint(&checkpoint)
            .expect_err("reject conflicting checkpoint");
        assert!(target.is_empty());
    }

    #[test]
    fn root_kind_validation_rejects_a_wrong_root_replay() {
        let frame = group(
            &GroupHeader {
                actor: [1; 16],
                counter: 0,
                epoch: 7,
                context_root: merge::engine::empty_context_root(7),
                context: Vec::new(),
            },
            "x",
        );
        let mut field = MergeField::default();
        field
            .admit(&frame)
            .expect("admit text-root frame without field validation");

        field
            .admit_update(MergeFieldKind::Doc, &frame)
            .expect_err("reject wrong-root replay");
        field
            .admit_update(MergeFieldKind::Text, &frame)
            .expect("keep valid exact replay idempotent");
        assert_eq!(
            field
                .value(MergeFieldKind::Text)
                .expect("read retained frame"),
            serde_json::json!("x")
        );
    }
}
