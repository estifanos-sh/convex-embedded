//! The Conflicts laws over any drawn history: every slot — a cell, a map key, an element's or a
//! node's placements, one text scalar's marks on a key — lists the same contributions with the
//! same dispositions, conflict and replacement links under any two delivery orders; its conflict
//! is exactly its `current` and `concurrent` contributions beside the `discarded` ones no live
//! placement saw; its `current` contribution is what the projection renders; a contribution
//! answers alone as it lists; and pages of any size concatenate to the listing.
#![cfg(feature = "testkit")]

use std::collections::BTreeSet;

use crate::history;

use hegel::generators as gs;
use hegel::{Generator, Hegel, TestCase};
use merge::{
    engine::{Disposition, Materialized, MaterializedContribution},
    protocol::{Container, ContainerKind, Group},
    testkit::ListedSlot as Named,
    Engine,
};

/// A doc's root map reaches every nested kind; a root of each slotted kind draws its conflicts
/// densely.
const ROOTS: [ContainerKind; 5] = [
    ContainerKind::Map,
    ContainerKind::Cell,
    ContainerKind::Sequence,
    ContainerKind::Tree,
    ContainerKind::Text,
];

fn engine(root: ContainerKind, groups: &[Group], order: &[usize]) -> Engine {
    let mut engine = Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: root,
        }],
    )
    .expect("an empty field");
    for index in order {
        engine.deliver(&groups[*index]).expect("a group delivers");
    }
    engine
}

/// What a slot answers: its whole listing, its conflict, and each contribution's direct
/// replacers, by identity.
#[derive(Debug, PartialEq)]
struct Listing {
    all: Vec<(String, &'static str)>,
    maximal: Vec<String>,
    replacers: Vec<Vec<String>>,
}

fn listing(materialized: Materialized<'_>, named: &Named) -> Option<Listing> {
    let (total, all) =
        materialized.contributions(named.container(), named.name(), false, 0, usize::MAX)?;
    assert_eq!(
        total,
        all.len(),
        "{named:?}: a total counts its whole listing"
    );
    let (conflict, maximal) =
        materialized.contributions(named.container(), named.name(), true, 0, usize::MAX)?;
    assert_eq!(
        conflict,
        maximal.len(),
        "{named:?}: a total counts its whole conflict"
    );
    let replacers = all
        .iter()
        .map(|entry| {
            let id = production(entry);
            let (count, page) = materialized
                .replacers(&id, named.scalar(), 0, usize::MAX)
                .unwrap_or_else(|| panic!("{named:?}: a listed contribution has replacers"));
            assert_eq!(count, page.len());
            page.into_iter().map(|each| each.operation_id).collect()
        })
        .collect();
    Some(Listing {
        all: all
            .iter()
            .map(|entry| (entry.operation_id.clone(), entry.disposition.name()))
            .collect(),
        maximal: maximal
            .into_iter()
            .map(|entry| entry.operation_id)
            .collect(),
        replacers,
    })
}

fn production(entry: &MaterializedContribution) -> merge::OperationId {
    entry
        .production_operation_id
        .clone()
        .expect("an applied contribution has production bytes")
}

/// The laws one slot's listing keeps within one engine.
fn lawful(engine: &Engine, named: &Named, pages: usize) {
    let materialized = engine.materialized();
    let Some((_, all)) =
        materialized.contributions(named.container(), named.name(), false, 0, usize::MAX)
    else {
        return;
    };
    let (_, maximal) = materialized
        .contributions(named.container(), named.name(), true, 0, usize::MAX)
        .expect("a listed slot lists its conflict");
    let disposition = |id: &str| {
        all.iter()
            .find(|entry| entry.operation_id == id)
            .map(|entry| entry.disposition)
    };
    let current: Vec<&MaterializedContribution> = all
        .iter()
        .filter(|entry| entry.disposition == Disposition::Current)
        .collect();
    assert!(
        current.len() <= 1,
        "{named:?}: one current contribution at most: {all:?}"
    );
    for entry in &maximal {
        assert!(
            matches!(
                disposition(&entry.operation_id),
                Some(Disposition::Current | Disposition::Concurrent | Disposition::Discarded)
            ),
            "{named:?}: the conflict holds {entry:?}, which is neither current, concurrent nor \
             discarded: {all:?}"
        );
    }
    for entry in &all {
        if matches!(
            entry.disposition,
            Disposition::Current | Disposition::Concurrent
        ) {
            assert!(
                maximal
                    .iter()
                    .any(|each| each.operation_id == entry.operation_id),
                "{named:?}: the conflict leaves out {entry:?}: {maximal:?}"
            );
        }
        if let Named::Mark(..) = named {
            assert_ne!(entry.disposition, Disposition::Retracted, "{named:?}");
        }
        let alone = materialized
            .contribution(&production(entry), named.scalar())
            .unwrap_or_else(|| panic!("{named:?}: {entry:?} answers alone"));
        assert_eq!(
            &alone, entry,
            "{named:?}: a contribution answers alone as it lists"
        );
        let (_, replacers) = materialized
            .replacers(&production(entry), named.scalar(), 0, usize::MAX)
            .expect("a listed contribution has replacers");
        if entry.disposition == Disposition::Replaced {
            assert!(
                !replacers.is_empty(),
                "{named:?}: {entry:?} is replaced by nothing"
            );
        }
        let at = all
            .iter()
            .position(|each| each.operation_id == entry.operation_id)
            .expect("listed");
        for replacer in &replacers {
            let above = all
                .iter()
                .position(|each| each.operation_id == replacer.operation_id)
                .unwrap_or_else(|| panic!("{named:?}: replacer {replacer:?} is not in the slot"));
            assert!(
                above < at,
                "{named:?}: {replacer:?} replaced what outranks it"
            );
        }
    }
    rendered(engine, named, &all, current.first().copied());
    for maximal_only in [false, true] {
        let (total, whole) = materialized
            .contributions(named.container(), named.name(), maximal_only, 0, usize::MAX)
            .expect("listed");
        let mut paged = Vec::new();
        while paged.len() < total {
            let (again, page) = materialized
                .contributions(
                    named.container(),
                    named.name(),
                    maximal_only,
                    paged.len(),
                    pages,
                )
                .expect("listed");
            assert_eq!(again, total);
            assert!(!page.is_empty() && page.len() <= pages);
            paged.extend(page);
        }
        assert_eq!(
            paged, whole,
            "{named:?}: pages of {pages} concatenate to the listing"
        );
    }
}

/// The projection renders the slot's `current` contribution, and nothing when it has none.
fn rendered(
    engine: &Engine,
    named: &Named,
    all: &[MaterializedContribution],
    current: Option<&MaterializedContribution>,
) {
    let materialized = engine.materialized();
    let assigned = current
        .filter(|entry| entry.value.is_some())
        .map(|entry| entry.operation_id.as_str());
    let current = current.map(|entry| entry.operation_id.as_str());
    match named {
        Named::Cell(container) => {
            let shown = materialized
                .cell(container)
                .flatten()
                .map(|entry| entry.operation_id);
            assert_eq!(shown.as_deref(), current, "{named:?}");
        }
        Named::Key(container, key) => match engine.container(container).kind() {
            Some(ContainerKind::Map) => {
                let shown = materialized
                    .map_entry(container, key)
                    .flatten()
                    .map(|entry| entry.operation_id);
                assert_eq!(shown.as_deref(), current, "{named:?}");
            }
            Some(ContainerKind::Sequence) => {
                let shown = materialized
                    .sequence(container)
                    .unwrap_or_default()
                    .iter()
                    .any(|entry| entry.element_id == *key);
                assert_eq!(shown, current.is_some(), "{named:?}");
            }
            Some(ContainerKind::Tree) => {
                let shown = materialized
                    .tree(container)
                    .unwrap_or_default()
                    .iter()
                    .any(|entry| entry.node_id == *key);
                // A node renders at its current placement, or at the root once the cycle law
                // refused every placement it has.
                let fallen = all
                    .iter()
                    .all(|entry| entry.disposition == Disposition::Discarded);
                assert!(current.is_none() || shown, "{named:?}: {all:?}");
                assert!(!shown || current.is_some() || fallen, "{named:?}: {all:?}");
            }
            _ => {}
        },
        Named::Mark(container, scalar, key) => {
            let scalars = materialized.text(container).expect("a listed text");
            let shown = scalars
                .iter()
                .find(|each| each.scalar_id == *scalar)
                .expect("a listed scalar renders")
                .marks
                .iter()
                .find(|mark| mark.key == *key)
                .map(|mark| mark.operation_id.clone());
            assert_eq!(shown.as_deref(), assigned, "{named:?}");
        }
    }
}

/// Which kind of slot `named` is, for the tally of what the draws reached.
fn kind(engine: &Engine, named: &Named) -> &'static str {
    match (named, engine.container(named.container()).kind()) {
        (Named::Cell(_), _) => "cell",
        (Named::Mark(..), _) => "mark",
        (_, Some(ContainerKind::Sequence)) => "sequence",
        (_, Some(ContainerKind::Tree)) => "tree",
        _ => "map",
    }
}

