//! Every text read costs what it returns (AGENTS.md, "Read cost laws").
//!
//! A drawn round — a base run, a hidden history inserted and retracted, then drawn inserts,
//! retractions, marks, visibility controls and concurrent groups — is written once for the small
//! document and ten times, one region after another, for the large. The regions never anchor into
//! each other, so the first and last regions of both documents hold the same text, and a read
//! there may cost a logarithmic factor more at ten times the history, never the history itself.
//! Each read is taken right after a keystroke, so no cache built for an earlier read answers it.

use hegel::{generators as gs, tuples, Generator, Hegel, TestCase};
use merge::engine::{Engine, MaterializedPositionAnchor, SlotName, Work};
use merge::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
    TextMarkAffinity,
};
use merge::token::{PositionAffinity, PositionKind};

use crate::{history, HEAP};

const TEXT: &str = "text";
const BASE: usize = 384;
const HIDDEN: usize = 768;
const KEYS: [&str; 3] = ["bold", "link", "note"];

/// One drawn step: what it does, its extent, where it lands, and a key or affinity.
type Step = (u8, u8, u8, u8, bool);

struct Doc {
    engine: Engine,
    serial: usize,
    heads: Vec<String>,
}

/// What one round wrote: every scalar in insertion order, and its groups.
#[derive(Default)]
struct Region {
    scalars: Vec<String>,
    groups: Vec<String>,
    first: String,
    sentinel: String,
}

impl Doc {
    fn new() -> Self {
        Self {
            engine: Engine::new(
                "1",
                &[Container {
                    id: TEXT.to_owned(),
                    kind: ContainerKind::Text,
                }],
            )
            .expect("engine opens"),
            serial: 0,
            heads: Vec::new(),
        }
    }

    /// Deliver one group of `operations` depending on `dependencies`, each operation given its
    /// id, and make it a head.
    fn push(
        &mut self,
        dependencies: Vec<String>,
        operations: impl FnOnce(&str) -> Vec<Operation>,
    ) -> String {
        self.serial += 1;
        let actor = format!("w{}", self.serial);
        let id = format!("{actor}:1");
        let group = Group {
            lineage: [0; 32],
            id: id.clone(),
            actor_id: actor,
            counter: "1".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: dependencies.clone(),
            context_root: None,
            context: Vec::new(),
            operations: operations(&id),
        };
        self.engine.deliver(&group).expect("group delivers");
        self.heads.retain(|head| !dependencies.contains(head));
        self.heads.push(id.clone());
        id
    }

    fn insert(&mut self, dependencies: Vec<String>, after: &str, length: usize) -> (String, Vec<String>) {
        let mut scalars = Vec::new();
        let group = self.push(dependencies, |group| {
            let id = format!("{group}:0");
            scalars = (0..length).map(|offset| format!("{id}/{offset}")).collect();
            vec![Operation::TextInsert {
                id,
                container_id: TEXT.to_owned(),
                after_scalar_id: Some(after.to_owned()),
                text: "x".repeat(length),
            }]
        });
        (group, scalars)
    }

    fn retract(&mut self, dependencies: Vec<String>, scalars: &[String]) -> String {
        self.push(dependencies, |group| {
            vec![Operation::TextRetract {
                id: format!("{group}:0"),
                container_id: TEXT.to_owned(),
                scalar_ids: scalars.to_vec(),
            }]
        })
    }

