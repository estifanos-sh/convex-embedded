//! A CRDT field's local state, merged by the merge engine.
//!
//! A field retains canonical group frames and incrementally materializes the merge engine that
//! reads them. The frames remain authoritative, so identical groups converge regardless of their
//! arrival order.
//!
//! Effect payloads are canonical group frames. A checkpoint is those frames concatenated with
//! their own lengths, so a checkpoint is exactly the groups it folds rather than a second encoding
//! that could disagree with them.

use merge::hash::{HashMap, HashSet};
use std::cell::{Cell, Ref, RefCell};
use std::fmt::Write as _;
use std::sync::Arc;

use imbl::{
    HashMap as PersistentMap, HashSet as PersistentSet, OrdMap as PersistentOrdMap,
    Vector as PersistentVector,
};

use merge::{
    decode_group, encode_group,
    protocol::{Group, Operation as ProtocolOperation},
    AuthoredOperation, Engine, GroupHeader, Refusal,
};
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::error::StorageError;
use crate::field::materialized::Materialized;
use crate::field::project::project_container;
#[cfg(feature = "testkit")]
use crate::field::project::{project, InertReason};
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

/// A field's inert operations, each with why, in identity order.
#[cfg(feature = "testkit")]
pub(crate) type InertList = Arc<[([u8; 26], InertReason)]>;

#[derive(Clone)]
pub(crate) struct MergeField {
    groups: PersistentVector<Arc<Group>>,
    /// The index in `groups` of each held group, so a repeated frame is recognized without a
    /// scan of everything held.
    delivered: PersistentMap<String, usize>,
    /// The exact frames the groups were decoded from.
    ///
    /// Kept rather than re-encoded on demand, because a decoded group has already lost the one
    /// thing a checkpoint must preserve: the bytes a peer signed and hashed. Re-encoding would
    /// produce something that merges the same and hashes differently, which is the shape of a
    /// checkpoint nobody can verify.
    frames: PersistentVector<Arc<[u8]>>,
    /// The engine is keyed by root kind so map and text reads cannot share incompatible state.
    engine: RefCell<Option<(MergeFieldKind, Materialized)>>,
    /// What an author sees of this field: every container and the order of everything ever
    /// placed in it, kept beside the groups and extended as they arrive. Built on first use, so a
    /// field nobody writes to never pays for it; shared with an open author, so a group arriving
    /// while it works copies rather than moves under it.
    history: RefCell<Option<Arc<merge::AuthorHistory>>>,
    /// The counters held per actor, sorted, kept as groups arrive so the frontier is read off
    /// them rather than off every group; `None` once a counter is not numeric.
    counters: Option<PersistentOrdMap<String, PersistentVector<u64>>>,
    /// Groups no engine has verified, by index: admitted while none was materialized, or
    /// withheld by the one that was. A rebuild verifies these and trusts the rest — every other
    /// group was either applied live or hydrated from frames this replica or the deployment
    /// verified.
    unverified: RefCell<PersistentSet<usize>>,
    /// The manifest version whose paged text projection this field's engine last recorded; the
    /// engine's changes since then are all a projection update rewrites.
    projected: Cell<Option<i64>>,
    /// The field's canonical lineage key: every group it holds or authors names it, and a frame
    /// naming another is `foreignField`. The all-zero key of an unscoped field matches no field's.
    lineage: [u8; 32],
    /// The state image this field was installed from, when it was: every group in `groups`
    /// follows its cut.
    base: Option<Arc<Base>>,
}

/// The state image a field stands on, and what it reads off it.
#[derive(Clone, Debug)]
struct Base {
    /// The image as it was installed, as `merge::image` spells it.
    image: Vec<u8>,
    /// What was learned beside it since: facts, the contexts they stand on, and their nodes.
    facts: Vec<merge::image::Fact>,
    contexts: Vec<([u8; 32], Vec<u8>)>,
    nodes: Vec<Vec<u8>>,
    epoch: String,
    /// Its groups, each operation it does not carry elided: what an author reads of the cut.
    groups: Vec<Arc<Group>>,
    /// Each actor's counter at the cut: every group of that actor through it is placed.
    through: std::collections::BTreeMap<String, u64>,
}

impl Base {
    fn decode(bytes: Vec<u8>) -> Result<Self, StorageError> {
        let image = merge::image::Image::decode(&bytes).map_err(|error| codec(&error))?;
        let epoch = image.epoch.to_string();
        let groups = image
            .groups
            .into_iter()
            .map(|kept| Arc::new(kept.group))
            .collect();
        let through = image
            .clock
            .iter()
            .map(|fact| (hex(&fact.actor), fact.counter))
            .collect();
        Ok(Self {
            image: bytes,
            facts: Vec::new(),
            contexts: Vec::new(),
            nodes: Vec::new(),
            epoch,
            groups,
            through,
        })
    }

    fn contexts(&self) -> Vec<([u8; 32], &[u8])> {
        self.contexts
            .iter()
            .map(|(root, summary)| (*root, summary.as_slice()))
            .collect()
    }

    fn nodes(&self) -> Vec<&[u8]> {
        self.nodes.iter().map(Vec::as_slice).collect()
    }

    /// The image with what was learned beside it.
    fn bytes(&self) -> Result<Vec<u8>, StorageError> {
        if self.facts.is_empty() && self.contexts.is_empty() {
            return Ok(self.image.clone());
        }
        Ok(merge::image::Image::decode(&self.image)
            .map_err(|error| codec(&error))?
            .with_learned(&self.facts, &self.contexts(), &self.nodes()))
    }

    /// An engine of `kind` standing on this image and what was learned beside it.
    fn engine(&self, kind: MergeFieldKind) -> Result<Engine, StorageError> {
        let mut engine = Engine::install(&[root_container(kind)], &self.image)
            .map_err(StorageError::Inadmissible)?;
        engine
            .learn(&self.facts, &self.contexts(), &self.nodes())
            .map_err(StorageError::Inadmissible)?;
        Ok(engine)
    }

    /// Keep what was learned beside the image, each fact, context and node once.
    fn keep(
        &mut self,
        facts: &[merge::image::Fact],
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) {
        for fact in facts {
            if !self.facts.contains(fact) {
                self.facts.push(*fact);
            }
        }
        for (root, summary) in contexts {
            if !self.contexts.iter().any(|(held, _)| held == root) {
                self.contexts.push((*root, summary.to_vec()));
            }
        }
        let held: std::collections::HashSet<Vec<u8>> = self.nodes.iter().cloned().collect();
        for node in nodes {
            if !held.contains(*node) {
                self.nodes.push(node.to_vec());
            }
        }
    }

