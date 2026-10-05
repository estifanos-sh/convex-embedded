//! Law: an author's order holds one insertion's keys in order, a run of consecutive offsets as
//! one stretch, so placing a run costs a bounded number of visited entries however long it is.
//! The gate counts visited order entries; wall time is not asserted.

use merge::testkit::visited;
use merge::{AuthorText, RawPosition, RawScalar};

fn operation(index: usize) -> RawPosition {
    let mut raw = [0; 26];
    raw[..16].copy_from_slice(&[2; 16]);
    raw[16..24].copy_from_slice(&(index as u64).to_be_bytes());
    raw
}

fn held_text(held: &[RawScalar]) -> AuthorText {
    let mut text = AuthorText::default();
    text.insert(None, held.iter().copied());
    text
}

fn counted(run: impl FnOnce()) -> usize {
    let before = visited();
    run();
    visited() - before
}

/// One insertion of a run's consecutive offsets is one stretch of the author's order, whatever
/// its length: placing it visits a bounded number of entries at 6,000 and at 60,000 scalars, and
/// a run of every offset a scalar can spell, 0 through 65,535, is held whole.
#[test]
fn one_run_inserted_whole_is_one_stretch_of_the_order() {
    let run = |count: usize| -> Vec<RawScalar> {
        (0..count)
            .map(|at| merge::raw_scalar_at(&operation(7), at).expect("scalar offset fits"))
            .collect()
    };
    let visits: Vec<usize> = [6_000, 60_000]
        .iter()
        .map(|count| {
            let scalars = run(*count);
            counted(|| {
                AuthorText::default().insert(None, scalars);
            })
        })
        .collect();
    assert!(
        visits[1] < visits[0].max(1) * 2,
        "placing one run visited entries per scalar: {visits:?}"
    );
    let every = run(65_536);
    let text = held_text(&every);
    assert!(text.visible_between(0, 65_536));
    assert!(!text.visible_between(65_535, 65_537));
}

/// Keys placed in one insertion keep their order across the splices it is cut into: with more
/// single-scalar runs than one splice holds, each after the first lands at its own rank.
#[test]
fn an_insertion_longer_than_a_splice_keeps_its_order() {
    let keys: Vec<RawScalar> = (0..200)
        .map(|at| merge::raw_scalar_at(&operation(at), 5).expect("scalar offset fits"))
        .collect();
    for (rank, key) in keys.iter().enumerate().skip(1) {
        let mut text = held_text(&keys);
        text.retract(keys.iter().filter(|other| *other != key).copied());
        assert!(
            text.visible_between(rank - 1, rank + 1),
            "key {rank} is not at its rank"
        );
    }
}
