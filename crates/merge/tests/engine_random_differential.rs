//! Convergence over histories the corpus does not contain.
//!
//! The normative corpus is 49 hand-written cases, and a hand-written corpus covers the rules
//! someone thought to write down. It does not, for instance, contain two groups by one actor at
//! equal causal height, so deleting the counter comparison from the engine's priority order passes
//! every one of them. This file generates histories instead: three actors, deliberate concurrency,
//! hidden groups, dynamic containers that come and go, and text with marks — every anchor and
//! target authored against the view the engine itself reports, so that each one is a name a
//! real author could have written.
//!
//! Nothing here asserts an expected value; it asserts only that the same set of groups reaches
//! the same state whatever order it arrives in.

#[path = "support/protocol.rs"]
mod protocol;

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
        ("reg", ContainerKind::Cell),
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
    cells: Vec<String>,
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
fn author_view(scenario: &Scenario, dependencies: &[String]) -> View {
    let Ok(Value::Object(containers)) =
        protocol::evaluate(scenario, &closure(scenario, dependencies))
    else {
        return View::default();
    };
    let mut view = View::default();
    let mut names: Vec<(String, Value)> = containers.into_iter().collect();
    names.sort_by(|left, right| left.0.cmp(&right.0));
    for (id, state) in names {
        match state.get("kind").and_then(Value::as_str) {
            Some("cell") => view.cells.push(id),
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
    text_only: bool,
    /// Text histories without marks, whose insertions crowd a few anchors so concurrent
    /// siblings, split runs and hidden or retracted neighbours meet at the same gaps.
    seek: bool,
    /// Every group stands on its actor's previous one, as admission requires of production
    /// frames, so the history is one the hosted component and the device receive whole.
    admissible: bool,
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
            text_only: false,
            seek: false,
            admissible: false,
        }
    }

    /// Histories over one text root only: inserts, retractions, marks and hidden groups.
    fn text(seed: u64) -> Self {
        let mut builder = Self::new(seed);
        builder.scenario.containers = vec![Container {
            id: "tx".to_owned(),
            kind: ContainerKind::Text,
        }];
        builder.text_only = true;
        builder
    }

    /// Predecessor-seek histories: a first run every later insertion can split, then groups whose
    /// insertions compete for the same few gaps across priorities, hidden and retracted siblings.
    fn seek(seed: u64) -> Self {
        let mut builder = Self::text(seed);
        builder.seek = true;
        builder.admissible = true;
        builder.scenario.groups.push(Group {
            id: "alice:1".to_owned(),
            actor_id: "alice".to_owned(),
            counter: "1".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: Vec::new(),
            context_root: None,
            context: Vec::new(),
            operations: vec![Operation::TextInsert {
                id: "alice:1:0".to_owned(),
                container_id: "tx".to_owned(),
                after_scalar_id: None,
                text: "ABCDEF".to_owned(),
            }],
        });
        builder.counters.insert("alice".to_owned(), 1);
        builder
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
        let mut dependencies = self.dependencies();
        let previous = format!("{actor}:{}", counter - 1);
        if self.admissible
            && counter > 1
            && !closure(&self.scenario, &dependencies).contains(&previous)
        {
            dependencies.push(previous);
        }
        let view = author_view(&self.scenario, &dependencies);
        let controls = if !self.scenario.groups.is_empty() && self.rng.chance(15) {
            self.visibility(&id, &dependencies)
        } else {
            Vec::new()
        };
        let operations = if !controls.is_empty() {
            controls
        } else if !self.text_only && self.rng.chance(15) {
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
    fn visibility(&mut self, id: &str, dependencies: &[String]) -> Vec<Operation> {
        let target = if self.text_only {
            // Admission refuses a control over another actor's group or one its author has not
            // seen, so the frozen cases hold only what a replica could actually receive.
            let actor = id.split(':').next().unwrap_or_default();
            let mut own = closure(&self.scenario, dependencies)
                .into_iter()
                .filter(|group| group.split(':').next() == Some(actor))
                .collect::<Vec<_>>();
            own.sort();
            match self.pick(&own) {
                Some(target) => target,
                None => return Vec::new(),
            }
        } else {
            self.scenario.groups[self.rng.below(self.scenario.groups.len())]
                .id
                .clone()
        };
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
            ContainerKind::Cell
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
            _ => Operation::CellAssign {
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
        if self.seek {
            return if self.rng.below(6) == 4 {
                self.text_retract(op_id, view, spent)
            } else {
                self.text_insert(op_id, view, run)
            };
        }
        if self.text_only {
            return match self.rng.below(8) {
                0..=2 => self.text_insert(op_id, view, run),
                3 => self.text_retract(op_id, view, spent),
                _ => self.text_mark(op_id, view, run, spent),
            };
        }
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

    fn cell(&mut self, op_id: String, view: &View) -> Operation {
        Operation::CellAssign {
            id: op_id,
            container_id: view.cells[self.rng.below(view.cells.len())].clone(),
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
        // A seek history anchors within the first run, so concurrent insertions become siblings
        // and split it rather than spreading out.
        let reach = if self.seek {
            view.text.len().min(4)
        } else {
            view.text.len()
        };
        let anchor = if view.text.is_empty() || self.rng.chance(20) {
            None
        } else {
            Some(view.text[self.rng.below(reach)].clone())
        };
        let length = 1 + self.rng.below(if self.seek { 4 } else { 2 });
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
            return if self.text_only {
                self.text_insert(op_id, view, &mut Vec::new())
            } else {
                self.cell(op_id, view)
            };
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
                return if self.text_only {
                    self.text_insert(op_id, view, &mut Vec::new())
                } else {
                    self.cell(op_id, view)
                };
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

/// The same set delivered in one fixed order: what every other order of it has to reach.
fn canonical(scenario: &Scenario, delivery: &[String]) -> Value {
    let mut sorted = delivery.to_vec();
    sorted.sort();
    protocol::evaluate(scenario, &sorted).expect("the engine accepts every generated history")
}

#[test]
fn the_engine_converges_on_generated_histories() {
    compare_generated_histories();
}

fn compare_generated_histories() {
    let mut marks = 0_usize;
    let mut dynamics = 0_usize;
    let mut hidden = 0_usize;
    let mut compared = 0_usize;
    for seed in 1..400_u64 {
        let scenario = generate(seed, 4 + usize::try_from(seed % 4).unwrap());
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
                assert_eq!(
                    engine,
                    canonical(&scenario, delivery),
                    "seed {seed} does not converge on delivery {delivery:?}"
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

/// Seeds whose generated histories are frozen as shared protocol cases.
const GENERATED_TEXT_SEEDS: [u64; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

/// The history that split the frozen mark paths (sweep seed 136): an expanding start whose author
/// saw the scalar before it hidden, frozen with the delivery that once diverged.
#[test]
fn a_mark_bounded_by_a_hidden_scalar_is_a_shared_case() {
    let mut builder = Builder::text(136);
    for _ in 0..9 {
        builder.group();
    }
    let mut scenario = builder.scenario;
    scenario.law = "text.marks".to_owned();
    scenario.name = "an expanding mark start skips a scalar its author saw hidden".to_owned();
    let ids: Vec<String> = scenario
        .groups
        .iter()
        .map(|group| group.id.clone())
        .collect();
    let split = [
        "carol:1", "alice:2", "carol:4", "bob:1", "carol:2", "bob:2", "alice:1", "carol:3",
        "alice:3",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut sorted = ids.clone();
    sorted.sort();
    scenario.deliveries = vec![ids.clone(), split, sorted];
    scenario.expected = protocol::evaluate(&scenario, &ids).expect("generated history");
    for delivery in &scenario.deliveries {
        assert_eq!(
            protocol::evaluate(&scenario, delivery).expect("generated history"),
            scenario.expected
        );
    }
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/cases/text/marks-hidden-anchor.json");
    let mut text = serde_json::to_string_pretty(&scenario).expect("json");
    text.push('\n');
    if std::env::var_os("MERGE_CASES_WRITE").is_some() {
        std::fs::write(&path, text).expect("write case");
    } else {
        let recorded = std::fs::read_to_string(&path).expect("hidden-anchor case");
        assert_eq!(
            serde_json::from_str::<Value>(&recorded).expect("json"),
            serde_json::to_value(&scenario).expect("json")
        );
    }
}

/// Generated text-mark histories frozen as protocol cases, so every engine and every read path is
/// held to one rendering of marks over concurrency, retraction and hidden groups rather than only
/// to its own convergence. `MERGE_CASES_WRITE=1` rewrites them after a deliberate change.
#[test]
fn generated_text_mark_cases_are_what_the_engine_renders() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/cases/text");
    let seeds = std::env::var("MERGE_CASES_SEEDS").map_or_else(
        |_| GENERATED_TEXT_SEEDS.to_vec(),
        |list| {
            list.split(',')
                .map(|seed| seed.parse().expect("seed"))
                .collect()
        },
    );
    for seed in seeds {
        let mut builder = Builder::text(seed * 7919);
        builder.admissible = true;
        // Every case is checked under every delivery permutation and prefix, so a case stays at
        // the size of the hand-written ones.
        for _ in 0..6 {
            builder.group();
        }
        let mut scenario = builder.scenario;
        scenario.law = "text.marks".to_owned();
        scenario.name = format!("generated text marks {seed}");
        let ids: Vec<String> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
        scenario.deliveries = (0..3).map(|_| shuffled(&mut rng, &ids)).collect();
        scenario.expected = protocol::evaluate(&scenario, &ids).expect("generated history");
        for delivery in &scenario.deliveries {
            assert_eq!(
                protocol::evaluate(&scenario, delivery).expect("generated history"),
                scenario.expected,
                "seed {seed}"
            );
        }
        let path = directory.join(format!("marks-generated-{seed:02}.json"));
        let mut text = serde_json::to_string_pretty(&scenario).expect("json");
        text.push('\n');
        if std::env::var_os("MERGE_CASES_WRITE").is_some() {
            std::fs::write(&path, text).expect("write case");
        } else {
            let recorded = std::fs::read_to_string(&path).expect("generated case");
            assert_eq!(
                serde_json::from_str::<Value>(&recorded).expect("json"),
                serde_json::to_value(&scenario).expect("json"),
                "{}",
                path.display()
            );
        }
    }
}

const GENERATED_SEEK_SEEDS: [u64; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

/// The predecessor-seek corpus: concurrent insertions at shared gaps across priorities, split
/// runs, and hidden or retracted siblings, frozen as protocol cases so every engine path renders
/// them alike. `MERGE_CASES_WRITE=1` rewrites them after a deliberate change.
#[test]
fn generated_text_seek_cases_are_what_the_engine_renders() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/cases/text");
    for seed in GENERATED_SEEK_SEEDS {
        let mut builder = Builder::seek(seed * 104_729);
        while builder.scenario.groups.len() < 6 {
            builder.group();
        }
        let mut scenario = builder.scenario;
        scenario.law = "text.order".to_owned();
        scenario.name = format!("generated predecessor seek {seed}");
        let ids: Vec<String> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
        scenario.deliveries = (0..3).map(|_| shuffled(&mut rng, &ids)).collect();
        scenario.expected = protocol::evaluate(&scenario, &ids).expect("generated history");
        let path = directory.join(format!("seek-generated-{seed:02}.json"));
        let mut text = serde_json::to_string_pretty(&scenario).expect("json");
        text.push('\n');
        if std::env::var_os("MERGE_CASES_WRITE").is_some() {
            std::fs::write(&path, text).expect("write case");
        } else {
            let recorded = std::fs::read_to_string(&path).expect("generated case");
            assert_eq!(
                serde_json::from_str::<Value>(&recorded).expect("json"),
                serde_json::to_value(&scenario).expect("json"),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn text_marks_converge_on_admissible_generated_histories() {
    let mut compared = 0_usize;
    for seed in 1..600_u64 {
        let mut builder = Builder::text(seed);
        for _ in 0..(6 + usize::try_from(seed % 7).unwrap()) {
            builder.group();
        }
        let scenario = builder.scenario;
        let ids: Vec<String> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let expected = protocol::evaluate(&scenario, &ids).expect("generated history");
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
        for _ in 0..4 {
            let order = shuffled(&mut rng, &ids);
            assert_eq!(
                protocol::evaluate(&scenario, &order).expect("generated history"),
                expected,
                "seed {seed} does not converge on delivery {order:?}"
            );
            compared += 1;
        }
    }
    assert!(compared > 2_000);
}

/// Every page and point read of marked text, at every rank of every state a generated history
/// passes through, agrees with the document rendered whole: the sweep that opens mark windows
/// from an arbitrary rank and the walk that skips hidden segments are held to the full render.
#[test]
fn marked_text_pages_and_points_agree_with_the_whole_render() {
    let mut pages = 0_usize;
    for seed in 1..300_u64 {
        let mut builder = Builder::text(seed);
        for _ in 0..(6 + usize::try_from(seed % 7).unwrap()) {
            builder.group();
        }
        let scenario = builder.scenario;
        let mut engine = merge::Engine::new(&scenario.epoch, &scenario.containers).unwrap();
        for group in &scenario.groups {
            engine.deliver(group).unwrap();
            let materialized = engine.materialized();
            let whole = materialized.text("tx").unwrap();
            assert_eq!(
                materialized.text_length("tx"),
                Some(whole.len()),
                "seed {seed}"
            );
            for start in 0..=whole.len() {
                let page = materialized
                    .text_scalars("tx", start)
                    .unwrap()
                    .take(3)
                    .collect::<Vec<_>>();
                assert_eq!(
                    page,
                    whole[start..(start + 3).min(whole.len())],
                    "seed {seed} page at {start}"
                );
                pages += 1;
            }
            for scalar in whole.iter() {
                assert_eq!(
                    materialized
                        .text_marked_scalar("tx", &scalar.scalar_id)
                        .unwrap()
                        .as_ref(),
                    Some(scalar),
                    "seed {seed} point {}",
                    scalar.scalar_id
                );
            }
        }
    }
    assert!(pages > 5_000, "only {pages} pages compared");
}

/// Every delivery order of every six- and seven-group generated history reaches one value, and so
/// does every order of seed 136, whose hidden anchor split the frozen mark paths: the sweep above
/// samples orders, this one exhausts them.
#[test]
#[ignore = "release-only exhaustive delivery sweep"]
fn text_marks_converge_on_every_delivery_order() {
    let mut compared = 0_usize;
    let seeds = (1..600_u64).filter(|seed| seed % 7 <= 1).chain([136]);
    for seed in seeds {
        let mut builder = Builder::text(seed);
        for _ in 0..(6 + usize::try_from(seed % 7).unwrap()) {
            builder.group();
        }
        let scenario = builder.scenario;
        let ids: Vec<String> = scenario
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let expected = protocol::evaluate(&scenario, &ids).expect("generated history");
        let mut order = ids.clone();
        permute(&mut order, 0, &mut |order| {
            assert_eq!(
                protocol::evaluate(&scenario, order).expect("generated history"),
                expected,
                "seed {seed} does not converge on delivery {order:?}"
            );
            compared += 1;
        });
    }
    assert_eq!(compared, 85 * 720 + 86 * 5_040 + 362_880);
}

fn permute(order: &mut [String], at: usize, visit: &mut impl FnMut(&[String])) {
    if at == order.len() {
        visit(order);
        return;
    }
    for index in at..order.len() {
        order.swap(at, index);
        permute(order, at + 1, visit);
        order.swap(at, index);
    }
}