    /// Whether the group `actor:counter` lies below the cut.
    fn covers(&self, id: &str) -> bool {
        id.split_once(':').is_some_and(|(actor, counter)| {
            counter
                .parse::<u64>()
                .is_ok_and(|counter| self.through.get(actor).is_some_and(|at| counter <= *at))
        })
    }
}

/// The leading byte of a field held as a state image and the frames placed since: `0x04 ‖ vu32 ‖
/// image ‖ checkpoint`. A device's own spelling, never sent: a frame checkpoint opens with a
/// frame's four-byte length, which no frame this field admits starts with.
const BASED: u8 = 0x04;

/// A field's stored bytes split into the image it stands on and the frames since.
type Based<'a> = (&'a [u8], &'a [u8]);

impl Default for MergeField {
    fn default() -> Self {
        Self {
            groups: PersistentVector::new(),
            delivered: PersistentMap::new(),
            frames: PersistentVector::new(),
            engine: RefCell::new(None),
            history: RefCell::new(None),
            counters: Some(PersistentOrdMap::new()),
            unverified: RefCell::new(PersistentSet::new()),
            projected: Cell::new(None),
            lineage: [0; 32],
            base: None,
        }
    }
}

impl std::fmt::Debug for MergeField {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MergeField")
            .field("groups", &self.groups)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

impl MergeField {
    /// Every held structure is persistent, so a fork shares them all and each side's writes
    /// path-copy: a speculative edit costs the edit, never the history held.
    #[must_use]
    pub(crate) fn fork(&self) -> Self {
        self.clone()
    }

    /// This field scoped to its canonical lineage key.
    #[must_use]
    pub(crate) fn scoped(mut self, lineage: [u8; 32]) -> Self {
        self.lineage = lineage;
        self
    }

    /// The canonical lineage key this field is scoped to.
    pub(crate) const fn lineage(&self) -> [u8; 32] {
        self.lineage
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.base.is_none()
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Whether this field already holds `frame`'s group with these exact bytes; a repeat of a
    /// held group is a delivery to skip, not a change.
    pub(crate) fn holds(&self, frame: &[u8]) -> Result<bool, StorageError> {
        let Ok(group) = decode_group(frame) else {
            return Ok(false);
        };
        self.held_frame_matches(&group.id, frame)
    }

    /// Admit one update — a frame, or a container of them — into this field as `kind`.
    ///
    /// A repeat of a group already held is dropped rather than applied twice — the same group
    /// delivered twice is one contribution, and counting it twice is exactly the defect an
    /// idempotent merge exists to prevent.
    pub(crate) fn admit(&mut self, kind: MergeFieldKind, bytes: &[u8]) -> Result<(), StorageError> {
        self.admit_update(kind, bytes, false)
    }

    /// Admit one frame of an update whose `later` frames follow it, so a group naming one of them
    /// is judged as the cycle it is.
    pub(crate) fn admit_among(
        &mut self,
        kind: MergeFieldKind,
        frame: &[u8],
        later: merge::engine::Later<'_>,
    ) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| codec(&error))?;
        self.admit_frame(kind, &group, frame, false, later)
    }

    /// Admit frames this replica already held — a hydration from its own store — whose context
    /// roots were verified when they were first admitted. Never bytes from elsewhere: hydration
    /// hashes nothing, so its cost does not grow with the history it replays.
    pub(crate) fn admit_hydrated(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        if let Some((image, frames)) = Self::based(bytes)? {
            self.install_image(kind, image)?;
            return self.admit_since(kind, frames, true);
        }
        self.admit_update(kind, bytes, true)
    }

    /// The frames a field standing on an image held since, each its own delivery: they are held
    /// in the order they arrived, which places a frame before a group its witness names whenever
    /// it was withheld for it.
    fn admit_since(
        &mut self,
        kind: MergeFieldKind,
        frames: &[u8],
        trusted: bool,
    ) -> Result<(), StorageError> {
        let checkpoint = merge::checkpoint::Checkpoint::decode(frames)
            .map_err(|error| StorageError::Unsatisfiable(format!("CRDT {error}")))?;
        for frame in checkpoint.frames() {
            self.admit_update(kind, frame, trusted)?;
        }
        Ok(())
    }

    fn established_epoch(&self) -> Option<&str> {
        self.base
            .as_deref()
            .map(|base| base.epoch.as_str())
            .or_else(|| self.groups.front().map(|group| group.epoch.as_str()))
    }

    fn validate_epoch(&self, group: &Group) -> Result<(), StorageError> {
        if let Some(epoch) = self.established_epoch() {
            if group.epoch != epoch {
                return Err(StorageError::Inadmissible(Refusal::ForeignEpoch));
            }
        }
        Ok(())
    }

    fn held_frame_matches(&self, id: &str, frame: &[u8]) -> Result<bool, StorageError> {
        // A group below the image's cut is placed; its bytes are not held to compare.
        if self.base.as_deref().is_some_and(|base| base.covers(id)) {
            return Ok(true);
        }
        let Some(&index) = self.delivered.get(id) else {
            return Ok(false);
        };
        // One group may arrive described against different bases: identity is the canonical
        // bytes, never the witness.
        if self.frames.get(index).is_some_and(|held| {
            held.as_ref() == frame
                || matches!(
                    (merge::canonical_bytes(held), merge::canonical_bytes(frame)),
                    (Ok(held), Ok(frame)) if held == frame
                )
        }) {
            return Ok(true);
        }
        Err(StorageError::Inadmissible(Refusal::DuplicateIdentity))
    }

    pub(crate) fn authoring_epoch(&self, fallback: u64) -> Result<u64, StorageError> {
        self.established_epoch().map_or(Ok(fallback), |epoch| {
            epoch.parse::<u64>().map_err(|_| {
                StorageError::Unsatisfiable("CRDT field wire epoch is invalid".to_owned())
            })
        })
    }

