//! The same differential, over histories the corpus does not contain.
//!
//! The normative corpus is 49 hand-written cases, and a hand-written corpus covers the rules
//! someone thought to write down. It does not, for instance, contain two groups by one actor at
//! equal causal height, so deleting the counter comparison from the engine's priority order passes
//! every one of them. This file generates histories instead: three actors, deliberate concurrency,
//! hidden groups, dynamic containers that come and go, and text with marks — every anchor and
//! target authored against the view the reference itself reports, so that each one is a name a
//! real author could have written.
//!
//! The reference remains the oracle. Nothing here asserts an expected value; it asserts only that
//! the engine and the reference cannot be told apart.

#[allow(dead_code)]
#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

#[path = "support/reference.rs"]
mod reference;

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, ContainerOwner, Group, MarkBoundaryAffinity,
    Operation, Scenario, TextMarkAffinity,
};

/// A deterministic generator, so a failing history is named by its seed and replays exactly.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0, "an empty range has nothing to choose");
        usize::try_from(self.next() % u64::try_from(bound).unwrap()).unwrap()
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

const ACTORS: [&str; 3] = ["alice", "bob", "carol"];
const KEYS: [&str; 3] = ["one", "two", "three"];

fn root_containers() -> Vec<Container> {
    [
        ("reg", ContainerKind::Register),
        ("cnt", ContainerKind::Count),
        ("st", ContainerKind::Set),
        ("mp", ContainerKind::Map),
        ("tx", ContainerKind::Text),
        ("sq", ContainerKind::Sequence),
        ("tr", ContainerKind::Tree),
    ]
    .into_iter()
    .map(|(id, kind)| Container {
        id: id.to_owned(),
        kind,
    })
    .collect()
}

fn value(rng: &mut Rng) -> CanonicalValue {
    match rng.below(4) {
        0 => CanonicalValue::Null,
        1 => CanonicalValue::Boolean {
            value: rng.chance(50),
        },
        2 => CanonicalValue::String {
            value: KEYS[rng.below(KEYS.len())].to_owned(),
        },
        _ => CanonicalValue::Integer {
            value: rng.below(4).to_string(),
        },
    }
}

fn boundary(rng: &mut Rng) -> MarkBoundaryAffinity {
    if rng.chance(50) {
        MarkBoundaryAffinity::Fixed
    } else {
        MarkBoundaryAffinity::Expand
    }
}

fn closure(scenario: &Scenario, dependencies: &[String]) -> Vec<String> {
    let definitions: HashMap<&str, &Group> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = dependencies.to_vec();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(group) = definitions.get(id.as_str()) {
            pending.extend(group.dependency_group_ids.iter().cloned());
        }
    }
    seen.into_iter().collect()
}

/// What the author of this group can see: which containers exist for it, and what the one text
/// container currently shows it.
#[derive(Default)]
struct View {
    registers: Vec<String>,
    maps: Vec<String>,
    text: Vec<String>,
    /// Element and node identities, which double as the placement anchors that later operations
    /// name: an insert's operation id, element id, and position id are one value.
    sequence: Vec<String>,
    tree: Vec<String>,
    /// Each node paired with the nodes beneath it. Moving a node under one of its own descendants
    /// is the only way to reach a parent cycle, and concurrency alone does not find it.
    tree_descendants: HashMap<String, Vec<String>>,
}

