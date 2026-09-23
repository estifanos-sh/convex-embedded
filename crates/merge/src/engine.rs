//! The incremental merge engine: materialized state that one operation extends.
//!
//! [`crate::evaluate`] is the oracle. It replays every operation of every group on every read,
//! which is the right shape for a conformance subject and the wrong shape for a product: a text
//! field is read on every index-addressed edit, so a replaying evaluator turns a document's edit
//! cost into the square of its history.
//!
//! This module keeps the answer instead of the derivation. A delivered group is folded into
//! per-container state once, and a read renders that state. The reference decides what the answer
//! is; `tests/engine_differential.rs` is what holds the two together.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
    sync::Arc,
};

use serde_json::Value;

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
};
use crate::{ContainerId, GroupId, OperationId};

mod bind;
mod change;
pub use change::{touched_containers, ChangeBaseline, Changes};
mod container;
mod context;
pub use context::empty_context_root;
mod fold;
mod group;
mod materialized;
pub use materialized::{
    Materialized, MaterializedMapEntry, MaterializedPositionAnchor, MaterializedRegisterEntry,
    MaterializedSequenceEntry, MaterializedTextMark, MaterializedTextScalar, MaterializedTreeEntry,
};
mod names;
mod sequence;
mod state;
mod text;
mod tree;
mod tree_read;
pub use tree_read::TreeRead;
mod view;

use context::ContextClock;
use sequence::SequenceState;
use state::{CountState, MapState, RegisterState, SetState};
use text::{MarkWindow, TextState};
use tree::TreeState;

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
enum Closure {
    Prefix,
    Clock(HashMap<[u8; 16], u64>),
    Explicit(HashSet<Arc<str>>),
}

struct GroupRecord {
    id: Arc<str>,
    actor: Arc<str>,
    counter: Arc<str>,
    /// The wire identity behind `actor` and `counter`, when they spell one.
    actor_key: Option<[u8; 16]>,
    counter_number: Option<u64>,
    identity: Option<crate::GroupId>,
    height: usize,
    sequence: usize,
    dependencies: Vec<String>,
    operations: Vec<Operation>,
    closure: Closure,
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
                        through.get(&actor).is_some_and(|last| counter <= *last)
                    })
            }
            Closure::Explicit(ids) => ids.contains(&other.id),
        }
    }

    fn operation_id(&self, ordinal: usize) -> Option<OperationId> {
        Some(OperationId::from_parts(
            self.identity?,
            u8::try_from(ordinal).ok()?,
        ))
    }
}

type OpKey = (Arc<str>, usize);

#[derive(Clone)]
struct OpRef {
    group: Arc<GroupRecord>,
    ordinal: usize,
}

impl OpRef {
    fn operation(&self) -> &Operation {
        &self.group.operations[self.ordinal]
    }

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
        Operation::RegisterAssign { value, .. }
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
        Operation::RegisterAssign { .. } => Some(ContainerKind::Register),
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
        | Operation::GroupVisibilityAssign { .. } => None,
    }
}

