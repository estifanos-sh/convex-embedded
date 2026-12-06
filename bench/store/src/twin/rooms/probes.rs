//! The review probes as rooms histories (`arch/rooms-review4.md` P2, P3, P4; `arch/rooms-review5.md`
//! Q1, Q6; `arch/rooms-review6.md` S1, S2, S3), each in a room (`two`: the probe's accounts) and
//! among one account's devices (`one`: every account the probe does not need apart made one).

use super::ends::B;
use super::{History, Step};

const fn write(e: usize, shape: u8) -> Step {
    Step::Write {
        e,
        shape,
        deferred: false,
        refused: false,
    }
}

const ADD: u8 = 0;
const S: u8 = 1;
const T: u8 = 2;
const ST: u8 = 3;
const ADD_S: u8 = 4;

fn probe(name: &str, two: bool, principals: &[u32], steps: Vec<Step>) -> History {
    History {
        name: format!("{name} {}", if two { "two" } else { "one" }),
        principals: if two {
            principals.to_vec()
        } else {
            principals
                .iter()
                .map(|principal| if *principal <= 2 { 1 } else { *principal })
                .collect()
        },
        steps,
        apart: Vec::new(),
    }
}

/// S1, fold lag: Bob's deferred `+1` commits at T1, its row renders it at the settle, T2; Alice,
/// holding its frame, lands T1 and goes offline.
fn s1(two: bool) -> History {
    probe(
        "s1-fold-lag",
        two,
        &[1, 2],
        vec![
            Step::Write {
                e: 1,
                shape: ADD,
                deferred: true,
                refused: false,
            },
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            Step::Push { e: 1 },
            Step::Land { e: 0, row: 0 },
            Step::Offline { e: 0 },
            Step::Settle,
            Step::Online { e: 0 },
            Step::Land { e: 0, row: 0 },
        ],
    )
}

/// S2, a restore: Bob's queued `+1`, already relayed to Alice, pushes from a restored store as a
/// new device, its room frame dropped (sync/keys.yaml, Slot).
fn s2(two: bool) -> History {
    probe(
        "s2-restore",
        two,
        &[1, 2],
        vec![
            write(1, ADD),
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            Step::Restore { e: 1 },
            Step::Push { e: 1 },
            Step::Land { e: 0, row: 0 },
        ],
    )
}

/// S3, the delta's cursor: Bob's push computes its stamp first and commits second; Alice lands
/// Dee's commit between, so a cursor past Bob's stamp.
fn s3(two: bool) -> History {
    probe(
        "s3-cursor",
        two,
        &[1, 2, 2],
        vec![
            write(1, ADD),
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            write(2, ADD),
            Step::Begin { e: 1 },
            Step::Begin { e: 2 },
            Step::Commit { e: 2 },
            Step::Land { e: 0, row: 0 },
            Step::Commit { e: 1 },
            Step::Land { e: 0, row: 0 },
        ],
    )
}

/// P4, read history: A and B land one snapshot holding Bob's `+1`; A held its frame at the read,
/// B receives it after.
fn p4(two: bool) -> History {
    probe(
        "p4-history",
        two,
        &[1, 1, 2],
        vec![
            write(2, ADD),
            Step::Deliver {
                from: 2,
                to: 0,
                pick: 0.0,
            },
            Step::Push { e: 2 },
            Step::Land { e: 0, row: 0 },
            Step::Land { e: 1, row: 0 },
            Step::Deliver {
                from: 2,
                to: 1,
                pick: 0.0,
            },
        ],
    )
}

/// Q1, one chain an author across writers: Bob writes three `+1`s, pushes two, relays all three
/// to an offline Alice, reopens under a fresh writer and pushes the third.
fn q1(two: bool) -> History {
    probe(
        "q1-reopen",
        two,
        &[1, 2],
        vec![
            write(1, ADD),
            write(1, ADD),
            Step::Push { e: 1 },
            write(1, ADD),
            Step::Offline { e: 0 },
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.0,
            },
            Step::Reopen { e: 1 },
            Step::Push { e: 1 },
            Step::Online { e: 0 },
            Step::Land { e: 0, row: 0 },
        ],
    )
}

/// Q6, `deepest` and the carrier: a liar's reset of `s` names a fabricated reference near the
/// bound and is pushed; Bob lands it as `s`'s source and writes a `+1` naming it as his top; Alice,
/// never linked to the liar, holds Bob's frame and the answer.
fn q6(two: bool) -> History {
    let mut history = probe(
        "q6-deepest",
        two,
        &[1, 2, 3],
        vec![
            Step::Forge { e: 2, depth: B - 2 },
            Step::Push { e: 2 },
            Step::Land { e: 1, row: 1 },
            write(1, ADD),
            Step::Land { e: 0, row: 1 },
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.99,
            },
            Step::Land { e: 0, row: 0 },
        ],
    );
    history.apart.push((0, 2));
    history
}

/// P2, a late commit across a `Remove`: Carol's chain is written before account 4's `Remove` and
/// committed after it; Bob, past the `Remove`, lands it as `s`'s source and writes; the removed
/// account writes and is refused.
fn p2(two: bool) -> History {
    probe(
        "p2-remove",
        two,
        &[1, 2, 1, 4],
        vec![
            Step::Offline { e: 2 },
            write(2, S),
            write(2, S),
            write(2, S),
            Step::Remove { principal: 4 },
            Step::Land { e: 0, row: 0 },
            Step::Land { e: 1, row: 0 },
            Step::Land { e: 1, row: 1 },
            Step::Online { e: 2 },
            Step::Push { e: 2 },
            Step::Land { e: 1, row: 1 },
            write(1, ADD_S),
            Step::Deliver {
                from: 1,
                to: 0,
                pick: 0.99,
            },
            Step::Land { e: 0, row: 1 },
            write(3, ADD),
            Step::Deliver {
                from: 3,
                to: 0,
                pick: 0.99,
            },
            Step::Push { e: 3 },
        ],
    )
}

/// P3, a torn record: Dee resets `t` knowing nothing; Xav resets `s` and `t` knowing Carol's first
/// four frames; Carol resets `s` and `t` at depth 9 and pushes; Dee's late push makes `t`'s source
/// rank below Xav's record and `s`'s above it; Alice lands that answer holding Xav's frame.
fn p3(two: bool) -> History {
    let mut steps = vec![Step::Offline { e: 3 }, write(3, T)];
    steps.extend((0..4).map(|_| write(2, S)));
    steps.extend((0..4).map(|_| Step::Deliver {
        from: 2,
        to: 1,
        pick: 0.0,
    }));
    steps.push(write(1, ST));
    steps.extend((0..4).map(|_| write(2, S)));
    steps.extend([
        write(2, ST),
        Step::Push { e: 2 },
        Step::Online { e: 3 },
        Step::Push { e: 3 },
        Step::Deliver {
            from: 1,
            to: 0,
            pick: 0.99,
        },
        Step::Land { e: 0, row: 1 },
    ]);
    probe("p3-torn", two, &[1, 2, 1, 2], steps)
}

pub(super) fn all() -> Vec<History> {
    let made: [fn(bool) -> History; 8] = [s1, s2, s3, p4, q1, q6, p2, p3];
    made.iter()
        .flat_map(|make| [make(true), make(false)])
        .collect()
}
