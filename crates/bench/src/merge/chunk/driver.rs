//! Lane 8's driver gate (arch/writers build5.md §5, lane 8): devices holding `storage::held`
//! fields under the real driver (`remote::held`) against a simulated deployment: the check on a
//! stale `S` (the folded head, the writer's own unfolded rows, the call's earlier records), a
//! handler run at latest whose replaced records are logged with a correction under the
//! deployment author (ALT), Room, Closed, receipts, folds that lag and flip, versions, markers,
//! status queries and chunk answers, crashes and rotation. Devices learn of folds only through
//! their transitions. Every run goes through the identity oracle (wmint2.md): nothing lost,
//! duplicated or resurrected, every view a subsequence of the final order, every device's keys
//! the head's, no honest refusal, no char a device deleted shown again, and each replaced
//! record's correction ahead of its writer's later typing in the gap (§4.4). Every inserted char
//! is a unique scalar, so the oracle reads identities.

use remote::held::{
    Admission, Answer, Call, Chunks, Code, Controls, Durable, Fields, Held, Marker, Page, Pair,
    Resumed, Settled, Shape, Status, Transition, Verdict, Version,
};
use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Content, Edited, Fold};
use sequence::chunk::key::{Author, Key, Run, Who, author};
use sequence::chunk::map::Map;
use sequence::chunk::mint::{Minted, mint};
use sequence::chunk::op::Op;
use sequence::chunk::text::{Span, Text};
use sequence::chunk::writers::Writers;
use storage::held::{Cell, Chars, Doc, Field, Kept, Phase, State};

use super::world::{
    Container, Control, Out, Random, char_id, fault, id_char, ratio, translate, writer,
};

const FIELD: &str = "body";

fn held(error: &impl std::fmt::Display) -> String {
    error.to_string()
}

fn digest(value: &str) -> u128 {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x8422_2325_cbf2_9ce4;
    for byte in value.bytes() {
        a = (a ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        b = (b ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3 ^ 0x2);
    }
    (u128::from(a) << 64) | u128::from(b)
}

fn ids(text: &str) -> Vec<u32> {
    text.chars().map(char_id).collect()
}

fn flagged(id: u32) -> bool {
    id % 6 == 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Handler {
    /// Writes the argument it was handed.
    Write,
    /// Runs of flagged chars swap to one fresh flagged char; the value is capped.
    Mix,
}

/// A run's switches.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a world's independent switches, each a config axis"
)]
pub(super) struct Config {
    pub(super) devices: usize,
    pub(super) rounds: usize,
    pub(super) fold_every: usize,
    pub(super) lag: bool,
    pub(super) refuse: f64,
    pub(super) room: f64,
    pub(super) close: f64,
    pub(super) crash: f64,
    pub(super) rotate: f64,
    pub(super) flip: f64,
    pub(super) hosted: f64,
    pub(super) deletes: f64,
    pub(super) offline: f64,
    pub(super) multi: bool,
    /// Each device makes 1 to `burst` edits a round, so a call carries several records.
    pub(super) burst: usize,
    pub(super) handler: Handler,
    /// A transition snapshot reaches its device after the pushes of its round.
    pub(super) delay: bool,
    /// The drain's world: no view snapshots and no save at each commit, the oracle unread.
    pub(super) light: bool,
    /// The seed value's length.
    pub(super) seed: u32,
    /// An outside plain write of the row a round.
    pub(super) outside: f64,
    pub(super) controls: Controls,
    /// `DAUTHOR=pusher`: a correction minted under the pusher's device author and the
    /// deployment's counter.
    pub(super) pusher: bool,
    /// The 500 + writer id range (wmint2.md, W11): the deployment author is the device author of
    /// an index `devices` past the pusher's, one a rotated writer is admitted at.
    pub(super) range: bool,
    /// The deleted-char anchor: a correction's insert minted after the last char it deletes.
    pub(super) anchor: bool,
    /// The bound the deployment's first state and every fold are cut under, and each device's seed.
    pub(super) bound: Bound,
}

impl Config {
    const BASE: Self = Self {
        devices: 5,
        rounds: 40,
        fold_every: 2,
        lag: true,
        refuse: 0.03,
        room: 0.0,
        close: 0.0,
        crash: 0.0,
        rotate: 0.0,
        flip: 0.0,
        hosted: 0.0,
        deletes: 0.35,
        offline: 0.0,
        multi: true,
        burst: 4,
        handler: Handler::Mix,
        delay: true,
        light: false,
        seed: 20,
        outside: 0.0,
        controls: Controls {
            release_tail: false,
            tail_last: false,
            unordered: false,
            resend_rotated: false,
            digest: false,
            unbound: false,
            by_version: false,
            unlined: false,
        },
        pusher: false,
        range: false,
        anchor: false,
        bound: BOUND,
    };
}

#[derive(Clone)]
struct Logged {
    counter: i64,
    ops: Vec<Op>,
    correction: Option<Vec<Op>>,
}

struct Row {
    writer: Writer,
    records: Vec<Logged>,
}

#[derive(Clone)]
struct Receipt {
    verdict: Verdict,
    ops: Vec<Op>,
}

/// What the deployment's handlers and hosted runs did to the value, by identity.
#[derive(Default)]
pub(super) struct Handled {
    /// A replaced record's argument and what its handler wrote, by its writer and counter.
    replaced: FxHashMap<(Writer, i64), (Vec<u32>, Vec<u32>)>,
    /// Hosted runs: the chars each deleted and inserted.
    hosted_deleted: FxHashSet<u32>,
    hosted_inserted: FxHashSet<u32>,
}

pub(super) struct Deployment {
    field: Container,
    writers: Writers,
    rows: Vec<Row>,
    /// With lag, the rows the next fold takes: those committed before the last fold.
    ready: usize,
    ts: u64,
    control: Version,
    value: String,
    entry: Option<Version>,
    made: Vec<Map>,
    receipts: FxHashMap<(Writer, i64), Receipt>,
    deployed: FxHashMap<Writer, i64>,
    markers: Vec<Marker>,
    next_marker: u64,
    ever: FxHashSet<(Run, i64)>,
    random: Random,
    pub(super) handled: Handled,
    hosted: Writer,
    hosted_counter: i64,
    pub(super) honest: usize,
    pub(super) claims: usize,
    pub(super) resent: usize,
    pub(super) checks: usize,
    pub(super) own_rows: usize,
    pub(super) most_own_rows: usize,
    pub(super) closed: usize,
    pub(super) replaced: usize,
    pub(super) flipped: usize,
    pub(super) folds: usize,
    pub(super) not_run: usize,
    pub(super) restored: usize,
    /// Each fold's committed `ts`, to judge what a transition at a `ts` saw.
    pub(super) fold_ts: Vec<u64>,
    /// A char that reads as another (build4 §1's retyped `x`): the page's digest is over what
    /// a value reads, not over identities.
    pub(super) looks: FxHashMap<u32, u32>,
    /// Records the next fold flips, by writer and counter.
    pub(super) flip_next: FxHashSet<(Writer, i64)>,
    /// Each version the row held and its value, for an outside write that restores one.
    history: Vec<(Version, String)>,
    pub(super) outside: usize,
}

impl Deployment {
    fn new(seed: &str, bound: Bound, random: u32) -> Out<Self> {
        let field = Container::new(seed, bound, Control::None)?;
        let mut ever = FxHashSet::default();
        for seg in &field.head().text.segs {
            for k in 0..seg.len {
                ever.insert((
                    Run::clone(&seg.run),
                    seg.off + i64::try_from(k).unwrap_or(0),
                ));
            }
        }
        let control = Version {
            counter: 0,
            nonce: 1,
        };
        Ok(Self {
            field,
            writers: Writers::default(),
            rows: Vec::new(),
            ready: 0,
            ts: 0,
            control,
            value: seed.to_owned(),
            entry: Some(control),
            made: Vec::new(),
            receipts: FxHashMap::default(),
            deployed: FxHashMap::default(),
            markers: Vec::new(),
            next_marker: 0,
            ever,
            random: Random::new(random),
            handled: Handled::default(),
            hosted: Writer::replica("hosted:body"),
            hosted_counter: 0,
            honest: 0,
            claims: 0,
            resent: 0,
            checks: 0,
            own_rows: 0,
            most_own_rows: 0,
            closed: 0,
            replaced: 0,
            flipped: 0,
            folds: 0,
            not_run: 0,
            restored: 0,
            fold_ts: Vec::new(),
            looks: FxHashMap::default(),
            flip_next: FxHashSet::default(),
            history: vec![(control, seed.to_owned())],
            outside: 0,
        })
    }

    pub(super) fn idle(&self) -> bool {
        self.rows.is_empty()
    }

    fn render(&self) -> String {
        self.field.head().text.render()
    }

    fn page(&self) -> Page {
        let read: String = self
            .value
            .chars()
            .map(|c| id_char(self.reads(char_id(c))))
            .collect();
        Page {
            row: self.entry,
            digest: digest(&read),
        }
    }

    /// The char `id` reads as.
    fn reads(&self, id: u32) -> u32 {
        self.looks.get(&id).copied().unwrap_or(id)
    }

    /// An outside plain write of the row (build4 §5, build5 §2.5): it restores an old (value,
    /// version) pair, forges a version no fold wrote, or erases the entry. The chunks stay the
    /// control's until the next fold.
    fn write_outside(&mut self) {
        self.outside += 1;
        match self.random.below(3) {
            0 => {
                let at = self.random.below(self.history.len());
                if let Some((version, value)) = self.history.get(at).cloned() {
                    self.entry = Some(version);
                    self.value = value;
                }
            }
            1 => {
                self.entry = Some(Version {
                    counter: self.control.counter,
                    nonce: u64::from(u32::try_from(self.random.below(1 << 30)).unwrap_or(0))
                        + (1 << 40),
                });
            }
            _ => self.entry = None,
        }
        self.ts += 1;
    }

    fn put(&self, view: &mut Chunk, ops: &[Op], own: u32) -> Out<()> {
        translate(&self.field.maps, ops, u32::MAX, Some(own))?.apply(view, &self.field.router)
    }

    /// `S` for `writer`: the folded head and its own unfolded rows.
    fn stale(&mut self, writer: Writer, own: u32) -> Out<Chunk> {
        let mut view = self.field.head();
        let mut rows = 0;
        for row in self.rows.iter().filter(|row| row.writer == writer) {
            rows += 1;
            for logged in &row.records {
                self.put(&mut view, &logged.ops, own)?;
                if let Some(correction) = &logged.correction {
                    self.put(&mut view, correction, own)?;
                }
            }
        }
        self.checks += 1;
        self.own_rows += rows;
        self.most_own_rows = self.most_own_rows.max(rows);
        Ok(view)
    }

