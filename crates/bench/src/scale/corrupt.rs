//! `corrupt`: a segment block flipped after open, every segment read answered `EIO` after open, a log frame a later one vouches for, the salt a
//! run's first frame carries with a later one vouching for it, a torn tail and an arena record, each with `n` and `10n` calls queued and as many applied
//! (docs/spec/storage/end.md, Corrupt and Torn).
use std::path::Path;

use super::store::{Flaw, Recovery, corrupt as probe};

fn printed(item: &str, name: &str, unit: &str, n: u64, small: u64, large: u64) {
    println!(
        "{}",
        super::gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (small, large),
            "printed",
            true
        )
    );
}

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

#[expect(clippy::too_many_lines, reason = "one harness, its flaws in one table")]
pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 8;
    let mut pass = true;
    for (flaw, name, answered, opens, emptied, refused) in [
        (
            Flaw::Block,
            "block",
            Some("EMBEDDED_STORE_ENDED"),
            2,
            true,
            true,
        ),
        (
            Flaw::Unread,
            "unread",
            Some("EMBEDDED_STORE_ENDED"),
            2,
            true,
            true,
        ),
        (Flaw::Frame, "frame", None, 1, true, true),
        (Flaw::Salt, "salt", None, 1, true, true),
        (Flaw::Tail, "tail", None, 1, false, false),
        (
            Flaw::Arena,
            "arena",
            Some("EMBEDDED_STORE_ENDED"),
            2,
            true,
            true,
        ),
    ] {
        let run = |n: usize| -> Result<Recovery, String> {
            probe(dir, n, flaw).map_err(|error| format!("corrupt {name}: {error}"))
        };
        let (small, large) = (run(n)?, run(10 * n)?);
        let item = "D5";
        let size = n as u64;
        let met = small.answered == answered && large.answered == answered;
        println!(
            "{}",
            super::gate(
                item,
                &format!(
                    "corrupt {name}: the call that met it answered {}",
                    answered.unwrap_or("nothing")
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
        printed(
            item,
            &format!("corrupt {name}: the open that serves again emptied the store"),
            "opens",
            size,
            u64::from(small.emptied),
            u64::from(large.emptied),
        );
        let held = if emptied { (size, 10 * size) } else { (0, 0) };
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
        for (unit, small, large) in [
            ("reads", small.work.reads, large.work.reads),
            ("bytes read", small.work.fetched, large.work.fetched),
            ("writes", small.work.writes, large.work.writes),
            ("bytes written", small.work.bytes, large.work.bytes),
            ("syncs", small.work.syncs, large.work.syncs),
        ] {
            printed(
                item,
                &format!("corrupt {name}: reopen and carry {unit}"),
                unit,
                size,
                small,
                large,
            );
        }
    }
    Ok(pass)
}