    /// One update, all of it or none: a later frame refused leaves no earlier frame of the same
    /// update held.
    fn admit_update(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
        trusted: bool,
    ) -> Result<(), StorageError> {
        let update = merge::Update::decode(bytes).map_err(|error| codec(&error))?;
        let frames = update.frames();
        let groups = frames
            .iter()
            .map(|frame| decode_group(frame).map_err(|error| codec(&error)))
            .collect::<Result<Vec<_>, _>>()?;
        if groups.windows(2).any(|pair| pair[0].epoch != pair[1].epoch) {
            return Err(StorageError::Inadmissible(Refusal::ForeignEpoch));
        }
        if let [group] = groups.as_slice() {
            return self.admit_frame(
                kind,
                group,
                frames[0],
                trusted,
                merge::engine::Later::default(),
            );
        }
        let held = self.groups.len();
        if held > 0 || self.base.is_some() {
            self.materialized(kind)?;
        }
        let engine = self
            .engine
            .borrow()
            .as_ref()
            .map(|(_, engine)| engine.clone());
        let positions: HashMap<String, usize> = groups
            .iter()
            .enumerate()
            .map(|(at, group)| (group.id.clone(), at))
            .collect();
        for (at, group) in groups.iter().enumerate() {
            let later = merge::engine::Later::new(&positions, at);
            if let Err(error) = self.admit_frame(kind, group, frames[at], trusted, later) {
                self.truncate(held);
                if let Some(engine) = engine {
                    *self.engine.borrow_mut() = Some((kind, engine));
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Forget every group held at or after `held`, as a refused update leaves the field.
    fn truncate(&mut self, held: usize) {
        for group in self.groups.split_off(held) {
            self.delivered.remove(&group.id);
            if let (Some(counters), Ok(counter)) =
                (&mut self.counters, group.counter.parse::<u64>())
            {
                if let Some(held) = counters.get_mut(&group.actor_id) {
                    held.retain(|at| *at != counter);
                }
            }
        }
        self.frames.truncate(held);
        self.unverified.get_mut().retain(|at| *at < held);
        *self.history.get_mut() = None;
    }

    fn admit_frame(
        &mut self,
        kind: MergeFieldKind,
        group: &Group,
        frame: &[u8],
        trusted: bool,
        later: merge::engine::Later<'_>,
    ) -> Result<(), StorageError> {
        self.validate_epoch(group)?;
        if group.lineage != self.lineage {
            return Err(StorageError::Inadmissible(Refusal::ForeignField));
        }
        if self.held_frame_matches(&group.id, frame)? {
            return Ok(());
        }
        if self.is_empty() {
            let engine = Engine::new(&group.epoch, &[root_container(kind)])
                .map_err(|error| engine_error(&error))?
                .scoped(self.lineage);
            *self.engine.get_mut() = Some((kind, Materialized::new(engine)));
        } else {
            self.materialized(kind)?;
        }
        let verified = {
            let mut slot = self.engine.borrow_mut();
            let Some((_, engine)) = slot.as_mut() else {
                return Err(StorageError::Unsatisfiable(
                    "merge field engine is not installed".to_owned(),
                ));
            };
            engine.deliver_in(group, trusted, later);
            if let Some(refusal) = engine.refusal(&group.id) {
                return Err(StorageError::Inadmissible(refusal));
            }
            trusted || engine.applied(&group.id)
        };
        if !verified {
            self.unverified.get_mut().insert(self.groups.len());
        }
        if let Some(history) = self.history.get_mut().as_mut() {
            let history = Arc::make_mut(history);
            for operation in &group.operations {
                history.record(operation);
            }
        }
        self.delivered.insert(group.id.clone(), self.groups.len());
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
        self.groups.push_back(Arc::new(group.clone()));
        self.frames.push_back(Arc::from(frame));
        Ok(())
    }

    /// This field as an author reads it, container by container.
    pub(crate) fn author_source(&self) -> Arc<merge::AuthorHistory> {
        let mut slot = self.history.borrow_mut();
        Arc::clone(slot.get_or_insert_with(|| {
            Arc::new(merge::AuthorHistory::from_groups(
                self.base
                    .iter()
                    .flat_map(|base| base.groups.iter())
                    .chain(self.groups.iter())
                    .map(AsRef::as_ref),
            ))
        }))
    }

    /// The next counter for one actor: one past the greatest this field has seen it use.
    ///
    /// Derived from the groups rather than stored, because the groups are what a peer can check. A
    /// counter kept beside them could disagree with them after a crash, and the disagreement would
    /// only show when two groups claimed one identity.
    fn next_counter(&self, actor: &str) -> u64 {
        let greatest = match &self.counters {
            Some(counters) => counters.get(actor).and_then(|held| held.last().copied()),
            None => self
                .groups
                .iter()
                .filter(|group| group.actor_id == actor)
                .filter_map(|group| group.counter.parse::<u64>().ok())
                .max(),
        };
        let base = self
            .base
            .as_deref()
            .and_then(|base| base.through.get(actor).copied());
        greatest
            .max(base)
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
        actor: &[u8; 16],
    ) -> Result<([u8; 32], merge::witness::Witness), StorageError> {
        if self.is_empty() {
            return Ok((
                merge::engine::empty_context_root(epoch, &self.lineage),
                merge::witness::Witness::empty(),
            ));
        }
        self.materialized(kind)?;
        let engine = self.engine.borrow();
        let (_, engine) = engine.as_ref().ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT field has no engine to author against".to_owned())
        })?;
        match (engine.context_root(), engine.context_witness(actor)) {
            (Some(root), Some(witness)) => Ok((root, witness)),
            _ => Err(StorageError::Unsatisfiable(
                "CRDT field holds a group its clock cannot represent".to_owned(),
            )),
        }
    }

    /// Author one group into this field and return its canonical bytes.
    pub(crate) fn author(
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
        let (context_root, witness) = self.author_context(kind, epoch, &actor)?;
        let header = GroupHeader {
            lineage: self.lineage,
            actor,
            counter,
            epoch,
            // The author's view crosses the wire as the clock it held, described against a base
            // the receiver holds: delivery order is a property of one transport, and a receiver
            // replaying the same groups in another order has to reach the same text.
            context_root,
            witness,
        };
        let frame = encode_group(&header, operations).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group cannot be authored: {error:?}"))
        })?;
        self.validate_group(kind, &frame)?;
        self.admit(kind, &frame)?;
        Ok(frame)
    }

