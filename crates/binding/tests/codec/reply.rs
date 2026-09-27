//! A reply is encoded into the room it starts with, so a point read's answer is one allocation.

use binding::Reply;

use crate::HEAP;

/// The allocations encoding a reply takes whose answer is `bytes` long.
fn blocks(bytes: usize) -> u64 {
    let row = vec![7u8; bytes];
    let (usage, reply) = HEAP.measure(|| {
        let mut out = Reply::ok();
        out.bytes(&row);
        out.finish()
    });
    assert!(reply.len() > bytes);
    usage.blocks
}

#[test]
fn a_reply_up_to_a_point_reads_size_takes_one_allocation_at_any_length() {
    assert_eq!(blocks(90), 1);
    assert_eq!(blocks(900), blocks(90));
}