/// Exactly one text container per field, deliberately.
///
/// A second one is unreachable through the reference: `mark_coverage` builds its author topology
/// from the whole causal view rather than from the mark's own container, and then looks the
/// resulting boundary anchor up in the container-scoped topology, so a boundary that lands on
/// another container's scalar panics on `expand start anchor belongs to topology`. That is a
/// defect in the oracle, reported rather than worked around; the generator stays inside the shape
/// the oracle can answer.
fn author_view(scenario: &Scenario, dependencies: &[String]) -> View {
    let Value::Object(containers) = reference::evaluate(scenario, &closure(scenario, dependencies))
    else {
        return View::default();
    };
    let mut view = View::default();
    let mut names: Vec<(String, Value)> = containers.into_iter().collect();
    names.sort_by(|left, right| left.0.cmp(&right.0));
    for (id, state) in names {
        match state.get("kind").and_then(Value::as_str) {
            Some("register") => view.registers.push(id),
            Some("map") => view.maps.push(id),
            Some("sequence") => {
                view.sequence = state
                    .get("elements")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.get("id").and_then(Value::as_str))
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
            }
            Some("tree") => {
                let mut nodes = Vec::new();
                collect_tree_nodes(state.get("roots"), &mut nodes, &mut view.tree_descendants);
                view.tree = nodes;
            }
            Some("text") => {
                view.text = state
                    .get("scalars")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
            }
            _ => {}
        }
    }
    view
}

struct Builder {
    scenario: Scenario,
    counters: HashMap<String, u64>,
    dynamics: usize,
    rng: Rng,
}

impl Builder {
    fn new(seed: u64) -> Self {
        Self {
            scenario: Scenario {
                law: "engine.random".to_owned(),
                name: format!("random-{seed}"),
                epoch: "1".to_owned(),
                containers: root_containers(),
                groups: Vec::new(),
                deliveries: Vec::new(),
                prefixes: Vec::new(),
                expected: Value::Null,
            },
            counters: HashMap::new(),
            dynamics: 0,
            rng: Rng(seed | 1),
        }
    }

    fn dependencies(&mut self) -> Vec<String> {
        let existing: Vec<String> = self
            .scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        if existing.is_empty() {
            return Vec::new();
        }
        // Half the histories are chains, because a chain is what one writer produces and is the
        // shape the engine takes its frozen-view shortcut on. Generating only concurrent
        // histories would leave that shortcut unexercised.
        if self.rng.chance(45) {
            return vec![existing[existing.len() - 1].clone()];
        }
        let wanted = 1 + self.rng.below(2.min(existing.len()));
        let mut chosen: Vec<String> = Vec::new();
        for _ in 0..wanted {
            let candidate = existing[self.rng.below(existing.len())].clone();
            if !chosen.contains(&candidate) {
                chosen.push(candidate);
            }
        }
        chosen
    }

    fn group(&mut self) {
        let actor = ACTORS[self.rng.below(ACTORS.len())].to_owned();
        let counter = {
            let next = self.counters.entry(actor.clone()).or_insert(0);
            *next += 1;
            *next
        };
        let id = format!("{actor}:{counter}");
        let dependencies = self.dependencies();
        let view = author_view(&self.scenario, &dependencies);
        let operations = if !self.scenario.groups.is_empty() && self.rng.chance(15) {
            self.visibility(&id)
        } else if self.rng.chance(15) {
            self.creation(&id, &view)
        } else {
            self.ordinary(&id, &view)
        };
        self.scenario.groups.push(Group {
            id,
            actor_id: actor,
            counter: counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: dependencies,
            context_root: None,
            context: Vec::new(),
            operations,
        });
    }

    /// A sole-operation control group, which is how visibility is authored.
    fn visibility(&mut self, id: &str) -> Vec<Operation> {
        let target = self.scenario.groups[self.rng.below(self.scenario.groups.len())]
            .id
            .clone();
        vec![Operation::GroupVisibilityAssign {
            id: format!("{id}:0"),
            group_id: target,
            visible: self.rng.chance(35),
        }]
    }