fn run(tc: &TestCase, reached: &mut BTreeSet<(&'static str, &'static str)>) {
    let root = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
    let groups = history::groups(tc, root);
    let first = history::order(tc, groups.len());
    let second = history::order(tc, groups.len());
    let pages = tc.draw(gs::integers::<usize>().min_value(1).max_value(64));
    let left = engine(root, &groups, &first);
    let right = engine(root, &groups, &second);
    let named = left.listed_slots();
    assert_eq!(named, right.listed_slots());
    for each in &named {
        lawful(&left, each, pages);
        let listed = listing(left.materialized(), each);
        assert_eq!(
            listed,
            listing(right.materialized(), each),
            "{each:?} lists differently under delivery orders {first:?} and {second:?}"
        );
        for (_, disposition) in listed.iter().flat_map(|listed| &listed.all) {
            reached.insert((kind(&left, each), disposition));
        }
    }
}

#[test]
fn every_slot_lists_lawfully_and_alike_under_any_two_delivery_orders() {
    let mut reached = BTreeSet::new();
    Hegel::new(|tc: TestCase| run(&tc, &mut reached))
        .settings(history::settings(400))
        .run();
    for expected in [
        ("cell", "concurrent"),
        ("map", "retracted"),
        ("map", "replaced"),
        ("sequence", "retracted"),
        ("tree", "discarded"),
        ("mark", "replaced"),
        ("tree", "retracted"),
    ] {
        assert!(
            reached.contains(&expected),
            "no draw reached {expected:?}: {reached:?}"
        );
    }
}