    /// Author a mutation's plan into this field as one group and return its canonical bytes: the
    /// group the field's writer `actor` authors at `counter`, or at its next counter here.
    pub(crate) fn author_plan(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        counter: Option<u64>,
        epoch: u64,
        plan: crate::field::MergeAuthorPlan,
    ) -> Result<Vec<u8>, StorageError> {
        let epoch = self.authoring_epoch(epoch)?;
        let (context_root, witness) = self.author_context(kind, epoch, &actor)?;
        let counter = counter.unwrap_or_else(|| self.next_counter(&hex(&actor)));
        let scope = merge::checkpoint::CausalScope {
            lineage_key: self.lineage,
            epoch,
        };
        let author = merge::Author::new(
            GroupHeader {
                lineage: self.lineage,
                actor,
                counter,
                epoch,
                context_root,
                witness,
            },
            kind.root(),
            self.author_source(),
        )
        .map_err(StorageError::from)?;
        let mut draft = crate::field::MergeFieldDraft::new(
            scope,
            crate::store::MergeGroupDraft::unbound(author),
        );
        draft.execute_plan(plan)?;
        let (_, inner) = draft.into_parts();
        let frame = inner
            .author
            .finish()
            .map_err(StorageError::from)?
            .frame()
            .to_vec();
        self.validate_group(kind, &frame)?;
        self.admit(kind, &frame)?;
        Ok(frame)
    }

    /// What this field has applied, as a comparable byte string.
    ///
    /// Per actor, the contiguous runs of counters held, so two replicas holding the same groups
    /// produce the same frontier whatever order they arrived in. Arrival order is not a property of
    /// the state, and a frontier that depended on it would make identical replicas look divergent.
    ///
    /// Runs preserve gaps that a highest-counter-per-actor vector would hide.
    pub(crate) fn frontier(&self) -> Vec<u8> {
        self.frontier_without(&merge::hash::HashSet::default())
    }

    /// The frontier over every held group except `excluded` — the accepted frontier, when the
    /// excluded groups are the ones still pending hosted acceptance.
    pub(crate) fn frontier_without(&self, excluded: &merge::hash::HashSet<String>) -> Vec<u8> {
        let Some(held) = &self.counters else {
            return self.frontier_by_id(excluded);
        };
        let mut out = Vec::new();
        let empty = PersistentVector::new();
        let through = self
            .base
            .as_deref()
            .map_or_else(Default::default, |base| base.through.clone());
        let actors: std::collections::BTreeSet<&String> =
            held.keys().chain(through.keys()).collect();
        for actor in actors {
            let counters = held.get(actor).unwrap_or(&empty);
            let mut pairs: Vec<(u64, u64)> = Vec::new();
            // A group below the image's cut is held, and none of its actor's is excluded: they
            // were placed before anything this replica still waits on.
            if let Some(&last) = through.get(actor) {
                pairs.push((0, last));
            }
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
    fn frontier_by_id(&self, excluded: &merge::hash::HashSet<String>) -> Vec<u8> {
        let mut ids: Vec<&str> = self
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .filter(|id| !excluded.contains(*id))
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
    pub(crate) fn frame_bytes(&self) -> usize {
        self.frames.iter().map(|frame| frame.len()).sum::<usize>()
            + self.base.as_deref().map_or(0, |base| {
                base.image.len() + base.nodes.iter().map(Vec::len).sum::<usize>()
            })
    }

    /// Every group this field holds, as one self-describing byte string: its frames, or the image
    /// it stands on and the frames since.
    pub(crate) fn checkpoint_bytes(&self) -> Result<Vec<u8>, StorageError> {
        let frames =
            merge::checkpoint::Checkpoint::new(self.frames.iter().map(AsRef::as_ref).collect())
                .encode();
        let Some(base) = self.base.as_deref() else {
            return Ok(frames);
        };
        let image = base.bytes()?;
        let mut out = vec![BASED];
        merge::bytes::write_varint(u64::try_from(image.len()).unwrap_or(u64::MAX), &mut out);
        out.extend_from_slice(&image);
        out.extend_from_slice(&frames);
        Ok(out)
    }

    /// Stand an empty field on a state image: its groups placed at the cut it names, its clock
    /// that cut. The deployment's fold placed every group it carries, so none is judged again.
    pub(crate) fn install_image(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        if !self.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "a state image installs only into an empty field".to_owned(),
            ));
        }
        let base = Base::decode(bytes.to_vec())?;
        let engine = base.engine(kind)?;
        if engine.lineage() != self.lineage {
            return Err(StorageError::Inadmissible(Refusal::ForeignField));
        }
        self.base = Some(Arc::new(base));
        *self.engine.get_mut() = Some((kind, Materialized::new(engine)));
        *self.history.get_mut() = None;
        Ok(())
    }

