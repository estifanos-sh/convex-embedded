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
use crate::token::{PositionAffinity, PositionAnchor, PositionKind, PositionTokenValue};
use crate::{ContainerId, ElementId, NodeId, OperationId, PositionId, ScalarId};

mod bind;
mod change;
pub use change::{touched_containers, ChangeBaseline};
mod context;
pub use context::empty_context_root;
mod fold;
mod sequence;
mod state;
mod text;
mod tree;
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

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedRegisterEntry {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedMapEntry {
    pub key: String,
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedSequenceEntry {
    pub element_id: String,
    pub production_element_id: Option<ElementId>,
    pub position_id: String,
    pub production_position_id: Option<PositionId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTreeEntry {
    pub node_id: String,
    pub production_node_id: Option<NodeId>,
    pub parent_node_id: Option<String>,
    pub production_parent_node_id: Option<NodeId>,
    pub position_id: String,
    pub production_position_id: Option<PositionId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextMark {
    pub key: String,
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextScalar {
    pub scalar_id: String,
    pub production_scalar_id: Option<ScalarId>,
    pub value: char,
    pub marks: Vec<MaterializedTextMark>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaterializedPositionAnchor<'a> {
    Start,
    End,
    Position(&'a str),
    Scalar(&'a str),
}

/// Why the engine refused a scenario rather than answering it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    /// A container kind this engine does not implement.
    /// A delivery named a group the scenario does not define.
    UnknownGroup(String),
    MissingTreePlacement(String),
    MissingProductionIdentity(String),
    UnknownPositionAnchor,
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownGroup(id) => write!(formatter, "delivery names unknown group {id}"),
            Self::MissingTreePlacement(id) => {
                write!(
                    formatter,
                    "rendered tree node {id} has no selected placement"
                )
            }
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

    #[must_use]
    pub fn contains_ordinary_group(&self, target: &crate::GroupId) -> bool {
        self.reachable.values().any(|group| {
            group
                .operation_id(0)
                .is_some_and(|operation| operation.group() == *target)
                && group
                    .operations
                    .iter()
                    .all(|operation| !matches!(operation, Operation::GroupVisibilityAssign { .. }))
        })
    }

    #[must_use]
    pub fn ordinary_group_visibility(&self, target: &crate::GroupId) -> Option<bool> {
        let bytes = target.as_bytes();
        let actor = crate::bytes::hex(&bytes[..16]);
        let counter = u64::from_be_bytes(bytes[16..].try_into().expect("group counter width"));
        self.contains_ordinary_group(target).then(|| {
            self.controls
                .get(&format!("{actor}:{counter}"))
                .is_none_or(|(_, shown)| *shown)
        })
    }

    #[must_use]
    pub fn ordinary_group_descendants_including(
        &self,
        target: &crate::GroupId,
    ) -> Vec<crate::GroupId> {
        let Some(target_record) = self.reachable.values().find(|group| {
            group
                .operation_id(0)
                .is_some_and(|operation| operation.group() == *target)
        }) else {
            return Vec::new();
        };
        self.reachable
            .values()
            .filter(|group| {
                group
                    .operations
                    .iter()
                    .all(|operation| !matches!(operation, Operation::GroupVisibilityAssign { .. }))
                    && (group.id == target_record.id || group.knows(target_record))
            })
            .filter_map(|group| group.operation_id(0).map(|operation| operation.group()))
            .collect()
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

    #[must_use]
    pub fn container_activity(&self, container_id: &str) -> Option<ContainerActivity> {
        if self.active.contains(container_id) {
            return Some(ContainerActivity::Active);
        }
        self.declared_kind(container_id)
            .map(|_| ContainerActivity::Dormant)
    }

    pub fn production_container_id(&self, container_id: &str) -> Result<ContainerId, EngineError> {
        self.creates
            .get(container_id)
            .and_then(|record| record.identity)
            .ok_or_else(|| EngineError::MissingProductionIdentity(container_id.to_owned()))
    }

    #[must_use]
    pub fn production_container_name(&self, container_id: &ContainerId) -> Option<&str> {
        self.creates.iter().find_map(|(name, record)| {
            (record.identity.as_ref() == Some(container_id)).then_some(name.as_str())
        })
    }

    #[must_use]
    pub fn production_node_name(&self, node_id: &NodeId) -> Option<&str> {
        self.order.iter().find_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .find_map(|(ordinal, operation)| {
                    let Operation::TreeInsert { node_id: name, .. } = operation else {
                        return None;
                    };
                    group
                        .operation_id(ordinal)
                        .map(NodeId::from_operation)
                        .filter(|candidate| candidate == node_id)
                        .map(|_| name.as_str())
                })
        })
    }

    #[must_use]
    pub fn container_kind(&self, container_id: &str) -> Option<ContainerKind> {
        self.declared_kind(container_id)
    }

    #[must_use]
    pub fn materialized_register(
        &self,
        container_id: &str,
    ) -> Option<Option<MaterializedRegisterEntry>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Register)?;
        let KindState::Register(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entry())
    }

    #[must_use]
    pub fn materialized_count(&self, container_id: &str) -> Option<String> {
        let slot = self.materialized_slot(container_id, ContainerKind::Count)?;
        let KindState::Count(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.value())
    }

    #[must_use]
    pub fn materialized_set(&self, container_id: &str) -> Option<Vec<CanonicalValue>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Set)?;
        let KindState::Set(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.values())
    }

    #[must_use]
    pub fn materialized_map(&self, container_id: &str) -> Option<Vec<MaterializedMapEntry>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Map)?;
        let KindState::Map(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
    }

    #[must_use]
    pub fn materialized_sequence(
        &self,
        container_id: &str,
    ) -> Option<Vec<MaterializedSequenceEntry>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
    }

    pub fn materialized_tree(
        &self,
        container_id: &str,
    ) -> Result<Option<Vec<MaterializedTreeEntry>>, EngineError> {
        let Some(slot) = self.materialized_slot(container_id, ContainerKind::Tree) else {
            return Ok(None);
        };
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        state.entries().map(Some)
    }

    #[must_use]
    pub fn materialized_text(&self, container_id: &str) -> Option<Vec<MaterializedTextScalar>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.scalars())
    }

    #[must_use]
    pub fn materialized_plain_text(
        &self,
        container_id: &str,
    ) -> Option<Vec<MaterializedTextScalar>> {
        let slot = self.materialized_slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.plain_scalars())
    }

    pub fn materialized_position_index(
        &self,
        container_id: &str,
        parent_node_id: Option<&str>,
        kind: PositionKind,
        affinity: PositionAffinity,
        anchor: MaterializedPositionAnchor<'_>,
    ) -> Result<Option<usize>, EngineError> {
        let slot_kind = match kind {
            PositionKind::Sequence => ContainerKind::Sequence,
            PositionKind::Text => ContainerKind::Text,
            PositionKind::Tree => ContainerKind::Tree,
        };
        let Some(slot) = self.materialized_slot(container_id, slot_kind) else {
            return Ok(None);
        };
        let index = match (&slot.out, kind, anchor) {
            (_, _, MaterializedPositionAnchor::Start) => Some(0),
            (
                KindState::Sequence(state),
                PositionKind::Sequence,
                MaterializedPositionAnchor::End,
            ) => Some(state.entries().len()),
            (KindState::Text(state), PositionKind::Text, MaterializedPositionAnchor::End) => {
                Some(state.scalars().len())
            }
            (KindState::Tree(state), PositionKind::Tree, MaterializedPositionAnchor::End) => Some(
                state
                    .entries()?
                    .iter()
                    .filter(|entry| entry.parent_node_id.as_deref() == parent_node_id)
                    .count(),
            ),
            (
                KindState::Sequence(state),
                PositionKind::Sequence,
                MaterializedPositionAnchor::Position(anchor),
            ) => state.position_index(anchor, affinity),
            (
                KindState::Text(state),
                PositionKind::Text,
                MaterializedPositionAnchor::Scalar(anchor),
            ) => state.position_index(anchor, affinity),
            (
                KindState::Tree(state),
                PositionKind::Tree,
                MaterializedPositionAnchor::Position(anchor),
            ) => state.position_index(parent_node_id, anchor, affinity),
            (
                _,
                _,
                MaterializedPositionAnchor::Position(_) | MaterializedPositionAnchor::Scalar(_),
            ) => None,
            _ => unreachable!("the slot kind was checked"),
        };
        index.ok_or(EngineError::UnknownPositionAnchor).map(Some)
    }

    pub fn materialized_position_token_index(
        &self,
        container_id: &str,
        parent_node_id: Option<&str>,
        token: &PositionTokenValue,
    ) -> Result<Option<usize>, EngineError> {
        let anchor = match &token.anchor {
            PositionAnchor::Start => MaterializedPositionAnchor::Start,
            PositionAnchor::End => MaterializedPositionAnchor::End,
            PositionAnchor::Position(bytes) => {
                let anchor = self
                    .operation_name_by_production_bytes(bytes)
                    .ok_or(EngineError::UnknownPositionAnchor)?;
                MaterializedPositionAnchor::Position(anchor)
            }
            PositionAnchor::Scalar(bytes) => {
                let anchor = self
                    .scalar_name_by_production_bytes(bytes)
                    .ok_or(EngineError::UnknownPositionAnchor)?;
                return self.materialized_position_index(
                    container_id,
                    parent_node_id,
                    token.kind,
                    token.affinity,
                    MaterializedPositionAnchor::Scalar(&anchor),
                );
            }
        };
        self.materialized_position_index(
            container_id,
            parent_node_id,
            token.kind,
            token.affinity,
            anchor,
        )
    }

    fn operation_name_by_production_bytes(&self, bytes: &[u8; 25]) -> Option<&str> {
        self.order.iter().find_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .find_map(|(ordinal, operation)| {
                    group
                        .operation_id(ordinal)
                        .filter(|id| id.as_bytes() == bytes)
                        .map(|_| operation.id())
                })
        })
    }

    fn scalar_name_by_production_bytes(&self, bytes: &[u8; 27]) -> Option<String> {
        let operation = self.operation_name_by_production_bytes(bytes[..25].try_into().ok()?)?;
        let offset = u16::from_be_bytes(bytes[25..].try_into().ok()?);
        Some(format!("{operation}/{offset}"))
    }

    fn materialized_slot(&self, container_id: &str, kind: ContainerKind) -> Option<&Slot> {
        (self.active.contains(container_id) && self.declared_kind(container_id) == Some(kind))
            .then(|| &self.slots[container_id])
    }

    fn ensure_slot(&mut self, container_id: &str, kind: ContainerKind) {
        if self.slots.contains_key(container_id) {
            return;
        }
        self.slots.insert(container_id.to_owned(), Slot::new(kind));
    }

    fn declared_kind(&self, container_id: &str) -> Option<ContainerKind> {
        self.root_kinds
            .get(container_id)
            .copied()
            .or_else(|| self.creates.get(container_id).map(|record| record.kind))
    }
}
