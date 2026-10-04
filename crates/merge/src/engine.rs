//! The incremental merge engine: materialized state that one operation extends.
//!
//! [`crate::evaluate`] is the oracle. It replays every operation of every group on every read,
//! which is the right shape for a conformance subject and the wrong shape for a product: a text
//! field is read on every index-addressed edit, so a replaying evaluator turns a document's edit
//! cost into the square of its history.
//!
//! This module keeps the answer instead of the derivation. A delivered group is folded into
//! per-container state once, and a read renders that state. `tests/convergence/drawn.rs` holds it
//! to one answer under every delivery order of a drawn history, and the package's
//! `tests/storage/hegel-parity.ts` to the TypeScript engine's answer.

use crate::hash::HashSet;
use std::{cmp::Ordering, fmt, sync::Arc};

use imbl::{OrdSet as PersistentOrdSet, Vector as PersistentVector};

use crate::hash::{PersistentMap, PersistentSet};
use serde_json::Value;

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
};
use crate::{ContainerId, GroupId, OperationId};

mod admission;
mod group;
pub use admission::Refusal;
mod bind;
mod change;
pub use change::{touched_containers, ChangeBaseline, Changes};
mod clock_tree;
mod container;
pub(crate) mod context;
mod contributions;
pub use context::{empty_context_root, rescoped_roots};
mod fold;
mod later;
pub use later::Later;
mod materialized;
pub use materialized::{
    Discard, Disposition, Materialized, MaterializedCellEntry, MaterializedContribution,
    MaterializedDiscard, MaterializedMapEntry, MaterializedPositionAnchor,
    MaterializedSequenceEntry, MaterializedSetEntry, MaterializedTextMark, MaterializedTextScalar,
    MaterializedTextSpan, MaterializedTreeEntry, SlotKind, SlotName,
};
pub use text_scalars::MarkedScalars;
mod names;
pub(crate) mod order;
mod sequence;
mod state;
mod text;
mod text_cursor;
mod text_keys;
mod text_mark_index;
mod text_mark_slot;
mod text_mark_tree;
mod text_marks;
mod text_order;
mod text_scalars;
mod text_walk;
#[cfg(any(test, feature = "testkit"))]
mod text_work;
pub use text_cursor::TextCursor;
#[cfg(any(test, feature = "testkit"))]
pub use text_work::Spent as Work;
#[cfg(feature = "testkit")]
pub mod testkit;
mod transaction;
pub use transaction::EngineTxn;
mod tree;
mod tree_read;
pub use tree::{TreeList, TreeView};
pub use tree_read::TreeRead;
mod view;

use context::ContextClock;
use sequence::SequenceState;
use state::{CellState, CountState, MapState, SetState};
use text::{MarkWindow, TextSegment, TextState};
use tree::TreeState;
use view::Author;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerActivity {
    Active,
    Dormant,
}

/// Why the engine refused a scenario rather than answering it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    MissingProductionIdentity(String),
    UnknownPositionAnchor,
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingProductionIdentity(id) => {
                write!(
                    formatter,
                    "materialized identity {id} is not production encoded"
                )
            }
            Self::UnknownPositionAnchor => write!(formatter, "position anchor is not materialized"),
        }
    }
}

impl std::error::Error for EngineError {}

fn compare_decimal(left: &str, right: &str) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn canonical_key(value: &CanonicalValue) -> String {
    serde_json::to_string(value).expect("canonical values serialize")
}

/// The priority order of the rule, spelled in the fixture's decimal fields.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
struct Priority {
    height: usize,
    actor: Arc<str>,
    counter: Arc<str>,
    ordinal: usize,
}

impl Ord for Priority {
    fn cmp(&self, other: &Self) -> Ordering {
        self.height
            .cmp(&other.height)
            .then_with(|| self.actor.as_bytes().cmp(other.actor.as_bytes()))
            .then_with(|| compare_decimal(&self.counter, &other.counter))
            .then_with(|| self.ordinal.cmp(&other.ordinal))
    }
}

