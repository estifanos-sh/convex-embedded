use crate::document::{covered, group, page, Doc};
use merge::engine::Work as Spent;
use merge::protocol::Operation;

const SIZES: [usize; 3] = [4_000, 16_000, 100_000];

fn report(label: &str, rows: &[(usize, usize, usize, Spent)]) {
    for (size, marks, take, spent) in rows {
        eprintln!(
            "TEXT_PAGE {label} N={size} M={marks} k={take} visits={} predicates={} schedule={}",
            spent.visits, spent.predicates, spent.schedule
        );
    }
}

/// A page's work is bounded by what it returns and the marks over it: `take` scalars, each
/// source run the page crosses tested once per covering mark, and each covering mark opened once,
/// its window's end placed by rank within one order chunk.
fn assert_bounded(label: &str, rows: &[(usize, usize, usize, Spent)]) {
    for (size, marks, take, spent) in rows {
        let runs = take.div_ceil(64) + 2;
        assert!(
            spent.visits <= 2 * take + 64 + 64 * marks,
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
        .examined()
        .store(0, std::sync::atomic::Ordering::Relaxed);
    let anchor = anchored.then(|| format!("{}/0", chain[0]));
    doc.engine
        .deliver(&group(
            "a:1",
            if anchored { &["actor:1"] } else { &[] },
            vec![Operation::TextInsert {
                id: "a:1:0".to_owned(),
                container_id: "text".to_owned(),
                after_scalar_id: anchor,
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
    spent.visits + spent.schedule + state.examined().load(std::sync::atomic::Ordering::Relaxed)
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
/// out, beside retracted siblings, renders one text: a first group writes enough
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
            vec![Operation::TextRetract {
                id: "b:2:0".to_owned(),
                container_id: "text".to_owned(),
                scalar_ids: (0..6).map(|offset| format!("b:1:0/{offset}")).collect(),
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