    /// C11 and §4.3: an insert's author must be the pusher's device, and its key one no head
    /// ever held.
    fn admits(&self, ops: &[Op], own: u32) -> Out<bool> {
        for op in ops {
            let Op::Insert { spans, .. } = op else {
                continue;
            };
            for span in spans {
                let run = sequence::chunk::key::resolve(&span.run, &[own]).map_err(fault)?;
                if author(&run) != Some(Author::device(Who::Index(own))) {
                    return Ok(false);
                }
                let off = span.off;
                if (0..span.len).any(|k| {
                    self.ever
                        .contains(&(Run::clone(&run), off + i64::try_from(k).unwrap_or(0)))
                }) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn remember(&mut self, ops: &[Op], own: u32) -> Out<()> {
        for op in ops {
            let Op::Insert { spans, .. } = op else {
                continue;
            };
            for span in spans {
                let run = sequence::chunk::key::resolve(&span.run, &[own]).map_err(fault)?;
                for k in 0..span.len {
                    self.ever
                        .insert((Run::clone(&run), span.off + i64::try_from(k).unwrap_or(0)));
                }
            }
        }
        Ok(())
    }

    fn handle(argument: &[u32], handler: Handler, next_id: &mut u32) -> Vec<u32> {
        match handler {
            Handler::Write => argument.to_vec(),
            Handler::Mix => {
                let mut out = Vec::new();
                let mut k = 0;
                while k < argument.len() {
                    let id = argument.get(k).copied().unwrap_or(0);
                    let mut end = k + 1;
                    if flagged(id) {
                        while argument.get(end).is_some_and(|next| flagged(*next)) {
                            end += 1;
                        }
                    }
                    if end - k >= 2 {
                        let mut fresh = *next_id;
                        *next_id += 1;
                        while !flagged(fresh) {
                            fresh = *next_id;
                            *next_id += 1;
                        }
                        out.push(fresh);
                    } else {
                        out.push(id);
                    }
                    k = end;
                }
                out.truncate(60);
                out
            }
        }
    }

    /// The correction from `view` to `written`, by identity: each char `written` lacks deleted,
    /// each run of fresh chars minted under `author` at the writer's counter between the kept
    /// chars either side of it (§4.4), or, under the control, after the char before its right
    /// anchor in `view`, deleted or not.
    fn correct(
        &self,
        view: &Text,
        written: &str,
        author: Author,
        counter: &mut i64,
        anchor: bool,
    ) -> Out<Vec<Op>> {
        let old = ids(&view.render());
        let new = ids(written);
        let at: FxHashMap<u32, usize> = old.iter().enumerate().map(|(k, id)| (*id, k)).collect();
        let kept: FxHashSet<u32> = new.iter().copied().collect();
        let mut ops = Vec::new();
        let mut spans: Vec<Span> = Vec::new();
        for (k, id) in old.iter().enumerate() {
            if kept.contains(id) {
                continue;
            }
            let span = view.at(k).ok_or("a deleted char's key")?;
            match spans.last_mut() {
                Some(last)
                    if last.run == span.run
                        && last.off + i64::try_from(last.len).unwrap_or(0) == span.off =>
                {
                    last.len += 1;
                }
                _ => spans.push(span),
            }
        }
        if !spans.is_empty() {
            ops.push(Op::Delete { spans });
        }
        let mut k = 0;
        while k < new.len() {
            if new.get(k).is_some_and(|id| at.contains_key(id)) {
                k += 1;
                continue;
            }
            let start = k;
            while new.get(k).is_some_and(|id| !at.contains_key(id)) {
                k += 1;
            }
            let left = start
                .checked_sub(1)
                .and_then(|left| new.get(left))
                .and_then(|id| at.get(id).copied());
            let right = new.get(k).and_then(|id| at.get(id).copied());
            let left = if anchor {
                right.unwrap_or(old.len()).checked_sub(1)
            } else {
                left
            };
            let left = left.and_then(|left| view.at(left));
            let right = right.and_then(|right| view.at(right));
            let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
            let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
            let text: String = new
                .get(start..k)
                .unwrap_or_default()
                .iter()
                .map(|id| id_char(*id))
                .collect();
            let len = k - start;
            let Minted { run, off } = mint(
                left_key.as_ref(),
                right_key.as_ref(),
                len,
                author,
                counter,
                &self.field.router,
            )
            .map_err(fault)?;
            ops.push(Op::Insert {
                spans: vec![Span { run, off, len }],
                text,
            });
        }
        Ok(ops)
    }

    /// A call arrives: sized against Convex's limits, then each record answered from its
    /// receipt or checked on `S` and run by the handler at latest.
    #[expect(
        clippy::too_many_lines,
        reason = "the push, one record's steps after another"
    )]
    fn push(
        &mut self,
        call: &Call,
        cost: &dyn Fn(i64) -> u64,
        config: &Config,
        next_id: &mut u32,
    ) -> Out<Answer> {
        let contexts = 3 + 3 * call.runs.len();
        let mut at = 0usize;
        let mut total = 0u64;
        let mut over = contexts > 64;
        for run in &call.runs {
            let mut micros = 0u64;
            for (_, counter, _) in call.records.iter().skip(at).take(*run) {
                let factor = 0.85 + 0.3 * self.random.next();
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    clippy::cast_precision_loss,
                    reason = "a simulated time"
                )]
                let spent = (cost(*counter) as f64 * factor) as u64;
                micros += spent;
            }
            at += run;
            total += micros;
            over |= micros > 1_000_000;
        }
        over |= total > 15_000_000;
        if over || self.random.next() < config.close {
            self.closed += 1;
            return Ok(Answer::Closed);
        }
        let own = self.writers.admit(call.writer);
        let mut view = self.stale(call.writer, own)?;
        let restored = call.pairs.iter().any(|(_, pair)| {
            pair.row == self.entry
                && self.entry != Some(self.control)
                && pair.control != Some(self.control)
        });
        let mut verdicts = Vec::new();
        let mut logged = Vec::new();
        let mut ran = false;
        let mut cut = false;
        for (_, counter, rows) in &call.records {
            let ops = &root(rows)?;
            if let Some(receipt) = self.receipts.get(&(call.writer, *counter)).cloned() {
                self.resent += 1;
                if self.cells(&receipt.ops, own)? != self.cells(ops, own)? {
                    self.claims += 1;
                }
                verdicts.push(receipt.verdict);
                continue;
            }
            if cut || (ran && self.random.next() < config.room) {
                cut = true;
                self.not_run += 1;
                verdicts.push(Verdict::NotRun);
                continue;
            }
            ran = true;
            let verdict = if restored {
                self.restored += 1;
                Verdict::Refused(Code::Rejected)
            } else if self.random.next() < config.refuse {
                Verdict::Refused(Code::Rejected)
            } else if !self.admits(ops, own)? {
                self.honest += 1;
                Verdict::Refused(Code::Invariant)
            } else {
                self.put(&mut view, ops, own)?;
                self.remember(ops, own)?;
                let (argument, written) = if config.handler == Handler::Write {
                    (Vec::new(), Vec::new())
                } else {
                    let argument = ids(&view.text.render());
                    let written = Self::handle(&argument, config.handler, next_id);
                    (argument, written)
                };
                if written == argument {
                    logged.push(Logged {
                        counter: *counter,
                        ops: ops.clone(),
                        correction: None,
                    });
                    Verdict::Applied
                } else {
                    let text: String = written.iter().map(|id| id_char(*id)).collect();
                    let who = if config.pusher {
                        Author::device(Who::Index(own))
                    } else if config.range {
                        let past = u32::try_from(config.devices).unwrap_or(0);
                        Author::device(Who::Index(own + past))
                    } else {
                        Author::deployment(Who::Index(own))
                    };
                    let mut counter_now = *self.deployed.entry(call.writer).or_insert(1);
                    let correction =
                        self.correct(&view.text, &text, who, &mut counter_now, config.anchor)?;
                    self.deployed.insert(call.writer, counter_now);
                    self.put(&mut view, &correction, own)?;
                    self.remember(&correction, own)?;
                    self.handled
                        .replaced
                        .insert((call.writer, *counter), (argument, written));
                    self.replaced += 1;
                    logged.push(Logged {
                        counter: *counter,
                        ops: ops.clone(),
                        correction: Some(correction.clone()),
                    });
                    Verdict::Replaced(vec![Edited {
                        address: Vec::new(),
                        ops: correction,
                    }])
                }
            };
            self.receipts.insert(
                (call.writer, *counter),
                Receipt {
                    verdict: verdict.clone(),
                    ops: ops.clone(),
                },
            );
            verdicts.push(verdict);
        }
        self.markers
            .retain(|marker| !call.forget.contains(&marker.id) || marker.writer != call.writer);
        self.ts += 1;
        if !logged.is_empty() {
            self.rows.push(Row {
                writer: call.writer,
                records: logged,
            });
        }
        Ok(Answer::Ran {
            ts: self.ts,
            verdicts,
            chunks: Vec::new(),
        })
    }

    /// A hosted run (build3 §6, (c)): the handler's whole-value rewrite of its stale `S`, logged
    /// as a row under the field's hosted writer.
    fn host(&mut self, next_id: &mut u32) -> Out<()> {
        let writer = self.hosted;
        let own = self.writers.admit(writer);
        let mut view = self.stale(writer, own)?;
        let argument = ids(&view.text.render());
        if argument.is_empty() {
            return Ok(());
        }
        let mut written = argument;
        let at = self.random.below(written.len());
        let removed = written.remove(at);
        let fresh = *next_id;
        *next_id += 1;
        written.insert(self.random.below(written.len() + 1), fresh);
        let text: String = written.iter().map(|id| id_char(*id)).collect();
        let mut counter = self.hosted_counter + 1;
        let ops = self.correct(
            &view.text,
            &text,
            Author::device(Who::Index(own)),
            &mut counter,
            false,
        )?;
        self.hosted_counter = counter;
        self.put(&mut view, &ops, own)?;
        self.remember(&ops, own)?;
        self.handled.hosted_deleted.insert(removed);
        self.handled.hosted_inserted.insert(fresh);
        self.ts += 1;
        self.rows.push(Row {
            writer,
            records: vec![Logged {
                counter: self.ts.try_into().unwrap_or(0),
                ops,
                correction: None,
            }],
        });
        Ok(())
    }

    fn cells(&self, ops: &[Op], own: u32) -> Out<Vec<(bool, Run, i64)>> {
        let mut out = Vec::new();
        let translated = translate(&self.field.maps, ops, u32::MAX, Some(own))?;
        for span in translated.dels {
            for k in 0..span.len {
                out.push((
                    false,
                    Run::clone(&span.run),
                    span.off + i64::try_from(k).unwrap_or(0),
                ));
            }
        }
        for seg in translated.ins {
            for k in 0..seg.len {
                out.push((
                    true,
                    Run::clone(&seg.run),
                    seg.off + i64::try_from(k).unwrap_or(0),
                ));
            }
        }
        Ok(out)
    }

    /// One fold of the rows ready, in commit order: each record's ops then its correction, a
    /// flipped record neither, its writer told by a marker.
    fn fold(&mut self, flip: f64) -> Out<()> {
        let take = if self.ready == 0 {
            0
        } else {
            self.ready.min(self.rows.len())
        };
        let rows: Vec<Row> = self.rows.drain(..take).collect();
        self.ready = self.rows.len();
        if rows.is_empty() {
            return Ok(());
        }
        let owns: Vec<u32> = rows
            .iter()
            .map(|row| self.writers.admit(row.writer))
            .collect();
        let mut steps: Vec<(u32, Op)> = Vec::new();
        for (row, own) in rows.iter().zip(&owns) {
            let mut flipped = Vec::new();
            for logged in &row.records {
                let forced = self.flip_next.remove(&(row.writer, logged.counter));
                if row.writer != self.hosted && (forced || self.random.next() < flip) {
                    flipped.push((logged.counter, Code::Rejected));
                    continue;
                }
                for op in logged.ops.iter().chain(logged.correction.iter().flatten()) {
                    steps.push((*own, op.clone()));
                }
            }
            if !flipped.is_empty() {
                self.flipped += flipped.len();
                self.next_marker += 1;
                self.markers.push(Marker {
                    id: self.next_marker,
                    writer: row.writer,
                    field: FIELD.to_owned(),
                    flipped,
                });
            }
        }
        let field = &mut self.field;
        let version = field.version;
        let mut fold = Fold::new(
            Content::Text,
            field.router.clone(),
            &field.maps,
            &mut field.store,
        );
        for (own, op) in &steps {
            fold.step(op, &[*own]).map_err(fault)?;
        }
        let folded = fold
            .finish(&field.bound, &mut field.next, version)
            .map_err(fault)?;
        for chunk in folded.chunks {
            for seg in &chunk.text.segs {
                for k in 0..seg.len {
                    self.ever.insert((
                        Run::clone(&seg.run),
                        seg.off + i64::try_from(k).unwrap_or(0),
                    ));
                }
            }
            field.store.chunks.insert(chunk.inc, chunk);
        }
        for map in &folded.maps {
            field.store.chunks.remove(&map.inc);
            field.maps.insert(map.clone());
            self.made.push(map.clone());
        }
        field.rekeys += folded.maps.len();
        field.router = folded.router;
        field.version += 1;
        self.control = Version {
            counter: u64::from(version),
            nonce: u64::from(u32::try_from(self.random.below(1 << 30)).unwrap_or(0)) + 2,
        };
        self.entry = Some(self.control);
        self.value = self.render();
        self.history.push((self.control, self.value.clone()));
        self.folds += 1;
        self.ts += 1;
        self.fold_ts.push(self.ts);
        Ok(())
    }

    /// Marks the rows committed so far ready for the next fold.
    fn ripen(&mut self, lag: bool) {
        if !lag {
            self.ready = self.rows.len();
        }
    }

    /// The writer's first unfolded row.
    fn status(&self, writer: Writer) -> Option<Status> {
        self.rows
            .iter()
            .find(|row| row.writer == writer)
            .and_then(|row| row.records.first())
            .map(|logged| Status {
                counter: logged.counter,
                through: None,
            })
    }

    /// A chunk answer for a device whose control version is `held`.
    fn chunks(&self, held: Option<Version>, writer: Writer) -> Chunks {
        let since = held.filter(|held| {
            held.counter <= self.control.counter
                && (held.counter < self.control.counter || *held == self.control)
        });
        let fresh = since.is_some_and(|held| held != self.control && held.nonce != 0);
        let floor = match since {
            Some(held) if fresh || held == self.control => Some(held.counter),
            _ => None,
        };
        let chunks: Vec<Chunk> = self
            .field
            .router
            .entries()
            .iter()
            .filter(|entry| floor.is_none_or(|floor| u64::from(entry.version) > floor))
            .filter_map(|entry| self.field.store.chunks.get(&entry.inc).cloned())
            .collect();
        let maps: Vec<Map> = self
            .made
            .iter()
            .filter(|map| floor.is_none_or(|floor| u64::from(map.at) > floor))
            .cloned()
            .collect();
        Chunks::Started {
            control: self.control,
            page: self.page(),
            writer,
            own: self.writers.get(&writer),
            members: Vec::new(),
            status: self.status(writer),
            containers: vec![Shape {
                address: Vec::new(),
                router: self.field.router.clone(),
                shelves: None,
            }],
            docs: chunks
                .iter()
                .filter_map(|chunk| Some((chunk.inc, chunk.encode().ok()?)))
                .collect(),
            maps,
        }
    }

    /// The transition a device's subscriptions answer now.
    fn transition(&self, device: &Device) -> Transition {
        let wanted = device.held.wanted();
        let mut transition = Transition {
            ts: self.ts,
            pages: vec![(FIELD.to_owned(), self.page())],
            ..Transition::default()
        };
        for (name, version) in &wanted.chunks {
            transition
                .chunks
                .push((name.clone(), self.chunks(*version, device.held.writer)));
        }
        for (writer, name, _) in &wanted.status {
            transition.status.push((
                *writer,
                name.clone(),
                self.status(*writer),
                Admission::default(),
            ));
        }
        for marker in &self.markers {
            if wanted.markers.contains(&marker.writer) {
                transition.markers.push(marker.clone());
            }
        }
        transition
    }
}