    /// A dynamic container, published exactly once by the operation that owns it — into whichever
    /// map the author can currently see, so ownership nests.
    fn creation(&mut self, id: &str, view: &View) -> Vec<Operation> {
        let container = format!("dyn{}", self.dynamics);
        self.dynamics += 1;
        let kind = if self.rng.chance(50) {
            ContainerKind::Register
        } else {
            ContainerKind::Map
        };
        let host = view.maps[self.rng.below(view.maps.len())].clone();
        let key = KEYS[self.rng.below(KEYS.len())].to_owned();
        let mut operations = vec![
            Operation::ContainerCreate {
                id: format!("{id}:0"),
                kind,
                owner: ContainerOwner {
                    operation_id: format!("{id}:1"),
                    path: Vec::new(),
                },
            },
            Operation::MapAssign {
                id: format!("{id}:1"),
                container_id: host.clone(),
                key: key.clone(),
                value: CanonicalValue::Container {
                    container_id: container.clone(),
                    kind,
                },
            },
        ];
        // Sometimes retract the publication in the same group. The retraction's frozen view
        // includes the assignment two ordinals back, so the container is born already unowned —
        // which is the one place a mid-group activation would be read too early.
        if self.rng.chance(35) {
            operations.push(Operation::MapRetract {
                id: format!("{id}:2"),
                container_id: host,
                key,
            });
        }
        let ordinal = operations.len();
        operations.push(match kind {
            ContainerKind::Map => Operation::MapAssign {
                id: format!("{id}:{ordinal}"),
                container_id: container,
                key: KEYS[self.rng.below(KEYS.len())].to_owned(),
                value: value(&mut self.rng),
            },
            _ => Operation::RegisterAssign {
                id: format!("{id}:{ordinal}"),
                container_id: container,
                value: value(&mut self.rng),
            },
        });
        operations
    }

    fn ordinary(&mut self, id: &str, view: &View) -> Vec<Operation> {
        let count = 1 + self.rng.below(3);
        let mut operations = Vec::new();
        let mut run: Vec<String> = Vec::new();
        // A retraction earlier in the same group is already in the author's view, so a later mark
        // in that group cannot name what it removed.
        let mut spent: HashSet<String> = HashSet::new();
        for ordinal in 0..count {
            let op_id = format!("{id}:{ordinal}");
            operations.push(self.operation(op_id, view, &mut run, &mut spent));
        }
        operations
    }

    fn operation(
        &mut self,
        op_id: String,
        view: &View,
        run: &mut Vec<String>,
        spent: &mut HashSet<String>,
    ) -> Operation {
        match self.rng.below(21) {
            0 => Operation::CountAdd {
                id: op_id,
                container_id: "cnt".to_owned(),
                delta: format!(
                    "{}{}",
                    if self.rng.chance(30) { "-" } else { "" },
                    1 + self.rng.below(5)
                ),
            },
            1 => Operation::SetAdd {
                id: op_id,
                container_id: "st".to_owned(),
                value: value(&mut self.rng),
            },
            2 => Operation::SetRetract {
                id: op_id,
                container_id: "st".to_owned(),
                value: value(&mut self.rng),
            },
            3 => Operation::MapAssign {
                id: op_id,
                container_id: view.maps[self.rng.below(view.maps.len())].clone(),
                key: KEYS[self.rng.below(KEYS.len())].to_owned(),
                value: value(&mut self.rng),
            },
            4 => Operation::MapRetract {
                id: op_id,
                container_id: view.maps[self.rng.below(view.maps.len())].clone(),
                key: KEYS[self.rng.below(KEYS.len())].to_owned(),
            },
            5 | 6 => self.text_insert(op_id, view, run),
            7 => self.text_retract(op_id, view, spent),
            8 | 9 | 19 | 20 => self.text_mark(op_id, view, run, spent),
            10 | 11 => self.sequence_insert(op_id, view),
            12 => self.sequence_move(op_id, view),
            13 => self.sequence_retract(op_id, view),
            14 | 15 => self.tree_insert(op_id, view),
            16 => self.tree_move(op_id, view),
            18 => self.tree_cycle_move(op_id, view),
            17 => self.tree_retract(op_id, view),
            _ => unreachable!("the generator covers its own range"),
        }
    }

