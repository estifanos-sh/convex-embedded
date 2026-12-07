//! `bench-store twin rooms [from] [count] [design]`, `twin rooms probes [design] [probe]`, and every seed of
//! `twin [count] [from] all`: the whole-system oracle's world of principals sharing one audience
//! (`arch/rooms.md`, revision 6, §9: R0).
//!
//! Two accounts, each with one or two devices, share one keyless audience whose row holds a counter
//! `n` (row 0) and two plain cells `s` and `t` (row 1). Every device writes records (a `+1`, a
//! reset of `s`, `t` or both, or a `+1` beside a reset; a share deferred, rendered by the row's next
//! settle as fields/sequencer.yaml, Lag, renders a collaborative write, and a few refused by their
//! handler), pushes them when online, lands each row's answer, and sends every frame it holds over
//! peer links simulated in-process: a seeded schedule delivers frames out of order, drops them,
//! cuts a link and heals it (the healed end resends what the other lacks, as `hello`'s vector),
//! relays what it received, reopens a store under a fresh writer and restores one onto a new device.
//! The deployment is plain Convex: every record commits in push order, its handler's refusal writes
//! nothing, and the row is the serial application of what committed; it serves a deferred record's
//! effect only from the settle that renders it.
//!
//! An end is a device's rendering rule ([`ends::End`]): `main` (the device's principal session,
//! which places its own principal's frames and no other's), `rev6` or `rev7` (revision 6's and
//! revision 7's rules, models in the harness), or `product` (the device's own room rule,
//! `storage::room` over `sequence::room`). The world also seeds a succession, a split log and a
//! removed member's frames anchored before its removal (the probes). The checks read only what an
//! end shows, never how it decided it, after every step:
//!
//! - **counter** (c): the counter an end shows is the base plus every `+1` it has evidence of, once:
//!   its own, every frame it holds, and every one the row it landed rendered, less those it holds a
//!   refusal or a removal of (review 6 S1, S2, S3; review 5 Q1; review 4 P4);
//! - **whole** (d): the plain cells an end shows are the serial application, in some order, of a set
//!   of whole records: no record shows in one cell and not another (review 4 P3);
//! - **agree** (e): two ends holding the same records, the same landings and the same refusals show
//!   the same row (`agree`; `answers_split` allows a difference only where landings differ);
//! - **floor**: where a probe states it, a cell whose landed source outranks every reset placed there
//!   shows the source's value, the lower resets absorbed (docs/spec/sync/peers.yaml, Ranked);
//! - **unconvicted** and **blamed**: no honest author is convicted or named by `deepest` (review 4
//!   P2, review 5 Q6);
//! - **fault**: an end's store refuses nothing it keeps at an input's end or takes again at a
//!   reopen (docs/spec/storage/durability.md, Marker), and no verdict its author's account signed
//!   faults the link that brought it (docs/spec/sync/peers.yaml, Released);
//!
//! and once every device is online, every link healed and drained, every push committed, the row
//! settled and every row landed:
//!
//! - **lost** (a): every record committed, or refused with a typed code and kept at its device as a
//!   `rejected` revision (principles.NoLoss);
//! - **online** (b): every end shows the deployment's row, plain Convex's answer;
//! - **stall** (f): no frame waits and no link holds an undelivered frame.
//!
//! A world of one principal (`one`) is every device a sibling of one account: what main's sessions
//! already place. A world of two (`two`) is a room. The probes (`rooms/probes.rs`) are the review
//! scenarios, each run in both worlds.

mod ends;
mod hostile;
mod moves;
mod probes;
mod queried;
mod session;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde_json::Value as Json;

use super::history::Random;
use ends::{Design, End, Product, shown};

pub(super) const CELLS: usize = 3;
pub(super) const ROWS: usize = 2;
pub(super) const NAMES: [&str; CELLS] = ["n", "s", "t"];
const BASE: i64 = 10;
const BASES: [Content; CELLS] = [Content::Count(BASE), Content::Val(1), Content::Val(2)];
/// docs/spec/errors/codes.yaml: a handler's refusal, and a removed member's write.
const CODE: &str = "EMBEDDED_REJECTED";
/// A synthesized source's digest, apart from every room frame's.
const SYNTH: u64 = 1 << 40;