    /// Learn the heights and cuts of groups below the image's cut that a frame's witness names,
    /// and the contexts they stood on, keeping them beside the image so a hydration learns them
    /// again; a group waiting on them is judged.
    pub(crate) fn learn(
        &mut self,
        kind: MergeFieldKind,
        facts: &[merge::image::Fact],
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Result<(), StorageError> {
        if self.base.is_none() {
            return Ok(());
        }
        self.materialized(kind)?;
        if let Some((_, engine)) = self.engine.get_mut().as_mut() {
            engine
                .learn(facts, contexts, nodes)
                .map_err(StorageError::Inadmissible)?;
        }
        if let Some(base) = self.base.as_mut() {
            Arc::make_mut(base).keep(facts, contexts, nodes);
        }
        Ok(())
    }

    /// Learn a learned section as `merge::image::Learned` spells it.
    pub(crate) fn learn_encoded(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let learned = merge::image::Learned::decode(bytes).map_err(|error| codec(&error))?;
        if learned.is_empty() {
            return Ok(());
        }
        self.learn(kind, &learned.facts, &learned.contexts, &learned.nodes)
    }

    /// Everything learned beside the image this field stands on, as `merge::image::Learned`
    /// spells it: what a hydration learns again after installing the image. `None` when the field
    /// stands on no image or has learned nothing.
    pub(crate) fn learned(&self) -> Option<Vec<u8>> {
        let base = self.base.as_deref()?;
        if base.facts.is_empty() && base.contexts.is_empty() && base.nodes.is_empty() {
            return None;
        }
        Some(
            merge::image::Learned {
                facts: base.facts.clone(),
                contexts: base.contexts(),
                nodes: base.nodes(),
            }
            .encode(),
        )
    }

    /// Where in `groups`, in delivery order, this field holds each group `rebased`'s image does not
    /// cover and it does not hold: read off each actor's sorted counters past the cut, so it costs
    /// the groups past the cut, never every group held. A field whose counters are not all numeric
    /// is read whole.
    fn past(&self, rebased: &Self) -> Vec<usize> {
        let outside = |id: &str| {
            !rebased.base.as_deref().is_some_and(|base| base.covers(id))
                && !rebased.delivered.contains_key(id)
        };
        let Some(counters) = &self.counters else {
            return self
                .groups
                .iter()
                .enumerate()
                .filter(|(_, group)| outside(&group.id))
                .map(|(at, _)| at)
                .collect();
        };
        let mut past = Vec::new();
        for (actor, held) in counters {
            let from = rebased
                .base
                .as_deref()
                .and_then(|base| base.through.get(actor))
                .map_or(0, |through| {
                    match held.binary_search(&through.saturating_add(1)) {
                        Ok(at) | Err(at) => at,
                    }
                });
            for counter in &held.skip(from) {
                let id = format!("{actor}:{counter}");
                if let Some(&at) = self.delivered.get(&id) {
                    if outside(&id) {
                        past.push(at);
                    }
                }
            }
        }
        past.sort_unstable();
        past
    }

    /// Stand a field that holds groups on a newer state image: install the image into a fresh
    /// field, then admit each held group the image's cut does not cover, having learned what its
    /// witness names from this field's own clock. It costs the image and the held groups past the
    /// cut, never this field's history.
    fn rebase(
        &mut self,
        kind: MergeFieldKind,
        image: &[u8],
        frames: &[u8],
    ) -> Result<(), StorageError> {
        let mut rebased = Self::default().scoped(self.lineage);
        rebased.install_image(kind, image)?;
        rebased.admit_since(kind, frames, false)?;
        let past: Vec<(Arc<Group>, Arc<[u8]>)> = self
            .past(&rebased)
            .into_iter()
            .filter_map(|at| {
                Some((
                    Arc::clone(self.groups.get(at)?),
                    Arc::clone(self.frames.get(at)?),
                ))
            })
            .collect();
        if !past.is_empty() {
            let engine = self.materialized(kind)?;
            let learned = past
                .iter()
                .map(|(group, _)| engine.learned_for(group))
                .collect::<Vec<_>>();
            drop(engine);
            for ((_, frame), learned) in past.iter().zip(learned) {
                rebased.learn_encoded(kind, &learned)?;
                rebased.admit_update(kind, frame, false)?;
            }
        }
        *self = rebased;
        Ok(())
    }

    /// The image and the frames `bytes` hold when they spell a field standing on one.
    fn based(bytes: &[u8]) -> Result<Option<Based<'_>>, StorageError> {
        match bytes.first() {
            Some(&merge::image::IMAGE_TAG) => Ok(Some((bytes, &[]))),
            Some(&BASED) => {
                let mut reader = merge::bytes::Reader::new(&bytes[1..]);
                let length = reader
                    .vu32()
                    .ok()
                    .and_then(|length| usize::try_from(length).ok())
                    .ok_or_else(|| codec(&merge::WireError::Truncated))?;
                let image = reader
                    .take(length)
                    .ok_or_else(|| codec(&merge::WireError::Truncated))?;
                Ok(Some((image, reader.rest())))
            }
            _ => Ok(None),
        }
    }

    /// Admit a checkpoint: frames the deployment folded and placed. They arrived from elsewhere, so
    /// each root must resolve from its witness as the frame places.
    pub(crate) fn admit_checkpoint(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        if let Some((image, frames)) = Self::based(bytes)? {
            if !self.is_empty() {
                return self.rebase(kind, image, frames);
            }
            self.install_image(kind, image)?;
            return self.admit_since(kind, frames, false);
        }
        let checkpoint = merge::checkpoint::Checkpoint::decode(bytes)
            .map_err(|error| StorageError::Unsatisfiable(format!("CRDT {error}")))?;
        if checkpoint.frames().is_empty() {
            return Ok(());
        }
        let groups = checkpoint
            .frames()
            .iter()
            .map(|frame| decode_group(frame).map_err(|error| codec(&error)))
            .collect::<Result<Vec<_>, _>>()?;
        // The root is judged where `admit_frame` would reach it, so every path agrees on the code:
        // epoch, then field, then a held identity, and only then the context.
        if groups.windows(2).any(|pair| pair[0].epoch != pair[1].epoch) {
            return Err(StorageError::Inadmissible(Refusal::ForeignEpoch));
        }
        for (group, frame) in groups.iter().zip(checkpoint.frames()) {
            self.validate_epoch(group)?;
            if group.lineage != self.lineage {
                return Err(StorageError::Inadmissible(Refusal::ForeignField));
            }
            self.held_frame_matches(&group.id, frame)?;
        }
        // A frame alone cannot prove its root: the witness names groups only a receiver holding
        // them can rebuild the context from. So checkpoint frames are verified as they place.
        self.admit_update(kind, bytes, false)
    }