    fn register(&mut self, op_id: String, view: &View) -> Operation {
        Operation::RegisterAssign {
            id: op_id,
            container_id: view.registers[self.rng.below(view.registers.len())].clone(),
            value: value(&mut self.rng),
        }
    }

    /// An element placed at a gap the author can see. Anchoring to an element names that element's
    /// insert placement, which stays a legal anchor even after the element is moved away from it.
    fn sequence_insert(&mut self, op_id: String, view: &View) -> Operation {
        let after = self.anchor(&view.sequence);
        Operation::SequenceInsert {
            element_id: op_id.clone(),
            id: op_id,
            container_id: "sq".to_owned(),
            after_position_id: after,
            value: value(&mut self.rng),
        }
    }

    /// A second placement for an element that already exists. Two of these authored concurrently
    /// are what make one element compete with itself, and what can anchor two placements at each
    /// other.
    fn sequence_move(&mut self, op_id: String, view: &View) -> Operation {
        let Some(element_id) = self.pick(&view.sequence) else {
            return self.sequence_insert(op_id, view);
        };
        Operation::SequenceMove {
            id: op_id,
            container_id: "sq".to_owned(),
            element_id,
            after_position_id: self.anchor(&view.sequence),
        }
    }

    fn sequence_retract(&mut self, op_id: String, view: &View) -> Operation {
        let Some(element_id) = self.pick(&view.sequence) else {
            return self.sequence_insert(op_id, view);
        };
        Operation::SequenceRetract {
            id: op_id,
            container_id: "sq".to_owned(),
            element_id,
        }
    }

    fn tree_insert(&mut self, op_id: String, view: &View) -> Operation {
        Operation::TreeInsert {
            node_id: op_id.clone(),
            id: op_id,
            container_id: "tr".to_owned(),
            parent_node_id: self.anchor(&view.tree),
            after_position_id: self.anchor(&view.tree),
            value: value(&mut self.rng),
        }
    }

    /// Re-parenting a node. Concurrent moves are the only way a parent cycle is reachable, so this
    /// is the operation the cycle resolution exists for.
    fn tree_move(&mut self, op_id: String, view: &View) -> Operation {
        let Some(node_id) = self.pick(&view.tree) else {
            return self.tree_insert(op_id, view);
        };
        Operation::TreeMove {
            id: op_id,
            container_id: "tr".to_owned(),
            node_id,
            parent_node_id: self.anchor(&view.tree),
            after_position_id: self.anchor(&view.tree),
        }
    }

    /// Move a node beneath one of its own descendants.
    ///
    /// Authored alone this is the cycle the law rejects at authoring; authored concurrently with
    /// the descendant's own move it is the cycle only concurrency can produce. Either way it is the
    /// input the resolution exists for, and a purely random parent never finds it.
    fn tree_cycle_move(&mut self, op_id: String, view: &View) -> Operation {
        let mut nested: Vec<(&String, &Vec<String>)> = view
            .tree_descendants
            .iter()
            .filter(|(_, below)| !below.is_empty())
            .collect();
        nested.sort_by(|left, right| left.0.cmp(right.0));
        if nested.is_empty() {
            return self.tree_move(op_id, view);
        }
        let (node_id, below) = nested[self.rng.below(nested.len())];
        Operation::TreeMove {
            id: op_id,
            container_id: "tr".to_owned(),
            node_id: node_id.clone(),
            parent_node_id: Some(below[self.rng.below(below.len())].clone()),
            after_position_id: None,
        }
    }

    fn tree_retract(&mut self, op_id: String, view: &View) -> Operation {
        let Some(node_id) = self.pick(&view.tree) else {
            return self.tree_insert(op_id, view);
        };
        Operation::TreeRetract {
            id: op_id,
            container_id: "tr".to_owned(),
            node_id,
        }
    }