pub(super) struct Device {
    pub(super) held: Held,
    /// The held fields, as the device's store holds them.
    pub(super) fields: Fields,
    offline: bool,
    durable: Durable,
    snapshots: Vec<Vec<u32>>,
    /// The chars this device deleted, by the record that deleted them.
    deleted: FxHashMap<u32, i64>,
    cost: u64,
    pub(super) opens: usize,
    last_wanted: usize,
    /// The `ts` of the last transition delivered: a session never goes back.
    delivered: u64,
}

/// An insert record's chars and the char its insert followed.
type Typed = (Vec<u32>, Option<u32>);

/// What a run's devices authored, by identity.
#[derive(Default)]
pub(super) struct Ledger {
    inserted: FxHashMap<u32, (usize, i64)>,
    deleted: Vec<(u32, usize, i64)>,
    refused: FxHashSet<(usize, i64)>,
    /// Each insert record's chars and the char its insert followed, by device and counter.
    typed: FxHashMap<(usize, i64), Typed>,
    writers: FxHashMap<usize, Vec<Writer>>,
}

#[derive(Default, Debug)]
pub(super) struct Failures {
    pub(super) lost: usize,
    pub(super) duplicated: usize,
    pub(super) resurrected: usize,
    pub(super) order: usize,
    pub(super) keys: usize,
    pub(super) views: usize,
    pub(super) honest: usize,
    pub(super) errors: usize,
    pub(super) claims: usize,
    pub(super) shown: usize,
    pub(super) anchors: usize,
    /// Replaced records in the review's shape whose writer typed in the gap afterwards: the
    /// order check's cases, which no failure counts.
    pub(super) gapped: usize,
}

impl Failures {
    pub(super) const fn any(&self) -> bool {
        self.lost
            + self.duplicated
            + self.resurrected
            + self.order
            + self.keys
            + self.views
            + self.honest
            + self.errors
            + self.claims
            + self.shown
            > 0
    }

    fn add(&mut self, other: &Self) {
        self.lost += other.lost;
        self.duplicated += other.duplicated;
        self.resurrected += other.resurrected;
        self.order += other.order;
        self.keys += other.keys;
        self.views += other.views;
        self.honest += other.honest;
        self.errors += other.errors;
        self.claims += other.claims;
        self.shown += other.shown;
        self.anchors += other.anchors;
        self.gapped += other.gapped;
    }
}

#[derive(Default)]
pub(super) struct Counts {
    calls: u64,
    records: u64,
    runs: u64,
    halved: u64,
    kept: u64,
    fenced: u64,
    crashes: usize,
    rotations: usize,
    refused: usize,
    opens: usize,
}

pub(super) struct World {
    pub(super) deployment: Deployment,
    pub(super) devices: Vec<Device>,
    ledger: Ledger,
    random: Random,
    next_id: u32,
    seed_ids: Vec<u32>,
    config: Config,
    counts: Counts,
    shown: usize,
}

