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
//!
//! Sequence and tree containers are not implemented. They are refused rather than approximated,
//! because a plausible wrong order is worse than a stated gap.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
};

use serde_json::Value;

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation, Scenario,
};

mod bind;
mod context;
mod fold;
mod state;
mod text;
mod view;

use context::ContextClock;
use state::{CountState, MapState, RegisterState, SetState};
use text::{MarkWindow, TextState};

/// Why the engine refused a scenario rather than answering it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    /// A container kind this engine does not implement.
    UnsupportedKind(ContainerKind),
    /// A delivery named a group the scenario does not define.
    UnknownGroup(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedKind(kind) => {
                write!(formatter, "engine does not implement {kind:?} containers")
            }
            Self::UnknownGroup(id) => write!(formatter, "delivery names unknown group {id}"),
        }
    }
}

impl std::error::Error for EngineError {}

fn supported(kind: ContainerKind) -> Result<(), EngineError> {
    match kind {
        ContainerKind::Sequence | ContainerKind::Tree => Err(EngineError::UnsupportedKind(kind)),
        _ => Ok(()),
    }
}

fn compare_decimal(left: &str, right: &str) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn canonical_key(value: &CanonicalValue) -> String {
    serde_json::to_string(value).expect("canonical values serialize")
}

/// The priority order of `law:crdt-identity-v1`, spelled in the fixture's decimal fields.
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
/// promoted earlier", so the common single-writer history needs no per-group set at all. Anything
/// else pays for an explicit one.
enum Closure {
    Prefix,
    Explicit(HashSet<Arc<str>>),
}

struct GroupRecord {
    id: Arc<str>,
    actor: Arc<str>,
    counter: Arc<str>,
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
            Closure::Explicit(ids) => ids.contains(&other.id),
        }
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

fn operation_kind(operation: &Operation) -> Option<ContainerKind> {
    match operation {
        Operation::ContainerCreate { kind, .. } => Some(*kind),
        Operation::SequenceInsert { .. }
        | Operation::SequenceMove { .. }
        | Operation::SequenceRetract { .. } => Some(ContainerKind::Sequence),
        Operation::TreeInsert { .. }
        | Operation::TreeMove { .. }
        | Operation::TreeRetract { .. } => Some(ContainerKind::Tree),
        _ => None,
    }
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
        _ => None,
    }
}

#[derive(Clone)]
enum KindState {
    Register(RegisterState),
    Count(CountState),
    Set(SetState),
    Map(MapState),
    Text(Box<TextState>),
}

impl KindState {
    fn new(kind: ContainerKind) -> Self {
        match kind {
            ContainerKind::Count => Self::Count(CountState::default()),
            ContainerKind::Set => Self::Set(SetState::default()),
            ContainerKind::Map => Self::Map(MapState::default()),
            ContainerKind::Text => Self::Text(Box::default()),
            _ => Self::Register(RegisterState::default()),
        }
    }

    fn observe(&self) -> Value {
        match self {
            Self::Register(state) => state.observe(),
            Self::Count(state) => state.observe(),
            Self::Set(state) => state.observe(),
            Self::Map(state) => state.observe(),
            Self::Text(state) => state.observe(),
        }
    }