    /// A placement anchor, or the container start. Absent often enough that front insertion — the
    /// case where two authors contend for one gap — stays common.
    fn anchor(&mut self, candidates: &[String]) -> Option<String> {
        if candidates.is_empty() || self.rng.chance(30) {
            None
        } else {
            Some(candidates[self.rng.below(candidates.len())].clone())
        }
    }

    fn pick(&mut self, candidates: &[String]) -> Option<String> {
        if candidates.is_empty() {
            None
        } else {
            Some(candidates[self.rng.below(candidates.len())].clone())
        }
    }

    fn text_insert(&mut self, op_id: String, view: &View, run: &mut Vec<String>) -> Operation {
        let anchor = if view.text.is_empty() || self.rng.chance(20) {
            None
        } else {
            Some(view.text[self.rng.below(view.text.len())].clone())
        };
        let length = 1 + self.rng.below(2);
        let text: String = ['a', 'b', 'c', 'é', '🙂'][self.rng.below(5)]
            .to_string()
            .repeat(length);
        *run = (0..text.chars().count())
            .map(|offset| format!("{op_id}/{offset}"))
            .collect();
        Operation::TextInsert {
            id: op_id,
            container_id: "tx".to_owned(),
            after_scalar_id: anchor,
            text,
        }
    }

    fn text_retract(
        &mut self,
        op_id: String,
        view: &View,
        spent: &mut HashSet<String>,
    ) -> Operation {
        let live = Self::live(&view.text, spent);
        if live.is_empty() {
            return self.register(op_id, view);
        }
        let start = self.rng.below(live.len());
        let length = 1 + self.rng.below(2.min(live.len() - start));
        let taken = live[start..start + length].to_vec();
        spent.extend(taken.iter().cloned());
        Operation::TextRetract {
            id: op_id,
            container_id: "tx".to_owned(),
            scalar_ids: taken,
        }
    }

    fn text_mark(
        &mut self,
        op_id: String,
        view: &View,
        run: &[String],
        spent: &HashSet<String>,
    ) -> Operation {
        let usable = !run.is_empty() && run.iter().all(|id| !spent.contains(id));
        let scalar_ids = if usable && self.rng.chance(50) {
            run.to_vec()
        } else {
            let live = Self::live(&view.text, spent);
            if live.is_empty() {
                return self.register(op_id, view);
            }
            let start = self.rng.below(live.len());
            let length = 1 + self.rng.below(3.min(live.len() - start));
            live[start..start + length].to_vec()
        };
        let affinity = Some(TextMarkAffinity {
            start: boundary(&mut self.rng),
            end: boundary(&mut self.rng),
        });
        let key = KEYS[self.rng.below(KEYS.len())].to_owned();
        if self.rng.chance(30) {
            Operation::TextMarkRetract {
                id: op_id,
                container_id: "tx".to_owned(),
                scalar_ids,
                key,
                affinity,
            }
        } else {
            Operation::TextMarkAssign {
                id: op_id,
                container_id: "tx".to_owned(),
                scalar_ids,
                key,
                value: value(&mut self.rng),
                affinity,
            }
        }
    }

    fn live(scalars: &[String], spent: &HashSet<String>) -> Vec<String> {
        scalars
            .iter()
            .filter(|scalar| !spent.contains(*scalar))
            .cloned()
            .collect()
    }
}

fn generate(seed: u64, groups: usize) -> Scenario {
    let mut builder = Builder::new(seed);
    for _ in 0..groups {
        builder.group();
    }
    builder.scenario
}

fn shuffled(rng: &mut Rng, ids: &[String]) -> Vec<String> {
    let mut order = ids.to_vec();
    for index in (1..order.len()).rev() {
        order.swap(index, rng.below(index + 1));
    }
    order
}

