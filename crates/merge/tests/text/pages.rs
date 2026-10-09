use merge::protocol::Address;
use std::hint::black_box;

use merge::protocol::MarkBoundaryAffinity;

use crate::{
    document::{covered, Doc},
    HEAP,
};

fn measure(run: impl FnOnce()) -> (usize, usize) {
    let usage = HEAP.measure(run).0;
    (
        usize::try_from(usage.blocks).expect("blocks"),
        usize::try_from(usage.allocated).expect("bytes"),
    )
}

/// `A`, `size` scalars in insertions of 64, then `B`, under `marks` marks over `A` and `B`
/// written before the interior, so each of them covers every interior scalar.
fn document(size: usize, marks: usize, hidden: bool) -> Doc {
    let (mut doc, interior) = covered(size, 64, marks);
    if hidden {
        let middle = interior.len() / 2;
        doc.retract(&interior[..middle]);
        doc.retract(&interior[middle + 64..]);
    }
    doc
}

fn page(doc: &Doc, start: usize, take: usize) -> (usize, usize) {
    measure(|| {
        let page = doc
            .writer
            .engine
            .materialized()
            .text_scalars(Address::Root, start)
            .unwrap()
            .take(take)
            .collect::<Vec<_>>();
        assert_eq!(page.len(), take);
        black_box(page);
    })
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release allocation gate")]
fn marked_page_allocations_follow_the_page_not_the_text() {
    let mut rows = Vec::new();
    for hidden in [false, true] {
        for size in [4_096, 16_384, 102_400] {
            for marks in [0, 1, 64] {
                let doc = document(size, marks, hidden);
                let start = if hidden { 1 } else { size / 2 };
                for take in [1, 64] {
                    let cold = page(&doc, start, take);
                    let warm = page(&doc, start, take);
                    eprintln!(
                        "TEXT_ALLOC hidden={hidden} N={size} M={marks} k={take} cold={}/{}B warm={}/{}B",
                        cold.0, cold.1, warm.0, warm.1
                    );
                    rows.push((hidden, size, marks, take, cold, warm));
                }
            }
        }
    }
    for (hidden, size, marks, take, cold, warm) in &rows {
        let (_, _, _, _, small_cold, small_warm) = rows
            .iter()
            .find(|row| row.0 == *hidden && row.1 == 4_096 && row.2 == *marks && row.3 == *take)
            .unwrap();
        assert!(
            warm.1 <= small_warm.1 + 4_096 && cold.1 <= small_cold.1 * 2 + 8_192,
            "hidden={hidden} N={size} M={marks} k={take}: cold {cold:?} warm {warm:?} vs {small_cold:?} {small_warm:?}"
        );
        assert!(
            warm.0 <= take * 16 + marks * 4 + 64,
            "hidden={hidden} N={size} M={marks} k={take}: {} allocations",
            warm.0
        );
    }
}

/// Scalars a 64-scalar marked page steps over from the middle of one `size`-scalar insertion
/// under four marks each naming every scalar.
fn page_steps(size: usize) -> usize {
    let mut doc = Doc::new();
    // One insertion, so a page entered at its middle has to reach its start inside it.
    let scalars = doc.insert(None, &"p".repeat(size));
    for mark in 0..4 {
        doc.mark(&scalars, &format!("m{mark}"), MarkBoundaryAffinity::Fixed);
    }
    let state = doc.state();
    state.work().take();
    assert_eq!(state.marked(size / 2).take(64).count(), 64);
    state.work().take().visits
}

#[test]
fn a_marked_page_steps_over_its_own_scalars_only() {
    let small = page_steps(2_000);
    let large = page_steps(30_000);
    assert!(
        large <= 2 * small,
        "{large} steps at 30k scalars vs {small} at 2k"
    );
}
