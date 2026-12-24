//! A history as the TypeScript oracle draws it (`packages/embedded/bench/oracle/history.ts`):
//! the same splitmix32 stream and the same draw, so a seed names the same history on both sides,
//! and the same replay JSON. The twin's own steps (`crash`, `reopen`, `reconnect`) are drawn
//! after, from a second stream of the same seed, between the drawn steps: the TypeScript oracle
//! has no device store to crash, and its histories are the twin's with those removed. A third
//! stream of the seed turns half the texts rich, half the objects papers (`Kind::Rich`,
//! `Kind::Paper`) and half the trees fielded (`tree:fields`, each node declaring its `v` as a
//! `Cell`, docs/spec/fields/kinds.yaml, Values; docs/spec/fields/merge.yaml, Holds), which the
//! TypeScript oracle does not draw in its random histories: their histories are the TypeScript's
//! of a text, an object or a tree, half the rich texts and papers unstarted. Half the trees not
//! fielded are outlines (`Kind::Outline`, each node declaring a text, docs/spec/fields/kinds.yaml,
//! Composed), drawn from a stream of their own. Half the unstarted histories take a `move` in
//! their first third, a plain write the twin draws, so the field starts from a value the devices'
//! seeds are not of and their landings re-key (docs/spec/fields/log.yaml, Unlanded). A fourth
//! stream draws what a device's call meets on the wire: a `fly` puts a device's unsent records on
//! the wire, the deployment commits them at once and their answer lands only at that device's next
//! push, sync, crash or reopen, so it writes on before the answer lands; and a born history, the
//! row inserted by device 1's first call, which holds the field bare (docs/spec/fields/log.yaml,
//! Born), that device writing on before the bare answer lands. A sixth stream draws a power cut
//! after a device's push or call on the wire, which takes the device back to what its last fence
//! synced, the deployment having admitted what it sent since, then a write of that device under
//! the fresh writer its store takes, and its push (docs/spec/sync/reclaim.yaml, Fresh). An eighth
//! turns a write now and then into a `flip`: its record is answered applied while the fold
//! refuses it, which a marker tells the device (docs/spec/fields/log.yaml, Flipped). A ninth
//! draws a restore after a device's push: its store goes back to its last clean copy, then it
//! writes and pushes (docs/spec/sync/reclaim.yaml, Copies, Taken).

use super::Kind;

/// splitmix32: one seed, one stream.
pub(super) struct Random(u32);

impl Random {
    pub(super) const fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub(super) fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9);
        let mut z = self.0;
        z = (z ^ (z >> 16)).wrapping_mul(0x85eb_ca6b);
        z = (z ^ (z >> 13)).wrapping_mul(0xc2b2_ae35);
        f64::from(z ^ (z >> 16)) / 4_294_967_296.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Write {
        d: usize,
        pick: f64,
        at: f64,
        run: f64,
    },
    Push {
        d: usize,
        stale: u32,
    },
    Refuse {
        d: usize,
        pick: f64,
        at: f64,
    },
    Hosted {
        pick: f64,
        at: f64,
        stale: u32,
    },
    Settle,
    Sync {
        d: usize,
    },
    /// The device's store closes and opens again.
    Reopen {
        d: usize,
    },
    /// The device's newest record takes its room rank, its room frame a turn past its last
    /// (docs/spec/sync/peers.yaml, Ranked).
    Ranked {
        d: usize,
    },
    /// Every other device's newest record placed at the device as a room frame, then each let go
    /// at once, as a switched row's render lets go the foreign records its answer does not carry
    /// (docs/spec/sync/peers.yaml, Switched).
    Switched {
        d: usize,
    },
    /// The device's host has no other work: it takes the steps the store's idle wakes hand out
    /// until the machine asks for none (docs/spec/storage/maintenance.md, Unit).
    Idle {
        d: usize,
    },
    /// The device's push carrying no record of the field, after its queue (docs/spec/sync/push.yaml,
    /// Serial): the twin's own, as its `copies` arm.
    Unrelated {
        d: usize,
    },
    /// Device `to`'s store replaced by a copy of device `from`'s, closed clean
    /// (docs/spec/sync/reclaim.yaml, Copies): the twin's own, as its `copies` arm.
    Copied {
        from: usize,
        to: usize,
    },
    /// Another member deletes what a third places ahead of it, the deployment folding the delete
    /// first, in one fold or, `split`, in two (docs/spec/sync/peers.yaml, Ahead): the twin's own,
    /// as its `ahead` arm.
    Ahead {
        split: bool,
    },
}

impl Step {
    pub(super) fn line(&self) -> String {
        let f = |n: f64| format!("{n:.3}");
        match self {
            Self::Write { d, pick, at, run } => format!(
                "write d{} pick={} at={} run={}",
                d + 1,
                f(*pick),
                f(*at),
                if *run < 0.7 {
                    "as"
                } else if *run >= 0.9 {
                    "kept"
                } else {
                    "more"
                }
            ),
            Self::Refuse { d, pick, at } => {
                format!("refuse d{} pick={} at={}", d + 1, f(*pick), f(*at))
            }
            Self::Push { d, stale } => format!("push d{} stale={stale}", d + 1),
            Self::Hosted { pick, at, stale } => {
                format!("hosted pick={} at={} stale={stale}", f(*pick), f(*at))
            }
            Self::Settle => "settle".to_owned(),
            Self::Sync { d } => format!("sync d{}", d + 1),
            Self::Reopen { d } => format!("reopen d{}", d + 1),
            Self::Idle { d } => format!("idle d{}", d + 1),
            Self::Ranked { d } => format!("ranked d{}", d + 1),
            Self::Switched { d } => format!("switched d{}", d + 1),
            Self::Unrelated { d } => format!("unrelated d{}", d + 1),
            Self::Copied { from, to } => format!("copied d{} to d{}", from + 1, to + 1),
            Self::Ahead { split } => format!("ahead {}", if *split { "split" } else { "one" }),
        }
    }
}

/// What a write's replayed handler writes at its push (`history.ts`, `decodeHandler`): its
/// record's value, more drawn at `pick` and `at` over what the record's ops render, or what it
/// read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Handler {
    As,
    More { pick: f64, at: f64 },
    Kept,
}

impl Handler {
    pub(super) fn decode(run: f64) -> Self {
        if run < 0.7 {
            return Self::As;
        }
        if run >= 0.9 {
            return Self::Kept;
        }
        let scaled = (run - 0.7) / 0.2;
        Self::More {
            pick: scaled,
            at: (scaled * 7.31) % 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct History {
    pub kind: Kind,
    pub size: usize,
    pub devices: usize,
    pub steps: Vec<Step>,
    pub unstarted: bool,
    /// `history.ts`, `named`: the row's first value names its list and tree items by `_id`.
    pub named: bool,
    /// `history.ts`, `keys`: how many keys a map draws from.
    pub keys: usize,
    /// The row inserted by device 1's first call, which holds the field bare
    /// (docs/spec/fields/log.yaml, Born): the twin's own, as its `fly` and born steps.
    pub born: bool,
    pub writers: Writers,
}

/// Whose writer each device writes under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Writers {
    /// Each its own.
    Each,
    /// One: every device opens a copy of one store closed clean (docs/spec/sync/reclaim.yaml,
    /// Copies), the twin's own, as its `copies` arm.
    Copied,
}

impl History {}
