//! Law: a speculative fork of a merge field shares its committed history, so opening one and
//! authoring one edit into it costs work bounded by the edit, not by the groups already held. The
//! gate counts allocations on this thread; wall time is printed, never asserted.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

use merge::AuthoredOperation;

use super::MergeField;
use crate::types::MergeFieldKind;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + layout.size() as u64))
            .unwrap_or_default();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + new_size as u64))
            .unwrap_or_default();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const ACTOR: [u8; 16] = [1; 16];
const EPOCH: u64 = 7;

#[derive(Debug, Clone, Copy)]
struct Cost {
    allocations: u64,
    bytes: u64,
}

fn counted<R>(run: impl FnOnce() -> R) -> (Cost, R) {
    let allocations = ALLOCATIONS.with(Cell::get);
    let bytes = BYTES.with(Cell::get);
    let result = run();
    (
        Cost {
            allocations: ALLOCATIONS.with(Cell::get) - allocations,
            bytes: BYTES.with(Cell::get) - bytes,
        },
        result,
    )
}

fn insert(text: &str) -> [AuthoredOperation; 1] {
    [AuthoredOperation::TextInsert {
        container: None,
        after: None,
        text: text.to_owned(),
    }]
}

/// `groups` single-scalar groups by one actor, with the author view built as a plan reads it.
fn history(groups: u64) -> MergeField {
    let mut field = MergeField::default();
    for counter in 0..groups {
        field
            .author_reserved(MergeFieldKind::Text, ACTOR, counter, EPOCH, &insert("x"))
            .expect("author committed history");
    }
    let _ = field.author_source();
    field
}

/// One speculative edit: open a fork of `field`, author into it, keep the fork.
fn edit(field: &MergeField) -> (Cost, MergeField) {
    counted(|| {
        let mut fork = field.fork();
        fork.author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("z"))
            .expect("author the speculative edit");
        fork
    })
}

/// Counts one speculative edit at each history size and holds the largest within `bound` times
/// the smallest.
fn scale(sizes: &[u64], bound: u64) {
    let mut costs = Vec::new();
    for &groups in sizes {
        let field = history(groups);
        let held = field.checkpoint_bytes();
        let _ = edit(&field);
        let started = Instant::now();
        let (cost, fork) = edit(&field);
        let elapsed = started.elapsed();
        assert_eq!(fork.groups.len(), field.groups.len() + 1);
        assert_eq!(
            field.checkpoint_bytes(),
            held,
            "the base saw the fork's edit"
        );
        println!(
            "speculative edit groups={groups} allocations={} bytes={} elapsed={elapsed:?}",
            cost.allocations, cost.bytes
        );
        costs.push(cost);
    }
    let (Some(small), Some(large)) = (costs.first(), costs.last()) else {
        return;
    };
    assert!(
        large.allocations < small.allocations * bound,
        "edit allocations grew with history: {costs:?}"
    );
    assert!(
        large.bytes < small.bytes * bound,
        "edit bytes grew with history: {costs:?}"
    );
}

#[test]
fn a_speculative_edit_costs_the_edit_not_the_committed_history() {
    scale(&[1_000, 8_000], 2);
}

#[test]
#[ignore = "release scale gate: cargo nextest run --release -p storage --lib --run-ignored only"]
fn a_speculative_edit_stays_bounded_from_4k_to_100k_groups() {
    scale(&[4_000, 16_000, 100_000], 4);
}

#[test]
fn a_fork_and_its_base_diverge_without_seeing_each_other() {
    let base = history(8);
    let held = base.checkpoint_bytes();
    let frontier = base.frontier();

    let mut fork = base.fork();
    let edit = fork
        .author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("f"))
        .expect("author into the fork");
    assert_eq!(base.checkpoint_bytes(), held);
    assert_eq!(base.frontier(), frontier);
    assert!(!base.holds(&edit).expect("probe the base"));
    assert_eq!(
        base.value_json(MergeFieldKind::Text).expect("read base"),
        serde_json::json!("xxxxxxxx")
    );

    let mut sibling = base.fork();
    let other = sibling
        .author(MergeFieldKind::Text, [2; 16], EPOCH, &insert("s"))
        .expect("author into a sibling fork");
    assert!(!fork.holds(&other).expect("probe the fork"));
    assert_eq!(
        fork.value_json(MergeFieldKind::Text).expect("read fork"),
        serde_json::json!("fxxxxxxxx")
    );

    let conflicting = {
        let mut rival = base.fork();
        rival
            .author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("r"))
            .expect("author the rival edit under the same identity")
    };
    assert_ne!(conflicting, edit);
    fork.admit(MergeFieldKind::Text, &conflicting)
        .expect_err("one group identity with other bytes is refused");
    assert_eq!(
        fork.value_json(MergeFieldKind::Text).expect("reread fork"),
        serde_json::json!("fxxxxxxxx")
    );
    fork.admit(MergeFieldKind::Text, &other)
        .expect("the sibling's edit merges into the fork");
    assert_eq!(base.checkpoint_bytes(), held);
}

#[test]
fn a_refused_update_on_a_fork_rolls_back_and_a_retry_commits() {
    let base = history(4);
    let held = base.checkpoint_bytes();
    let mut fork = base.fork();
    let good = {
        let mut ahead = base.fork();
        ahead
            .author(MergeFieldKind::Text, [2; 16], EPOCH, &insert("g"))
            .expect("author the good edit")
    };
    let bad = {
        let mut ahead = base.fork();
        ahead
            .author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("b"))
            .expect("author the edit whose identity the fork will hold")
    };
    fork.author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("c"))
        .expect("author the edit that claims the identity first");
    let before = fork.checkpoint_bytes();
    let frontier = fork.frontier();
    let update = merge::checkpoint::Checkpoint::new(vec![good.as_slice(), bad.as_slice()]).encode();
    fork.admit(MergeFieldKind::Text, &update)
        .expect_err("the second frame conflicts, so the whole update is refused");
    assert_eq!(fork.checkpoint_bytes(), before);
    assert_eq!(fork.frontier(), frontier);
    assert!(!fork.holds(&good).expect("probe the fork"));

    fork.admit(MergeFieldKind::Text, &good)
        .expect("the good frame alone commits on retry");
    assert!(fork.holds(&good).expect("probe the fork"));
    assert_eq!(base.checkpoint_bytes(), held);
}

/// Law: a field hydrated from frames it already verified replays them without digesting a
/// single context root; only what it then authors digests one.
#[test]
fn a_hydrated_history_replays_without_deriving_its_roots_again() {
    let roots = |field: &MergeField| {
        field
            .engine
            .borrow()
            .as_ref()
            .map_or(0, |(_, engine)| engine.roots_derived())
    };
    for groups in [100, 1_500] {
        let held = history(groups).checkpoint_bytes();
        let mut cold = MergeField::default();
        cold.admit_hydrated(MergeFieldKind::Text, &held)
            .expect("hydrate the held frames");
        cold.materialize(MergeFieldKind::Text)
            .expect("materialize the hydrated field");
        let hydrated = roots(&cold);
        cold.author(MergeFieldKind::Text, ACTOR, EPOCH, &insert("z"))
            .expect("author after the cold open");
        let authored = roots(&cold);
        println!("cost matrix: cold open text groups={groups} roots_derived={hydrated} after_edit={authored}");
        assert_eq!(
            hydrated, 0,
            "hydrating {groups} verified groups derived roots"
        );
        assert!(authored <= 2, "one edit derived {authored} roots");
    }
}
