use crate::sequence::{fork, resurrection, same_gap, Sequence};
use crate::HEAP;

fn allocated(run: impl FnOnce()) -> usize {
    usize::try_from(HEAP.measure(run).0.allocated).expect("bytes")
}

/// A million elements in each adversarial shape: every insert at one gap, a fork of concurrent
/// writers at one anchor, a batch retracted then resurrected, and an appended chain. The reads a
/// list view makes right after the last edit cost their output, not the million: the same work
/// and bytes as at 4k but for the seek's depth.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn million_element_sequences_read_their_output_after_an_edit() {
    for (label, build) in [
        ("same gap", &same_gap as &dyn Fn(usize) -> Sequence),
        ("fork", &fork as &dyn Fn(usize) -> Sequence),
        ("resurrection", &resurrection as &dyn Fn(usize) -> Sequence),
        (
            "appended",
            &Sequence::appended as &dyn Fn(usize) -> Sequence,
        ),
    ] {
        let mut measured = [4_000, 1_000_000].map(|size| {
            let mut sequence = build(size);
            sequence.edit();
            assert!(sequence.engine.work("").is_some());
            let bytes = allocated(|| sequence.read(size));
            (sequence.engine.work("").unwrap().visits, bytes)
        });
        let [(small_work, small_bytes), (large_work, large_bytes)] = &mut measured;
        println!(
            "{label}: read after an edit 4k work={small_work} bytes={small_bytes}, \
             1M work={large_work} bytes={large_bytes}"
        );
        assert!(
            *large_bytes <= *small_bytes * 2,
            "{label}: 4k={small_bytes} 1M={large_bytes}"
        );
        assert!(
            *large_work <= *small_work + 64,
            "{label}: 4k={small_work} 1M={large_work}"
        );
    }
}
