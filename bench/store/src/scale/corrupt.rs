//! `corrupt`: a segment block flipped after open, rot in a frame of the outbox with frames after
//! it, a torn tail, an arena record, store records their codec refuses (a document's stored
//! value, a document's fields past its creation time, a kept room frame, a revision snapshot that
//! is no object, a queued push's envelope, the count of sends, the replica record, the cached
//! identity state and one naming another partition, a table's hosted number met as a write reads it
//! and as a named id notes it, a forward record beside a call not forwarded, a document an index entry names gone, a search
//! index's heads gone, a file body whose runs cover fewer chunks than its size, a count of sends
//! past its range, a negative count of queued pushes, a push's frames keyed by no mutation id and
//! one whose header its codec refuses, a searched row's text that is no UTF-8, a vector whose
//! element is text in no UTF-8), an outbox header of another format and one whose two copies disagree on the
//! format, each with `n` and `10n` calls queued and as many applied (docs/spec/storage/end.md,
//! Corrupt and Torn; docs/spec/storage/outbox.md, Rot and Frozen: an outbox of another format
//! empties with the store, its queued calls not replayed).
use std::path::Path;

use super::store::{Flaw, Recovery, corrupt as probe};

fn equal(
    item: &str,
    name: &str,
    unit: &str,
    n: u64,
    (small, large): (u64, u64),
    want: (u64, u64),
) -> bool {
    let pass = (small, large) == want;
    let bound = format!("= {} and {}", want.0, want.1);
    println!(
        "{}",
        super::gate(item, name, unit, (n, 10 * n), (small, large), &bound, pass)
    );
    pass
}

/// Each flaw: the calls queued, the flaw, its name, what the call that met it answers, the opens
/// to serve again, whether its queued calls are replayed, and whether the store opened emptied and
/// damage again refuses the open. A
/// flipped block is met only by a read the block cache does not serve: at 8 calls the segment is
/// one data block, which the open decodes and keeps, so the block row starts at 80, whose segment
/// spans blocks the open has not read.
type Case = (
    usize,
    Flaw,
    &'static str,
    Option<&'static str>,
    u64,
    bool,
    bool,
);

const CASES: [Case; 27] = [
    (8, Flaw::Frame, "frame", None, 1, true, true),
    (8, Flaw::Tail, "tail", None, 1, false, false),
    (8, Flaw::Format, "format", None, 1, false, true),
    (8, Flaw::Mixed, "mixed", None, 1, false, true),
    (
        8,
        Flaw::Arena,
        "arena",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Record,
        "record",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Fields,
        "fields",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Room,
        "room",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Snapshot,
        "snapshot",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Envelope,
        "envelope",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Sends,
        "sends",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Replica,
        "replica",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Identity,
        "identity",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Misidentified,
        "misidentified",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Hosted,
        "hosted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Noted,
        "noted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Forwarded,
        "forwarded",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unbodied,
        "unbodied",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Headless,
        "headless",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Runs,
        "runs",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unsent,
        "unsent",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Uncounted,
        "uncounted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unkeyed,
        "unkeyed",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unheadered,
        "unheadered",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Untexted,
        "untexted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unvectored,
        "unvectored",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        80,
        Flaw::Block,
        "block",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
];

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (n, flaw, name, answered, opens, replayed, refused) in CASES {
        let run = |n: usize| -> Result<Recovery, String> {
            probe(dir, n, flaw).map_err(|error| format!("corrupt {name}: {error}"))
        };
        let (small, large) = (run(n)?, run(10 * n)?);
        let item = "D5";
        let size = n as u64;
        let ends = answered.is_some();
        let met = small.answered == answered
            && large.answered == answered
            && small.ended == ends
            && large.ended == ends;
        println!(
            "{}",
            super::gate(
                item,
                &format!(
                    "corrupt {name}: the call that met it answered {}{}",
                    answered.unwrap_or("nothing"),
                    if ends { " and ended the instance" } else { "" }
                ),
                "calls",
                (size, 10 * size),
                (u64::from(met), u64::from(met)),
                "= 1",
                met
            )
        );
        pass &= met;
        pass &= equal(
            item,
            &format!("corrupt {name}: opens to serve again"),
            "opens",
            size,
            (small.opens, large.opens),
            (opens, opens),
        );
        let held = if replayed { (size, 10 * size) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: queued calls replayed"),
            "calls",
            size,
            (small.held, large.held),
            held,
        );
        pass &= super::none(
            item,
            &format!("corrupt {name}: applied calls replayed"),
            "calls",
            size,
            small.applied,
            large.applied,
        );
        let emptied = (u64::from(small.emptied), u64::from(large.emptied));
        let want = if refused { (1, 1) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: the instance that served again opened emptied"),
            "opens",
            size,
            emptied,
            want,
        );
        let again = (u64::from(small.refused), u64::from(large.refused));
        let want = if refused { (1, 1) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: damage again refuses the next open"),
            "refusals",
            size,
            again,
            want,
        );
    }
    Ok(pass)
}
