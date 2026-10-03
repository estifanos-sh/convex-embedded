//! Every text read costs what it returns (AGENTS.md, "Read cost laws").
//!
//! A drawn round is written as two regions for the small document and twenty for the large
//! (`merge::testkit::Regions`), so the first and last regions of both hold the same text and a
//! read there may cost a logarithmic factor more at ten times the history, never the history
//! itself. Each read is taken right after a keystroke, so no cache an earlier read built answers
//! it.

use std::hint::black_box;

use hegel::{generators as gs, tuples, Hegel, TestCase};
use merge::decode_group;
use merge::engine::{Engine, MaterializedPositionAnchor, SlotName, Work};
use merge::protocol::ContainerKind;
use merge::testkit::{Region, RegionStep, Regions, REGION_BASE};
use merge::token::{PositionAffinity, PositionKind};

use crate::{history, HEAP};

/// A root text's container.
const TEXT: &str = "";
const LINEAGE: [u8; 32] = [7; 32];
const KEYS: [&str; 3] = ["bold", "link", "note"];

/// A drawn round written `rounds` times, and the engine a reader holds it in.
struct Document {
    regions: Regions,
    engine: Engine,
}

impl Document {
    fn new(rounds: usize, steps: &[RegionStep]) -> Self {
        let regions = Regions::written(ContainerKind::Text, LINEAGE, rounds, steps);
        let mut engine = Regions::engine(ContainerKind::Text, LINEAGE);
        for frame in regions.frames() {
            engine
                .deliver(&decode_group(frame).expect("a written frame decodes"))
                .expect("a written group delivers");
        }
        Self { regions, engine }
    }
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

/// Take one read's cost right after a keystroke in region `region`.
fn read<R>(document: &mut Document, region: usize, run: impl FnOnce(&Engine) -> R) -> (Spent, R) {
    let keystroke = document.regions.keystroke(region);
    document
        .engine
        .deliver(&decode_group(&keystroke).expect("a keystroke decodes"))
        .expect("a keystroke delivers");
    let engine = &document.engine;
    let state = engine.text_state(TEXT).expect("text state");
    state.work().take();
    let examined = state.examined();
    examined.store(0, std::sync::atomic::Ordering::Relaxed);
    let (usage, result) = HEAP.measure(|| run(engine));
    let state = engine.text_state(TEXT).expect("text state");
    let spent = Spent::of(
        state.work().take(),
        examined.load(std::sync::atomic::Ordering::Relaxed),
        usage,
    );
    (spent, result)
}

/// The visible rank at which `region` starts, and the scalar `at` of its base as drawn.
fn located(engine: &Engine, region: &Region, at: u8) -> (usize, String) {
    let first = Regions::name(region.first());
    let start = engine
        .materialized()
        .position_index(
            TEXT,
            None,
            PositionKind::Text,
            PositionAffinity::Right,
            MaterializedPositionAnchor::Scalar(&first),
        )
        .expect("a region's first scalar is placed")
        .expect("text container");
    (
        start,
        Regions::name(&region.scalars[usize::from(at) * REGION_BASE / 256]),
    )
}

/// One read, its result kept alive until it is measured.
type Read<'a> = Box<dyn Fn(&Engine) + 'a>;

fn placed(engine: &Engine, scalar: &str, affinity: PositionAffinity) -> usize {
    engine
        .materialized()
        .position_index(
            TEXT,
            None,
            PositionKind::Text,
            affinity,
            MaterializedPositionAnchor::Scalar(scalar),
        )
        .expect("placed")
        .expect("text")
}

/// The reads that walk or seek the order: pages, runs, a range, points, ranks and positions.
fn order_reads(scalar: &str, offset: usize) -> Vec<(&'static str, Read<'_>)> {
    vec![
        (
            "page",
            Box::new(move |engine| {
                let page = engine.materialized().text_scalars(TEXT, offset);
                black_box(page.expect("text").take(64).count());
            }),
        ),
        (
            "runs",
            Box::new(move |engine| {
                let runs = engine.materialized().text_cursor(TEXT, offset);
                black_box(runs.expect("text").take(16).count());
            }),
        ),
        (
            "range",
            Box::new(move |engine| {
                let from = placed(engine, scalar, PositionAffinity::Right);
                let range = engine.materialized().text_scalars(TEXT, from);
                black_box(range.expect("text").take(32).count());
            }),
        ),
        (
            "point",
            Box::new(move |engine| {
                black_box(engine.materialized().text_scalar(TEXT, scalar));
            }),
        ),
        (
            "rank",
            Box::new(move |engine| {
                black_box(engine.materialized().text_scalar_at(TEXT, offset));
            }),
        ),
        (
            "position",
            Box::new(move |engine| {
                black_box(placed(engine, scalar, PositionAffinity::Left));
            }),
        ),
        (
            "length",
            Box::new(|engine| {
                black_box(engine.materialized().text_length(TEXT));
            }),
        ),
    ]
}

/// The reads that weigh the marks over one scalar.
fn mark_reads<'a>(scalar: &'a str, key: &'a str) -> Vec<(&'static str, Read<'a>)> {
    let slot = SlotName::Mark { scalar, key };
    vec![
        (
            "marked point",
            Box::new(move |engine| {
                black_box(engine.materialized().text_marked_scalar(TEXT, scalar));
            }),
        ),
        (
            "mark slot",
            Box::new(move |engine| {
                black_box(
                    engine
                        .materialized()
                        .contributions(TEXT, slot, false, 0, 16),
                );
            }),
        ),
        (
            "mark conflict",
            Box::new(move |engine| {
                black_box(engine.materialized().maximal(TEXT, slot));
            }),
        ),
    ]
}