const BOUND: Bound = Bound {
    bytes: 256,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

impl World {
    pub(super) fn new(config: Config, seed: u32) -> Out<Self> {
        let mut text = String::new();
        let mut seed_ids = Vec::new();
        for id in 0..config.seed {
            seed_ids.push(id);
            text.push(id_char(id));
        }
        let deployment = Deployment::new(
            &text,
            config.bound,
            seed.wrapping_mul(7919).wrapping_add(13),
        )?;
        let mut devices = Vec::new();
        let mut ledger = Ledger::default();
        for index in 0..config.devices {
            let field = Field::Text(Box::new(
                Chars::born(&text, &config.bound).map_err(|error| held(&error))?,
            ));
            let mut driver = Held::new(writer(index + 1));
            driver.controls = config.controls;
            driver.hold(FIELD);
            let mut fields = Fields::new();
            fields.insert(FIELD.to_owned(), field);
            let durable = driver.save(&fields).map_err(|error| held(&error))?;
            ledger.writers.insert(index, vec![driver.writer]);
            devices.push(Device {
                held: driver,
                fields,
                offline: false,
                durable,
                snapshots: Vec::new(),
                deleted: FxHashMap::default(),
                cost: 1_660,
                opens: 0,
                last_wanted: 0,
                delivered: 0,
            });
        }
        let mut world = Self {
            deployment,
            devices,
            ledger,
            random: Random::new(seed),
            next_id: config.seed.max(20),
            seed_ids,
            config,
            counts: Counts::default(),
            shown: 0,
        };
        for index in 0..world.devices.len() {
            world.exchange(index)?;
        }
        Ok(world)
    }

    fn device(&mut self, index: usize) -> Out<&mut Device> {
        self.devices
            .get_mut(index)
            .ok_or_else(|| "device".to_owned())
    }

    /// Delivers a transition the deployment answers now, and what it settles.
    fn exchange(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get(index).ok_or("device")?;
        if device.offline {
            return Ok(());
        }
        let transition = self.deployment.transition(device);
        self.deliver(index, transition)
    }

    fn deliver(&mut self, index: usize, transition: Transition) -> Out<()> {
        let device = self.device(index)?;
        if transition.ts < device.delivered {
            return Ok(());
        }
        device.delivered = transition.ts;
        let settled = device
            .held
            .transition(&mut device.fields, transition)
            .map_err(|error| format!("transition: {error}"))?;
        let wanted = device.held.wanted();
        let open = wanted.chunks.len();
        if open > device.last_wanted {
            device.opens += open - device.last_wanted;
        }
        device.last_wanted = open;
        self.settle(index, &settled);
        self.watch(index)
    }

    fn settle(&mut self, index: usize, settled: &[Settled]) {
        for each in settled {
            if let Settled::Refused { counter, .. } = each {
                self.ledger.refused.insert((index, *counter));
                self.counts.refused += 1;
                if let Some(device) = self.devices.get_mut(index) {
                    device.deleted.retain(|_, by| by != counter);
                }
            }
        }
    }

    /// No char a device deleted is shown again on it.
    fn watch(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get(index).ok_or("device")?;
        if device.deleted.is_empty() {
            return Ok(());
        }
        let Some(field) = device.fields.get(FIELD).and_then(Field::chars) else {
            return Ok(());
        };
        let shown = field
            .render()
            .chars()
            .filter(|c| device.deleted.contains_key(&char_id(*c)))
            .count();
        self.shown += shown;
        Ok(())
    }

    fn edit(&mut self, index: usize) -> Out<()> {
        let roll = self.random.next();
        let multi = self.config.multi;
        let shown = self
            .devices
            .get(index)
            .and_then(|device| device.fields.get(FIELD))
            .and_then(Field::chars)
            .map_or_default(|field| usize::try_from(field.view.total().shown).unwrap_or(0));
        if roll < self.config.deletes && shown > 0 {
            let at = self.random.below(shown);
            let len = (if multi { 1 + self.random.below(3) } else { 1 }).min(shown - at);
            self.delete(index, at, len)
        } else {
            let at = self.random.below(shown + 1);
            let len = if multi { 1 + self.random.below(3) } else { 1 };
            self.insert(index, at, len)
        }
    }

    fn commit(&mut self, index: usize, counter: i64) -> Out<()> {
        let device = self.device(index)?;
        let cost = device.cost;
        device.held.author(FIELD, counter, cost);
        if self.config.light {
            return Ok(());
        }
        let device = self.devices.get_mut(index).ok_or("device")?;
        let render = device
            .fields
            .get(FIELD)
            .and_then(Field::chars)
            .map_or_else(String::new, Chars::render);
        device.snapshots.push(ids(&render));
        device.durable = device
            .held
            .save(&device.fields)
            .map_err(|error| held(&error))?;
        Ok(())
    }

    pub(super) fn delete(&mut self, index: usize, at: usize, len: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        let field = device
            .fields
            .get_mut(FIELD)
            .and_then(Field::chars_mut)
            .ok_or("field")?;
        let before = field.render();
        let counter = field
            .delete(
                u64::try_from(at).unwrap_or(0),
                u64::try_from(len).unwrap_or(0),
            )
            .map_err(|error| held(&error))?;
        for c in before.chars().skip(at).take(len) {
            self.ledger.deleted.push((char_id(c), index, counter));
            device.deleted.insert(char_id(c), counter);
        }
        self.commit(index, counter)
    }

    pub(super) fn insert(&mut self, index: usize, at: usize, len: usize) -> Out<()> {
        let first = self.next_id;
        self.next_id += u32::try_from(len).unwrap_or(0);
        let typed: Vec<u32> = (first..self.next_id).collect();
        self.type_ids(index, at, &typed)
    }

    /// `index` types the chars `typed` at `at`.
    fn type_ids(&mut self, index: usize, at: usize, typed: &[u32]) -> Out<()> {
        let text: String = typed.iter().map(|id| id_char(*id)).collect();
        let light = self.config.light;
        let device = self.devices.get_mut(index).ok_or("device")?;
        let field = device
            .fields
            .get_mut(FIELD)
            .and_then(Field::chars_mut)
            .ok_or("field")?;
        let anchor = if light {
            None
        } else {
            at.checked_sub(1)
                .and_then(|left| field.render().chars().nth(left))
                .map(char_id)
        };
        let counter = field
            .insert(u64::try_from(at).unwrap_or(0), &text)
            .map_err(|error| held(&error))?;
        for id in typed {
            self.ledger.inserted.insert(*id, (index, counter));
        }
        self.ledger
            .typed
            .insert((index, counter), (typed.to_vec(), anchor));
        self.commit(index, counter)
    }

    /// The device's process ends and opens what its store made durable.
    fn crash(&mut self, index: usize) -> Out<()> {
        let controls = self.config.controls;
        let device = self.device(index)?;
        device.fields.clear();
        device.held =
            Held::open(&device.durable, &mut device.fields).map_err(|error| held(&error))?;
        device.held.controls = controls;
        device.delivered = 0;
        self.counts.crashes += 1;
        self.exchange(index)
    }

    /// A device with nothing on the wire sends its next call, and takes its answer.
    fn send(&mut self, index: usize) -> Out<()> {
        let crash = self.config.crash;
        let device = self.device(index)?;
        if device.offline || device.held.busy() {
            return Ok(());
        }
        let Some(call) = device
            .held
            .send(&mut device.fields)
            .map_err(|error| format!("send: {error}"))?
        else {
            return Ok(());
        };
        if call.fence {
            device.durable = device
                .held
                .save(&device.fields)
                .map_err(|error| held(&error))?;
        }
        if crash > 0.0 && self.random.next() < crash / 2.0 {
            return self.crash(index);
        }
        let device = self.devices.get(index).ok_or("device")?;
        let cost = device.cost;
        let answer = self
            .deployment
            .push(&call, &|_| cost, &self.config, &mut self.next_id)?;
        if crash > 0.0 && self.random.next() < crash / 2.0 {
            return self.crash(index);
        }
        let device = self.device(index)?;
        let settled = device
            .held
            .answer(&mut device.fields, answer)
            .map_err(|error| format!("answer: {error}"))?;
        self.settle(index, &settled);
        self.watch(index)
    }

    fn rotate(&mut self, index: usize) -> Out<()> {
        let fresh = writer(1000 + self.counts.rotations * 64 + index);
        let device = self.device(index)?;
        if device.offline {
            return Ok(());
        }
        if device
            .held
            .rotate(&mut device.fields, fresh)
            .map_err(|error| format!("rotate: {error}"))?
        {
            device.durable = device
                .held
                .save(&device.fields)
                .map_err(|error| held(&error))?;
            self.ledger.writers.entry(index).or_default().push(fresh);
            self.counts.rotations += 1;
        }
        Ok(())
    }

    fn fold(&mut self) -> Out<()> {
        self.deployment.fold(self.config.flip)?;
        self.deployment.ripen(self.config.lag);
        Ok(())
    }

    fn round(&mut self, round: usize) -> Out<()> {
        let mut snapshots = Vec::new();
        for index in 0..self.devices.len() {
            let toggle = self.random.next();
            let offline = self.config.offline;
            let device = self.device(index)?;
            if device.offline && toggle < 0.2 {
                device.offline = false;
            } else if !device.offline && toggle < offline && !device.held.busy() {
                device.offline = true;
            }
            let edits = 1 + self.random.below(self.config.burst.max(1));
            for _ in 0..edits {
                self.edit(index)?;
            }
            if self.config.delay {
                let device = self.devices.get(index).ok_or("device")?;
                if !device.offline {
                    snapshots.push((index, self.deployment.transition(device)));
                }
            }
        }
        if self.random.next() < self.config.hosted {
            self.deployment.host(&mut self.next_id)?;
        }
        if self.random.next() < self.config.outside {
            self.deployment.write_outside();
        }
        for index in 0..self.devices.len() {
            if self.random.next() < self.config.rotate {
                self.rotate(index)?;
            }
            self.send(index)?;
        }
        if round.is_multiple_of(self.config.fold_every.max(1)) {
            self.fold()?;
        }
        for (index, transition) in snapshots {
            self.deliver(index, transition)?;
        }
        for index in 0..self.devices.len() {
            self.exchange(index)?;
        }
        Ok(())
    }

    /// Every device online; sends, folds and transitions until nothing is unsettled.
    pub(super) fn finish(&mut self) -> Out<()> {
        for device in &mut self.devices {
            device.offline = false;
        }
        for _ in 0..10_000 {
            for index in 0..self.devices.len() {
                self.send(index)?;
            }
            self.deployment.ripen(false);
            self.fold()?;
            for index in 0..self.devices.len() {
                self.exchange(index)?;
                self.exchange(index)?;
            }
            let unsettled = self
                .devices
                .iter()
                .any(|device| device.held.unsettled() > 0);
            if self.deployment.idle() && !unsettled {
                return Ok(());
            }
        }
        Err("finish: the calls did not end".to_owned())
    }

    pub(super) fn play(&mut self) -> Out<()> {
        for round in 0..self.config.rounds {
            self.round(round)?;
        }
        self.finish()
    }

    /// The identity oracle over the run's end.
    #[expect(clippy::too_many_lines, reason = "the oracle, one check after another")]
    pub(super) fn judge(&self) -> Failures {
        let mut failures = Failures {
            honest: self.deployment.honest,
            claims: self.deployment.claims,
            shown: self.shown,
            ..Failures::default()
        };
        let head = self.deployment.field.head().text;
        let final_ids = ids(&head.render());
        let mut position: FxHashMap<u32, usize> = FxHashMap::default();
        for (at, id) in final_ids.iter().enumerate() {
            if position.insert(*id, at).is_some() {
                failures.duplicated += 1;
            }
        }
        let refused =
            |device: usize, counter: i64| self.ledger.refused.contains(&(device, counter));
        let mut deleted: FxHashSet<u32> = self
            .ledger
            .deleted
            .iter()
            .filter(|(_, device, counter)| !refused(*device, *counter))
            .map(|(id, _, _)| *id)
            .collect();
        let mut expected: FxHashSet<u32> = self.seed_ids.iter().copied().collect();
        for (id, (device, counter)) in &self.ledger.inserted {
            if !refused(*device, *counter) {
                expected.insert(*id);
            }
        }
        let mut writer_of: FxHashMap<Writer, usize> = FxHashMap::default();
        for (device, writers) in &self.ledger.writers {
            for writer in writers {
                writer_of.insert(*writer, *device);
            }
        }
        for ((writer, counter), (argument, written)) in &self.deployment.handled.replaced {
            let Some(device) = writer_of.get(writer) else {
                continue;
            };
            if refused(*device, *counter) {
                continue;
            }
            let kept: FxHashSet<u32> = written.iter().copied().collect();
            let given: FxHashSet<u32> = argument.iter().copied().collect();
            for id in argument {
                if !kept.contains(id) {
                    deleted.insert(*id);
                }
            }
            for id in written {
                if !given.contains(id) {
                    expected.insert(*id);
                }
            }
        }
        deleted.extend(self.deployment.handled.hosted_deleted.iter().copied());
        expected.extend(self.deployment.handled.hosted_inserted.iter().copied());
        for id in &expected {
            if !deleted.contains(id) && !position.contains_key(id) {
                failures.lost += 1;
            }
        }
        for id in &final_ids {
            if deleted.contains(id) || !expected.contains(id) {
                failures.resurrected += 1;
            }
        }
        let head_keys: Vec<(Run, i64)> = head
            .segs
            .iter()
            .flat_map(|seg| {
                (0..seg.len).map(move |k| {
                    (
                        Run::clone(&seg.run),
                        seg.off + i64::try_from(k).unwrap_or(0),
                    )
                })
            })
            .collect();
        for device in &self.devices {
            let Some(field) = device.fields.get(FIELD).and_then(Field::chars) else {
                failures.views += 1;
                continue;
            };
            if field.render() != head.render() {
                failures.views += 1;
            }
            let mut keys = Vec::new();
            for piece in field.view.pieces() {
                if piece.hidden > 0 {
                    continue;
                }
                match &piece.cell {
                    Cell::Keyed { run, off } if piece.state != State::Gap => {
                        for k in 0..piece.len {
                            keys.push((Run::clone(run), off + i64::from(k)));
                        }
                    }
                    _ => keys.push((Run::from(Vec::new()), -1)),
                }
            }
            if keys != head_keys {
                failures.keys += 1;
            }
            for snapshot in &device.snapshots {
                let mut last = None;
                for id in snapshot {
                    if let Some(&at) = position.get(id) {
                        if last.is_some_and(|last| at <= last) {
                            failures.order += 1;
                            break;
                        }
                        last = Some(at);
                    }
                }
            }
        }
        for ((writer, counter), (argument, written)) in &self.deployment.handled.replaced {
            let Some(&device) = writer_of.get(writer) else {
                continue;
            };
            if refused(device, *counter) {
                continue;
            }
            let Some((typed, _)) = self.ledger.typed.get(&(device, *counter)) else {
                continue;
            };
            let kept: FxHashSet<u32> = written.iter().copied().collect();
            let given: FxHashSet<u32> = argument.iter().copied().collect();
            let gone: Vec<usize> = argument
                .iter()
                .enumerate()
                .filter(|(_, id)| !kept.contains(id))
                .map(|(at, _)| at)
                .collect();
            let (Some(&first), Some(&last)) = (gone.first(), gone.last()) else {
                continue;
            };
            let tail = argument.get(last + 1 - typed.len().min(last + 1)..=last);
            if typed.is_empty() || last + 1 - first != gone.len() || tail != Some(typed.as_slice())
            {
                continue;
            }
            let fresh: Vec<usize> = written
                .iter()
                .filter(|id| !given.contains(id))
                .filter_map(|id| position.get(id).copied())
                .collect();
            if fresh.is_empty() {
                continue;
            }
            let mut after: FxHashSet<u32> = typed.iter().copied().collect();
            let mut later: Vec<(&i64, &Typed)> = self
                .ledger
                .typed
                .iter()
                .filter(|((each, c), _)| *each == device && c > counter)
                .map(|((_, c), typed)| (c, typed))
                .collect();
            later.sort_by_key(|(c, _)| **c);
            let mut chained = Vec::new();
            for (c, (ids_typed, anchor)) in later {
                if refused(device, *c) {
                    continue;
                }
                if anchor.is_some_and(|anchor| after.contains(&anchor)) {
                    after.extend(ids_typed.iter().copied());
                    chained.extend(ids_typed.iter().filter_map(|id| position.get(id).copied()));
                }
            }
            if chained.is_empty() {
                continue;
            }
            failures.gapped += 1;
            let last_fresh = fresh.iter().max().copied().unwrap_or(0);
            if chained.iter().any(|at| *at < last_fresh) {
                failures.anchors += 1;
            }
        }
        failures
    }
}

#[derive(Clone, Copy)]
struct Named {
    name: &'static str,
    config: Config,
}

fn configs() -> Vec<Named> {
    let base = Config::BASE;
    vec![
        Named {
            name: "stale S: folds a round late, handler mix, refusing 0.03",
            config: base,
        },
        Named {
            name: "Room 0.02, closing 0.10",
            config: Config {
                room: 0.02,
                close: 0.10,
                ..base
            },
        },
        Named {
            name: "Room 0.15, closing 0.10 (kept tails first)",
            config: Config {
                room: 0.15,
                close: 0.10,
                ..base
            },
        },
        Named {
            name: "crash 0.06, Room 0.05, closing 0.05 (resends past receipts)",
            config: Config {
                crash: 0.06,
                room: 0.05,
                close: 0.05,
                ..base
            },
        },
        Named {
            name: "rotation 0.02, Room 0.05, offline 0.10",
            config: Config {
                rotate: 0.02,
                room: 0.05,
                offline: 0.10,
                ..base
            },
        },
        Named {
            name: "outside writes 0.15 (restored, forged, erased), offline 0.10",
            config: Config {
                outside: 0.15,
                offline: 0.10,
                ..base
            },
        },
        Named {
            name: "two corrections and hosted writes 0.3 on a stale S, flips 0.03",
            config: Config {
                hosted: 0.3,
                flip: 0.03,
                devices: 6,
                ..base
            },
        },
    ]
}

/// A control: it switches a config and says whether that config runs under it.
type Switch = Box<dyn Fn(&mut Config) -> bool>;

fn controlled(name: &str) -> Option<Switch> {
    Some(match name {
        "release" => Box::new(|config: &mut Config| {
            config.controls.release_tail = true;
            config.room >= 0.15
        }),
        "tail" => Box::new(|config: &mut Config| {
            config.controls.tail_last = true;
            config.room > 0.0 && config.close > 0.0
        }),
        "unordered" => Box::new(|config: &mut Config| {
            config.controls.unordered = true;
            config.close > 0.0
        }),
        "rotated" => Box::new(|config: &mut Config| {
            config.controls.resend_rotated = true;
            config.rotate > 0.0
        }),
        "pusher" => Box::new(|config: &mut Config| {
            config.pusher = true;
            config.room == 0.0 && config.hosted == 0.0
        }),
        "digest" => Box::new(|config: &mut Config| {
            config.controls.digest = true;
            true
        }),
        "unbound" => Box::new(|config: &mut Config| {
            config.controls.unbound = true;
            config.delay
        }),
        "version" => Box::new(|config: &mut Config| {
            config.controls.by_version = true;
            true
        }),
        "range" => Box::new(|config: &mut Config| {
            config.range = true;
            config.rotate *= 5.0;
            config.rotate > 0.0
        }),
        "anchor" => Box::new(|config: &mut Config| {
            config.anchor = true;
            config.room == 0.0 && config.hosted == 0.0
        }),
        _ => return None,
    })
}

fn line(named: &Named, seeds: u32) -> (serde_json::Value, usize) {
    let mut failed = 0;
    let mut total = Failures::default();
    let mut counts = Counts::default();
    let mut deployment = (
        0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize,
    );
    let mut first_error = None;
    for seed in 0..seeds {
        let played = World::new(named.config, seed + 1).and_then(|mut world| {
            world.play()?;
            Ok(world)
        });
        let world = match played {
            Ok(world) => world,
            Err(error) => {
                failed += 1;
                total.errors += 1;
                first_error.get_or_insert(error);
                continue;
            }
        };
        let failures = world.judge();
        if failures.any() {
            failed += 1;
        }
        total.add(&failures);
        for device in &world.devices {
            let c = device.held.counts;
            counts.calls += c.calls;
            counts.records += c.records;
            counts.runs += c.runs;
            counts.halved += c.halved;
            counts.kept += c.kept;
            counts.fenced += c.fenced;
            counts.opens += device.opens;
        }
        counts.crashes += world.counts.crashes;
        counts.rotations += world.counts.rotations;
        counts.refused += world.counts.refused;
        let d = &world.deployment;
        deployment.0 += d.replaced;
        deployment.1 += d.closed;
        deployment.2 += d.not_run;
        deployment.3 += d.resent;
        deployment.4 += d.flipped;
        deployment.5 += d.folds;
        deployment.6 += d.own_rows;
        deployment.7 += d.checks;
        deployment.8 += d.outside;
        deployment.9 += d.restored;
    }
    let calls = usize::try_from(counts.calls).unwrap_or(0);
    let out = serde_json::json!({
        "driver": "contract",
        "config": named.name,
        "runs": seeds,
        "failed": failed,
        "lost": total.lost,
        "duplicated": total.duplicated,
        "resurrected": total.resurrected,
        "order": total.order,
        "keys": total.keys,
        "views": total.views,
        "honestRefusals": total.honest,
        "claims": total.claims,
        "shownAgain": total.shown,
        "anchorOrder": total.anchors,
        "anchorCases": total.gapped,
        "errors": total.errors,
        "firstError": first_error,
        "calls": counts.calls,
        "records/call": ratio(usize::try_from(counts.records).unwrap_or(0), calls),
        "runs/call": ratio(usize::try_from(counts.runs).unwrap_or(0), calls),
        "fenced": counts.fenced,
        "halvings": counts.halved,
        "keptNotRun": counts.kept,
        "crashes": counts.crashes,
        "rotations": counts.rotations,
        "refused": counts.refused,
        "replaced": deployment.0,
        "closed": deployment.1,
        "notRun": deployment.2,
        "resentFromReceipts": deployment.3,
        "outsideWrites": deployment.8,
        "restoredRefusals": deployment.9,
        "flipped": deployment.4,
        "folds": deployment.5,
        "ownRows/check": ratio(deployment.6, deployment.7),
        "chunkOpens": counts.opens,
    });
    (out, failed)
}

/// The contract configs, 0 failed runs each; or one control, which must fail at least one run
/// in the configs it applies to.
fn contract(seeds: u32, control: Option<&str>) -> Out<()> {
    let mut named = configs();
    if let Some(name) = control {
        let apply =
            controlled(name).ok_or_else(|| format!("chunk driver contract: no control {name}"))?;
        named.retain_mut(|each| apply(&mut each.config));
    }
    let mut failed = 0;
    for each in &named {
        let (out, runs) = line(each, seeds);
        println!("{out}");
        failed += runs;
    }
    match (control, failed) {
        (None, 0) | (Some(_), 1..) => Ok(()),
        (None, _) => Err(format!("chunk driver contract: {failed} failing runs")),
        (Some(control), 0) => Err(format!(
            "chunk driver contract: the control {control} failed nothing"
        )),
    }
}

/// build2.md §1 and build4.md §10: one device drains `n` records authored offline, typed at the
/// end, with no fold at all (`stall`) or a fold every `every` calls. Answers the line, and
/// whether every record was answered with no call closed.
fn drained(n: usize, micros: u64, every: usize, unlined: bool) -> Out<serde_json::Value> {
    let config = Config {
        devices: 1,
        refuse: 0.0,
        handler: Handler::Write,
        light: true,
        controls: Controls {
            unlined,
            ..Config::BASE.controls
        },
        ..Config::BASE
    };
    let mut world = World::new(config, 7)?;
    let device = world.device(0)?;
    device.cost = micros;
    for k in 0..n {
        let at = 20 + k;
        world.insert(0, at, 1)?;
    }
    let mut sends = 0usize;
    let mut gated = 0usize;
    for _ in 0..100_000 {
        let device = world.devices.first().ok_or("device")?;
        if device.held.unsettled() == 0 && world.deployment.idle() {
            break;
        }
        let before = device.held.counts.calls;
        world.send(0)?;
        let device = world.devices.first().ok_or("device")?;
        let sent = device.held.counts.calls > before;
        let waiting = device.held.unsettled() > 0 && !device.held.busy();
        let unsent = waiting && device_unanswered(device);
        if !sent && unsent {
            gated += 1;
        }
        sends += usize::from(sent);
        if every > 0 && sends.is_multiple_of(every) && sent {
            world.deployment.ripen(false);
            world.fold()?;
        }
        if every == 0 && !unsent {
            world.deployment.ripen(false);
            world.fold()?;
        }
        world.exchange(0)?;
    }
    let device = world.devices.first().ok_or("device")?;
    let counts = device.held.counts;
    Ok(serde_json::json!({
        "driver": "drain",
        "records": n,
        "microsARecord": micros,
        "foldEvery": every,
        "unlined": unlined,
        "calls": counts.calls,
        "runs": counts.runs,
        "runs/call": ratio(usize::try_from(counts.runs).unwrap_or(0), usize::try_from(counts.calls).unwrap_or(1)),
        "halvings": counts.halved,
        "closed": world.deployment.closed,
        "sendsGatedOnFold": gated,
        "ownRows": world.deployment.own_rows,
        "mostOwnRows/check": world.deployment.most_own_rows,
        "ownRows/check": ratio(world.deployment.own_rows, world.deployment.checks),
        "unsettled": device.held.unsettled(),
    }))
}

/// Whether the device holds records no call has carried yet.
fn device_unanswered(device: &Device) -> bool {
    device
        .fields
        .get(FIELD)
        .and_then(Field::chars)
        .is_some_and(|field| {
            field
                .records
                .values()
                .any(|record| record.phase != storage::held::Phase::Sent)
        })
}

/// The drain gate: 0 halvings, no send gated on a fold, every record answered, with runs at
/// the user Line and calls at the system Line; `unlined`, the control, must close calls.
fn drain(unlined: bool) -> Out<()> {
    let mut red = Vec::new();
    for (n, micros) in [
        (1_000, 1_660),
        (1_000, 2_980),
        (10_000, 1_660),
        (10_000, 2_980),
    ] {
        for every in [0, 1] {
            let line = drained(n, micros, every, unlined)?;
            println!("{line}");
            let at = |key: &str| {
                line.get(key)
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(u64::MAX)
            };
            if at("halvings") != 0 || at("closed") != 0 {
                red.push(format!("{n} at {micros} µs, fold every {every}: halved"));
            }
            if at("sendsGatedOnFold") != 0 || at("unsettled") != 0 {
                red.push(format!(
                    "{n} at {micros} µs, fold every {every}: a send waited or a record stayed"
                ));
            }
        }
    }
    match (unlined, red.is_empty()) {
        (false, true) | (true, false) => Ok(()),
        (false, false) => Err(format!("chunk driver drain: {}", red.join("; "))),
        (true, true) => Err("chunk driver drain: the unlined control halved nothing".to_owned()),
    }
}

/// §4.4's scripted case (wmint2-review.md, `intent`): S = "L s R" with `s` a flagged seed char,
/// the writer types a flagged `x` after `s`, the handler swaps "s x" for one fresh flagged `f`,
/// and before the correction reaches it the writer types `y` after `x`. A serial plain Convex run
/// reads "L f y R". Answers how many cases put `y` first.
fn intent(anchor: bool) -> Out<(usize, usize)> {
    let mut wrong = 0;
    let mut cases = 0;
    for s in (6..19u32).step_by(6) {
        for seed in 1..=40 {
            let config = Config {
                devices: 1,
                refuse: 0.0,
                delay: false,
                anchor,
                ..Config::BASE
            };
            let mut world = World::new(config, seed)?;
            let at = usize::try_from(s).unwrap_or(0) + 1;
            world.next_id += seed * 6;
            let x = world.next_id.next_multiple_of(6);
            world.next_id = x + 1;
            world.type_ids(0, at, &[x])?;
            world.send(0)?;
            let y = world.next_id;
            world.next_id += 1;
            world.type_ids(0, at + 1, &[y])?;
            world.send(0)?;
            world.finish()?;
            let head = ids(&world.deployment.render());
            let f = head.iter().position(|id| flagged(*id) && *id > x);
            let y = head.iter().position(|id| *id == y);
            cases += 1;
            match (f, y) {
                (Some(f), Some(y)) if f < y => {}
                _ => wrong += 1,
            }
        }
    }
    Ok((wrong, cases))
}

/// §4.4's order, red under the deleted-char anchor.
fn order(anchor: bool) -> Out<()> {
    let (wrong, cases) = intent(anchor)?;
    println!(
        "{}",
        serde_json::json!({"driver": "intent", "anchor": if anchor { "deleted" } else { "kept" }, "cases": cases, "yBeforeF": wrong})
    );
    match (anchor, wrong) {
        (false, 0) | (true, 1..) => Ok(()),
        (false, _) => Err(format!(
            "chunk driver order: y before f in {wrong} of {cases}"
        )),
        (true, 0) => {
            Err("chunk driver order: the deleted-anchor control put y first nowhere".to_owned())
        }
    }
}

/// build4 §1's three interleavings on one field "ax", each with the chunk answer landing before
/// the device's delete (`early`) or between its local commit and its send: the device deletes
/// the x it shows once the page delivered the fold. Answers the final value by identity and as it
/// reads, and whether the view the device deleted from was the folded head: a device whose own
/// pending record holds its chunks open is fed at its first exchange, whichever order was asked.
fn interleaving(case: usize, early: bool, digest: bool) -> Out<(Vec<u32>, Vec<u32>, bool)> {
    let config = Config {
        devices: 3,
        refuse: 0.0,
        delay: false,
        handler: Handler::Write,
        seed: 2,
        controls: Controls {
            digest,
            ..Config::BASE.controls
        },
        ..Config::BASE
    };
    let mut world = World::new(config, 11)?;
    let look = |world: &mut World, index: usize, at: usize| -> Out<()> {
        let id = world.next_id;
        world.next_id += 1;
        world.deployment.looks.insert(id, 1);
        world.type_ids(index, at, &[id])
    };
    let fold = |world: &mut World| -> Out<()> {
        world.deployment.ripen(false);
        world.fold()
    };
    match case {
        0 => {
            world.delete(1, 1, 1)?;
            look(&mut world, 2, 2)?;
            world.send(1)?;
            world.send(2)?;
            fold(&mut world)?;
        }
        1 => {
            world.delete(1, 1, 1)?;
            world.send(1)?;
            fold(&mut world)?;
            world.exchange(1)?;
            world.exchange(1)?;
            look(&mut world, 1, 1)?;
            world.send(1)?;
            fold(&mut world)?;
        }
        _ => {
            look(&mut world, 0, 2)?;
            world.delete(1, 1, 1)?;
            world.send(0)?;
            world.send(1)?;
            fold(&mut world)?;
        }
    }
    world.exchange(0)?;
    if early {
        world.exchange(0)?;
        world.exchange(0)?;
    }
    let shown = world
        .devices
        .first()
        .and_then(|device| device.fields.get(FIELD))
        .and_then(Field::chars)
        .map(|field| ids(&field.render()));
    let fed = shown == Some(ids(&world.deployment.render()));
    world.delete(0, 1, 1)?;
    if !early {
        world.exchange(0)?;
        world.exchange(0)?;
    }
    world.send(0)?;
    world.finish()?;
    let head = ids(&world.deployment.render());
    let read = head.iter().map(|id| world.deployment.reads(*id)).collect();
    Ok((head, read, fed))
}

/// The stale-key gate: 0 stale-key deletes under the version, red under the digest. Fed before
/// the delete, the device deletes the x the page delivered, so the value must read "a"; fed after
/// its commit, it deleted the x it was handed, so by wbase.md's ground truth (a scalar is meant
/// gone only if a typist deleted it from a value it was handed) that x must be gone and the x it
/// was never handed kept. A case asked late is judged by the view the device deleted from: the own
/// row's device is fed before its delete in both orders.
fn stale(digest: bool) -> Out<()> {
    let names = ["third party", "undo across folds", "own row"];
    let mut stale = 0;
    let mut late = 0;
    let mut cases = Vec::new();
    for (case, name) in names.iter().enumerate() {
        for early in [true, false] {
            let (head, read, fed) = interleaving(case, early, digest)?;
            let fed = early || fed;
            let bad = if fed {
                read != [0]
            } else {
                head.len() != 2 || head.first() != Some(&0) || head.contains(&1)
            };
            if fed {
                stale += usize::from(bad);
            } else {
                late += usize::from(bad);
            }
            let order = |before: bool| {
                if before {
                    "before the delete"
                } else {
                    "between commit and send"
                }
            };
            cases.push(serde_json::json!({"case": name, "asked": order(early), "feed": order(fed), "value": head, "reads": read, "staleKeyDelete": bad}));
        }
    }
    println!(
        "{}",
        serde_json::json!({"driver": "stale", "signal": if digest { "digest" } else { "version" }, "cases": cases, "staleKeyDeletes": stale, "afterCommit": late})
    );
    match (digest, stale + late) {
        (false, 0) | (true, 1..) => Ok(()),
        (false, _) => Err(format!(
            "chunk driver stale: {stale} stale-key deletes, {late} after the commit"
        )),
        (true, 0) => Err("chunk driver stale: the digest control deleted nothing stale".to_owned()),
    }
}

/// A fold that folds one of a call's records and flips the next, both reaching the device
/// between two of its transitions: the folded record leaves by its status, the flipped one by
/// its marker, in the one transition, and the view is the head.
fn flip() -> Out<()> {
    let config = Config {
        devices: 2,
        refuse: 0.0,
        delay: false,
        handler: Handler::Write,
        ..Config::BASE
    };
    let mut world = World::new(config, 5)?;
    world.insert(0, 3, 2)?;
    world.insert(0, 8, 1)?;
    world.delete(0, 12, 2)?;
    let flipped = world
        .devices
        .first()
        .and_then(|device| device.fields.get(FIELD))
        .and_then(Field::chars)
        .and_then(|field| field.records.keys().nth(1).copied())
        .ok_or("flip: a second record")?;
    let writer = world.devices.first().ok_or("device")?.held.writer;
    world.deployment.flip_next.insert((writer, flipped));
    world.send(0)?;
    world.deployment.ripen(false);
    world.fold()?;
    let before = world.counts.refused;
    world.exchange(0)?;
    let refused = world.counts.refused - before;
    world.exchange(0)?;
    let device = world.devices.first().ok_or("device")?;
    let pending = device.held.unsettled();
    world.finish()?;
    let failures = world.judge();
    println!(
        "{}",
        serde_json::json!({"driver": "flip", "refusedInTheTransition": refused, "pendingAfter": pending, "failed": failures.any()})
    );
    if refused != 1 || pending != 0 || failures.any() {
        return Err(format!(
            "chunk driver flip: refused {refused}, pending {pending}, {failures:?}"
        ));
    }
    Ok(())
}

/// A device's call is lost on the wire, another device's write folds, and the device's store
/// reopens as the product's does (its held state resumed from the records its store keeps, every
/// kept row through its bytes) before its push lane takes the record again: it goes with the pair
/// its row was minted with (docs/spec/sync/push.yaml, Lost). `kept` false resumes with no pair, as a store
/// that does not keep it. Answers the pair minted, the pair resent, and the restored refusals
/// the resend met.
fn resent(kept: bool) -> Out<(Pair, Pair, usize)> {
    let config = Config {
        devices: 2,
        refuse: 0.0,
        delay: false,
        handler: Handler::Write,
        ..Config::BASE
    };
    let mut world = World::new(config, 7)?;
    world.insert(0, 2, 2)?;
    world.send(0)?;
    world.fold()?;
    world.exchange(0)?;
    world.insert(0, 4, 1)?;
    let device = world.device(0)?;
    let lost = device
        .held
        .send(&mut device.fields)
        .map_err(|error| format!("send: {error}"))?
        .ok_or("resent: a call")?;
    let minted = lost
        .pairs
        .first()
        .map(|(_, pair)| *pair)
        .ok_or("resent: a pair")?;
    world.insert(1, 1, 1)?;
    world.send(1)?;
    world.fold()?;
    let device = world.device(0)?;
    let writer = device.held.writer;
    let mut resumed = Vec::new();
    for (name, held_field) in &mut device.fields {
        let field = held_field.chars_mut().ok_or("a held text")?;
        let mut saved = field.save().map_err(|error| held(&error))?;
        for record in &mut saved.records {
            *record = Kept::decode(&record.encode().map_err(|error| held(&error))?)
                .map_err(|refusal| refusal.to_string())?;
            if !kept {
                record.pair = Pair::default();
            }
        }
        *field = Chars::open(&saved).map_err(|error| held(&error))?;
        for record in field.records.values() {
            if record.phase != Phase::Local {
                resumed.push(Resumed {
                    name: name.clone(),
                    counter: record.counter,
                    writer: record.writer,
                    answered: false,
                });
            }
        }
    }
    device.held = Held::resume(writer, &resumed);
    device.held.hold(FIELD);
    device.delivered = 0;
    world.exchange(0)?;
    let device = world.device(0)?;
    let (_, counter, _) = lost.records.first().ok_or("resent: a record")?;
    let (_, resent, _, fence) = device
        .held
        .minted(&mut device.fields, FIELD, *counter, &mut None)
        .map_err(|error| format!("minted: {error}"))?;
    let call = device
        .held
        .fly(&mut device.fields, &[(FIELD.to_owned(), *counter)], fence)
        .map_err(|error| format!("fly: {error}"))?;
    let cost = device.cost;
    let before = world.deployment.restored;
    let answer = world
        .deployment
        .push(&call, &|_| cost, &world.config, &mut world.next_id)?;
    let refused = world.deployment.restored - before;
    let device = world.device(0)?;
    let settled = device
        .held
        .answer(&mut device.fields, answer)
        .map_err(|error| format!("answer: {error}"))?;
    world.settle(0, &settled);
    Ok((minted, resent, refused))
}

/// The resend gate: a lost call goes again after a reopen with its rows' pairs, against a store
/// that keeps none.
fn resend() -> Out<()> {
    let shown = |pair: Pair| {
        let one = |version: Option<Version>| {
            version.map_or_else(|| "none".to_owned(), |version| version.counter.to_string())
        };
        format!("{}/{}", one(pair.control), one(pair.row))
    };
    let (unkept, dropped, unkept_refused) = resent(false)?;
    let (minted, again, refused) = resent(true)?;
    println!(
        "{}",
        serde_json::json!({"driver": "resend", "minted": shown(minted), "resent": shown(again), "restoredRefusals": refused, "unkeptMinted": shown(unkept), "unkeptResent": shown(dropped), "unkeptRestoredRefusals": unkept_refused})
    );
    if minted != again {
        return Err(format!(
            "chunk driver resend: minted with {}, resent with {}",
            shown(minted),
            shown(again)
        ));
    }
    Ok(())
}

/// What one job run left: device 0's view as the job left it, once its push settled, and at the
/// end, beside the head at the end.
struct Jobbed {
    /// Whether the field's dictionary had indexed device 0's writer when the job ran, and once it
    /// ended.
    indexed: (bool, bool),
    ran: String,
    settled: String,
    ended: String,
    head: String,
}

/// docs/spec/mutations/scheduler.yaml, Unreplicated: device 0, offline before the field's
/// dictionary indexed its writer, types a char `x` (a pending record) at the end of the seed, then
/// runs a job itself, folded into its head: an append `e`, or `deletes` a delete of `x`. Its store
/// reopens as the product's does (chunks through `Chunk::store` and `Chunk::stored`, records
/// through their bytes), then it replicates; once its push settled, device 1 runs the job's write
/// as the deployment's own run of it, and every device drains.
fn jobbed(deletes: bool) -> Out<Jobbed> {
    let config = Config {
        devices: 2,
        refuse: 0.0,
        delay: false,
        handler: Handler::Write,
        seed: 3,
        light: true,
        ..Config::BASE
    };
    let mut world = World::new(config, 7)?;
    world.device(0)?.offline = true;
    world.insert(0, 3, 1)?;
    let job = world.next_id;
    world.next_id += 1;
    let device = world.device(0)?;
    let field = device
        .fields
        .get_mut(FIELD)
        .and_then(Field::chars_mut)
        .ok_or("field")?;
    let counter = if deletes {
        field.delete(3, 1)
    } else {
        field.insert(4, &id_char(job).to_string())
    }
    .map_err(|error| held(&error))?;
    field.fold(counter).map_err(|error| held(&error))?;
    let indexed = field.own.is_some();
    let ran = field.render();
    let mut durable = device
        .held
        .save(&device.fields)
        .map_err(|error| held(&error))?;
    for kept in durable.fields.values_mut() {
        for chunk in &mut kept.saved.chunks {
            *chunk = Chunk::stored(&chunk.store().map_err(|error| held(&error))?, chunk.inc)
                .map_err(|refusal| refusal.to_string())?;
        }
        for record in &mut kept.saved.records {
            *record = Kept::decode(&record.encode().map_err(|error| held(&error))?)
                .map_err(|refusal| refusal.to_string())?;
        }
    }
    device.fields.clear();
    device.held = Held::open(&durable, &mut device.fields).map_err(|error| held(&error))?;
    device.delivered = 0;
    device.offline = false;
    world.finish()?;
    let shown = |world: &World, index: usize| {
        world
            .devices
            .get(index)
            .and_then(|device| device.fields.get(FIELD))
            .and_then(Field::chars)
            .map_or_else(String::new, Chars::render)
    };
    let settled = shown(&world, 0);
    if deletes {
        world.delete(1, 3, 1)?;
    } else {
        world.type_ids(1, 4, &[job])?;
    }
    world.finish()?;
    let known = world
        .devices
        .first()
        .and_then(|device| device.fields.get(FIELD))
        .and_then(Field::chars)
        .is_some_and(|field| field.own.is_some());
    Ok(Jobbed {
        indexed: (indexed, known),
        ran,
        settled,
        ended: shown(&world, 0),
        head: world.deployment.render(),
    })
}

/// The job gate: a job a device ran while it did not replicate leaves its view the head's once
/// the deployment ran it and nothing is pending, and a pending char the job deleted shows the
/// same before and after its push settles. An appended char the device shows before the
/// deployment ran the job is its offline truth, and its view once the push settled is reported.
fn job() -> Out<()> {
    let mut red = Vec::new();
    for deletes in [false, true] {
        let ran = jobbed(deletes)?;
        let case = if deletes { "delete" } else { "append" };
        let ids = |text: &str| {
            ids(text)
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(".")
        };
        println!(
            "{}",
            serde_json::json!({"driver": "job", "case": case, "indexedAtJob": ran.indexed.0, "indexedAtEnd": ran.indexed.1, "ran": ids(&ran.ran), "settled": ids(&ran.settled), "ended": ids(&ran.ended), "head": ids(&ran.head)})
        );
        if ran.ended != ran.head {
            red.push(format!("{case}: the device ends apart from the head"));
        }
        if deletes && ran.ran != ran.settled {
            red.push(format!(
                "{case}: the device's view swapped as its push settled"
            ));
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk driver job: {}", red.join("; ")))
    }
}

/// What one job's fold costs a field of `n` chars, its seed's one incarnation or, `paged`, a head
/// of incarnations of `PAGE` chars each as the deployment's fold pages one: an append and a delete
/// of a head char at its middle, each folded (docs/spec/mutations/scheduler.yaml, Unreplicated),
/// then the flush that writes them.
fn folded(n: u32, paged: bool) -> Out<serde_json::Value> {
    const PAGE: u32 = 64;
    let text: String = (0..n).map(id_char).collect();
    let mut field = if paged {
        let mut entries = Vec::new();
        let mut chunks = Vec::new();
        for (at, first) in (0..n).step_by(PAGE as usize).enumerate() {
            let inc = u32::try_from(at).map_err(|_| "fold: incarnation")? + 1;
            let chars = PAGE.min(n - first);
            let run: Run = std::rc::Rc::from([sequence::chunk::key::El::Inc(inc)].as_slice());
            let page: String = (first..first + chars).map(id_char).collect();
            chunks.push(Chunk::new(
                inc,
                Text::new(vec![sequence::chunk::text::Seg::new(run, 0, page)]),
            ));
            entries.push(sequence::chunk::router::Entry {
                inc,
                version: 0,
                chars,
            });
        }
        Chars::install(
            sequence::chunk::router::Router::new(entries),
            &chunks,
            sequence::chunk::map::Maps::default(),
        )
    } else {
        Chars::seed(&text)
    }
    .map_err(|error| held(&error))?;
    field.flush().map_err(|error| held(&error))?;
    let before = field.work;
    let middle = u64::from(n / 2);
    let appended = field
        .insert(middle, &id_char(n).to_string())
        .map_err(|error| held(&error))?;
    field.fold(appended).map_err(|error| held(&error))?;
    let deleted = field.delete(middle + 1, 1).map_err(|error| held(&error))?;
    field.fold(deleted).map_err(|error| held(&error))?;
    let flush = field.flush().map_err(|error| held(&error))?;
    let chunks: Vec<usize> = flush
        .docs
        .iter()
        .filter(|(_, doc, _, _)| matches!(doc, Doc::Chunk))
        .filter_map(|(_, _, _, bytes)| bytes.as_ref().map(Vec::len))
        .collect();
    Ok(serde_json::json!({
        "chars": n,
        "placed": field.work.placed - before.placed,
        "hidden": field.work.hidden - before.hidden,
        "removed": field.work.removed - before.removed,
        "dead": field.dead.len(),
        "retained": field.retained.len(),
        "records": field.records.len(),
        "chunks": chunks.len(),
        "chunkBytes": chunks.iter().sum::<usize>(),
        "flushedRecords": flush.records.len(),
        "shown": field.view.total().shown,
    }))
}

/// The fold's cost row: one job's fold at `n` and `10n` seed chars (Principle 7).
fn fold(n: u32) -> Out<()> {
    for paged in [false, true] {
        let few = folded(n, paged)?;
        let many = folded(10 * n, paged)?;
        println!(
            "{}",
            serde_json::json!({"driver": "fold", "paged": paged, "n": few, "10n": many})
        );
    }
    Ok(())
}

/// One keystroke of drain-text's typist at `cursor`: it jumps with probability 1/20 and
/// backspaces with probability 1/10, else types one char.
fn keystroke(world: &mut World, index: usize, cursor: &mut usize) -> Out<()> {
    let shown = world
        .devices
        .get(index)
        .and_then(|device| device.fields.get(FIELD))
        .and_then(Field::chars)
        .map_or_default(|field| usize::try_from(field.view.total().shown).unwrap_or(0));
    if world.random.next() < 0.05 {
        *cursor = world.random.below(shown + 1);
    }
    *cursor = (*cursor).min(shown);
    if world.random.next() < 0.1 && *cursor > 0 {
        *cursor -= 1;
        return world.delete(index, *cursor, 1);
    }
    world.insert(index, *cursor, 1)?;
    *cursor += 1;
    Ok(())
}

/// The ids of the returning device's seed: a char it deletes there deletes the deployment's char
/// under that key, as a plain mutation's positional delete takes what the row holds there.
const UNSEEN: u32 = 1_000_000;

/// drain-text's returning device: it goes offline holding the field unstarted at its seed, the
/// row is then written plainly, so the fold that starts the field seeds it from another value
/// under the same keys, and both devices type `n` keystrokes (device 0 online, sent and folded as
/// it types) before device 1 comes back and drains. Answers the identity oracle's failures and
/// the first index where device 1's view parts from the head.
fn reopened(n: usize, seed: u32) -> Out<(Failures, Option<usize>)> {
    let config = Config {
        devices: 2,
        refuse: 0.0,
        delay: false,
        handler: Handler::Write,
        seed: 200,
        light: true,
        bound: Bound {
            bytes: usize::MAX,
            chars: 128,
            runs: Bound::RUNS,
        },
        ..Config::BASE
    };
    let mut world = World::new(config, seed)?;
    let unseen: String = (0..config.seed).map(|id| id_char(id + UNSEEN)).collect();
    let returning = Held::new(writer(2));
    let device = world.device(1)?;
    device.held = returning;
    device.held.hold(FIELD);
    device.fields.insert(
        FIELD.to_owned(),
        Field::Text(Box::new(
            Chars::born(&unseen, &config.bound).map_err(|error| held(&error))?,
        )),
    );
    device.offline = true;
    device.delivered = 0;
    device.cost = 29_000;
    let mut cursors = [0usize, 0usize];
    for k in 0..n {
        keystroke(&mut world, 0, &mut cursors[0])?;
        keystroke(&mut world, 1, &mut cursors[1])?;
        world.send(0)?;
        if k % 2 == 1 {
            world.deployment.ripen(false);
            world.fold()?;
        }
        world.exchange(0)?;
    }
    world.device(1)?.offline = false;
    world.finish()?;
    for (id, _, _) in &mut world.ledger.deleted {
        if *id >= UNSEEN {
            *id -= UNSEEN;
        }
    }
    let head = world.deployment.render();
    let parted = world
        .devices
        .get(1)
        .and_then(|device| device.fields.get(FIELD))
        .and_then(Field::chars)
        .and_then(|field| {
            field
                .render()
                .chars()
                .zip(head.chars())
                .position(|(a, b)| a != b)
        });
    Ok((world.judge(), parted))
}

/// docs/spec/fields/merge.yaml, Born: a value's first state cut under the production bound by the
/// device (`Chars::born`) and by the deployment's first state (`Container::new`) stands in the same
/// incarnations of the same chars. Three values past the bound: plain chars, non-BMP chars (four
/// bytes each) and a mix of both. Answers the cuts matched of the values.
fn born() -> Out<()> {
    let plain: String = (0..3000).map(id_char).collect();
    let emoji: String = (0..1500)
        .map(|k| char::from_u32(0x1_F600 + k % 80).unwrap_or('?'))
        .collect();
    let mixed: String = (0..3000)
        .map(|k| if k % 3 == 0 { '\u{1F680}' } else { id_char(k) })
        .collect();
    let mut matched = 0;
    for (name, value) in [("plain", plain), ("emoji", emoji), ("mixed", mixed)] {
        let deployment = Container::new(&value, storage::held::BOUND, Control::None)?;
        let device = Chars::born(&value, &storage::held::BOUND).map_err(|error| held(&error))?;
        let cut = |router: &sequence::chunk::router::Router| -> Vec<(u32, u32)> {
            router
                .entries()
                .iter()
                .map(|entry| (entry.inc, entry.chars))
                .collect()
        };
        let theirs = cut(&deployment.router);
        let ours = cut(&device.view.router);
        let same = theirs == ours && theirs.len() > 1 && device.render() == value;
        matched += usize::from(same);
        println!(
            "{}",
            serde_json::json!({"driver": "born", "value": name, "chars": value.chars().count(), "bytes": value.len(), "deploymentChunks": theirs.len(), "deviceChunks": ours.len(), "same": same})
        );
    }
    println!(
        "{}",
        serde_json::json!({"driver": "born", "matched": matched, "of": 3})
    );
    if matched == 3 {
        Ok(())
    } else {
        Err(format!("chunk driver born: {matched} of 3 cuts matched"))
    }
}

/// The reopen gate: every seed's returning device shows the head, its keys the head's, nothing
/// lost or resurrected.
fn reopen(seeds: u32) -> Out<()> {
    let mut red = Vec::new();
    for n in [100, 1_000] {
        let mut failed = 0;
        let mut parted = Vec::new();
        let mut total = Failures::default();
        for seed in 1..=seeds {
            let (failures, at) = reopened(n, seed)?;
            if failures.any() {
                failed += 1;
                parted.push(serde_json::json!({"seed": seed, "partedAt": at}));
            }
            total.add(&failures);
        }
        println!(
            "{}",
            serde_json::json!({"driver": "reopen", "keystrokes": n, "runs": seeds, "failed": failed, "lost": total.lost, "duplicated": total.duplicated, "resurrected": total.resurrected, "views": total.views, "keys": total.keys, "honestRefusals": total.honest, "parted": parted})
        );
        if failed > 0 {
            red.push(format!("{n} keystrokes: {failed} of {seeds} runs"));
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk driver reopen: {}", red.join("; ")))
    }
}

/// `chunk driver <case>`: the contract over its seeds and a control, or one scripted case.
pub(super) fn run(arguments: &[String]) -> Out<()> {
    let control = |name: &str| arguments.get(1).is_some_and(|given| given == name);
    match arguments {
        [case, seeds, rest @ ..] if case == "contract" => {
            let seeds = seeds
                .parse()
                .map_err(|_| "chunk driver contract: seeds".to_owned())?;
            contract(seeds, rest.first().map(String::as_str))
        }
        [case, ..] if case == "stale" => stale(control("digest")),
        [case] if case == "flip" => flip(),
        [case] if case == "resend" => resend(),
        [case] if case == "job" => job(),
        [case, n] if case == "fold" => fold(n.parse().map_err(|_| "chunk driver fold: n".to_owned())?),
        [case, ..] if case == "order" => order(control("anchor")),
        [case, ..] if case == "drain" => drain(control("unlined")),
        [case] if case == "born" => born(),
        [case, seeds] if case == "reopen" => reopen(
            seeds
                .parse()
                .map_err(|_| "chunk driver reopen: seeds".to_owned())?,
        ),
        _ => Err("usage: chunk driver contract <seeds> [control] | stale [digest] | flip | resend | job | fold <n> | order [anchor] | drain [unlined] | reopen <seeds> | born | kernel [open|once]".to_owned()),
    }
}

/// A text record's root ops: its rows are one, at the root.
fn root(rows: &[Edited]) -> Out<Vec<Op>> {
    match rows {
        [only] if only.address.is_empty() => Ok(only.ops.clone()),
        _ => Err("a text record's rows are its root's".to_owned()),
    }
}
