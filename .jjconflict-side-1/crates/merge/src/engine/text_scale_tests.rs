use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
    TextMarkAffinity,
};

use super::super::text_work::Spent;
use super::super::{Engine, KindState};
use super::TextState;

const SIZES: [usize; 3] = [4_000, 16_000, 100_000];

struct Doc {
    engine: Engine,
    counter: u64,
    groups: Vec<Group>,
}

impl Doc {
    fn new() -> Self {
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
    fn push(&mut self, operations: impl FnOnce(&str) -> Vec<Operation>) -> String {
        self.counter += 1;
        let id = format!("actor:{}", self.counter);
        let operations = operations(&id);
        let group = Group {
            id: id.clone(),
            actor_id: "actor".to_owned(),
            counter: self.counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: (self.counter > 1)
                .then(|| format!("actor:{}", self.counter - 1))
                .into_iter()
                .collect(),
            context_root: None,
            context: Vec::new(),
            operations,
        };
        self.engine.deliver(&group).expect("group delivers");
        self.groups.push(group);
        id
    }

    fn insert(&mut self, after: Option<String>, text: String) -> String {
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

    fn mark(&mut self, scalars: Vec<String>, key: &str, affinity: MarkBoundaryAffinity) {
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

    fn retract(&mut self, scalars: &[String]) -> Vec<String> {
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

    fn hide(&mut self, groups: &[String]) {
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

    fn replay(&self) -> Self {
        let mut doc = Self::new();
        for group in &self.groups {
            doc.engine.deliver(group).expect("group replays");
        }
        doc
    }

    fn state(&self) -> &TextState {
        let KindState::Text(state) = &self.engine.slots.get("text").expect("text slot").out else {
            panic!("text state");
        };
        state
    }
}

/// `A`, `B`, then `size` scalars between them in insertions of `run` scalars; `marks` marks over
/// `A` and `B` written before the interior, so every interior scalar is covered by each of them,
/// on four keys so each key's winner is contested. Returns the document and its interior scalars.
fn covered(size: usize, run: usize, marks: usize) -> (Doc, Vec<String>) {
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
fn page(
    state: &TextState,
    start: usize,
    take: usize,
) -> (Spent, Vec<super::MaterializedTextScalar>) {
    state.work().take();
    let scalars = state.marked(start).take(take).collect::<Vec<_>>();
    (state.work().take(), scalars)
}

fn report(label: &str, rows: &[(usize, usize, usize, Spent)]) {
    for (size, marks, take, spent) in rows {
        eprintln!(
            "TEXT_PAGE {label} N={size} M={marks} k={take} visits={} predicates={} schedule={}",
            spent.visits, spent.predicates, spent.schedule
        );
    }
}

/// A page's work is bounded by what it returns and the marks over it: `take` scalars, each
/// source run the page crosses tested once per covering mark, and each covering mark opened once.
fn assert_bounded(label: &str, rows: &[(usize, usize, usize, Spent)]) {
    for (size, marks, take, spent) in rows {
        let runs = take.div_ceil(64) + 2;
        assert!(
            spent.visits <= 2 * take + 64,
            "{label} N={size} M={marks} k={take}: visited {} scalars",
            spent.visits
        );
        assert!(
            spent.predicates <= runs * marks + take,
            "{label} N={size} M={marks} k={take}: tested {} mark candidates",
            spent.predicates
        );
        assert!(
            spent.schedule <= 4 * marks + 16,
            "{label} N={size} M={marks} k={take}: scheduled {} entries",
            spent.schedule
        );
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn marked_pages_cost_their_output_and_covering_marks_not_the_text() {
    let mut rows = Vec::new();
    for size in SIZES {
        for marks in [1, 64] {
            let (doc, interior) = covered(size, 64, marks);
            for take in [1, 64] {
                let start = size / 2;
                let (spent, scalars) = page(doc.state(), start, take);
                assert_eq!(scalars.len(), take);
                assert_eq!(scalars[0].scalar_id, interior[start - 1]);
                assert_eq!(scalars[0].marks.len(), marks.min(4));
                rows.push((size, marks, take, spent));
            }
        }
    }
    report("covered", &rows);
    assert_bounded("covered", &rows);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn marked_pages_skip_hidden_retained_history() {
    let mut all = Vec::new();
    for run in [64, 16_384] {
        let mut rows = Vec::new();
        for size in SIZES {
            for marks in [1, 64] {
                let (mut doc, interior) = covered(size, run, marks);
                let middle = size / 2;
                let mut hidden = interior[..middle].to_vec();
                hidden.extend_from_slice(&interior[middle + 64..]);
                doc.retract(&hidden);
                for take in [1, 64] {
                    let (spent, scalars) = page(doc.state(), 1, take);
                    assert_eq!(scalars.len(), take);
                    assert_eq!(scalars[0].scalar_id, interior[middle]);
                    rows.push((size, marks, take, spent));
                }
            }
        }
        report(&format!("hidden run={run}"), &rows);
        all.push((format!("hidden run={run}"), rows));
    }
    for (label, rows) in &all {
        assert_bounded(label, rows);
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_retained_mark_keeps_repeated_appends_and_reads_local() {
    let mut rows = Vec::new();
    for size in SIZES {
        let (mut doc, interior) = covered(size, 64, 1);
        let mut after = interior[size - 1].clone();
        let mut total = Spent::default();
        for step in 0..64 {
            let insert = doc.insert(Some(after), "y".to_owned());
            after = format!("{insert}/0");
            let (spent, scalars) = page(doc.state(), size + step - 62, 64);
            assert_eq!(scalars.len(), 64);
            assert_eq!(scalars[63].scalar_id, after);
            assert_eq!(scalars[63].marks.len(), 1);
            total.visits += spent.visits;
            total.predicates += spent.predicates;
            total.schedule += spent.schedule;
        }
        rows.push((size, 1, 64 * 64, total));
    }
    report("append/read x64", &rows);
    for (size, _, _, spent) in &rows {
        assert!(spent.visits <= 64 * (2 * 64 + 64), "N={size}: {spent:?}");
        assert!(spent.predicates <= 64 * (4 + 64), "N={size}: {spent:?}");
        assert!(spent.schedule <= 64 * 20, "N={size}: {spent:?}");
    }
}

/// Every page agrees with the whole marked read and with each scalar's own marked point read.
fn agree(state: &TextState) -> Vec<super::MaterializedTextScalar> {
    let whole = state.marked(0).collect::<Vec<_>>();
    assert_eq!(whole.len(), state.length());
    for start in 0..whole.len() {
        let page = state.marked(start).take(16).collect::<Vec<_>>();
        assert_eq!(
            page,
            whole[start..whole.len().min(start + 16)],
            "page at {start}"
        );
        assert_eq!(
            state.marked_scalar(&whole[start].scalar_id).as_ref(),
            Some(&whole[start]),
            "point read at {start}"
        );
    }
    whole
}

#[test]
fn hidden_bulk_resurrects_between_affinity_marked_ends_exactly() {
    let mut doc = Doc::new();
    let ends = doc.insert(None, "AB".to_owned());
    let mut after = format!("{ends}/0");
    let mut interior = Vec::new();
    for _ in 0..40 {
        let insert = doc.insert(Some(after), "abcdefg".to_owned());
        interior.extend((0..7).map(|offset| format!("{insert}/{offset}")));
        after = format!("{insert}/6");
    }
    let retracts = doc.retract(&interior);
    for (key, affinity) in [
        ("k0", MarkBoundaryAffinity::Expand),
        ("k1", MarkBoundaryAffinity::Fixed),
        ("k0", MarkBoundaryAffinity::Fixed),
    ] {
        doc.mark(
            vec![format!("{ends}/0"), format!("{ends}/1")],
            key,
            affinity,
        );
    }
    let hidden = agree(doc.state());
    assert_eq!(hidden.len(), 2);
    assert!(hidden.iter().all(|scalar| scalar.marks.len() == 2));
    doc.hide(&retracts[..1]);
    // The resurrected interior was written before the marks, so none of them covers it.
    let resurrected = agree(doc.state());
    assert_eq!(resurrected.len(), 2 + 256);
    assert!(resurrected[1..257]
        .iter()
        .all(|scalar| scalar.marks.is_empty()));
    let late = doc.insert(Some(interior[100].clone()), "LATE".to_owned());
    doc.mark(
        interior[102..107].to_vec(),
        "k1",
        MarkBoundaryAffinity::Fixed,
    );
    doc.hide(&retracts[1..]);
    let whole = agree(doc.state());
    assert_eq!(whole.len(), 2 + 280 + 4);
    let at = |id: &str| {
        whole
            .iter()
            .find(|scalar| scalar.scalar_id == id)
            .expect("scalar renders")
    };
    // Written after every mark over the ends: covered by the highest mark of each key.
    for offset in 0..4 {
        let marks = &at(&format!("{late}/{offset}")).marks;
        assert_eq!(
            marks
                .iter()
                .map(|mark| mark.key.as_str())
                .collect::<Vec<_>>(),
            ["k0", "k1"]
        );
    }
    assert!(at(&interior[101]).marks.is_empty());
    for named in &interior[102..107] {
        assert_eq!(at(named).marks.len(), 1);
    }
    assert!(at(&interior[107]).marks.is_empty());
    let replayed = doc.replay();
    assert_eq!(agree(replayed.state()), whole);
    assert_eq!(replayed.engine.observe(), doc.engine.observe());
}

fn group(id: &str, dependencies: &[&str], operations: Vec<Operation>) -> Group {
    let (actor, counter) = id.split_once(':').expect("group id");
    Group {
        id: id.to_owned(),
        actor_id: actor.to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies.iter().map(|id| (*id).to_owned()).collect(),
        context_root: None,
        context: Vec::new(),
        operations,
    }
}

/// Scalars the rebuilt path examines freezing `marks` marks, each written by its own concurrent
/// author over two adjacent scalars of `size`, in a history with a visibility control so every
/// author's view is rebuilt.
fn rebuilt_marks(size: usize, marks: usize) -> (usize, Engine) {
    let mut engine = Doc::new().engine;
    let text = |id: &str, after: Option<&str>, text: String| Operation::TextInsert {
        id: id.to_owned(),
        container_id: "text".to_owned(),
        after_scalar_id: after.map(str::to_owned),
        text,
    };
    for (id, dependencies, operation) in [
        ("a:1", vec![], text("a:1:0", None, "x".repeat(size))),
        (
            "d:1",
            vec!["a:1"],
            text("d:1:0", Some("a:1:0/0"), "z".to_owned()),
        ),
        (
            "c:1",
            vec!["d:1"],
            Operation::GroupVisibilityAssign {
                id: "c:1:0".to_owned(),
                group_id: "d:1".to_owned(),
                visible: false,
            },
        ),
    ] {
        engine
            .deliver(&group(id, &dependencies, vec![operation]))
            .expect("setup delivers");
    }
    let KindState::Text(state) = &engine.slots.get("text").expect("text slot").out else {
        panic!("text state");
    };
    state.work().take();
    for mark in 0..marks {
        let id = format!("b{mark}:1");
        engine
            .deliver(&group(
                &id,
                &["a:1"],
                vec![Operation::TextMarkAssign {
                    id: format!("{id}:0"),
                    container_id: "text".to_owned(),
                    scalar_ids: vec![
                        format!("a:1:0/{}", 2 * mark + 1),
                        format!("a:1:0/{}", 2 * mark + 2),
                    ],
                    key: "k".to_owned(),
                    value: CanonicalValue::Boolean { value: true },
                    affinity: Some(TextMarkAffinity {
                        start: MarkBoundaryAffinity::Expand,
                        end: MarkBoundaryAffinity::Expand,
                    }),
                }],
            ))
            .expect("mark delivers");
    }
    let KindState::Text(state) = &engine.slots.get("text").expect("text slot").out else {
        panic!("text state");
    };
    let spent = state.work().take().visits;
    (spent, engine)
}

#[test]
fn rebuilt_mark_boundaries_cost_the_scalars_around_them() {
    for (size, marks) in [(256, 1), (256, 64), (4_096, 64)] {
        let (spent, engine) = rebuilt_marks(size, marks);
        eprintln!("REBUILT_MARKS N={size} M={marks} scalars={spent}");
        assert!(
            spent <= 8 * marks,
            "N={size} M={marks}: examined {spent} scalars"
        );
        let KindState::Text(state) = &engine.slots.get("text").expect("text slot").out else {
            panic!("text state");
        };
        let marked = state
            .marked(0)
            .filter(|scalar| !scalar.marks.is_empty())
            .count();
        assert_eq!(marked, 2 * marks);
    }
}

/// The work one concurrent insertion's predecessor seek spends when it lands beside a
/// higher-priority subtree of `size` insertions: at the document's start, or anchored inside it.
/// Its actor sorts below the chain's at the same height, so it follows the whole subtree.
fn concurrent_seek(size: usize, anchored: bool) -> usize {
    let mut doc = Doc::new();
    let mut after = None;
    let mut chain = Vec::with_capacity(size);
    for _ in 0..size {
        let insert = doc.insert(after, "x".to_owned());
        after = Some(format!("{insert}/0"));
        chain.push(insert);
    }
    let state = doc.state();
    state.work().take();
    state
        .order
        .order
        .examined
        .store(0, std::sync::atomic::Ordering::Relaxed);
    let anchor = anchored.then(|| format!("{}/0", chain[0]));
    doc.engine
        .deliver(&group(
            "a:1",
            if anchored { &["actor:1"] } else { &[] },
            vec![Operation::TextInsert {
                id: "a:1:0".to_owned(),
                container_id: "text".to_owned(),
                after_scalar_id: anchor.clone(),
                text: "z".to_owned(),
            }],
        ))
        .expect("concurrent insert delivers");
    let state = doc.state();
    let spent = state.work().take();
    let text = state
        .marked(0)
        .map(|scalar| scalar.value)
        .collect::<String>();
    assert_eq!(text.len(), size + 1);
    assert!(
        text.ends_with('z'),
        "the lower-priority insertion follows the subtree"
    );
    spent.visits
        + spent.schedule
        + state
            .order
            .order
            .examined
            .load(std::sync::atomic::Ordering::Relaxed)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_concurrent_insert_seeks_its_predecessor_in_history_flat_work() {
    for anchored in [false, true] {
        let spent = SIZES.map(|size| concurrent_seek(size, anchored));
        eprintln!("CONCURRENT_SEEK anchored={anchored} N={SIZES:?} work={spent:?}");
        assert!(
            spent.iter().all(|work| *work <= 2 * spent[0] + 64),
            "anchored={anchored}: {spent:?} over {SIZES:?}"
        );
    }
}

fn insert_at(id: &str, after: Option<&str>, text: &str) -> Operation {
    Operation::TextInsert {
        id: id.to_owned(),
        container_id: "text".to_owned(),
        after_scalar_id: after.map(str::to_owned),
        text: text.to_owned(),
    }
}

/// Every delivery order of concurrent insertions landing in a gap whose order labels have run
/// out, beside hidden and retracted siblings, renders one text: a first group writes enough
/// insertions at the document's start to exhaust the labels there and relabel them.
#[test]
#[cfg_attr(debug_assertions, ignore = "release relabel sweep")]
fn concurrent_insertions_converge_across_relabel_windows() {
    let dense = (0..5_000)
        .map(|ordinal| insert_at(&format!("base:1:{ordinal}"), None, "x"))
        .collect::<Vec<_>>();
    let groups = [
        group("base:1", &[], dense),
        group("a:1", &[], vec![insert_at("a:1:0", None, "lo")]),
        group(
            "zed:1",
            &["base:1"],
            vec![
                insert_at("zed:1:0", None, "hi"),
                insert_at("zed:1:1", Some("base:1:2500/0"), "mid"),
                Operation::TextRetract {
                    id: "zed:1:2".to_owned(),
                    container_id: "text".to_owned(),
                    scalar_ids: (2_490..2_500)
                        .map(|ordinal| format!("base:1:{ordinal}/0"))
                        .collect(),
                },
            ],
        ),
        group(
            "b:1",
            &["base:1"],
            vec![insert_at("b:1:0", Some("base:1:2500/0"), "hidden")],
        ),
        group(
            "b:2",
            &["b:1"],
            vec![Operation::GroupVisibilityAssign {
                id: "b:2:0".to_owned(),
                group_id: "b:1".to_owned(),
                visible: false,
            }],
        ),
    ];
    let mut relabelled = 0;
    let mut rendered = None;
    let mut order = (0..groups.len()).collect::<Vec<_>>();
    let mut visit = |order: &[usize]| {
        let mut doc = Doc::new();
        for index in order {
            doc.engine.deliver(&groups[*index]).expect("group delivers");
        }
        relabelled += doc.state().work().take().schedule;
        let observed = doc.engine.observe();
        match &rendered {
            None => rendered = Some(observed),
            Some(first) => assert_eq!(&observed, first, "delivery {order:?}"),
        }
    };
    permute(&mut order, 0, &mut visit);
    assert!(relabelled > 0, "the dense gap never relabelled");
    let text = rendered.expect("a delivery")["text"]["text"]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(text.starts_with("hi"));
    assert!(text.ends_with("lo"));
    assert!(!text.contains("hidden"));
    assert_eq!(text.chars().count(), 2 + 5_000 - 10 + 3 + 2);
}

fn permute(order: &mut [usize], at: usize, visit: &mut impl FnMut(&[usize])) {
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