impl PartialOrd for Priority {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// What a group's author had already merged.
///
/// A chain of groups each depending on the one before it has the same closure as "everything
/// promoted earlier", so the common single-writer history needs no per-group set at all. A group
/// carrying a causal context names its closure as one counter per actor, which is what its
/// author's clock was. Only a group spelling reachability as dependency labels pays for a set.
#[cfg_attr(feature = "testkit", visibility::make(pub))]
enum Closure {
    Prefix,
    /// The author's context, shared with every group authored on the same clock.
    Clock(clock_tree::ClockTree),
    Explicit(HashSet<Arc<str>>),
}

#[cfg_attr(feature = "testkit", visibility::make(pub))]
struct GroupRecord {
    pub id: Arc<str>,
    pub actor: Arc<str>,
    pub counter: Arc<str>,
    /// The wire identity behind `actor` and `counter`, when they spell one.
    pub actor_key: Option<[u8; 16]>,
    pub counter_number: Option<u64>,
    pub identity: Option<crate::GroupId>,
    pub height: usize,
    pub sequence: usize,
    pub dependencies: Vec<String>,
    pub operations: Vec<Operation>,
    pub closure: Closure,
}

impl GroupRecord {
    fn priority(&self, ordinal: usize) -> Priority {
        Priority {
            height: self.height,
            actor: Arc::clone(&self.actor),
            counter: Arc::clone(&self.counter),
            ordinal,
        }
    }

    fn knows(&self, other: &Self) -> bool {
        match &self.closure {
            Closure::Prefix => other.sequence < self.sequence,
            Closure::Clock(through) => {
                other
                    .actor_key
                    .zip(other.counter_number)
                    .is_some_and(|(actor, counter)| {
                        through
                            .get(&actor)
                            .is_some_and(|last| counter <= last.through_counter)
                    })
            }
            Closure::Explicit(ids) => ids.contains(&other.id),
        }
    }

    fn operation_id(&self, ordinal: usize) -> Option<OperationId> {
        Some(OperationId::from_parts(
            self.identity?,
            u16::try_from(ordinal).ok()?,
        ))
    }
}

type OpKey = (Arc<str>, usize);

#[derive(Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
struct OpRef {
    pub group: Arc<GroupRecord>,
    pub ordinal: usize,
}

impl OpRef {
    fn operation(&self) -> &Operation {
        &self.group.operations[self.ordinal]
    }

    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn priority(&self) -> Priority {
        self.group.priority(self.ordinal)
    }

    fn key(&self) -> OpKey {
        (Arc::clone(&self.group.id), self.ordinal)
    }

    fn id(&self) -> &str {
        self.operation().id()
    }

    fn production_id(&self) -> Option<OperationId> {
        self.group.operation_id(self.ordinal)
    }