/// Every equal-output read of one region, each by name with its cost.
fn reads(document: &mut Document, region: usize, at: u8, key: u8) -> Vec<(&'static str, Spent)> {
    let (start, scalar) = located(&document.engine, &document.regions.regions()[region], at);
    let offset = start + usize::from(at) * REGION_BASE / 512;
    let key = KEYS[usize::from(key) % KEYS.len()];
    // A walk can run past its region into the next, which a short drawn region makes likely: only
    // the last region's walks read the same text at both sizes.
    let last = region + 1 == document.regions.regions().len();
    order_reads(&scalar, offset)
        .into_iter()
        .filter(|(name, _)| last || !matches!(*name, "page" | "runs" | "range"))
        .chain(mark_reads(&scalar, key))
        .map(|(name, run)| (name, read(document, region, |engine| run(engine)).0))
        .collect()
}

fn steps(tc: &TestCase) -> Vec<RegionStep> {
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
        let mut small = Document::new(2, &steps);
        let mut large = Document::new(20, &steps);
        for (label, one, ten) in [("first", 0, 0), ("last", 1, 19)] {
            let measured = reads(&mut small, one, at, key);
            let grown = reads(&mut large, ten, at, key);
            for ((name, one), (_, ten)) in measured.iter().zip(&grown) {
                eprintln!("TEXT_READ {label} {name} x1={one:?} x10={ten:?}");
                assert!(
                    within(*one, *ten),
                    "{name} in the {label} region grew with the history: {one:?}, then {ten:?}"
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
        for rounds in [2, 20] {
            let mut document = Document::new(rounds, &steps);
            let region = rounds - 1;
            for (name, (spent, length)) in [
                (
                    "string",
                    read(&mut document, region, |engine| {
                        let text = engine.materialized().text_string(TEXT);
                        text.expect("text").chars().count()
                    }),
                ),
                (
                    "scalars",
                    read(&mut document, region, |engine| {
                        engine.materialized().text(TEXT).expect("text").len()
                    }),
                ),
                (
                    "plain scalars",
                    read(&mut document, region, |engine| {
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

/// A document's text is found by its identity without a scan, and listed among the texts a paged
/// projection keeps; an identity no create names resolves to nothing.
#[test]
fn a_document_names_its_text_by_identity() {
    let regions = Regions::written(ContainerKind::Map, LINEAGE, 1, &[]);
    let mut engine = Regions::engine(ContainerKind::Map, LINEAGE);
    for frame in regions.frames() {
        engine
            .deliver(&decode_group(frame).expect("a written frame decodes"))
            .expect("a written group delivers");
    }
    let text = regions.text().expect("the map publishes a text");
    let name = regions.container();
    assert_eq!(engine.names().container(&text), Some(name.as_str()));
    assert_eq!(engine.materialized().texts(), vec![(name.as_str(), text)]);
    let mut bytes = *text.operation().as_bytes();
    bytes[23] ^= 1;
    let foreign = merge::ContainerId::from_operation(
        merge::OperationId::decode(&bytes).expect("an operation identity"),
    );
    assert_eq!(engine.names().container(&foreign), None);
}