    /// This field read as one container kind, through the engine it keeps materialized.
    ///
    /// Only ever called with groups held: a field holding nothing reads as its kind's empty value
    /// without an engine at all.
    pub(crate) fn observation(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        Ok(self.materialized(kind)?.observe())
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
                .map(|(_, engine)| &**engine)
        })
        .map_err(|_| StorageError::Unsatisfiable("merge field engine is not installed".to_owned()))
    }

    fn install(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        let mut engine = if let Some(base) = self.base.as_deref() {
            base.engine(kind)?
        } else {
            let epoch = self
                .groups
                .front()
                .map_or("0", |group| group.epoch.as_str());
            Engine::new(epoch, &[root_container(kind)])
                .map_err(|error| engine_error(&error))?
                .scoped(self.lineage)
        };
        for (at, group) in self.groups.iter().enumerate() {
            if self.unverified.borrow().contains(&at) {
                engine.deliver(group)
            } else {
                engine.deliver_trusted(group)
            }
            .map_err(|error| engine_error(&error))?;
        }
        self.unverified
            .borrow_mut()
            .retain(|at| !engine.applied(&self.groups[*at].id));
        *self.engine.borrow_mut() = Some((kind, Materialized::new(engine)));
        Ok(())
    }

    /// Install the engine for `kind` on this field so every fork taken from it carries the
    /// engine along instead of replaying the groups; the cache calls this once per hydration.
    /// The manifest version of the text projection this field's engine last recorded.
    pub(crate) fn projected_at(&self) -> Option<i64> {
        self.projected.get()
    }

    /// Record that the projections of the texts `containers` names, read as `kind`, are written
    /// at manifest `version`.
    pub(crate) fn text_projected(
        &self,
        kind: MergeFieldKind,
        containers: &[String],
        version: i64,
    ) -> Result<(), StorageError> {
        self.materialize(kind)?;
        if let Some((_, engine)) = self.engine.borrow_mut().as_mut() {
            for container in containers {
                engine.text_projected(container);
            }
        }
        self.projected.set(Some(version));
        Ok(())
    }

    pub(crate) fn materialize(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        self.materialized(kind).map(drop)
    }

    /// What deriving the change of admitting `update` reads of this field, kept before it is
    /// admitted: the containers the update touches, not the field.
    pub(crate) fn change_baseline(
        &self,
        kind: MergeFieldKind,
        update: &[u8],
    ) -> Result<merge::engine::ChangeBaseline, StorageError> {
        let groups = super::change::update_groups(update)?;
        self.with_materialized_engine(kind, |engine| {
            engine
                .changes()
                .baseline(&groups)
                .map_err(StorageError::Unsatisfiable)
        })
    }

    /// Every container of this field kept, for a change whose update is not known ahead of
    /// admitting it. What a change is derived from is the materialized state, not the groups
    /// and frames behind it, and copying those is what made a keystroke's commit grow with the
    /// document.
    pub(crate) fn change_baseline_whole(
        &self,
        kind: MergeFieldKind,
    ) -> Result<merge::engine::ChangeBaseline, StorageError> {
        self.with_materialized_engine(kind, |engine| {
            engine
                .changes()
                .whole()
                .map_err(StorageError::Unsatisfiable)
        })
    }

    pub(crate) fn with_materialized_engine<T>(
        &self,
        kind: MergeFieldKind,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let engine = self.materialized(kind)?;
        read(&engine)
    }

    /// Refuse an authored group that writes into a container this replica holds retired: its
    /// author saw the retirement, so the edit could only land inert.
    pub(crate) fn authorable_frame(
        &self,
        kind: MergeFieldKind,
        frame: &[u8],
    ) -> Result<(), StorageError> {
        let group = decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
        })?;
        self.with_materialized_engine(kind, |engine| authorable(engine, &group))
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
        if group.lineage != self.lineage {
            return Err(StorageError::Inadmissible(Refusal::ForeignField));
        }
        if self.held_frame_matches(&group.id, frame)? {
            return Ok(());
        }
        let judge = |mut candidate: Engine| {
            authorable(&candidate, &group)?;
            candidate
                .deliver(&group)
                .map_err(|error| engine_error(&error))?;
            candidate
                .refusal(&group.id)
                .map_or(Ok(()), |refusal| Err(StorageError::Inadmissible(refusal)))
        };
        if self.is_empty() {
            return judge(
                Engine::new(&group.epoch, &[root_container(kind)])
                    .map_err(|error| engine_error(&error))?
                    .scoped(self.lineage),
            );
        }
        self.with_materialized_engine(kind, |engine| judge(engine.clone()))
    }

    /// Every operation of this field that renders nothing, with why: references a render could not
    /// follow, edits whose container a concurrent group retired, and tree operations that hold no
    /// place. Sorted by identity bytes, then
    /// reason, so the device and the component list one field the same way.
    #[cfg(feature = "testkit")]
    pub(crate) fn inert(&self, kind: MergeFieldKind) -> Result<InertList, StorageError> {
        Ok(self.inert_derive(kind)?.into())
    }

    #[cfg(feature = "testkit")]
    fn inert_derive(
        &self,
        kind: MergeFieldKind,
    ) -> Result<Vec<([u8; 26], InertReason)>, StorageError> {
        if self.is_empty() {
            return Ok(Vec::new());
        }
        let engine = self.materialized(kind)?;
        let mut inert: Vec<([u8; 26], InertReason)> = engine
            .materialized()
            .dormant()
            .iter()
            .map(|operation| (*operation.as_bytes(), InertReason::TargetNotLive))
            .collect();
        inert.extend(
            engine
                .materialized()
                .discarded()
                .into_iter()
                .filter_map(|entry| {
                    let reason = match entry.reason {
                        merge::engine::Discard::StructuralIdentityNotLive => {
                            InertReason::StructuralIdentityNotLive
                        }
                        merge::engine::Discard::TreeCycle => InertReason::TreeCycle,
                        merge::engine::Discard::InvalidTextMarkRange => {
                            InertReason::InvalidTextMarkRange
                        }
                    };
                    entry
                        .production_operation_id
                        .map(|operation| (*operation.as_bytes(), reason))
                }),
        );
        let observed = engine.observe();
        drop(engine);
        if observed.get(ROOT).is_some() {
            for reference in project(&observed, ROOT)?.inert {
                let raw = merge::raw_position(&reference.container_id).ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "an inert reference names no wire identity".to_owned(),
                    )
                })?;
                inert.push((raw, reference.reason));
            }
        }
        super::project::drop_json_iteratively(observed);
        inert.sort_unstable();
        inert.dedup();
        Ok(inert)
    }

    /// A count root's exact sum.
    pub(crate) fn count(&self) -> Result<i128, StorageError> {
        if self.is_empty() {
            return Ok(0);
        }
        self.with_materialized_engine(MergeFieldKind::Count, |engine| {
            engine
                .materialized()
                .count(ROOT)
                .unwrap_or_else(|| "0".to_owned())
                .parse()
                .map_err(|_| {
                    StorageError::Unsatisfiable("CRDT count exceeds its exact range".to_owned())
                })
        })
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn value_json(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        self.value_json_shaped(kind, None)
    }

    /// The field's value as its shape declares it: a text the shape marks rich reads as
    /// `{ text, marks }`.
    pub(crate) fn value_json_shaped(
        &self,
        kind: MergeFieldKind,
        shape: Option<&JsonValue>,
    ) -> Result<JsonValue, StorageError> {
        if self.is_empty() {
            return Ok(empty_shaped(kind, shape));
        }
        // A text's value is its rendered string alone; the observation would name every scalar.
        // A rich text reads its marks too, so it renders through the observation.
        if kind == MergeFieldKind::Text && shape.is_none() {
            let text = self
                .materialized(kind)?
                .materialized()
                .text_string(ROOT)
                .unwrap_or_default();
            return Ok(JsonValue::String(text));
        }
        let observed = self.observation(kind)?;
        if observed.get(ROOT).is_none() {
            return Ok(empty_shaped(kind, shape));
        }
        let projected = project_container(&observed, ROOT, shape);
        super::project::drop_json_iteratively(observed);
        projected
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

/// An author writes only into containers that render in the field it holds, or that its own
/// group creates. Admission does not ask this of a received group, whose author's view is not this
/// replica's: rendering holds such an edit inert instead.
fn authorable(engine: &Engine, group: &Group) -> Result<(), StorageError> {
    let created: HashSet<&str> = group
        .operations
        .iter()
        .filter(|operation| matches!(operation, ProtocolOperation::ContainerCreate { .. }))
        .map(ProtocolOperation::id)
        .collect();
    let dormant = group
        .operations
        .iter()
        .filter_map(ProtocolOperation::container_id)
        .filter(|container| *container != ROOT && !created.contains(container))
        .any(|container| {
            engine.container(container).activity() != Some(merge::engine::ContainerActivity::Active)
        });
    if dormant {
        Err(StorageError::Inadmissible(Refusal::TargetNotLive))
    } else {
        Ok(())
    }
}

/// Frame bytes the codec refused, spelled the same way.
const fn codec(error: &merge::WireError) -> StorageError {
    StorageError::Inadmissible(error.refusal())
}

fn engine_error(error: &merge::EngineError) -> StorageError {
    StorageError::Unsatisfiable(format!("CRDT field does not merge: {error:?}"))
}

/// The value a field of each kind reads as while it holds nothing.
/// A field's empty value as its shape declares it: a rich text's is `{ text: "", marks: [] }`.
pub(crate) fn empty_shaped(kind: MergeFieldKind, shape: Option<&JsonValue>) -> JsonValue {
    let rich = shape
        .and_then(|shape| shape.get("marks"))
        .and_then(JsonValue::as_bool)
        == Some(true);
    if kind == MergeFieldKind::Text && rich {
        return json!({ "text": "", "marks": [] });
    }
    empty_value(kind)
}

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

    /// A map created and published at the document root's `key` by `actor`'s next group, as the
    /// operation identity that creates it.
    fn published_map(field: &mut MergeField, actor: [u8; 16], key: &str) -> [u8; 26] {
        let counter = field.next_counter(&super::hex(&actor));
        field
            .author(
                MergeFieldKind::Doc,
                actor,
                1,
                &[
                    AuthoredOperation::ContainerCreate { kind: 3 },
                    AuthoredOperation::MapAssign {
                        container: None,
                        key: key.to_owned(),
                        value: merge::protocol::CanonicalValue::Container {
                            container_id: format!("{}:{counter}:0", super::hex(&actor)),
                            kind: merge::protocol::ContainerKind::Map,
                        },
                    },
                ],
            )
            .expect("author the published map");
        let mut create = [0; 26];
        create[..16].copy_from_slice(&actor);
        create[16..24].copy_from_slice(&counter.to_be_bytes());
        create
    }

    #[test]
    fn a_write_into_a_container_its_author_never_saw_is_noncausal() {
        let mut field = MergeField::default();
        let map = published_map(&mut field, [1; 16], "page");
        let stranger = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [2; 16],
                counter: 0,
                epoch: 1,
                context_root: merge::engine::empty_context_root(1, &[0; 32]),
                witness: merge::witness::Witness::default(),
            },
            &[AuthoredOperation::MapAssign {
                container: Some(map),
                key: "x".to_owned(),
                value: merge::protocol::CanonicalValue::Null,
            }],
        )
        .expect("encode the stranger's write");
        let error = field
            .admit(MergeFieldKind::Doc, &stranger)
            .expect_err("a write into an unseen container is refused");
        assert!(
            error.to_string().contains("refused noncausalReference"),
            "{error}"
        );
    }

    #[test]
    fn an_edit_into_a_container_its_author_saw_replaced_is_refused_to_author_and_held_inert_on_receipt(
    ) {
        let mut field = MergeField::default();
        let map = published_map(&mut field, [1; 16], "page");
        field
            .author(
                MergeFieldKind::Doc,
                [1; 16],
                1,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "page".to_owned(),
                    value: merge::protocol::CanonicalValue::String {
                        value: "closed".to_owned(),
                    },
                }],
            )
            .expect("replace the published map");
        let edit = [AuthoredOperation::MapAssign {
            container: Some(map),
            key: "title".to_owned(),
            value: merge::protocol::CanonicalValue::Null,
        }];
        let error = field
            .author(MergeFieldKind::Doc, [2; 16], 1, &edit)
            .expect_err("an author cannot write into a map it saw replaced");
        assert!(
            error.to_string().contains("refused targetNotLive"),
            "{error}"
        );

        let (context_root, witness) = field
            .author_context(MergeFieldKind::Doc, 1, &[2; 16])
            .expect("the field's clock");
        let received = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [2; 16],
                counter: 0,
                epoch: 1,
                context_root,
                witness,
            },
            &edit,
        )
        .expect("encode the edit another replica authored");
        let before = field.value_json(MergeFieldKind::Doc).expect("read before");
        field
            .admit(MergeFieldKind::Doc, &received)
            .expect("a received edit into a replaced map is admitted");
        assert_eq!(
            field.value_json(MergeFieldKind::Doc).expect("read after"),
            before
        );
    }

    #[test]
    fn a_mark_naming_a_scalar_its_author_never_saw_is_noncausal() {
        let mut field = MergeField::default();
        let text = field
            .author(
                MergeFieldKind::Text,
                [1; 16],
                1,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "AB".to_owned(),
                }],
            )
            .expect("author the text");
        let mut scalar = [0; 28];
        scalar[..24].copy_from_slice(&text[4..28]);
        let stranger = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [2; 16],
                counter: 0,
                epoch: 1,
                context_root: merge::engine::empty_context_root(1, &[0; 32]),
                witness: merge::witness::Witness::default(),
            },
            &[AuthoredOperation::TextMarkAssign {
                container: None,
                scalars: vec![scalar],
                key: "bold".to_owned(),
                value: merge::protocol::CanonicalValue::Boolean { value: true },
                affinity: merge::protocol::TextMarkAffinity {
                    start: merge::protocol::MarkBoundaryAffinity::Fixed,
                    end: merge::protocol::MarkBoundaryAffinity::Fixed,
                },
            }],
        )
        .expect("encode the stranger's mark");
        let error = field
            .admit(MergeFieldKind::Text, &stranger)
            .expect_err("a mark over unseen text is refused");
        assert!(
            error.to_string().contains("refused noncausalReference"),
            "{error}"
        );
    }

    #[test]
    fn a_context_whose_root_its_leaves_do_not_digest_to_is_refused() {
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Text,
                [1; 16],
                1,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "A".to_owned(),
                }],
            )
            .expect("author the text");
        let (_, witness) = field
            .author_context(MergeFieldKind::Text, 1, &[2; 16])
            .expect("the field's clock");
        let forged = encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [2; 16],
                counter: 0,
                epoch: 1,
                context_root: [9; 32],
                witness,
            },
            &[AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: "B".to_owned(),
            }],
        )
        .expect("encode the forged context");
        let error = field
            .admit(MergeFieldKind::Text, &forged)
            .expect_err("a root its leaves never digest to is refused, not withheld");
        assert!(
            error.to_string().contains("refused contextMismatch"),
            "{error}"
        );
    }

    #[test]
    fn a_malformed_frame_is_refused_as_a_frame_not_reparsed_as_a_checkpoint() {
        let header = GroupHeader {
            lineage: [0; 32],
            actor: [7; 16],
            counter: 0,
            epoch: 0,
            context_root: [0; 32],
            witness: merge::witness::Witness::default(),
        };
        let mut frame = group(&header, "x");
        frame[merge::Prelude::BYTES] = 0xff;
        let admitted = MergeField::default()
            .admit(MergeFieldKind::Text, &frame)
            .err()
            .map(|error| error.to_string());
        assert!(
            admitted
                .as_deref()
                .is_some_and(|error| error.contains("refused unknownTag")),
            "{admitted:?}"
        );
        let split = crate::field::update_frames(&frame).expect("a frame splits as itself");
        assert_eq!(split, vec![frame.as_slice()]);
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
        let mut checkpoint = first.checkpoint_bytes().unwrap();
        checkpoint.extend(foreign.checkpoint_bytes().unwrap());

        let mut target = MergeField::default();
        let error = target
            .admit_checkpoint(MergeFieldKind::Text, &checkpoint)
            .expect_err("a mixed-epoch checkpoint is refused");
        assert!(
            error.to_string().contains("refused foreignEpoch"),
            "{error}"
        );
        assert!(target.is_empty());
    }

    /// A checkpoint's placement is trusted, not its roots: a frame whose root its leaves do not
    /// digest to is refused `contextMismatch` and lands nothing, as on every other ingest path
    /// (the shrunk ingest history: one authored group, its root overwritten, as a checkpoint).
    #[test]
    fn a_checkpoint_frame_whose_root_its_leaves_do_not_digest_is_refused() {
        let mut source = MergeField::default();
        source
            .author(
                MergeFieldKind::Text,
                [1; 16],
                7,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "x".to_owned(),
                }],
            )
            .expect("author a frame");
        let mut checkpoint = source.checkpoint_bytes().unwrap();
        // The root is the 32 bytes before the prelude's end, behind the checkpoint's length.
        checkpoint[4 + 36..4 + 68].fill(0);
        let mut target = MergeField::default();
        let error = target
            .admit_checkpoint(MergeFieldKind::Text, &checkpoint)
            .expect_err("a forged root is refused");
        assert!(
            matches!(
                error,
                crate::StorageError::Inadmissible(merge::Refusal::ContextMismatch)
            ),
            "{error}"
        );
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
        target
            .admit(MergeFieldKind::Text, &frame)
            .expect("admit first frame");
        assert_eq!(
            target
                .value_json(MergeFieldKind::Text)
                .expect("read first frame"),
            serde_json::json!("x")
        );
    }

    #[test]
    fn conflicting_group_id_after_checkpoint_is_rejected() {
        let header = GroupHeader {
            lineage: [0; 32],
            actor: [1; 16],
            counter: 0,
            epoch: 7,
            context_root: merge::engine::empty_context_root(7, &[0; 32]),
            witness: merge::witness::Witness::default(),
        };
        let first = group(&header, "x");
        let conflicting = group(&header, "y");
        let mut source = MergeField::default();
        source
            .admit(MergeFieldKind::Text, &first)
            .expect("admit first frame");

        let mut target = MergeField::default();
        target
            .admit_checkpoint(MergeFieldKind::Text, &source.checkpoint_bytes().unwrap())
            .expect("hydrate checkpoint");
        target
            .validate_group(MergeFieldKind::Text, &conflicting)
            .expect_err("reject conflicting group validation");
        target
            .admit(MergeFieldKind::Text, &conflicting)
            .expect_err("reject conflicting group admission");
        assert_eq!(
            target
                .value_json(MergeFieldKind::Text)
                .expect("read held group"),
            serde_json::json!("x")
        );
    }

    #[test]
    fn conflicting_group_id_checkpoint_is_rejected_without_admitting_its_prefix() {
        let header = GroupHeader {
            lineage: [0; 32],
            actor: [1; 16],
            counter: 0,
            epoch: 7,
            context_root: merge::engine::empty_context_root(7, &[0; 32]),
            witness: merge::witness::Witness::default(),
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
            .admit_checkpoint(MergeFieldKind::Text, &checkpoint)
            .expect_err("reject conflicting checkpoint");
        assert!(target.is_empty());
    }

    #[test]
    fn root_kind_validation_rejects_a_wrong_root_replay() {
        let frame = group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [1; 16],
                counter: 0,
                epoch: 7,
                context_root: merge::engine::empty_context_root(7, &[0; 32]),
                witness: merge::witness::Witness::default(),
            },
            "x",
        );
        let error = MergeField::default()
            .admit(MergeFieldKind::Doc, &frame)
            .expect_err("reject a text write into a document root");
        assert!(
            error.to_string().contains("refused containerKindMismatch"),
            "{error}"
        );
        let mut field = MergeField::default();
        field
            .admit(MergeFieldKind::Text, &frame)
            .expect("admit the text-root frame");
        field
            .admit(MergeFieldKind::Text, &frame)
            .expect("keep valid exact replay idempotent");
        assert_eq!(
            field
                .value_json(MergeFieldKind::Text)
                .expect("read retained frame"),
            serde_json::json!("x")
        );
    }
}