    /// Whether this operation's author had merged `other` when writing it: a group in the
    /// closure, or an earlier ordinal of its own group.
    fn saw(&self, other: &Self) -> bool {
        self.group.knows(&other.group)
            || (self.group.id == other.group.id && other.ordinal < self.ordinal)
    }
}

fn operation_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::CellAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TextMarkAssign { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn collect_value_containers(value: &CanonicalValue, into: &mut Vec<String>) {
    match value {
        CanonicalValue::Container { container_id, .. } => into.push(container_id.clone()),
        CanonicalValue::Array { items } => {
            for item in items {
                collect_value_containers(item, into);
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                collect_value_containers(&entry.value, into);
            }
        }
        _ => {}
    }
}

fn referenced_containers(operation: &Operation) -> Vec<String> {
    let mut result = Vec::new();
    if let Some(container_id) = operation.container_id() {
        result.push(container_id.to_owned());
    }
    if let Some(value) = operation_value(operation) {
        collect_value_containers(value, &mut result);
    }
    result
}

fn implied_kind(operation: &Operation) -> Option<ContainerKind> {
    match operation {
        Operation::CellAssign { .. } => Some(ContainerKind::Cell),
        Operation::CountAdd { .. } => Some(ContainerKind::Count),
        Operation::SetAdd { .. } | Operation::SetRetract { .. } => Some(ContainerKind::Set),
        Operation::MapAssign { .. } | Operation::MapRetract { .. } => Some(ContainerKind::Map),
        Operation::TextInsert { .. }
        | Operation::TextRetract { .. }
        | Operation::TextMarkAssign { .. }
        | Operation::TextMarkRetract { .. } => Some(ContainerKind::Text),
        Operation::ContainerCreate { .. }
        | Operation::SequenceInsert { .. }
        | Operation::SequenceMove { .. }
        | Operation::SequenceRetract { .. }
        | Operation::TreeInsert { .. }
        | Operation::TreeMove { .. }
        | Operation::TreeRetract { .. }
        | Operation::Elided { .. } => None,
    }
}

#[derive(Clone)]
enum KindState {
    Cell(CellState),
    Count(CountState),
    Set(SetState),
    Map(MapState),
    Sequence(SequenceState),
    Text(Box<TextState>),
    Tree(Box<TreeState>),
}

impl KindState {
    fn new(kind: ContainerKind) -> Self {
        match kind {
            ContainerKind::Count => Self::Count(CountState::default()),
            ContainerKind::Set => Self::Set(SetState::default()),
            ContainerKind::Map => Self::Map(MapState::default()),
            ContainerKind::Sequence => Self::Sequence(SequenceState::default()),
            ContainerKind::Text => Self::Text(Box::default()),
            ContainerKind::Tree => Self::Tree(Box::default()),
            ContainerKind::Cell => Self::Cell(CellState::default()),
        }
    }

    fn observe(&self) -> Value {
        match self {
            Self::Cell(state) => state.observe(),
            Self::Count(state) => state.observe(),
            Self::Set(state) => state.observe(),
            Self::Map(state) => state.observe(),
            Self::Sequence(state) => state.observe(),
            Self::Text(state) => state.observe(),
            Self::Tree(state) => state.observe(),
        }
    }

    /// Whether `id` is an operation this container renders.
    fn is_materialized(&self, id: &str) -> bool {
        match self {
            Self::Cell(state) => state.is_materialized(id),
            Self::Set(state) => state.is_materialized(id),
            Self::Map(state) => state.is_materialized(id),
            Self::Sequence(state) => state.is_materialized(id),
            Self::Tree(state) => state.is_materialized(id),
            Self::Count(_) | Self::Text(_) => false,
        }
    }

    /// The operations whose rendering flipped since activation last asked; a kind that owns
    /// nothing answers `None`.
    fn take_moved(&mut self) -> Option<HashSet<Arc<str>>> {
        match self {
            Self::Cell(state) => Some(state.take_moved()),
            Self::Set(state) => Some(state.take_moved()),
            Self::Map(state) => Some(state.take_moved()),
            Self::Sequence(state) => Some(state.take_moved()),
            Self::Tree(state) => Some(state.take_moved()),
            Self::Count(_) | Self::Text(_) => None,
        }
    }
}

#[derive(Clone)]
struct Slot {
    /// Membership as the container-activation fixpoint reads it: every visible operation, before
    /// any container reference is checked. The reference derives activation from exactly this set
    /// and only then filters what it renders, so the two cannot be one structure.
    raw: KindState,
    /// Membership as a read renders it: visible operations whose container references all resolve.
    out: KindState,
}

impl Slot {
    fn new(kind: ContainerKind) -> Self {
        Self {
            raw: KindState::new(kind),
            out: KindState::new(kind),
        }
    }
}

#[derive(Clone)]
struct CreateRecord {
    kind: ContainerKind,
    owner: String,
    identity: Option<ContainerId>,
    /// The level the container renders at, fixed by its one publication; `None` when an owner's
    /// own depth was not known when it was created.
    depth: Option<usize>,
}

/// One field's materialized state, extended one group at a time.
#[derive(Clone)]
pub struct Engine {
    epoch: String,
    lineage: [u8; 32],
    roots: Vec<Container>,
    root_kinds: PersistentMap<String, ContainerKind>,
    withheld: PersistentMap<String, Group>,
    blocked: PersistentMap<String, HashSet<String>>,
    waiters: PersistentMap<String, Vec<String>>,
    /// What a ready group's context root resolved to when it was scheduled, for its promotion.
    resolved: PersistentMap<String, context::Context>,
    /// Withheld groups delivered as trusted, whose roots are not derived when they resolve.
    trusted: PersistentSet<String>,
    context: ContextClock,
    ready: Vec<String>,
    reachable: PersistentMap<String, Arc<GroupRecord>>,
    order: PersistentVector<Arc<GroupRecord>>,
    symbolic_names: bool,
    coverage: PersistentMap<String, Vec<String>>,
    windows: PersistentMap<String, Arc<MarkWindow>>,
    /// Marks whose named run skips a scalar their author held: admitted, applying nothing.
    skipped: PersistentMap<String, OpRef>,
    slots: PersistentMap<String, Slot>,
    creates: PersistentMap<String, CreateRecord>,
    /// Each bound create's name by its production identity, so a read resolves a container token
    /// without scanning every create.
    container_names: PersistentMap<crate::ContainerId, String>,
    op_container: PersistentMap<String, String>,
    references: PersistentMap<String, PersistentSet<OpKey>>,
    active: PersistentSet<String>,
    /// The dynamic containers each container's operations publish, by the owner's container. A
    /// container whose create was taken back stays listed: activation reads it as dormant.
    owned: PersistentMap<String, PersistentSet<String>>,
    /// The dynamic containers each owner operation publishes, so activation re-examines only the
    /// children of the owners a write moved.
    created_by: PersistentMap<String, PersistentSet<String>>,
    /// The children of each container whose create was taken back; activation always re-examines
    /// them, so they go dormant with their create.
    uncreated: PersistentMap<String, PersistentSet<String>>,
    /// Children activation examined, so cost gates count work rather than time.
    #[cfg(feature = "testkit")]
    activation_visits: Arc<std::sync::atomic::AtomicUsize>,
    /// Containers whose operations changed since activation was last brought in line with them.
    activity_dirty: PersistentSet<String>,
    admitted: PersistentSet<OpKey>,
    rendered: PersistentSet<OpKey>,
    chain_intact: bool,
    chain_last: Option<String>,
    /// Every actor with an applied group.
    actors: PersistentOrdSet<Arc<str>>,
    /// The last delivery of each id admission turned away, with why; none of its operations ever
    /// folds, and a later delivery of the id is judged afresh.
    refused: PersistentMap<String, Refusal>,
    /// Groups admission has examined: the work a cost gate counts.
    #[cfg(any(test, feature = "testkit"))]
    examined: std::cell::Cell<usize>,
}

impl Engine {
    /// A field with the declared root containers and no history.
    pub fn new(epoch: &str, containers: &[Container]) -> Result<Self, EngineError> {
        let mut engine = Self {
            epoch: epoch.to_owned(),
            lineage: [0; 32],
            roots: containers.to_vec(),
            root_kinds: containers
                .iter()
                .map(|container| (container.id.clone(), container.kind))
                .collect(),
            withheld: PersistentMap::default(),
            blocked: PersistentMap::default(),
            waiters: PersistentMap::default(),
            resolved: PersistentMap::default(),
            trusted: PersistentSet::default(),
            context: ContextClock::new(epoch.parse().unwrap_or(0)),
            ready: Vec::new(),
            reachable: PersistentMap::default(),
            order: PersistentVector::new(),
            symbolic_names: false,
            coverage: PersistentMap::default(),
            windows: PersistentMap::default(),
            skipped: PersistentMap::default(),
            slots: PersistentMap::default(),
            creates: PersistentMap::default(),
            container_names: PersistentMap::default(),
            op_container: PersistentMap::default(),
            references: PersistentMap::default(),
            active: PersistentSet::default(),
            owned: PersistentMap::default(),
            created_by: PersistentMap::default(),
            uncreated: PersistentMap::default(),
            #[cfg(feature = "testkit")]
            activation_visits: Arc::default(),
            activity_dirty: PersistentSet::default(),
            admitted: PersistentSet::default(),
            rendered: PersistentSet::default(),
            chain_intact: true,
            chain_last: None,
            actors: PersistentOrdSet::new(),
            refused: PersistentMap::default(),
            #[cfg(any(test, feature = "testkit"))]
            examined: std::cell::Cell::new(0),
        };
        for container in containers {
            engine.ensure_slot(&container.id, container.kind);
            engine.active.insert(container.id.clone());
        }
        Ok(engine)
    }

    /// The field a state image describes, with the declared root containers: its groups placed
    /// at the heights it gives them, its clock at the cut it names, and every context that clock
    /// names interned, each checked against the root it is filed under. Install costs what the
    /// image carries, never the history behind it.
    pub fn install(containers: &[Container], bytes: &[u8]) -> Result<Self, Refusal> {
        let image = crate::image::Image::decode(bytes).map_err(|error| error.refusal())?;
        let mut engine = Self::new(&image.epoch.to_string(), containers)
            .map_err(|_| Refusal::ContextMismatch)?
            .scoped(image.lineage);
        engine.learn_clock(&image.contexts, &image.nodes)?;
        engine.context.install(&image.clock);
        for fact in &image.learned {
            engine.context.learn(fact);
        }
        engine.chain_intact = false;
        for kept in image.groups {
            engine.install_group(kept);
        }
        for (container, sum) in &image.counts {
            engine.ensure_slot(container, ContainerKind::Count);
            if let Some(slot) = engine.slots.get_mut(container) {
                for state in [&mut slot.raw, &mut slot.out] {
                    if let KindState::Count(state) = state {
                        state.start(sum);
                    }
                }
            }
        }
        Ok(engine)
    }

    /// Learn the heights and cuts of placed groups an installed image did not carry, and the
    /// contexts they stood on, so a group whose witness names them resolves; every group waiting
    /// on such facts is judged again.
    pub fn learn(
        &mut self,
        facts: &[crate::image::Fact],
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Result<(), Refusal> {
        self.learn_clock(contexts, nodes)?;
        for fact in facts {
            self.context.learn(fact);
        }
        self.release(fold::UNLEARNED);
        self.drain();
        Ok(())
    }

    /// Whether the operation `id` (`actor:counter:ordinal`) belongs to a group below the cut of an
    /// image this engine was installed from.
    pub(crate) fn installed_below(&self, id: &str) -> bool {
        let mut parts = id.split(':');
        let (Some(actor), Some(counter)) = (parts.next(), parts.next()) else {
            return false;
        };
        match (fold::actor_bytes(actor), counter.parse::<u64>()) {
            (Some(actor), Ok(counter)) => self.context.installed(&actor, counter),
            _ => false,
        }
    }

    /// What a replica standing on an image needs to resolve `group`'s witness, read off this
    /// engine's clock as one learned section (`image::Learned`): the fact of every group the
    /// witness names, the contexts they stood on and those tries' nodes, each once. A named group
    /// this engine never placed is left out; the learner holds it or cannot judge the group.
    #[must_use]
    pub fn learned_for(&self, group: &Group) -> Vec<u8> {
        let mut facts = Vec::new();
        let mut contexts: Vec<([u8; 32], Vec<u8>)> = Vec::new();
        let mut nodes: Vec<Vec<u8>> = Vec::new();
        let mut filed: HashSet<Vec<u8>> = HashSet::default();
        for (actor, counter) in context::ContextClock::named(&group.witness) {
            let Some((fact, context)) = self.context.exported(actor, counter) else {
                continue;
            };
            if !facts.contains(&fact) {
                facts.push(fact);
            }
            let Some((root, summary, bodies)) = context else {
                continue;
            };
            if contexts.iter().any(|(held, _)| *held == root) {
                continue;
            }
            contexts.push((root, summary));
            for body in bodies {
                if filed.insert(body.clone()) {
                    nodes.push(body);
                }
            }
        }
        crate::image::Learned {
            facts,
            contexts: contexts
                .iter()
                .map(|(root, summary)| (*root, summary.as_slice()))
                .collect(),
            nodes: nodes.iter().map(Vec::as_slice).collect(),
        }
        .encode()
    }

    fn learn_clock(
        &mut self,
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Result<(), Refusal> {
        let mut stored =
            clock_tree::Stored::new(nodes.iter().copied()).ok_or(Refusal::NonCanonical)?;
        let scope = self.context.scope(&self.lineage);
        for (root, summary) in contexts {
            let tree = clock_tree::ClockTree::stored(summary, &mut stored)
                .ok_or(Refusal::ContextMismatch)?;
            if crate::checkpoint::context_digest(&scope, &tree.root()) != *root {
                return Err(Refusal::ContextMismatch);
            }
            self.context.intern(*root, tree);
        }
        Ok(())
    }

    /// The same field scoped to the canonical lineage key `lineage`: a group whose frame names
    /// another field's key is refused as `foreignField`. A new engine is scoped to the all-zero
    /// key, which no field derives.
    #[must_use]
    pub const fn scoped(mut self, lineage: [u8; 32]) -> Self {
        self.lineage = lineage;
        self
    }

    /// The canonical lineage key this field is scoped to, which a group authored for it carries.
    #[must_use]
    pub const fn lineage(&self) -> [u8; 32] {
        self.lineage
    }

    #[must_use]
    pub fn transaction(&self) -> EngineTxn<'_> {
        EngineTxn::new(self)
    }

    /// How many context roots this engine has digested, verifying groups or answering
    /// [`Self::context_root`]: a replay of groups already verified digests none.
    #[must_use]
    pub fn roots_derived(&self) -> usize {
        self.context.digests()
    }

    /// The causal-context root a group authored against this engine's state commits to.
    ///
    /// `None` while the engine holds a group whose actor is not a wire identity: the clock cannot
    /// represent that group, so no root derived here would name the set this engine actually has.
    /// The root is bound to the lineage this field is scoped to.
    #[must_use]
    pub fn context_root(&self) -> Option<[u8; 32]> {
        self.context.root(&self.lineage)
    }

    /// How many groups admission has examined: each delivery judged and each withheld group
    /// scheduled.
    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn groups_examined(&self) -> usize {
        self.examined.get()
    }

    /// The read work a sequence, text or tree container has spent since last asked, clearing it:
    /// what a cost gate counts in place of time.
    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn work(&self, container_id: &str) -> Option<Work> {
        match &self.slots.get(container_id)?.out {
            KindState::Text(state) => Some(state.work().take()),
            KindState::Tree(state) => Some(Work {
                visits: state.take_work(),
                ..Work::default()
            }),
            KindState::Sequence(state) => Some(Work {
                visits: state.take_work(),
                ..Work::default()
            }),
            _ => None,
        }
    }

    /// One applied group by its wire identity.
    #[must_use]
    pub fn group<'a>(&'a self, id: &'a GroupId) -> group::Group<'a> {
        group::Group { engine: self, id }
    }

    /// The witness of [`Self::context_root`] a group `actor` authors here carries: against the
    /// nearest base this engine holds, so its size is what changed since, not the clock's width.
    #[must_use]
    pub fn context_witness(&self, actor: &[u8; 16]) -> Option<crate::witness::Witness> {
        self.context.witness(actor)
    }

    /// One root or created container by its name.
    #[must_use]
    pub fn container<'a>(&'a self, id: &'a str) -> container::Container<'a> {
        container::Container { engine: self, id }
    }

    /// The rendered value of every active container.
    #[must_use]
    pub const fn materialized(&self) -> Materialized<'_> {
        Materialized { engine: self }
    }

    /// The text name of a production identity in the applied history.
    #[must_use]
    pub const fn names(&self) -> names::Names<'_> {
        names::Names { engine: self }
    }

    /// The change journal derivation from a kept baseline or an earlier engine.
    #[must_use]
    pub const fn changes(&self) -> Changes<'_> {
        Changes { engine: self }
    }