#[derive(Clone)]
enum KindState {
    Register(RegisterState),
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
            ContainerKind::Register => Self::Register(RegisterState::default()),
        }
    }

    fn observe(&self) -> Value {
        match self {
            Self::Register(state) => state.observe(),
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
            Self::Register(state) => state.is_materialized(id),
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
            Self::Register(state) => Some(state.take_moved()),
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
}

/// One field's materialized state, extended one group at a time.
#[derive(Clone)]
pub struct Engine {
    epoch: String,
    roots: Vec<Container>,
    root_kinds: HashMap<String, ContainerKind>,
    withheld: HashMap<String, Group>,
    blocked: HashMap<String, HashSet<String>>,
    waiters: HashMap<String, Vec<String>>,
    /// Groups held because their causal-context root names a state this engine has never been in.
    unresolved: Vec<String>,
    /// What a ready group's context root resolved to when it was scheduled, for its promotion.
    resolved: HashMap<String, context::Context>,
    /// Withheld groups delivered as trusted, whose roots are not derived when they resolve.
    trusted: HashSet<String>,
    context: ContextClock,
    ready: Vec<String>,
    reachable: HashMap<String, Arc<GroupRecord>>,
    order: Vec<Arc<GroupRecord>>,
    /// The winning `GroupVisibilityAssign` per target group.
    controls: HashMap<String, (Priority, bool)>,
    /// Groups whose operations are currently counted.
    registered: HashSet<String>,
    coverage: HashMap<String, Vec<String>>,
    windows: HashMap<String, Arc<MarkWindow>>,
    slots: HashMap<String, Slot>,
    creates: HashMap<String, CreateRecord>,
    op_container: HashMap<String, String>,
    references: HashMap<String, HashSet<OpKey>>,
    active: HashSet<String>,
    /// The dynamic containers each container's operations publish, by the owner's container. A
    /// container whose create was taken back stays listed: activation reads it as dormant.
    owned: HashMap<String, HashSet<String>>,
    /// Containers whose operations changed since activation was last brought in line with them.
    activity_dirty: HashSet<String>,
    admitted: HashSet<OpKey>,
    rendered: HashSet<OpKey>,
    chain_intact: bool,
    chain_last: Option<String>,
    /// Every actor with an applied group.
    actors: BTreeSet<Arc<str>>,
}

impl Engine {
    /// A field with the declared root containers and no history.
    pub fn new(epoch: &str, containers: &[Container]) -> Result<Self, EngineError> {
        let mut engine = Self {
            epoch: epoch.to_owned(),
            roots: containers.to_vec(),
            root_kinds: containers
                .iter()
                .map(|container| (container.id.clone(), container.kind))
                .collect(),
            withheld: HashMap::new(),
            blocked: HashMap::new(),
            waiters: HashMap::new(),
            unresolved: Vec::new(),
            resolved: HashMap::new(),
            trusted: HashSet::new(),
            context: ContextClock::new(epoch.parse().unwrap_or(0)),
            ready: Vec::new(),
            reachable: HashMap::new(),
            order: Vec::new(),
            controls: HashMap::new(),
            registered: HashSet::new(),
            coverage: HashMap::new(),
            windows: HashMap::new(),
            slots: HashMap::new(),
            creates: HashMap::new(),
            op_container: HashMap::new(),
            references: HashMap::new(),
            active: HashSet::new(),
            owned: HashMap::new(),
            activity_dirty: HashSet::new(),
            admitted: HashSet::new(),
            rendered: HashSet::new(),
            chain_intact: true,
            chain_last: None,
            actors: BTreeSet::new(),
        };
        for container in containers {
            engine.ensure_slot(&container.id, container.kind);
            engine.active.insert(container.id.clone());
        }
        Ok(engine)
    }

    /// The causal-context root a group authored against this engine's state commits to.
    ///
    /// `None` while the engine holds a group whose actor is not a wire identity: the clock cannot
    /// represent that group, so no root derived here would name the set this engine actually has.
    #[must_use]
    pub fn context_root(&self) -> Option<[u8; 32]> {
        self.context.root()
    }

    /// The leaves [`Self::context_root`] digests, for the frame that commits to it.
    #[must_use]
    pub fn context_leaves(&self) -> Option<Vec<crate::checkpoint::ActorClockLeaf>> {
        self.context.leaves()
    }

    /// One applied group by its wire identity.
    #[must_use]
    pub fn group<'a>(&'a self, id: &'a GroupId) -> group::Group<'a> {
        group::Group { engine: self, id }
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
    pub fn deliver(&mut self, group: &Group) -> Result<(), EngineError> {
        self.deliver_as(group, false);
        Ok(())
    }

    /// Deliver a group whose context root this replica verified when it first held it, so the
    /// root is not derived again: what rebuilding an engine from the frames a field keeps costs.
    pub fn deliver_trusted(&mut self, group: &Group) -> Result<(), EngineError> {
        self.deliver_as(group, true);
        Ok(())
    }

    fn deliver_as(&mut self, group: &Group, trusted: bool) {
        if group.epoch != self.epoch
            || self.reachable.contains_key(&group.id)
            || self.withheld.contains_key(&group.id)
        {
            return;
        }
        self.enqueue(group, trusted);
        self.drain();
    }

    /// Whether a delivered group is applied rather than withheld.
    #[must_use]
    pub fn applied(&self, group_id: &str) -> bool {
        self.reachable.contains_key(group_id)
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
