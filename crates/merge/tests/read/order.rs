use merge::protocol::Address;
use std::hint::black_box;

use merge::AuthoredOperation;

use testkit::{Dimension, Scaling, Work};

use crate::sequence::{fork, same_gap, Sequence};
use crate::HEAP;

fn allocated(run: impl FnOnce()) -> usize {
    usize::try_from(HEAP.measure(run).0.allocated).expect("bytes")
}

/// The bytes a list view allocates reading a sequence of `size` right after one edit to it.
fn reads_after_an_edit(size: usize) -> usize {
    let mut sequence = Sequence::appended(size);
    sequence.read(size);
    sequence.edit();
    allocated(|| sequence.read(size))
}

#[test]
fn reads_after_an_edit_cost_their_output_not_the_sequence() {
    let small = reads_after_an_edit(4_000);
    let large = reads_after_an_edit(64_000);
    println!("bytes read after an edit: 4k={small} 64k={large}");
    assert!(
        large <= small * 2,
        "reading a sequence after an edit re-derived its order: 4k={small} 64k={large}"
    );
}

#[test]
fn every_page_of_one_shows_the_entry_the_whole_order_holds_there() {
    let mut sequence = Sequence::appended(300);
    for _ in 0..40 {
        sequence.edit();
    }
    let raw = *sequence.placements[10].as_bytes();
    sequence.push(&[
        AuthoredOperation::SequenceMove {
            container: None,
            element: raw,
            after: None,
        },
        AuthoredOperation::SequenceRetract {
            container: None,
            element: *sequence.placements[20].as_bytes(),
        },
    ]);
    let materialized = sequence.engine.materialized();
    let (length, whole) = materialized
        .sequence_page(Address::Root, 0, usize::MAX)
        .unwrap();
    assert_eq!(length, whole.len());
    for (index, entry) in whole.iter().enumerate() {
        let (_, page) = materialized.sequence_page(Address::Root, index, 1).unwrap();
        assert_eq!(page.as_slice(), std::slice::from_ref(entry));
    }
}

#[test]
fn adversarial_shapes_read_their_output_after_an_edit() {
    for (label, build) in [
        ("same gap", &same_gap as &dyn Fn(usize) -> Sequence),
        ("fork", &fork as &dyn Fn(usize) -> Sequence),
    ] {
        let mut small = build(4_000);
        small.edit();
        let small_bytes = allocated(|| small.read(4_000));
        let mut large = build(64_000);
        large.edit();
        let large_bytes = allocated(|| large.read(64_000));
        println!("{label}: bytes read after an edit 4k={small_bytes} 64k={large_bytes}");
        assert!(
            large_bytes <= small_bytes * 2,
            "{label}: 4k={small_bytes} 64k={large_bytes}"
        );
    }
}

/// Chunks, tree nodes and entries the root sequence's reads examined since last asked.
fn work(sequence: &Sequence) -> usize {
    sequence
        .engine
        .work(Address::Root)
        .expect("a sequence counts its work")
        .visits
}

/// A list view's reads of a sequence: the visible prefix and `PAGES` continuation pages from the
/// middle, each from the offset the last one ended at, as a cursor resumes; the work and the
/// bytes they cost.
fn pages(sequence: &Sequence) -> (usize, usize) {
    const PAGE: usize = 32;
    const PAGES: usize = 8;
    let materialized = sequence.engine.materialized();
    let (length, _) = materialized.sequence_page(Address::Root, 0, 0).unwrap();
    let _ = work(sequence);
    let bytes = allocated(|| {
        let (_, prefix) = materialized.sequence_page(Address::Root, 0, PAGE).unwrap();
        assert_eq!(prefix.len(), PAGE.min(length));
        let mut offset = length / 2;
        for _ in 0..PAGES {
            let (_, page) = materialized
                .sequence_page(Address::Root, offset, PAGE)
                .unwrap();
            offset += page.len();
            black_box(page);
        }
    });
    (work(sequence), bytes)
}

const SCALES: [usize; 3] = [1_000, 16_000, 100_000];