    /// Write one round after `after`: a base run and its sentinel, a hidden history under the
    /// base's middle, then `steps`.
    fn round(&mut self, after: Option<&str>, steps: &[Step]) -> Region {
        let mut region = Region::default();
        let heads = self.heads.clone();
        let base = self.push(heads, |group| {
            vec![Operation::TextInsert {
                id: format!("{group}:0"),
                container_id: TEXT.to_owned(),
                after_scalar_id: after.map(str::to_owned),
                text: "b".repeat(BASE + 1),
            }]
        });
        region.groups.push(base.clone());
        let scalars = (0..=BASE)
            .map(|offset| format!("{base}:0/{offset}"))
            .collect::<Vec<_>>();
        region.first.clone_from(&scalars[0]);
        region.sentinel.clone_from(&scalars[BASE]);
        region.scalars.extend_from_slice(&scalars[..BASE]);
        let (hidden, history) = self.insert(self.heads.clone(), &scalars[BASE / 2], HIDDEN);
        region.groups.push(hidden);
        for chunk in history.chunks(256) {
            let retract = self.retract(self.heads.clone(), chunk);
            region.groups.push(retract);
        }
        let mut known = region.scalars.len();
        for &(action, extent, at, detail, concurrent) in steps {
            // A concurrent step does not depend on the group before it, so it reads only what
            // was written before that group.
            let last = region.groups[region.groups.len() - 1].clone();
            let (dependencies, reach) = if concurrent {
                let mut dependencies = self
                    .heads
                    .iter()
                    .filter(|head| **head != last)
                    .cloned()
                    .collect::<Vec<_>>();
                let before = region.groups[region.groups.len() - 2].clone();
                if !dependencies.contains(&before) {
                    dependencies.push(before);
                }
                (dependencies, known)
            } else {
                (self.heads.clone(), region.scalars.len())
            };
            let pick = |byte: u8| usize::from(byte) * reach / 256;
            let written_before = region.scalars.len();
            let group = match action % 5 {
                0 | 1 => {
                    let anchor = region.scalars[pick(at)].clone();
                    let (group, scalars) =
                        self.insert(dependencies, &anchor, 1 + usize::from(extent % 48));
                    region.scalars.extend(scalars);
                    group
                }
                2 => {
                    let from = pick(at);
                    let to = (from + 1 + usize::from(extent % 64)).min(reach);
                    let scalars = region.scalars[from..to].to_vec();
                    self.retract(dependencies, &scalars)
                }
                3 => {
                    let from = pick(at);
                    let to = (from + 1 + usize::from(extent % 64)).min(reach);
                    let scalars = region.scalars[from..to].to_vec();
                    let affinity = |bit: u8| {
                        if detail & bit == 0 {
                            MarkBoundaryAffinity::Fixed
                        } else {
                            MarkBoundaryAffinity::Expand
                        }
                    };
                    self.push(dependencies, |group| {
                        vec![Operation::TextMarkAssign {
                            id: format!("{group}:0"),
                            container_id: TEXT.to_owned(),
                            scalar_ids: scalars,
                            key: KEYS[usize::from(detail) % KEYS.len()].to_owned(),
                            value: CanonicalValue::String {
                                value: group.to_owned(),
                            },
                            affinity: Some(TextMarkAffinity {
                                start: affinity(8),
                                end: affinity(16),
                            }),
                        }]
                    })
                }
                _ => {
                    let target = region.groups[usize::from(at) * region.groups.len() / 256].clone();
                    self.push(dependencies, |group| {
                        vec![Operation::GroupVisibilityAssign {
                            id: format!("{group}:0"),
                            group_id: target,
                            visible: extent % 3 == 0,
                        }]
                    })
                }
            };
            region.groups.push(group);
            known = written_before;
        }
        region
    }
}

/// A document of `rounds` regions of the drawn round, each after the last region's sentinel.
fn document(rounds: usize, steps: &[Step]) -> (Doc, Vec<Region>) {
    let mut doc = Doc::new();
    let mut regions: Vec<Region> = Vec::new();
    for _ in 0..rounds {
        let after = regions.last().map(|region| region.sentinel.clone());
        let region = doc.round(after.as_deref(), steps);
        regions.push(region);
    }
    (doc, regions)
}

/// What one read spent: the engine's counted work and the allocations it made.
#[derive(Clone, Copy, Debug, Default)]
struct Spent {
    work: usize,
    blocks: u64,
    bytes: u64,
}

impl Spent {
    fn of(work: Work, examined: usize, usage: testkit::Usage) -> Self {
        Self {
            work: work.visits + work.predicates + work.schedule + examined,
            blocks: usage.blocks,
            bytes: usage.allocated,
        }
    }
}

/// Take one read's cost on a fork of `engine` that has just taken a keystroke in `region`.
fn read<R>(engine: &Engine, region: &Region, run: impl FnOnce(&Engine) -> R) -> (Spent, R) {
    let mut fork = engine.clone();
    let group = Group {
        lineage: [0; 32],
        id: "key:1".to_owned(),
        actor_id: "key".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: region.groups.last().cloned().into_iter().collect(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::TextInsert {
            id: "key:1:0".to_owned(),
            container_id: TEXT.to_owned(),
            after_scalar_id: Some(region.scalars[BASE - 1].clone()),
            text: "k".to_owned(),
        }],
    };
    fork.deliver(&group).expect("keystroke delivers");
    let state = fork.text_state(TEXT).expect("text state");
    state.work().take();
    let examined = state.examined();
    examined.store(0, std::sync::atomic::Ordering::Relaxed);
    let (usage, result) = HEAP.measure(|| run(&fork));
    let state = fork.text_state(TEXT).expect("text state");
    let spent = Spent::of(
        state.work().take(),
        examined.load(std::sync::atomic::Ordering::Relaxed),
        usage,
    );
    (spent, result)
}

/// The visible rank at which `region` starts, and the scalar `at` of its base as drawn.
fn located(engine: &Engine, region: &Region, at: u8) -> (usize, String) {
    let start = engine
        .materialized()
        .position_index(
            TEXT,
            None,
            PositionKind::Text,
            PositionAffinity::Right,
            MaterializedPositionAnchor::Scalar(&region.first),
        )
        .expect("a region's first scalar is placed")
        .expect("text container");
    (start, region.scalars[usize::from(at) * BASE / 256].clone())
}