pub(super) const fn row(cell: usize) -> usize {
    if cell == 0 { 0 } else { 1 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Set(i64),
    Add,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Content {
    None,
    Count(i64),
    Val(i64),
}

impl Content {
    fn apply(self, act: Act) -> Self {
        match (act, self) {
            (Act::Set(value), _) | (Act::Add, Self::Val(value)) => Self::Val(value),
            (Act::Add, Self::Count(n)) => Self::Count(n + 1),
            (Act::Add, Self::None) => Self::Count(1),
        }
    }

    fn line(self) -> String {
        match self {
            Self::None => "none".to_owned(),
            Self::Count(n) => n.to_string(),
            Self::Val(value) => match Record::of(value) {
                Some(id) => format!("#{id}"),
                None => "base".to_owned(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub id: usize,
    pub end: usize,
    pub writes: Vec<(usize, Act)>,
    pub deferred: bool,
    pub refused: bool,
}

impl Record {
    /// The value record `id` resets `cell` to, apart from every other record's and the base's.
    fn value(id: usize, cell: usize) -> i64 {
        i64::try_from(1000 + id * 10 + cell).unwrap_or(i64::MAX)
    }

    fn of(value: i64) -> Option<usize> {
        usize::try_from(value - 1000).ok().map(|at| at / 10)
    }

    fn adds(&self) -> bool {
        self.writes.iter().any(|(_, act)| *act == Act::Add)
    }

    fn sets(&self, cell: usize) -> bool {
        self.writes
            .iter()
            .any(|(at, act)| *at == cell && matches!(act, Act::Set(_)))
    }
}

/// A reference: the named frame's room author, turn, digest, era (successions, removals) and
/// depth. Revisions 6 and 7 read the removal count alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ref {
    pub author: u32,
    pub turn: u32,
    pub id: u64,
    pub succ: u32,
    pub rem: u32,
    pub d: u64,
    /// The named frame's header digest where a product end signed it; none in the other designs
    /// and for a synthesized source.
    pub digest: Option<[u8; 32]>,
}

/// A record's frame as it travels: the record, its principal and room author, and what a design
/// reads of its header (`stamp` main's, the rest revision 6's).
#[derive(Clone, Debug)]
pub(super) struct Frame {
    pub record: Record,
    pub principal: u32,
    pub author: u32,
    pub turn: u32,
    pub stamp: u64,
    pub id: u64,
    pub succ: u32,
    pub rem: u32,
    pub anchor: u32,
    /// The audience log's chain digest at the anchor, as the author held it.
    pub log: u64,
    pub refs: Vec<Ref>,
    /// The author's room chain before the frame, as a product end's header states it; zero in
    /// the designs that keep none (docs/spec/sync/peers.yaml, Forked).
    pub chain: [u8; 32],
    /// A product end's header and its device key's signature as written: what an end taking the
    /// frame holds byte for byte, so its store's copy reads back under the same digest.
    pub signed: Option<Box<(sequence::room::Header, [u8; 64])>>,
}

/// The audience log's chain digest after `removals` entries of the root `successions` names.
pub(super) const fn log(successions: u32, removals: u32) -> u64 {
    ((successions as u64) << 32) | removals as u64
}

pub(super) struct Commit {
    pub record: usize,
    pub version: u32,
    /// The stamp the push's mutation computed as it began (review 6, F3).
    pub stamp: u64,
    pub refused: bool,
    /// The version whose row first holds the record's effect.
    pub rendered: Option<u32>,
    /// The room frame the push carried; none for a record pushed with its frame dropped.
    pub header: Option<Frame>,
    /// The reference the row's cells name as their source where this record's reset stands.
    pub source: Ref,
}

/// A cell's standing source: the reference and the op index of the write that stands.
pub(super) type Source = Option<(Ref, u32)>;

/// One row's answer: the served cells, each with its source and the op index of the write that
/// stands, the deployment's commits through its version, and the audience log's removals.
pub(super) struct Answer<'a> {
    pub row: usize,
    pub version: u32,
    pub cells: Vec<(usize, Content, Source)>,
    pub commits: &'a [Commit],
    pub successions: u32,
    pub removals: u32,
    pub removed: Vec<u32>,
}

impl Answer<'_> {
    /// The records the row's served cells hold: main's status of each record folded.
    pub(super) fn folded(&self) -> BTreeSet<usize> {
        self.commits
            .iter()
            .filter(|commit| commit.rendered.is_some_and(|at| at <= self.version))
            .map(|commit| commit.record)
            .collect()
    }

    pub(super) fn refused(&self) -> impl Iterator<Item = usize> + '_ {
        self.commits
            .iter()
            .filter(|commit| commit.refused)
            .map(|commit| commit.record)
    }

    /// Revision 7's Ranked: the row's fold unit's mark a room author, one past the greatest turn of
    /// a framed record writing the unit that its render took in, written by the transaction that
    /// renders it.
    pub(super) fn marks(&self) -> BTreeMap<u32, u32> {
        let mut marks: BTreeMap<u32, u32> = BTreeMap::new();
        for commit in self.commits {
            if let Some(header) = &commit.header
                && !commit.refused
                && header
                    .record
                    .writes
                    .iter()
                    .any(|(cell, _)| row(*cell) == self.row)
                && commit.rendered.is_some_and(|at| at <= self.version)
            {
                let mark = marks.entry(header.author).or_insert(0);
                *mark = (*mark).max(header.turn + 1);
            }
        }
        marks
    }

    /// revision 6's peers Ranked: one decided-through row a room author with a committed
    /// room frame, advanced at the frame's admission, with the stamp of the push that last moved it.
    pub(super) fn thru_rows(&self) -> Vec<(u32, u32, u64)> {
        let mut rows: BTreeMap<u32, (u32, u64)> = BTreeMap::new();
        for commit in self.commits {
            if let Some(header) = &commit.header {
                let row = rows.entry(header.author).or_insert((0, 0));
                if header.turn + 1 > row.0 {
                    *row = (header.turn + 1, commit.stamp);
                }
            }
        }
        rows.into_iter()
            .map(|(author, (thru, stamp))| (author, thru, stamp))
            .collect()
    }
}

#[derive(Default)]
struct Deployment {
    version: u32,
    clock: u64,
    commits: Vec<Commit>,
    /// The audience log's `Remove`s: the version each was ordered at, and the principal.
    removes: Vec<(u32, u32)>,
    /// The audience's successions, and the `Remove`s before the newest root's log.
    successions: u32,
    root: usize,
}

impl Deployment {
    fn removed(&self, principal: u32) -> bool {
        self.removes.iter().any(|(_, gone)| *gone == principal)
    }

    /// The newest root's removals.
    fn removals(&self) -> u32 {
        u32::try_from(self.removes.len() - self.root).unwrap_or(u32::MAX)
    }

    /// Each cell's content and standing source, from the commits `served` lets in, in commit order.
    fn fold(
        &self,
        records: &[Record],
        served: &dyn Fn(&Commit) -> bool,
    ) -> [(Content, Source); CELLS] {
        let mut cells = BASES.map(|base| (base, None));
        for commit in &self.commits {
            if commit.refused || !served(commit) {
                continue;
            }
            let Some(record) = records.get(commit.record) else {
                continue;
            };
            for (op, (cell, act)) in record.writes.iter().enumerate() {
                if let Some(slot) = cells.get_mut(*cell) {
                    slot.0 = slot.0.apply(*act);
                    if matches!(act, Act::Set(_)) {
                        slot.1 = Some((commit.source.clone(), u32::try_from(op).unwrap_or(0)));
                    }
                }
            }
        }
        cells
    }

    /// Plain Convex's row: every committed record, rendered or not.
    fn plain(&self, records: &[Record]) -> [Content; CELLS] {
        self.fold(records, &|_| true).map(|(content, _)| content)
    }

    fn commit(
        &mut self,
        records: &[Record],
        (record, principal): (usize, u32),
        stamp: u64,
        header: Option<Frame>,
    ) -> bool {
        self.version += 1;
        let Some(written) = records.get(record) else {
            return true;
        };
        let refused = written.refused || self.removed(principal);
        let (successions, removals) = (self.successions, self.removals());
        let source = if let Some(frame) = &header {
            frame.reference()
        } else {
            // revision 6's peers Ranked: a synthesized source, one depth above the
            // source it replaced in its count.
            let standing = self.fold(records, &|_| true);
            let below = written
                .writes
                .iter()
                .filter_map(|(cell, _)| standing.get(*cell))
                .filter_map(|(_, source)| source.as_ref())
                .filter(|(source, _)| source.succ == successions && source.rem == removals)
                .map(|(source, _)| source.d)
                .max()
                .unwrap_or(0);
            let position = self.commits.len();
            Ref {
                author: 0,
                turn: u32::try_from(position).unwrap_or(u32::MAX),
                id: SYNTH + position as u64,
                succ: successions,
                rem: removals,
                d: below + 1,
                digest: None,
            }
        };
        self.commits.push(Commit {
            record,
            version: self.version,
            stamp,
            refused,
            rendered: (!written.deferred).then_some(self.version),
            header,
            source,
        });
        refused
    }

    fn settle(&mut self) {
        self.version += 1;
        for commit in &mut self.commits {
            if commit.rendered.is_none() {
                commit.rendered = Some(self.version);
            }
        }
    }

    fn answer(&self, records: &[Record], at: usize) -> Answer<'_> {
        let version = self.version;
        let cells = self.fold(records, &|commit| {
            commit.rendered.is_some_and(|r| r <= version)
        });
        Answer {
            row: at,
            version,
            cells: cells
                .into_iter()
                .enumerate()
                .filter(|(cell, _)| row(*cell) == at)
                .map(|(cell, (content, source))| (cell, content, source))
                .collect(),
            commits: &self.commits,
            successions: self.successions,
            removals: self.removals(),
            removed: self
                .removes
                .iter()
                .map(|(_, principal)| *principal)
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Applied,
    Rejected,
}

/// What the world knows of a device besides its end: the oracle's ground truth.
struct Device {
    principal: u32,
    online: bool,
    outbox: Vec<usize>,
    flight: Vec<(usize, u64)>,
    outcomes: BTreeMap<usize, (Outcome, &'static str)>,
    /// Every record the device holds: its own and every frame that reached it.
    held: BTreeSet<usize>,
    landed: [u32; ROWS],
    /// Records the device holds a refusal of: its own push's answer, a landing where its design
    /// takes refusals from landings, or else a `rejected` verdict a link brought.
    refusals: BTreeSet<usize>,
    /// The `rejected` verdicts the device can send on: its own account's records its deployment
    /// refused, and those links brought (docs/spec/sync/peers.yaml, Released).
    verdicts: BTreeSet<usize>,
    /// Principals a landing showed removed.
    removed: BTreeSet<u32>,
    /// Queued records a restore took the room author of: they push with their frames dropped
    /// (sync/keys.yaml, Slot).
    unframed: BTreeSet<usize>,
    restores: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    /// `shape`: 0 a `+1`, 1 `s`, 2 `t`, 3 `s` and `t`, 4 a `+1` and `s`, 5 a `+1`, `s` and `t`.
    Write {
        e: usize,
        shape: u8,
        deferred: bool,
        refused: bool,
    },
    Push {
        e: usize,
    },
    Begin {
        e: usize,
    },
    Commit {
        e: usize,
    },
    Settle,
    Land {
        e: usize,
        row: usize,
    },
    Offline {
        e: usize,
    },
    Online {
        e: usize,
    },
    Deliver {
        from: usize,
        to: usize,
        pick: f64,
    },
    Drop {
        from: usize,
        to: usize,
        pick: f64,
    },
    Cut {
        a: usize,
        b: usize,
    },
    Heal {
        a: usize,
        b: usize,
    },
    Reopen {
        e: usize,
    },
    Restore {
        e: usize,
    },
    Remove {
        principal: u32,
    },
    /// The audience succeeds to a new root, its log's removals counted from 0.
    Succeed,
    /// A `+1` whose frame states a log digest at its anchor that is not the deployment's: its author
    /// read a split log.
    Split {
        e: usize,
    },
    /// Device `e` must show record `record`'s reset at `cell` (**floor**): a probe's expectation of
    /// which write wins where a landed source outranks a placed reset.
    Shows {
        e: usize,
        cell: usize,
        record: usize,
    },
    /// A liar's write: a `+1`-free reset of `s` naming a fabricated reference at `depth`.
    Forge {
        e: usize,
        depth: u64,
    },
}

impl Step {
    fn line(&self) -> String {
        match *self {
            Self::Write {
                e,
                shape,
                deferred,
                refused,
            } => format!(
                "d{e} writes {}{}{}",
                ["+1", "s", "t", "s t", "+1 s", "+1 s t"]
                    .get(usize::from(shape))
                    .unwrap_or(&"?"),
                if deferred { " deferred" } else { "" },
                if refused { " refused" } else { "" }
            ),
            Self::Push { e } => format!("d{e} pushes"),
            Self::Begin { e } => format!("d{e} begins its push"),
            Self::Commit { e } => format!("d{e}'s push commits"),
            Self::Settle => "the row settles".to_owned(),
            Self::Land { e, row } => format!("d{e} lands row {row}"),
            Self::Offline { e } => format!("d{e} offline"),
            Self::Online { e } => format!("d{e} online"),
            Self::Deliver { from, to, pick } => format!("d{from} -> d{to} delivers ({pick:.2})"),
            Self::Drop { from, to, pick } => format!("d{from} -> d{to} drops ({pick:.2})"),
            Self::Cut { a, b } => format!("d{a} | d{b} cut"),
            Self::Heal { a, b } => format!("d{a} | d{b} healed"),
            Self::Reopen { e } => format!("d{e} reopens"),
            Self::Restore { e } => format!("d{e} restored onto a new device"),
            Self::Remove { principal } => {
                format!("the deployment orders account {principal}'s Remove")
            }
            Self::Succeed => "the audience succeeds to a new root".to_owned(),
            Self::Split { e } => format!("d{e} writes +1 on a split log"),
            Self::Shows { e, cell, record } => format!(
                "d{e} must show #{record} at {}",
                NAMES.get(cell).unwrap_or(&"?")
            ),
            Self::Forge { e, depth } => {
                format!("d{e} forges s naming a reference at depth {depth}")
            }
        }
    }
}

/// A history: each device's principal, and its steps.
#[derive(Clone, Debug)]
pub(super) struct History {
    pub name: String,
    pub principals: Vec<u32>,
    pub steps: Vec<Step>,
    /// Links that start cut.
    pub apart: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(super) struct Failure {
    pub step: usize,
    pub check: &'static str,
    pub message: String,
}

impl Failure {
    /// A failure's class: its check and what differed, without the counts.
    fn shape(&self) -> String {
        let what: String = self
            .message
            .chars()
            .map(|c| if c.is_ascii_digit() { '#' } else { c })
            .collect();
        let mut squeezed = String::with_capacity(what.len());
        for c in what.chars() {
            if !(c == '#' && squeezed.ends_with('#') || c == ' ' && squeezed.ends_with("# ")) {
                squeezed.push(c);
            }
            if c == '#' && squeezed.ends_with("# #") {
                squeezed.truncate(squeezed.len() - 2);
            }
        }
        format!(
            "{} | {}",
            self.check,
            squeezed.chars().take(60).collect::<String>()
        )
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Counted {
    pub histories: u64,
    pub steps: u64,
    pub writes: u64,
    pub commits: u64,
    pub delivered: u64,
    pub dropped: u64,
    pub relayed: u64,
    pub checks: u64,
}

impl Counted {
    fn add(&mut self, other: Self) {
        self.histories += other.histories;
        self.steps += other.steps;
        self.writes += other.writes;
        self.commits += other.commits;
        self.delivered += other.delivered;
        self.dropped += other.dropped;
        self.relayed += other.relayed;
        self.checks += other.checks;
    }

    fn line(&self) -> String {
        format!(
            "{} histories, {} steps, {} writes, {} commits, {} frames delivered ({} relayed), {} dropped, {} checks",
            self.histories,
            self.steps,
            self.writes,
            self.commits,
            self.delivered,
            self.relayed,
            self.dropped,
            self.checks
        )
    }
}

struct World {
    /// A restore drops its queued records' room frames (revision 6).
    drops: bool,
    /// The design takes a co-member's refusal from its author's signed verdict alone, which links
    /// carry after the frame and exchange as they heal, never from a landing (the product).
    told: bool,
    /// Each link's verdicts in flight, by record.
    told_links: BTreeMap<(usize, usize), Vec<usize>>,
    /// Each refused record's verdict as its author's device signed it.
    signatures: BTreeMap<usize, [u8; 64]>,
    records: Vec<Record>,
    frames: BTreeMap<usize, Frame>,
    ends: Vec<Box<dyn End>>,
    devices: Vec<Device>,
    deployment: Deployment,
    links: BTreeMap<(usize, usize), Vec<usize>>,
    up: BTreeSet<(usize, usize)>,
    liars: BTreeSet<u32>,
    /// Devices that forged a frame: (e) holds between honest ends.
    forgers: BTreeSet<usize>,
    /// A probe's expectation the next check holds (**floor**): a device, a cell and the record whose
    /// reset it must show there.
    shows: Option<(usize, usize, usize)>,
    /// Records whose frame states a split log, and the devices that wrote them: no other end has
    /// evidence of one from its frame, and its author's log is not the others' (e).
    splits: BTreeSet<usize>,
    split: BTreeSet<usize>,
    log: Option<Vec<String>>,
    /// The parity lines every end's order wrote, where asked.
    parity: Option<Vec<String>>,
    counted: Counted,
}

const fn pair(a: usize, b: usize) -> (usize, usize) {
    if a < b { (a, b) } else { (b, a) }
}

fn pick(len: usize, at: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a draw below a small count"
    )]
    let picked = (at * len as f64).floor() as usize;
    picked.min(len.saturating_sub(1))
}

impl World {
    fn new(design: Design, history: &History, log: bool) -> Self {
        let count = history.principals.len();
        let seated: Vec<u32> = (0..count)
            .flat_map(|e| {
                let restores = history
                    .steps
                    .iter()
                    .filter(|step| matches!(step, Step::Restore { e: at } if *at == e))
                    .count();
                (0..=u32::try_from(restores).unwrap_or(u32::MAX)).map(move |at| author(e, at))
            })
            .collect();
        let ends = history
            .principals
            .iter()
            .enumerate()
            .map(|(e, principal)| {
                design.open(*principal, author(e, 0), &history.principals, &seated)
            })
            .collect();
        let devices = history
            .principals
            .iter()
            .map(|principal| Device {
                principal: *principal,
                online: true,
                outbox: Vec::new(),
                flight: Vec::new(),
                outcomes: BTreeMap::new(),
                held: BTreeSet::new(),
                landed: [0; ROWS],
                refusals: BTreeSet::new(),
                verdicts: BTreeSet::new(),
                removed: BTreeSet::new(),
                unframed: BTreeSet::new(),
                restores: 0,
            })
            .collect();
        let mut up = BTreeSet::new();
        for a in 0..count {
            for b in a + 1..count {
                if !history.apart.contains(&(a, b)) {
                    up.insert((a, b));
                }
            }
        }
        let mut world = Self {
            drops: design.drops(),
            told: design == Design::Product,
            told_links: BTreeMap::new(),
            signatures: BTreeMap::new(),
            records: Vec::new(),
            frames: BTreeMap::new(),
            ends,
            devices,
            deployment: Deployment::default(),
            links: BTreeMap::new(),
            up,
            liars: BTreeSet::new(),
            forgers: BTreeSet::new(),
            shows: None,
            splits: BTreeSet::new(),
            split: BTreeSet::new(),
            log: log.then(Vec::new),
            parity: None,
            counted: Counted::default(),
        };
        for e in 0..count {
            for at in 0..ROWS {
                world.land(e, at);
            }
        }
        world
    }

    fn say(&mut self, line: String) {
        if let Some(log) = &mut self.log {
            log.push(line);
        }
    }

    fn enqueue(&mut self, from: usize, id: usize) {
        if self.unrelayed(from, id) {
            return;
        }
        for to in 0..self.devices.len() {
            if to == from || !self.up.contains(&pair(from, to)) {
                continue;
            }
            if self
                .devices
                .get(to)
                .is_some_and(|device| device.held.contains(&id))
            {
                continue;
            }
            let queue = self.links.entry((from, to)).or_default();
            if !queue.contains(&id) {
                queue.push(id);
            }
        }
    }

    fn write(
        &mut self,
        e: usize,
        writes: Vec<(usize, Act)>,
        deferred: bool,
        refused: bool,
    ) -> Option<usize> {
        let id = self.records.len();
        let principal = self.devices.get(e)?.principal;
        let writes = writes
            .into_iter()
            .map(|(cell, act)| match act {
                Act::Set(_) => (cell, Act::Set(Record::value(id, cell))),
                Act::Add => (cell, Act::Add),
            })
            .collect();
        let record = Record {
            id,
            end: e,
            writes,
            deferred,
            refused,
        };
        let frame = self.ends.get_mut(e)?.write(&record, principal)?;
        self.records.push(record);
        self.frames.insert(id, frame);
        let device = self.devices.get_mut(e)?;
        device.held.insert(id);
        device.outbox.push(id);
        self.counted.writes += 1;
        self.enqueue(e, id);
        Some(id)
    }

    fn deliver(&mut self, from: usize, to: usize, at: f64, lose: bool) {
        self.frame(from, to, at, lose);
        if !lose {
            self.told(from, to);
        }
    }

    fn frame(&mut self, from: usize, to: usize, at: f64, lose: bool) {
        let Some(queue) = self.links.get_mut(&(from, to)) else {
            return;
        };
        if queue.is_empty() {
            return;
        }
        let id = queue.remove(pick(queue.len(), at));
        if lose {
            self.counted.dropped += 1;
            return;
        }
        let Some(device) = self.devices.get_mut(to) else {
            return;
        };
        if !device.held.insert(id) {
            return;
        }
        let Some(frame) = self.frames.get(&id) else {
            return;
        };
        if let Some(end) = self.ends.get_mut(from) {
            end.send(frame);
        }
        if let Some(end) = self.ends.get_mut(to) {
            end.receive(frame);
        }
        self.counted.delivered += 1;
        if frame.record.end != from {
            self.counted.relayed += 1;
        }
        self.enqueue(to, id);
    }

    fn cut(&mut self, a: usize, b: usize) {
        self.up.remove(&pair(a, b));
        for link in [(a, b), (b, a)] {
            self.links.remove(&link);
            self.told_links.remove(&link);
        }
    }

    fn heal(&mut self, a: usize, b: usize) {
        self.up.insert(pair(a, b));
        for (from, to) in [(a, b), (b, a)] {
            let held: Vec<usize> = self
                .devices
                .get(from)
                .map_or_else(Vec::new, |device| device.held.iter().copied().collect());
            for id in held {
                if self.unrelayed(from, id) {
                    continue;
                }
                if self
                    .devices
                    .get(to)
                    .is_some_and(|device| !device.held.contains(&id))
                {
                    let queue = self.links.entry((from, to)).or_default();
                    if !queue.contains(&id) {
                        queue.push(id);
                    }
                }
            }
            // The far end's `Undecided` names what it holds and shows; this end answers with
            // the verdicts it holds of them.
            let answered: Vec<usize> = match (self.devices.get(from), self.devices.get(to)) {
                (Some(near), Some(far)) => near
                    .verdicts
                    .iter()
                    .copied()
                    .filter(|id| far.held.contains(id) && !far.verdicts.contains(id))
                    .collect(),
                _ => Vec::new(),
            };
            let queue = self.told_links.entry((from, to)).or_default();
            for id in answered {
                if !queue.contains(&id) {
                    queue.push(id);
                }
            }
        }
    }

    fn begin(&mut self, e: usize) {
        let Some(device) = self.devices.get_mut(e) else {
            return;
        };
        if !device.online {
            return;
        }
        for id in std::mem::take(&mut device.outbox) {
            self.deployment.clock += 1;
            device.flight.push((id, self.deployment.clock));
        }
    }

    fn commit(&mut self, e: usize) {
        let Some(device) = self.devices.get_mut(e) else {
            return;
        };
        if !device.online {
            return;
        }
        let mut signed = Vec::new();
        for (id, stamp) in std::mem::take(&mut device.flight) {
            let header = if device.unframed.contains(&id) {
                None
            } else {
                self.frames.get(&id).cloned()
            };
            let refused =
                self.deployment
                    .commit(&self.records, (id, device.principal), stamp, header);
            self.counted.commits += 1;
            device.outcomes.insert(
                id,
                if refused {
                    (Outcome::Rejected, CODE)
                } else {
                    (Outcome::Applied, "")
                },
            );
            if refused {
                device.refusals.insert(id);
            }
            let said = self
                .ends
                .get_mut(e)
                .and_then(|end| end.verdict(id, refused));
            if refused && self.told {
                // An end holding no frame of its record signs no verdict, and sends none.
                if let Some(signature) = said {
                    self.signatures.insert(id, signature);
                    device.verdicts.insert(id);
                    signed.push(id);
                }
            }
        }
        for id in signed {
            self.tell(e, id, None);
        }
    }

    /// Device `from` sends its verdict of `id` on every link that is up but `except`'s.
    fn tell(&mut self, from: usize, id: usize, except: Option<usize>) {
        for to in 0..self.devices.len() {
            if to == from || Some(to) == except || !self.up.contains(&pair(from, to)) {
                continue;
            }
            let queue = self.told_links.entry((from, to)).or_default();
            if !queue.contains(&id) {
                queue.push(id);
            }
        }
    }

    /// Whether device `from` relays no frame of `id`: it holds its author's `rejected`, and a
    /// stream relays no rejected frame (docs/spec/sync/peers.yaml, Room).
    fn unrelayed(&self, from: usize, id: usize) -> bool {
        self.told
            && self
                .devices
                .get(from)
                .is_some_and(|device| device.verdicts.contains(&id))
    }

    /// The verdicts in flight from `from` reach `to`, after the frames sent before them: each of a
    /// frame `to` holds is taken and goes round, one whose frame is still in flight on the link
    /// waits behind it, and one of a frame `to` neither holds nor has coming is dropped
    /// (docs/spec/sync/peers.yaml, Released).
    fn told(&mut self, from: usize, to: usize) {
        let Some(queue) = self.told_links.remove(&(from, to)) else {
            return;
        };
        let mut behind = Vec::new();
        let relayer = self
            .devices
            .get(from)
            .map_or(0, |device| author(from, device.restores));
        for id in queue {
            let Some(device) = self.devices.get_mut(to) else {
                return;
            };
            if !device.held.contains(&id) {
                if self
                    .links
                    .get(&(from, to))
                    .is_some_and(|frames| frames.contains(&id))
                {
                    behind.push(id);
                }
                continue;
            }
            if device.verdicts.contains(&id) {
                continue;
            }
            let signature = self.signatures.get(&id).copied().unwrap_or([0; 64]);
            // The end takes the verdict as its link's `Rejected` is taken, or drops it: a relayer
            // it refuses a link to, or a frame it no longer holds whole or in part.
            if !self
                .ends
                .get_mut(to)
                .is_some_and(|end| end.rejected(id, relayer, signature))
            {
                continue;
            }
            device.verdicts.insert(id);
            device.refusals.insert(id);
            self.tell(to, id, Some(from));
        }
        if !behind.is_empty() {
            self.told_links
                .entry((from, to))
                .or_default()
                .extend(behind);
        }
    }

    fn land(&mut self, e: usize, at: usize) {
        let Some(device) = self.devices.get_mut(e) else {
            return;
        };
        if !device.online {
            return;
        }
        let answer = self.deployment.answer(&self.records, at);
        if let Some(end) = self.ends.get_mut(e) {
            end.land(&answer);
        }
        if let Some(slot) = device.landed.get_mut(at) {
            *slot = answer.version;
        }
        if self.told {
            // Ranked: a landing's marks decide every turn of an author below its mark at the
            // row, a refused record's among them.
            let marks = answer.marks();
            device.refusals.extend(
                answer
                    .commits
                    .iter()
                    .filter(|commit| commit.refused)
                    .filter_map(|commit| {
                        let frame = self.frames.get(&commit.record)?;
                        let writes = frame.record.writes.iter().any(|(cell, _)| row(*cell) == at);
                        (writes
                            && marks
                                .get(&frame.author)
                                .is_some_and(|mark| frame.turn < *mark))
                        .then_some(commit.record)
                    }),
            );
        } else {
            device.refusals.extend(answer.refused());
        }
        device.removed.extend(answer.removed.iter().copied());
    }

    fn take(&mut self, step: &Step) {
        self.counted.steps += 1;
        let shapes: [&[(usize, Act)]; 6] = [
            &[(0, Act::Add)],
            &[(1, Act::Set(0))],
            &[(2, Act::Set(0))],
            &[(1, Act::Set(0)), (2, Act::Set(0))],
            &[(0, Act::Add), (1, Act::Set(0))],
            &[(0, Act::Add), (1, Act::Set(0)), (2, Act::Set(0))],
        ];
        match *step {
            Step::Write {
                e,
                shape,
                deferred,
                refused,
            } => {
                let writes = shapes
                    .get(usize::from(shape))
                    .copied()
                    .unwrap_or(&[])
                    .to_vec();
                self.write(e, writes, deferred, refused);
            }
            Step::Push { e } => {
                self.begin(e);
                self.commit(e);
            }
            Step::Begin { e } => self.begin(e),
            Step::Commit { e } => self.commit(e),
            Step::Settle => self.deployment.settle(),
            Step::Land { e, row } => self.land(e, row),
            Step::Offline { e } | Step::Online { e } => {
                if let Some(device) = self.devices.get_mut(e) {
                    device.online = matches!(step, Step::Online { .. });
                }
            }
            Step::Deliver { from, to, pick } => self.deliver(from, to, pick, false),
            Step::Drop { from, to, pick } => self.deliver(from, to, pick, true),
            Step::Cut { a, b } => self.cut(a, b),
            Step::Heal { a, b } => self.heal(a, b),
            Step::Reopen { e } => {
                if let Some(end) = self.ends.get_mut(e) {
                    end.reopen();
                }
            }
            Step::Restore { e } => {
                if let (Some(device), Some(end)) = (self.devices.get_mut(e), self.ends.get_mut(e)) {
                    device.restores += 1;
                    if self.drops {
                        device.unframed.extend(device.outbox.iter().copied());
                        device
                            .unframed
                            .extend(device.flight.iter().map(|(id, _)| *id));
                    }
                    end.restore(author(e, device.restores));
                }
            }
            Step::Remove { principal } => {
                self.deployment.version += 1;
                self.deployment
                    .removes
                    .push((self.deployment.version, principal));
            }
            Step::Shows { e, cell, record } => self.shows = Some((e, cell, record)),
            Step::Succeed => {
                self.deployment.version += 1;
                self.deployment.successions += 1;
                self.deployment.root = self.deployment.removes.len();
            }
            Step::Split { e } => {
                if let Some(id) = self.write(e, vec![(0, Act::Add)], false, false)
                    && let Some(frame) = self.frames.get_mut(&id)
                {
                    frame.log = u64::MAX - id as u64;
                    self.splits.insert(id);
                    self.split.insert(e);
                }
            }
            Step::Forge { e, depth } => {
                if let Some(id) = self.write(e, vec![(1, Act::Set(0))], false, false) {
                    self.forgers.insert(e);
                    if let Some(frame) = self.frames.get_mut(&id) {
                        self.liars.insert(frame.author);
                        frame.refs.push(Ref {
                            author: 999,
                            turn: 0,
                            id: SYNTH * 2 + id as u64,
                            succ: frame.succ,
                            rem: frame.rem,
                            d: depth,
                            digest: None,
                        });
                    }
                }
            }
        }
    }

    fn honest(&self, id: usize) -> bool {
        self.frames
            .get(&id)
            .is_none_or(|frame| !self.liars.contains(&frame.author))
    }

    /// (c): the `+1`s device `e` has evidence of.
    fn known(&self, e: usize) -> Option<BTreeSet<usize>> {
        let device = self.devices.get(e)?;
        let landed = *device.landed.first()?;
        let mut known: BTreeSet<usize> = device
            .held
            .iter()
            .copied()
            .filter(|id| {
                let Some(record) = self.records.get(*id) else {
                    return false;
                };
                let principal = self.frames.get(id).map_or(0, |frame| frame.principal);
                record.adds()
                    && self.honest(*id)
                    && (record.end == e || !self.splits.contains(id))
                    && !device.refusals.contains(id)
                    && !device.removed.contains(&principal)
            })
            .collect();
        for commit in &self.deployment.commits {
            if commit.version <= landed
                && !commit.refused
                && commit.rendered.is_some_and(|at| at <= landed)
                && self.records.get(commit.record).is_some_and(Record::adds)
            {
                known.insert(commit.record);
            }
        }
        Some(known)
    }

    fn counter(&self, e: usize, cells: &[Content; CELLS]) -> Result<(), String> {
        let known = self.known(e).unwrap_or_default();
        let expected = BASE + i64::try_from(known.len()).unwrap_or(i64::MAX);
        let shown = match cells.first() {
            Some(Content::Count(n)) => *n,
            _ => -1,
        };
        if shown == expected {
            return Ok(());
        }
        let listed: Vec<String> = known.iter().map(|id| format!("#{id}")).collect();
        Err(format!(
            "d{e} shows n = {shown}, {expected} known: {} (base {BASE} and {})",
            if shown < expected {
                "a +1 it holds is hidden"
            } else {
                "a +1 counted twice"
            },
            listed.join(" ")
        ))
    }

    /// (d): the plain cells are some serial order of whole records.
    fn whole(&self, e: usize, cells: &[Content; CELLS]) -> Result<(), String> {
        let mut standing: BTreeMap<usize, Option<usize>> = BTreeMap::new();
        for cell in 1..CELLS {
            let shown = match cells.get(cell) {
                Some(Content::Val(value)) => Record::of(*value),
                _ => None,
            };
            if let Some(id) = shown
                && !self.records.get(id).is_some_and(|record| record.sets(cell))
            {
                return Err(format!(
                    "d{e} shows {} at {}, which no record wrote there",
                    Content::Val(Record::value(id, cell)).line(),
                    NAMES.get(cell).unwrap_or(&"?")
                ));
            }
            standing.insert(cell, shown);
        }
        let included: BTreeSet<usize> = standing.values().flatten().copied().collect();
        let mut before: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for id in &included {
            let Some(record) = self.records.get(*id) else {
                continue;
            };
            for (cell, act) in &record.writes {
                if !matches!(act, Act::Set(_)) {
                    continue;
                }
                match standing.get(cell).copied().flatten() {
                    Some(shown) if shown == *id => {}
                    Some(shown) => {
                        before.entry(*id).or_default().insert(shown);
                    }
                    None => {
                        return Err(format!(
                            "d{e} shows #{id} at one cell and the base at {}, which #{id} writes",
                            NAMES.get(*cell).unwrap_or(&"?")
                        ));
                    }
                }
            }
        }
        for start in &included {
            let mut seen = BTreeSet::new();
            let mut stack: Vec<usize> = before.get(start).into_iter().flatten().copied().collect();
            while let Some(at) = stack.pop() {
                if at == *start {
                    let shownline: Vec<String> = (1..CELLS)
                        .map(|cell| {
                            format!(
                                "{} {}",
                                NAMES.get(cell).unwrap_or(&"?"),
                                cells.get(cell).map_or_else(String::new, |c| c.line())
                            )
                        })
                        .collect();
                    return Err(format!(
                        "d{e} shows {}: record #{start} is torn, no order of whole records gives it",
                        shownline.join(", ")
                    ));
                }
                if seen.insert(at) {
                    stack.extend(before.get(&at).into_iter().flatten().copied());
                }
            }
        }
        Ok(())
    }

    fn check(&mut self) -> Result<(), (&'static str, String)> {
        if let Some((e, fault)) = self
            .ends
            .iter()
            .enumerate()
            .find_map(|(e, end)| end.fault().map(|fault| (e, fault.to_owned())))
        {
            return Err(("fault", format!("d{e}: {fault}")));
        }
        let rendered: Vec<[Content; CELLS]> =
            self.ends.iter().map(|end| shown(end.as_ref())).collect();
        self.counted.checks += 1;
        if let Some((e, cell, record)) = self.shows.take() {
            let expected = Content::Val(Record::value(record, cell));
            let shown = rendered
                .get(e)
                .and_then(|cells| cells.get(cell))
                .copied()
                .unwrap_or(Content::None);
            if shown != expected {
                return Err((
                    "floor",
                    format!(
                        "d{e} shows {} at {} where the landed source #{record} outranks every placed reset",
                        shown.line(),
                        NAMES.get(cell).unwrap_or(&"?")
                    ),
                ));
            }
        }
        for (e, cells) in rendered.iter().enumerate() {
            if self.forgers.contains(&e) {
                continue;
            }
            self.counter(e, cells)
                .map_err(|message| ("counter", message))?;
            self.whole(e, cells).map_err(|message| ("whole", message))?;
            if let Some(end) = self.ends.get(e) {
                for author in end.convicted() {
                    if !self.liars.contains(&author) {
                        return Err((
                            "unconvicted",
                            format!("d{e} convicts honest author {author}"),
                        ));
                    }
                }
                // Checked, `capped_shown`: naming the carrier is evidence until the end lands the
                // answer that carries the source; once it has, the source's author is named.
                let landed = self
                    .devices
                    .get(e)
                    .map_or(0, |device| device.landed.iter().copied().max().unwrap_or(0));
                let sourced = self.deployment.commits.iter().any(|commit| {
                    commit.version <= landed
                        && commit
                            .header
                            .as_ref()
                            .is_some_and(|frame| self.liars.contains(&frame.author))
                });
                for author in end.blamed() {
                    if sourced && !self.liars.contains(&author) {
                        return Err((
                            "blamed",
                            format!("d{e}'s deepest names honest author {author}"),
                        ));
                    }
                }
            }
        }
        for (a, left) in self.devices.iter().enumerate() {
            for (b, right) in self.devices.iter().enumerate().skip(a + 1) {
                let honest = !self.forgers.contains(&a)
                    && !self.forgers.contains(&b)
                    && !self.split.contains(&a)
                    && !self.split.contains(&b);
                let same = honest
                    && left.held == right.held
                    && left.landed == right.landed
                    && left.refusals == right.refusals
                    && left.removed == right.removed;
                if same && rendered.get(a) != rendered.get(b) {
                    let line = |cells: Option<&[Content; CELLS]>| {
                        cells.map_or_else(String::new, |cells| {
                            cells
                                .iter()
                                .zip(NAMES)
                                .map(|(content, name)| format!("{name} {}", content.line()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                    };
                    return Err((
                        "agree",
                        format!(
                            "d{a} and d{b} hold the same records and landings but show {} and {}",
                            line(rendered.get(a)),
                            line(rendered.get(b))
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Every frame and verdict in flight delivered.
    fn drain(&mut self) {
        while let Some((&(from, to), _)) = self
            .links
            .iter()
            .chain(&self.told_links)
            .find(|(_, queue)| !queue.is_empty())
        {
            self.deliver(from, to, 0.0, false);
        }
    }

    /// Every device online, every link healed and drained, every push committed, settled and
    /// landed; then (a), (b) and (f).
    fn quiesce(&mut self) -> Result<(), (&'static str, String)> {
        let count = self.devices.len();
        for device in &mut self.devices {
            device.online = true;
        }
        for a in 0..count {
            for b in a + 1..count {
                self.heal(a, b);
            }
        }
        self.drain();
        for e in 0..count {
            self.commit(e);
            self.begin(e);
            self.commit(e);
        }
        self.drain();
        self.deployment.settle();
        for e in 0..count {
            for at in 0..ROWS {
                self.land(e, at);
            }
        }
        self.check()?;
        let plain = self.deployment.plain(&self.records);
        for record in &self.records {
            let committed = self
                .deployment
                .commits
                .iter()
                .find(|commit| commit.record == record.id);
            let kept = self
                .devices
                .get(record.end)
                .and_then(|device| device.outcomes.get(&record.id).copied());
            match (committed, kept) {
                (Some(commit), Some((Outcome::Applied, _))) if !commit.refused => {}
                (Some(commit), Some((Outcome::Rejected, code)))
                    if commit.refused && !code.is_empty() => {}
                _ => {
                    return Err((
                        "lost",
                        format!(
                            "#{} of d{} is neither committed nor refused with a code and kept",
                            record.id, record.end
                        ),
                    ));
                }
            }
        }
        for (e, end) in self.ends.iter().enumerate() {
            if self.forgers.contains(&e) {
                continue;
            }
            let cells = shown(end.as_ref());
            if cells != plain {
                return Err((
                    "online",
                    format!(
                        "d{e} shows {} online and settled; plain Convex's row is {}",
                        cells
                            .iter()
                            .map(|c| c.line())
                            .collect::<Vec<_>>()
                            .join(", "),
                        plain
                            .iter()
                            .map(|c| c.line())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
            if end.waits() > 0 {
                return Err((
                    "stall",
                    format!(
                        "d{e} holds {} frame(s) waiting with every event in",
                        end.waits()
                    ),
                ));
            }
        }
        if self.links.values().any(|queue| !queue.is_empty()) {
            return Err((
                "stall",
                "a link holds an undelivered frame once drained".to_owned(),
            ));
        }
        Ok(())
    }

    fn run(&mut self, history: &History) -> Option<Failure> {
        self.counted.histories += 1;
        for (at, step) in history.steps.iter().enumerate() {
            self.say(format!("  [{at}] {}", step.line()));
            self.take(step);
            if self.log.is_some() {
                let views: Vec<String> = self
                    .ends
                    .iter()
                    .enumerate()
                    .map(|(e, end)| {
                        format!(
                            "d{e} {}",
                            shown(end.as_ref())
                                .iter()
                                .map(|c| c.line())
                                .collect::<Vec<_>>()
                                .join("/")
                        )
                    })
                    .collect();
                self.say(format!("       {}", views.join("  ")));
            }
            if let Some(parity) = &mut self.parity {
                for end in &mut self.ends {
                    end.parity(parity);
                }
            }
            if let Err((check, message)) = self.check() {
                return Some(Failure {
                    step: at,
                    check,
                    message,
                });
            }
        }
        self.say("  [end] online, healed, drained, pushed, settled, landed".to_owned());
        self.quiesce().err().map(|(check, message)| Failure {
            step: history.steps.len(),
            check,
            message,
        })
    }
}

/// Device `e`'s room author after `restores` restores; 0 is the synthesized sources'.
fn author(e: usize, restores: u32) -> u32 {
    u32::try_from(e).unwrap_or(0) + 1 + restores * 100
}

fn ran(design: Design, history: &History, log: bool) -> (Option<Failure>, Counted, Vec<String>) {
    let mut world = World::new(design, history, log);
    let failure = world.run(history);
    (failure, world.counted, world.log.unwrap_or_default())
}

/// A seed's history: one principal's devices (`one`) or two principals' (`two`).
fn draw(seed: u32, two: bool) -> History {
    let mut random = Random::new(seed ^ 0x726f_6f6d);
    let devices = 2 + random.below(3);
    let principals: Vec<u32> = (0..devices)
        .map(|e| if two && e % 2 == 1 { 2 } else { 1 })
        .collect();
    let length = 12 + random.below(24);
    let mut steps = Vec::with_capacity(length);
    for _ in 0..length {
        let e = random.below(devices);
        let other = (e + 1 + random.below(devices - 1)) % devices;
        let roll = random.next();
        let at = random.next();
        steps.push(if roll < 0.30 {
            let shape = u8::try_from(random.below(6)).unwrap_or(0);
            // fields/log.yaml, Deferred: only a record whose collaborative fields of one row are
            // its whole effect defers; a plain write renders at its commit.
            Step::Write {
                e,
                shape,
                deferred: random.next() < 0.3 && shape == 0,
                refused: random.next() < 0.06,
            }
        } else if roll < 0.40 {
            Step::Push { e }
        } else if roll < 0.44 {
            Step::Begin { e }
        } else if roll < 0.48 {
            Step::Commit { e }
        } else if roll < 0.53 {
            Step::Settle
        } else if roll < 0.63 {
            Step::Land {
                e,
                row: random.below(ROWS),
            }
        } else if roll < 0.66 {
            Step::Offline { e }
        } else if roll < 0.69 {
            Step::Online { e }
        } else if roll < 0.85 {
            Step::Deliver {
                from: e,
                to: other,
                pick: at,
            }
        } else if roll < 0.88 {
            Step::Drop {
                from: e,
                to: other,
                pick: at,
            }
        } else if roll < 0.91 {
            Step::Cut { a: e, b: other }
        } else if roll < 0.95 {
            Step::Heal { a: e, b: other }
        } else if roll < 0.98 {
            Step::Reopen { e }
        } else {
            Step::Restore { e }
        });
    }
    History {
        name: format!("seed {seed} {}", if two { "two" } else { "one" }),
        principals,
        steps,
        apart: Vec::new(),
    }
}

/// The shortest history failing with the same class: steps deleted by halves.
fn shrink(design: Design, history: &History, class: &str) -> History {
    let fails = |candidate: &History| {
        ran(design, candidate, false)
            .0
            .is_some_and(|failure| failure.shape() == class)
    };
    let mut held = history.clone();
    let mut moved = true;
    while moved {
        moved = false;
        let mut chunk = (held.steps.len() / 2).max(1);
        loop {
            let mut at = held.steps.len().saturating_sub(chunk);
            loop {
                let mut steps = held.steps.clone();
                steps.drain(at..(at + chunk).min(steps.len()));
                let shorter = History {
                    steps,
                    ..held.clone()
                };
                if fails(&shorter) {
                    held = shorter;
                    moved = true;
                }
                if at == 0 {
                    break;
                }
                at = at.saturating_sub(chunk);
            }
            if chunk == 1 {
                break;
            }
            chunk /= 2;
        }
    }
    held
}

fn report(design: Design, history: &History, failure: &Failure, shrunk: bool) {
    let history = if shrunk {
        shrink(design, history, &failure.shape())
    } else {
        history.clone()
    };
    let (again, _, lines) = ran(design, &history, true);
    let failure = again.unwrap_or_else(|| failure.clone());
    println!(
        "rooms {} {}: {} at step {}/{}: {}",
        design.name(),
        history.name,
        failure.check,
        failure.step,
        history.steps.len(),
        failure.message
    );
    let principals: Vec<String> = history
        .principals
        .iter()
        .enumerate()
        .map(|(e, principal)| format!("d{e} account {principal}"))
        .collect();
    println!("  {}", principals.join(", "));
    for line in lines {
        println!("{line}");
    }
}

/// The rooms rows `reds.json` lists: a class reported, not failed, and failed once its seed runs
/// without it.
fn listed() -> Vec<(String, u32, String)> {
    let Ok(rows) = serde_json::from_str::<Json>(super::growth::REDS) else {
        return Vec::new();
    };
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let class = row.get("class")?.as_str()?;
            class.starts_with("rooms ").then_some(())?;
            Some((
                class.to_owned(),
                u32::try_from(row.get("seed")?.as_u64()?).ok()?,
                row.get("owner")?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// Each seed's histories of one and two principals under `designs`, then every probe; classes
/// printed once with their seeds, the first of each shrunk. Whether nothing unlisted failed and no
/// listed class went stale.
fn rooms(from: u32, count: u32, designs: &[Design], shrunk: bool) -> bool {
    let began = Instant::now();
    let listed = listed();
    let mut classes: Vec<(String, Vec<u32>)> = Vec::new();
    let mut counted = Counted::default();
    for design in designs {
        for two in [false, true] {
            for seed in from..from.saturating_add(count) {
                let history = draw(seed, two);
                let (failure, ran, _) = ran(*design, &history, false);
                counted.add(ran);
                let Some(failure) = failure else {
                    continue;
                };
                let key = format!(
                    "rooms {} {} | {}",
                    design.name(),
                    if two { "two" } else { "one" },
                    failure.shape()
                );
                if let Some((_, seeds)) = classes.iter_mut().find(|(held, _)| *held == key) {
                    seeds.push(seed);
                    continue;
                }
                if !listed.iter().any(|(held, _, _)| *held == key) {
                    report(*design, &history, &failure, shrunk);
                }
                classes.push((key, vec![seed]));
            }
        }
        for history in probes::all() {
            let (failure, ran, _) = ran(*design, &history, false);
            counted.add(ran);
            let Some(failure) = failure else {
                println!("rooms {} {}: green", design.name(), history.name);
                continue;
            };
            let key = format!(
                "rooms {} {} | {}",
                design.name(),
                history.name,
                failure.shape()
            );
            println!(
                "rooms {} {}: RED {} at step {}: {}",
                design.name(),
                history.name,
                failure.check,
                failure.step,
                failure.message
            );
            classes.push((key, vec![0]));
        }
    }
    let mut unlisted = 0;
    for (key, seeds) in &classes {
        let owner = listed
            .iter()
            .find(|(held, _, _)| held == key)
            .map(|(_, _, owner)| owner);
        unlisted += usize::from(owner.is_none());
        let shown: Vec<String> = seeds.iter().take(12).map(u32::to_string).collect();
        println!(
            "class {key}: {} seed(s): {}{}",
            seeds.len(),
            shown.join(" "),
            owner.map_or_else(String::new, |owner| format!("; listed, owner {owner}"))
        );
    }
    let mut stale = 0;
    let range = from..from.saturating_add(count);
    for (key, seed, owner) in &listed {
        let designed = designs
            .iter()
            .any(|design| key.starts_with(&format!("rooms {} ", design.name())));
        if designed
            && (*seed == 0 || range.contains(seed))
            && !classes.iter().any(|(held, _)| held == key)
        {
            stale += 1;
            println!(
                "class RED {key} (seed {seed}, owner {owner}) is no longer red: delete its row in bench/oracle/reds.json"
            );
        }
    }
    println!(
        "rooms: {}; {unlisted} failure class(es), {} listed; wall {:.2} s",
        counted.line(),
        classes.len() - unlisted,
        began.elapsed().as_secs_f64()
    );
    unlisted == 0 && stale == 0
}

/// `twin rooms probes [design]`: every probe under each design with its log.
fn logged(designs: &[Design], only: Option<&str>) -> bool {
    let mut green = true;
    for design in designs {
        for history in probes::all() {
            if only.is_some_and(|name| !history.name.starts_with(name)) {
                continue;
            }
            let (failure, _, lines) = ran(*design, &history, true);
            println!(
                "rooms {} {}: {}",
                design.name(),
                history.name,
                failure.as_ref().map_or_else(
                    || "green".to_owned(),
                    |failure| format!(
                        "RED {} at step {}: {}",
                        failure.check, failure.step, failure.message
                    )
                )
            );
            green &= failure.is_none();
            for line in lines {
                println!("{line}");
            }
        }
    }
    green
}

fn designs(name: Option<&str>) -> Vec<Design> {
    name.and_then(Design::decode)
        .map_or_else(|| Design::ALL.to_vec(), |design| vec![design])
}

/// `twin rooms parity <path> [from] [count]`: every seed and probe under the device's own room
/// rule, each header its ends took, each landing's marks and each cell's fold written to `path`
/// as a line the TypeScript port checks (`bench/oracle/rooms.ts`). Whether the file was written.
fn parity(path: &str, from: u32, count: u32) -> bool {
    let mut lines = Vec::new();
    let histories = (from..from.saturating_add(count))
        .flat_map(|seed| [draw(seed, false), draw(seed, true)])
        .chain(probes::all());
    for history in histories {
        let mut world = World::new(Design::Product, &history, false);
        world.parity = Some(Vec::new());
        world.run(&history);
        lines.extend(world.parity.unwrap_or_default());
    }
    lines.extend(hostile::parity());
    lines.push(String::new());
    let written = std::fs::write(path, lines.join("\n"));
    println!(
        "rooms parity: {} line(s) to {path}{}",
        lines.len() - 1,
        written
            .as_ref()
            .err()
            .map_or_else(String::new, |error| format!(": {error}"))
    );
    written.is_ok()
}

/// One growth row's history: four devices of two accounts, linked, writing `writes` records in
/// turn (a `+1`, `s`, `s` and `t`), each delivered to every other device as written; `landed`, every
/// device pushes every 8 writes, the row settles and every device lands both rows every 16, else
/// every device is offline from the deployment and nothing lands.
fn grown(writes: usize, landed: bool) -> History {
    let devices = 4;
    let mut steps = Vec::new();
    if !landed {
        steps.extend((0..devices).map(|e| Step::Offline { e }));
    }
    for at in 0..writes {
        let e = at % devices;
        steps.push(Step::Write {
            e,
            shape: [0, 1, 3][at % 3],
            deferred: false,
            refused: false,
        });
        for to in (0..devices).filter(|to| *to != e) {
            steps.push(Step::Deliver {
                from: e,
                to,
                pick: 0.0,
            });
        }
        if landed && at % 8 == 7 {
            steps.extend((0..devices).map(|e| Step::Push { e }));
        }
        if landed && at % 16 == 15 {
            steps.push(Step::Settle);
            for e in 0..devices {
                steps.extend((0..ROWS).map(|row| Step::Land { e, row }));
            }
        }
    }
    History {
        name: format!(
            "growth {writes} {}",
            if landed { "landed" } else { "offline" }
        ),
        principals: vec![1, 2, 1, 2],
        steps,
        apart: Vec::new(),
    }
}

/// `twin rooms growth [writes]`: the room rule's counted work at `writes` and ten times as many,
/// landed and offline, per frame taken: takes, index lookups, writes placed and taken out, placed
/// writes renders walked (every end renders every cell after every step), fences; then a header's
/// bytes at 1 and 10 carried deletes and a unit's marks bytes at 1, 10 and 100 authors.
fn growth(writes: usize) -> bool {
    use std::sync::atomic::Ordering;
    let names = ["taken", "looked", "placed", "unplaced", "walked", "fences"];
    for landed in [true, false] {
        let mut rows = Vec::new();
        for size in [writes, writes * 10] {
            let history = grown(size, landed);
            let before: Vec<u64> = storage::room::WORK
                .iter()
                .map(|counter| counter.load(Ordering::Relaxed))
                .collect();
            let mut world = World::new(Design::Product, &history, false);
            let failure = world.run(&history);
            let counted: Vec<u64> = storage::room::WORK
                .iter()
                .zip(before)
                .map(|(counter, at)| counter.load(Ordering::Relaxed) - at)
                .collect();
            let checks = world.counted.checks;
            if let Some(failure) = failure {
                println!(
                    "rooms growth {}: RED {} at step {}: {}",
                    history.name, failure.check, failure.step, failure.message
                );
                return false;
            }
            rows.push((size, counted, checks));
        }
        let [(small, at, checks), (large, at_m, checks_m)] = rows.as_slice() else {
            return false;
        };
        for (index, name) in names.iter().enumerate() {
            let per = |counted: &[u64], by: u64| {
                #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
                let ratio = counted.get(index).copied().unwrap_or(0) as f64 / by.max(1) as f64;
                ratio
            };
            let (taken, taken_m) = (
                at.first().copied().unwrap_or(0),
                at_m.first().copied().unwrap_or(0),
            );
            let (by, by_m, unit) = if *name == "walked" {
                (*checks, *checks_m, "check")
            } else {
                (taken, taken_m, "take")
            };
            let (a, b) = (per(at, by), per(at_m, by_m));
            println!(
                "rooms growth {}: {name} {:.2} a {unit} at {small} writes, {:.2} at {large} ({:.2}x)",
                if landed { "landed" } else { "offline" },
                a,
                b,
                if a > 0.0 { b / a } else { 0.0 }
            );
        }
    }
    let reference = sequence::room::Reference {
        author: sequence::room::Author::default(),
        turn: 0,
        digest: [0; 32],
        era: sequence::room::Era::default(),
        depth: 1,
    };
    for deletes in [0, 1, 10] {
        let header = sequence::room::Header {
            author: sequence::room::Author::default(),
            turn: 0,
            anchor: 0,
            log: [0; 32],
            era: sequence::room::Era::default(),
            body: [0; 32],
            writer: [0; 17],
            counter: 0,
            chain: [0; 32],
            deletes: vec![[0; 32]; deletes],
            references: vec![reference; 2],
            digest: [0; 32],
        };
        let mut out = value::Writer::new();
        header.encode(&mut out);
        println!(
            "rooms growth header: {} B with 2 references and {deletes} carried delete(s)",
            out.finish().len()
        );
    }
    for authors in [1, 10, 100] {
        let mut marks = sequence::room::Marks::default();
        for device in 1..=authors {
            marks.take(sequence::room::Author { account: 1, device }, 7);
        }
        let mut out = value::Writer::new();
        marks.encode(&mut out);
        println!(
            "rooms growth marks: {} B a unit's landing at {authors} room author(s)",
            out.finish().len()
        );
    }
    true
}

/// `twin rooms [from] [count] [design]`, `twin rooms probes [design] [probe]`,
/// `twin rooms parity <path> [from] [count]`, `twin rooms growth [writes]`, `twin rooms hostile`,
/// `twin rooms session`, `twin rooms moves`.
pub(super) fn command(args: &[String]) -> bool {
    let ran = commanded(args);
    Product::close();
    ran
}

fn commanded(args: &[String]) -> bool {
    let text = |at: usize| args.get(at).map(String::as_str);
    let number = |at: usize, or: u32| text(at).and_then(|n| n.parse().ok()).unwrap_or(or);
    if text(0) == Some("probes") {
        return logged(&designs(text(1)), text(2));
    }
    if text(0) == Some("hostile") {
        return hostile::run();
    }
    if text(0) == Some("session") {
        return session::run();
    }
    if text(0) == Some("queried") {
        return queried::run();
    }
    if text(0) == Some("costs") {
        return queried::costs();
    }
    if text(0) == Some("moves") {
        return moves::run();
    }
    if text(0) == Some("growth") {
        return growth(usize::try_from(number(1, 100)).unwrap_or(100));
    }
    if text(0) == Some("parity") {
        return parity(
            text(1).unwrap_or("rooms-parity.jsonl"),
            number(2, 1),
            number(3, 300),
        );
    }
    rooms(number(0, 1), number(1, 300), &designs(text(2)), true)
}

/// `twin [count] [from] all`: each seed under the device's own room rule, the probes after.
pub(super) fn seeded(from: u32, count: u32) -> bool {
    let hostile = hostile::run();
    let session = session::run();
    let moves = moves::run();
    let queried = queried::run();
    let rooms = rooms(from, count, &[Design::Product], false);
    Product::close();
    rooms && hostile && session && moves && queried
}