/// Ask the oracle, and report separately when it has no answer.
///
/// `mark_coverage` builds a mark's author topology from the visibility-filtered causal view while
/// `observe_text` builds the document's topology from the unfiltered one. So hiding a group whose
/// scalars later text is anchored to orphans that text inside the author's topology alone, and the
/// reference reaches `expect("validated mark start")`. That is a defect in the oracle rather than a
/// semantics it defines — there is no answer, only a panic — so those histories are counted and
/// skipped rather than quietly generated around.
fn oracle(scenario: &Scenario, delivery: &[String]) -> Option<Value> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reference::evaluate(scenario, delivery)
    }))
    .ok()
}

#[test]
fn the_engine_agrees_with_the_reference_on_generated_histories() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let outcome = std::panic::catch_unwind(compare_generated_histories);
    std::panic::set_hook(previous);
    if let Err(failure) = outcome {
        // The silencing hook above keeps the oracle's own panics out of the log, and
        // `resume_unwind` deliberately does not call the hook — so without this the differential
        // reports a bare FAILED with nothing to debug from.
        let message = failure
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| failure.downcast_ref::<&str>().copied())
            .unwrap_or("<non-string panic payload>");
        eprintln!("{message}");
        std::panic::resume_unwind(failure);
    }
}

fn compare_generated_histories() {
    let mut marks = 0_usize;
    let mut dynamics = 0_usize;
    let mut hidden = 0_usize;
    let mut compared = 0_usize;
    let mut unanswerable = 0_usize;
    for seed in 1..400_u64 {
        let Ok(scenario) =
            std::panic::catch_unwind(|| generate(seed, 4 + usize::try_from(seed % 4).unwrap()))
        else {
            unanswerable += 1;
            continue;
        };
        for group in &scenario.groups {
            for operation in &group.operations {
                match operation {
                    Operation::TextMarkAssign { .. } | Operation::TextMarkRetract { .. } => {
                        marks += 1;
                    }
                    Operation::ContainerCreate { .. } => dynamics += 1,
                    Operation::GroupVisibilityAssign { visible: false, .. } => hidden += 1,
                    _ => {}
                }
            }
        }
        let ids: Vec<String> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
        for _ in 0..6 {
            let order = shuffled(&mut rng, &ids);
            for length in 0..=order.len() {
                let delivery = &order[..length];
                let engine = protocol::evaluate(&scenario, delivery)
                    .unwrap_or_else(|error| panic!("seed {seed} refused: {error}"));
                let Some(expected) = oracle(&scenario, delivery) else {
                    unanswerable += 1;
                    continue;
                };
                assert_eq!(
                    engine, expected,
                    "seed {seed} disagrees with the reference on delivery {delivery:?}"
                );
                compared += 1;
            }
        }
    }
    // A generator that stopped producing the hard shapes would still pass every assertion above,
    // so what it produced is checked too.
    assert!(marks > 100, "generated only {marks} mark operations");
    assert!(
        dynamics > 50,
        "generated only {dynamics} dynamic containers"
    );
    assert!(hidden > 50, "generated only {hidden} hidden groups");
    assert!(
        compared > 10_000,
        "only {compared} deliveries were actually compared"
    );
    // The oracle's own gap, stated rather than hidden. A number that grows without explanation
    // means the generator drifted into shapes the reference cannot evaluate.
    assert!(
        unanswerable * 10 < compared,
        "the reference could not answer {unanswerable} of {} deliveries",
        compared + unanswerable
    );
}

/// Every node in a rendered tree, parents before children, and what lies beneath each one.
fn collect_tree_nodes(
    nodes: Option<&Value>,
    out: &mut Vec<String>,
    descendants: &mut HashMap<String, Vec<String>>,
) -> Vec<String> {
    let mut here = Vec::new();
    let Some(Value::Array(items)) = nodes else {
        return here;
    };
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        out.push(id.to_owned());
        let below = collect_tree_nodes(item.get("children"), out, descendants);
        here.push(id.to_owned());
        here.extend(below.iter().cloned());
        descendants.insert(id.to_owned(), below);
    }
    here
}