    /// Fold one delivered group into the materialized state.
    ///
    /// A group whose causal dependencies have not arrived is withheld and promoted when they do,
    /// so a caller may deliver in whatever order the transport produces. A group carrying a
    /// causal-context root is withheld the same way until this engine reaches the state that root
    /// names — which, for a root no delivery can produce here, is never. That is a refusal rather
    /// than a guess: placing a group whose author's view cannot be resolved would order it one way
    /// on this replica and another on one that could resolve it.
    /// Record that a projection of the text `container_id` as it stands has been written, so
    /// [`Materialized::text_unprojected`] reports only changes after it.
    pub fn text_projected(&mut self, container_id: &str) {
        if let Some(slot) = self.slots.get_mut(container_id) {
            if let KindState::Text(state) = &mut slot.out {
                state.projected();
            }
        }
    }

    pub fn deliver(&mut self, group: &Group) -> Result<(), EngineError> {
        self.deliver_as(group, false, Later::default());
        Ok(())
    }

    /// Deliver a group whose context root this replica verified when it first held it, so the
    /// root is not derived again: what rebuilding an engine from the frames a field keeps costs.
    pub fn deliver_trusted(&mut self, group: &Group) -> Result<(), EngineError> {
        self.deliver_as(group, true, Later::default());
        Ok(())
    }