/// The most entries one chunk of the order holds.
const CHUNK: usize = 64;

/// Work at each of `SCALES` grows no faster than the logarithm of the size: at most `slack`
/// visits past the smallest scale's work for each doubling beyond it, beside two chunks' worth
/// of entries, since how full the chunks a read lands in are differs with the size. Bytes stay
/// within twice the smallest scale's.
fn flat(label: &str, measured: &[(usize, usize)], slack: usize) {
    let (base_work, base_bytes) = measured[0];
    for (&size, &(work, bytes)) in SCALES.iter().zip(measured) {
        let doublings = (size / SCALES[0]).ilog2() as usize;
        println!("{label}: n={size} work={work} bytes={bytes}");
        assert!(
            work <= base_work + 2 * CHUNK + slack * doublings,
            "{label}: work at {size} is {work}, {base_work} at {}",
            SCALES[0]
        );
        assert!(
            bytes <= base_bytes * 2,
            "{label}: bytes at {size} are {bytes}, {base_bytes} at {}",
            SCALES[0]
        );
    }
}

/// Visible-prefix and continuation pages cost their output and a logarithmic seek on an appended
/// chain at 1k, 16k and 100k.
#[test]
fn sequence_pages_cost_their_output_at_every_scale() {
    let measured = SCALES.map(|size| {
        let sequence = Sequence::appended(size);
        pages(&sequence)
    });
    flat("visible", &measured, 16);
}

/// With every other element retracted, a page walks at most one hidden entry per rendered one
/// beside its seek, at 1k, 16k and 100k.
#[test]
fn alternating_visibility_pages_cost_twice_their_output() {
    let measured = SCALES.map(|size| {
        let mut sequence = Sequence::appended(size);
        sequence.retract((1..size).step_by(2));
        let (length, _) = sequence
            .engine
            .materialized()
            .sequence_page(Address::Root, 0, 0)
            .unwrap();
        assert_eq!(length, size / 2);
        pages(&sequence)
    });
    flat("alternating", &measured, 16);
    // Nine pages of 32 at two entries each, beside the seeks that start them.
    assert!(
        measured
            .iter()
            .all(|&(work, _)| work <= 2 * 9 * 32 + 5 * (CHUNK + 32)),
        "{measured:?}"
    );
}

/// Every element but the first and last `EDGE` retracted: pages that cross the hidden middle
/// skip its zero-weight subtrees, so their work is the
/// same at 1k, 16k and 100k but for the seek's depth.
#[test]
fn pages_skip_zero_weight_subtrees() {
    const EDGE: usize = 24;
    let measured = SCALES.map(|size| {
        let mut sequence = Sequence::appended(size);
        sequence.retract(EDGE..size - EDGE);
        let materialized = sequence.engine.materialized();
        let (length, _) = materialized.sequence_page(Address::Root, 0, 0).unwrap();
        assert_eq!(length, 2 * EDGE);
        let _ = work(&sequence);
        let bytes = allocated(|| {
            let (_, across) = materialized
                .sequence_page(Address::Root, EDGE / 2, EDGE)
                .unwrap();
            assert_eq!(across.len(), EDGE);
            assert_eq!(
                *across[EDGE / 2].position_id.operation(),
                sequence.placements[size - EDGE]
            );
        });
        (work(&sequence), bytes)
    });
    flat("hidden middle", &measured, 8);
    assert!(
        measured[2].0 < 400,
        "the 100k hidden middle walked {measured:?}"
    );
}

/// An insert allocates the same whatever the chunk it lands in holds: a chunk of a few items and
/// one of ten times as many (a chunk holds at most 64 entries, so both shapes are one chunk).
#[test]
fn an_insert_allocates_the_same_whatever_its_chunk_holds_as_it_scales() {
    Scaling::new(&[Dimension::constant("items", 4, 6)])
        .slack("blocks", 8)
        .run(testkit::settings(6), |shape| {
            let mut sequence = Sequence::appended(shape.count("items"));
            sequence.edit();
            let (usage, ()) = HEAP.measure(|| sequence.edit());
            Work::new().with("blocks", usage.blocks)
        });
}
