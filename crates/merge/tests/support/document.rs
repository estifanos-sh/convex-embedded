#![allow(
    dead_code,
    reason = "shared by a test binary and the bench binary, each using a subset"
)]

use merge::engine::{Engine, Work as Spent};
use merge::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
    TextMarkAffinity,
};
use merge::testkit::TextState;

pub(crate) struct Doc {
    pub(crate) engine: Engine,
    pub(crate) counter: u64,
    pub(crate) groups: Vec<Group>,
}

impl Doc {
    pub(crate) fn new() -> Self {
        Self {
            engine: Engine::new(
                "1",
                &[Container {
                    id: "text".to_owned(),
                    kind: ContainerKind::Text,
                }],
            )
            .expect("engine opens"),
            counter: 0,
            groups: Vec::new(),
        }
    }

    /// Delivers one group of `operations`, each given its operation id, after the previous group.
    pub(crate) fn push(&mut self, operations: impl FnOnce(&str) -> Vec<Operation>) -> String {
        self.counter += 1;
        let id = format!("actor:{}", self.counter);
        let operations = operations(&id);
        let group = Group {
            lineage: [0; 32],
            id: id.clone(),
            actor_id: "actor".to_owned(),
            counter: self.counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: (self.counter > 1)
                .then(|| format!("actor:{}", self.counter - 1))
                .into_iter()
                .collect(),
            context_root: None,
            witness: merge::witness::Witness::default(),
            operations,
        };
        self.engine.deliver(&group).expect("group delivers");
        self.groups.push(group);
        id
    }

    pub(crate) fn insert(&mut self, after: Option<String>, text: String) -> String {
        let group = self.push(|group| {
            vec![Operation::TextInsert {
                id: format!("{group}:0"),
                container_id: "text".to_owned(),
                after_scalar_id: after,
                text,
            }]
        });
        format!("{group}:0")
    }

    pub(crate) fn mark(&mut self, scalars: Vec<String>, key: &str, affinity: MarkBoundaryAffinity) {
        self.push(|group| {
            vec![Operation::TextMarkAssign {
                id: format!("{group}:0"),
                container_id: "text".to_owned(),
                scalar_ids: scalars,
                key: key.to_owned(),
                value: CanonicalValue::String {
                    value: group.to_owned(),
                },
                affinity: Some(TextMarkAffinity {
                    start: affinity,
                    end: affinity,
                }),
            }]
        });
    }

    pub(crate) fn retract(&mut self, scalars: &[String]) -> Vec<String> {
        scalars
            .chunks(256)
            .map(|scalars| {
                self.push(|group| {
                    vec![Operation::TextRetract {
                        id: format!("{group}:0"),
                        container_id: "text".to_owned(),
                        scalar_ids: scalars.to_vec(),
                    }]
                })
            })
            .collect()
    }

    pub(crate) fn hide(&mut self, groups: &[String]) {
        for hidden in groups {
            self.push(|group| {
                vec![Operation::GroupVisibilityAssign {
                    id: format!("{group}:0"),
                    group_id: hidden.clone(),
                    visible: false,
                }]
            });
        }
    }

    pub(crate) fn replay(&self) -> Self {
        let mut doc = Self::new();
        for group in &self.groups {
            doc.engine.deliver(group).expect("group replays");
        }
        doc
    }

    pub(crate) fn state(&self) -> &TextState {
        let Some(state) = self.engine.text_state("text") else {
            panic!("text state");
        };
        state
    }
}

/// `A`, `B`, then `size` scalars between them in insertions of `run` scalars; `marks` marks over
/// `A` and `B` written before the interior, so every interior scalar is covered by each of them,
/// on four keys so each key's winner is contested. Returns the document and its interior scalars.
pub(crate) fn covered(size: usize, run: usize, marks: usize) -> (Doc, Vec<String>) {
    let mut doc = Doc::new();
    let ends = doc.insert(None, "AB".to_owned());
    for mark in 0..marks {
        doc.mark(
            vec![format!("{ends}/0"), format!("{ends}/1")],
            &format!("k{}", mark % 4),
            MarkBoundaryAffinity::Fixed,
        );
    }
    let mut after = format!("{ends}/0");
    let mut interior = Vec::with_capacity(size);
    let mut left = size;
    while left > 0 {
        let length = left.min(run);
        let insert = doc.insert(Some(after), "x".repeat(length));
        interior.extend((0..length).map(|offset| format!("{insert}/{offset}")));
        after = format!("{insert}/{}", length - 1);
        left -= length;
    }
    (doc, interior)
}

/// The work one page of `take` marked scalars from `start` spends, with the page.
pub(crate) fn page(
    state: &TextState,
    start: usize,
    take: usize,
) -> (Spent, Vec<merge::engine::MaterializedTextScalar>) {
    state.work().take();
    let scalars = state.marked(start).take(take).collect::<Vec<_>>();
    (state.work().take(), scalars)
}

pub(crate) fn group(id: &str, dependencies: &[&str], operations: Vec<Operation>) -> Group {
    let (actor, counter) = id.split_once(':').expect("group id");
    Group {
        lineage: [0; 32],
        id: id.to_owned(),
        actor_id: actor.to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies.iter().map(|id| (*id).to_owned()).collect(),
        context_root: None,
        witness: merge::witness::Witness::default(),
        operations,
    }
}