    /// Deliver one group of an update, knowing the groups the update carries after it: a group
    /// naming one of those names work that cannot precede it.
    pub fn deliver_in(&mut self, group: &Group, trusted: bool, later: Later<'_>) {
        self.deliver_as(group, trusted, later);
    }

    fn deliver_as(&mut self, group: &Group, trusted: bool, later: Later<'_>) {
        if self.reachable.contains_key(&group.id)
            || self.withheld.contains_key(&group.id)
            || self.installed(&group.actor_id, &group.counter)
        {
            return;
        }
        // A refusal claims no identity: the refused bytes may have forged this id, so every
        // delivery is judged on its own bytes and answers only for itself.
        self.refused.remove(&group.id);
        let verdict = if group.epoch != self.epoch {
            Err(Refusal::ForeignEpoch)
        } else if group.lineage != self.lineage {
            Err(Refusal::ForeignField)
        } else {
            self.judge_delivery(group, later)
        };
        if let Err(refusal) = verdict {
            self.refuse(&group.id, refusal);
            return;
        }
        self.enqueue(group, trusted);
        self.drain();
    }

    #[cold]
    #[inline(never)]
    fn refuse(&mut self, group_id: &str, refusal: Refusal) {
        self.refused.insert(group_id.to_owned(), refusal);
    }