/// Every read of one region, each by name with its cost: the equal-output reads compared across
/// sizes.
fn reads(engine: &Engine, region: &Region, at: u8, key: u8) -> Vec<(&'static str, Spent)> {
    let (start, scalar) = located(engine, region, at);
    let offset = start + usize::from(at) * BASE / 512;
    let key = KEYS[usize::from(key) % KEYS.len()];
    let mut spent = Vec::new();
    let mut take = |name, cost: Spent| spent.push((name, cost));
    take(
        "page",
        read(engine, region, |engine| {
            engine
                .materialized()
                .text_scalars(TEXT, offset)
                .expect("text")
                .take(64)
                .count()
        })
        .0,
    );
    take(
        "runs",
        read(engine, region, |engine| {
            engine
                .materialized()
                .text_cursor(TEXT, offset)
                .expect("text")
                .take(16)
                .count()
        })
        .0,
    );
    take(
        "range",
        read(engine, region, |engine| {
            let from = engine
                .materialized()
                .position_index(
                    TEXT,
                    None,
                    PositionKind::Text,
                    PositionAffinity::Right,
                    MaterializedPositionAnchor::Scalar(&scalar),
                )
                .expect("placed")
                .expect("text");
            engine
                .materialized()
                .text_scalars(TEXT, from)
                .expect("text")
                .take(32)
                .count()
        })
        .0,
    );
    take(
        "point",
        read(engine, region, |engine| {
            engine.materialized().text_scalar(TEXT, &scalar)
        })
        .0,
    );
    take(
        "marked point",
        read(engine, region, |engine| {
            engine.materialized().text_marked_scalar(TEXT, &scalar)
        })
        .0,
    );
    take(
        "rank",
        read(engine, region, |engine| {
            engine.materialized().text_scalar_at(TEXT, offset)
        })
        .0,
    );
    take(
        "position",
        read(engine, region, |engine| {
            engine.materialized().position_index(
                TEXT,
                None,
                PositionKind::Text,
                PositionAffinity::Left,
                MaterializedPositionAnchor::Scalar(&scalar),
            )
        })
        .0,
    );
    take(
        "length",
        read(engine, region, |engine| {
            engine.materialized().text_length(TEXT)
        })
        .0,
    );
    take(
        "mark slot",
        read(engine, region, |engine| {
            engine.materialized().contributions(
                TEXT,
                SlotName::Mark { scalar: &scalar, key },
                false,
                0,
                16,
            )
        })
        .0,
    );
    take(
        "mark basis",
        read(engine, region, |engine| {
            engine
                .materialized()
                .maximal(TEXT, SlotName::Mark { scalar: &scalar, key })
        })
        .0,
    );
    spent
}

fn steps(tc: &TestCase) -> Vec<Step> {
    tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::booleans(),
        ))
        .max_size(24),
    )
}

/// Ten times the history costs an equal-output read a logarithmic factor at most.
fn within(small: Spent, large: Spent) -> bool {
    large.work <= small.work + small.work / 4 + 64
        && large.blocks <= small.blocks + small.blocks / 4 + 16
        && large.bytes <= small.bytes + small.bytes / 4 + 4_096
}

#[test]
fn every_text_read_costs_its_output_not_ten_times_the_history() {
    Hegel::new(|tc: TestCase| {
        let steps = steps(&tc);
        let at = tc.draw(gs::integers::<u8>());
        let key = tc.draw(gs::integers::<u8>());
        let (small, small_regions) = document(1, &steps);
        let (large, large_regions) = document(10, &steps);
        for (label, index) in [("first", 0), ("last", 9)] {
            let region = &small_regions[0];
            let measured = reads(&small.engine, region, at, key);
            let grown = reads(&large.engine, &large_regions[index], at, key);
            for ((name, one), (_, ten)) in measured.iter().zip(&grown) {
                eprintln!("TEXT_READ {label} {name} x1={one:?} x10={ten:?}");
                assert!(
                    within(*one, *ten),
                    "{name} in the {label} region grew with the history: {one:?} at x1, {ten:?} at x10"
                );
            }
        }
    })
    .settings(history::settings(12))
    .run();
}

/// A whole-value read costs the visible text: the scalars it renders, never the retracted
/// history between them.
#[test]
fn a_value_read_costs_the_visible_text_not_the_hidden_history() {
    Hegel::new(|tc: TestCase| {
        let steps = steps(&tc);
        for rounds in [1, 10] {
            let (doc, regions) = document(rounds, &steps);
            let region = &regions[rounds - 1];
            for (name, (spent, length)) in [
                (
                    "string",
                    read(&doc.engine, region, |engine| {
                        engine
                            .materialized()
                            .text_string(TEXT)
                            .expect("text")
                            .chars()
                            .count()
                    }),
                ),
                (
                    "scalars",
                    read(&doc.engine, region, |engine| {
                        engine.materialized().text(TEXT).expect("text").len()
                    }),
                ),
                (
                    "plain scalars",
                    read(&doc.engine, region, |engine| {
                        engine.materialized().plain_text(TEXT).expect("text").len()
                    }),
                ),
            ] {
                eprintln!("TEXT_VALUE rounds={rounds} {name} length={length} {spent:?}");
                assert!(
                    spent.work <= 3 * length + 256,
                    "a {name} read of {length} visible scalars worked {} at {rounds} rounds",
                    spent.work
                );
            }
        }
    })
    .settings(history::settings(8))
    .run();
}