    fn is_materialized(&self, id: &str) -> bool {
        match self {
            Self::Register(state) => state.is_materialized(id),
            Self::Set(state) => state.is_materialized(id),
            Self::Map(state) => state.is_materialized(id),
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
    text_containers: usize,
}

impl Engine {
    /// A field with the declared root containers and no history.
    pub fn new(epoch: &str, containers: &[Container]) -> Result<Self, EngineError> {
        for container in containers {
            supported(container.kind)?;
        }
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
            text_containers: 0,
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

    /// Fold one delivered group into the materialized state.
    ///
    /// A group whose causal dependencies have not arrived is withheld and promoted when they do,
    /// so a caller may deliver in whatever order the transport produces. A group carrying a
    /// causal-context root is withheld the same way until this engine reaches the state that root
    /// names — which, for a root no delivery can produce here, is never. That is a refusal rather
    /// than a guess: placing a group whose author's view cannot be resolved would order it one way
    /// on this replica and another on one that could resolve it.
    pub fn deliver(&mut self, group: &Group) -> Result<(), EngineError> {
        for operation in &group.operations {
            if let Some(kind) = operation_kind(operation) {
                supported(kind)?;
            }
        }
        if group.epoch != self.epoch
            || self.reachable.contains_key(&group.id)
            || self.withheld.contains_key(&group.id)
        {
            return Ok(());
        }
        self.enqueue(group);
        self.drain();
        Ok(())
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
        if kind == ContainerKind::Text {
            self.text_containers += 1;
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

/// Evaluate a scenario through the engine rather than through the reference replay.
pub fn evaluate(scenario: &Scenario, delivery: &[String]) -> Result<Value, EngineError> {
    let mut engine = Engine::new(&scenario.epoch, &scenario.containers)?;
    let definitions: HashMap<&str, &Group> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    for id in delivery {
        let group = definitions
            .get(id.as_str())
            .ok_or_else(|| EngineError::UnknownGroup(id.clone()))?;
        engine.deliver(group)?;
    }
    Ok(engine.observe())
}

#[cfg(test)]
mod tests {
    use super::{Engine, EngineError};
    use crate::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation, Scenario};
    use serde_json::json;

    fn scenario(containers: Vec<Container>, groups: Vec<Group>) -> Scenario {
        Scenario {
            format: "convex-crdt-scenario/v1".to_owned(),
            law: "engine.unit".to_owned(),
            name: "unit".to_owned(),
            epoch: "1".to_owned(),
            containers,
            groups,
            deliveries: Vec::new(),
            prefixes: Vec::new(),
            expected: serde_json::Value::Null,
        }
    }

    fn counter(id: &str, delta: &str) -> Group {
        Group {
            id: id.to_owned(),
            actor_id: "alice".to_owned(),
            counter: "1".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: Vec::new(),
            context_root: None,
            operations: vec![Operation::CountAdd {
                id: format!("{id}:0"),
                container_id: "cnt".to_owned(),
                delta: delta.to_owned(),
            }],
        }
    }

    /// The engine has to be able to live wherever the store puts it, and a reference count that
    /// pins it to one thread is the kind of thing only a compile-time check catches.
    #[test]
    fn the_engine_can_cross_a_thread_boundary() {
        fn assert_send<T: Send>() {}
        assert_send::<Engine>();
    }

    #[test]
    fn a_delivery_naming_a_group_the_scenario_lacks_is_refused() {
        let scenario = scenario(
            vec![Container {
                id: "cnt".to_owned(),
                kind: ContainerKind::Count,
            }],
            Vec::new(),
        );
        assert_eq!(
            super::evaluate(&scenario, &["missing".to_owned()]),
            Err(EngineError::UnknownGroup("missing".to_owned()))
        );
    }

    #[test]
    fn an_unimplemented_root_kind_is_refused_before_anything_is_answered() {
        for kind in [ContainerKind::Sequence, ContainerKind::Tree] {
            let scenario = scenario(
                vec![Container {
                    id: "ord".to_owned(),
                    kind,
                }],
                Vec::new(),
            );
            assert_eq!(
                super::evaluate(&scenario, &[]),
                Err(EngineError::UnsupportedKind(kind))
            );
        }
    }

    /// A transport may hand the same group over twice. Counting it twice would be a silent
    /// divergence rather than a failure, so it is pinned.
    #[test]
    fn redelivering_a_group_changes_nothing() {
        let containers = vec![Container {
            id: "cnt".to_owned(),
            kind: ContainerKind::Count,
        }];
        let group = counter("alice:1", "5");
        let mut engine = Engine::new("1", &containers).expect("engine opens");
        engine.deliver(&group).expect("first delivery");
        engine.deliver(&group).expect("second delivery");
        assert_eq!(
            engine.observe(),
            json!({ "cnt": { "kind": "count", "value": "5" } })
        );
    }

    /// A group authored against another epoch is not this field's history at all.
    #[test]
    fn a_foreign_epoch_group_contributes_nothing() {
        let containers = vec![Container {
            id: "cnt".to_owned(),
            kind: ContainerKind::Count,
        }];
        let mut group = counter("alice:1", "5");
        group.epoch = "2".to_owned();
        let mut engine = Engine::new("1", &containers).expect("engine opens");
        engine.deliver(&group).expect("delivery is accepted");
        assert_eq!(
            engine.observe(),
            json!({ "cnt": { "kind": "count", "value": "0" } })
        );
    }

    /// A register with no history reads as its kind's empty value, not as an absent container.
    #[test]
    fn an_untouched_root_still_reads_as_its_empty_value() {
        let containers = vec![
            Container {
                id: "reg".to_owned(),
                kind: ContainerKind::Register,
            },
            Container {
                id: "st".to_owned(),
                kind: ContainerKind::Set,
            },
        ];
        let engine = Engine::new("1", &containers).expect("engine opens");
        assert_eq!(
            engine.observe(),
            json!({
                "reg": { "kind": "register", "assigned": false },
                "st": { "kind": "set", "values": [] },
            })
        );
    }

    /// Delivery order is the transport's, not the history's: a group whose cause has not arrived
    /// waits and then lands.
    #[test]
    fn a_group_delivered_before_its_dependency_is_held_and_then_folded() {
        let containers = vec![Container {
            id: "reg".to_owned(),
            kind: ContainerKind::Register,
        }];
        let assign = |id: &str, counter: &str, value: &str, dependencies: Vec<String>| Group {
            id: id.to_owned(),
            actor_id: "alice".to_owned(),
            counter: counter.to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: dependencies,
            context_root: None,
            operations: vec![Operation::RegisterAssign {
                id: format!("{id}:0"),
                container_id: "reg".to_owned(),
                value: CanonicalValue::String {
                    value: value.to_owned(),
                },
            }],
        };
        let first = assign("alice:1", "1", "first", Vec::new());
        let second = assign("alice:2", "2", "second", vec!["alice:1".to_owned()]);
        let mut engine = Engine::new("1", &containers).expect("engine opens");
        engine.deliver(&second).expect("held");
        assert_eq!(
            engine.observe(),
            json!({ "reg": { "kind": "register", "assigned": false } }),
            "a group whose dependency is absent contributes nothing"
        );
        engine.deliver(&first).expect("released");
        assert_eq!(
            engine.observe(),
            json!({
                "reg": {
                    "kind": "register",
                    "assigned": true,
                    "value": { "type": "string", "value": "second" }
                }
            })
        );
    }
}