    /// Whether a delivered group is applied rather than withheld.
    #[must_use]
    pub fn applied(&self, group_id: &str) -> bool {
        self.reachable.contains_key(group_id)
            || group_id
                .split_once(':')
                .is_some_and(|(actor, counter)| self.installed(actor, counter))
    }

    /// Whether the group `actor:counter` lies below the cut an installed image placed.
    fn installed(&self, actor: &str, counter: &str) -> bool {
        fold::actor_bytes(actor)
            .zip(counter.parse::<u64>().ok())
            .is_some_and(|(actor, counter)| self.context.installed(&actor, counter))
    }

    /// The materialized value of every active container.
    #[must_use]
    pub fn observe(&self) -> Value {
        let mut output = serde_json::Map::new();
        for container in &self.roots {
            output.insert(
                container.id.clone(),
                self.slots[&container.id].out.observe(),
            );
        }
        for id in self.creates.keys() {
            if self.root_kinds.contains_key(id) || !self.active.contains(id) {
                continue;
            }
            if let Some(slot) = self.slots.get(id) {
                output.insert(id.clone(), slot.out.observe());
            }
        }
        Value::Object(output)
    }

    fn ensure_slot(&mut self, container_id: &str, kind: ContainerKind) {
        if self.slots.contains_key(container_id) {
            return;
        }
        self.slots.insert(container_id.to_owned(), Slot::new(kind));
    }
}
