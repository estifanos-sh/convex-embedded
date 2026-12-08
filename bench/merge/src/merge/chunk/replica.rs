//! Lane 7's contract gate (arch/writers build5.md §5): devices holding `storage::held` fields
//! against a deployment folding their calls into a router of chunks, every run through the
//! identity oracle (wmint2.md): no char lost, duplicated or resurrected, every view a subsequence
//! of the final order, every device's keys the head's, no insert on a held key, no honest
//! refusal. Every inserted char is a unique scalar, so the oracle reads identities.

use std::collections::HashSet;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::ChosenSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Content, Fold};
use sequence::chunk::key::{Author, Run, Who, author, resolve};
use sequence::chunk::map::Map;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::Router;
use sequence::chunk::writers::Writers;
use storage::held::{Chars, Saved, State};

use super::world::{Container, Out, Random, TIE, char_id, fault, id_char, writer};

pub(super) fn held(error: &storage::StorageError) -> String {
    error.to_string()
}

/// One fold's answer as every device applies it: each record's writer index and ops, the maps
/// its re-keys made, the router after it.
#[derive(Clone)]
pub(super) struct Folded {
    pub(super) records: Vec<(u32, Writer, i64, Vec<Op>)>,
    pub(super) made: Vec<Map>,
    pub(super) router: Router,
    /// The chunks the fold wrote, as its answer carries them.
    pub(super) chunks: Vec<Chunk>,
}

/// The deployment: a container folding rows in commit order, the check (C11: an insert's keys
/// are its pusher's and none the head ever held), and every key it ever placed.
pub(super) struct Deployment {
    pub(super) field: Container,
    pub(super) writers: Writers,
    queued: Vec<(Writer, i64, Vec<Op>)>,
    /// With `lag`, the rows the next fold takes: those queued before the last fold.
    ready: Vec<(Writer, i64, Vec<Op>)>,
    pub(super) lag: bool,
    ever: FxHashSet<(Run, i64)>,
    pub(super) honest: usize,
    pub(super) folds: usize,
    pub(super) largest_row: usize,
    /// Every fold's answer, in order: a device applies those past the last it landed.
    pub(super) log: Vec<Folded>,
    /// Each record's receipt by writer and counter: its logged row, or none when refused.
    receipts: FxHashMap<(Writer, i64), Option<Vec<Op>>>,
    /// Resends whose rows did not name the cells their receipt holds (admission.yaml, Claim).
    pub(super) claims: usize,
    /// Resends answered from a receipt, and those whose bytes differ from it but name its cells
    /// under the maps made since: a re-key between the send and the crash.
    pub(super) resent: usize,
    pub(super) translated: usize,
}

impl Deployment {
    pub(super) fn new(seed: &str, bound: Bound) -> Out<Self> {
        let field = Container::new(seed, bound)?;
        let mut ever = FxHashSet::default();
        for seg in &field.text().segs {
            for k in 0..seg.len {
                ever.insert((
                    Run::clone(&seg.run),
                    seg.off + i64::try_from(k).unwrap_or(0),
                ));
            }
        }
        Ok(Self {
            field,
            writers: Writers::default(),
            queued: Vec::new(),
            ready: Vec::new(),
            lag: false,
            ever,
            honest: 0,
            folds: 0,
            largest_row: 0,
            log: Vec::new(),
            receipts: FxHashMap::default(),
            claims: 0,
            resent: 0,
            translated: 0,
        })
    }

    /// The check: a record whose insert names a key the head ever held, or a run not its
    /// pusher's, is refused; an honest record never is.
    pub(super) fn check(&mut self, pusher: Writer, ops: &[Op]) -> Out<bool> {
        let own = self.writers.get(&pusher);
        let bytes = Row { ops: ops.to_vec() }
            .encode(Row::OWN, Some(pusher.tie()))
            .map_err(fault)?
            .len();
        self.largest_row = self.largest_row.max(bytes);
        for op in ops {
            let Op::Insert { spans, .. } = op else {
                continue;
            };
            for span in spans {
                let run = match own {
                    Some(own) => resolve(&span.run, &[own]).map_err(fault)?,
                    None => Run::clone(&span.run),
                };
                let mine = author(&run).is_some_and(|author| match (author.who(), own) {
                    (Who::Named(_), _) => author == Author::device(Who::OWN),
                    (Who::Index(index), Some(own)) => {
                        author == Author::device(Who::Index(own)) && index == own
                    }
                    (Who::Index(_), None) => false,
                });
                let held = (0..span.len).any(|k| {
                    self.ever
                        .contains(&(Run::clone(&run), span.off + i64::try_from(k).unwrap_or(0)))
                });
                if !mine || held {
                    self.honest += 1;
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub(super) fn queue(&mut self, pusher: Writer, counter: i64, ops: Vec<Op>) {
        self.queued.push((pusher, counter, ops));
    }

    /// A record pushed: answered from its receipt when it has one (a resend must name the cells
    /// the receipt holds), else checked and logged or refused. Answers whether it stands.
    pub(super) fn receive(
        &mut self,
        pusher: Writer,
        counter: i64,
        ops: Vec<Op>,
        refuse: bool,
    ) -> Out<bool> {
        if let Some(receipt) = self.receipts.get(&(pusher, counter)) {
            let Some(logged) = receipt.clone() else {
                return Ok(false);
            };
            self.resent += 1;
            if self.cells(pusher, &logged)? != self.cells(pusher, &ops)? {
                self.claims += 1;
            } else if logged != ops {
                self.translated += 1;
            }
            return Ok(true);
        }
        let stands = !refuse && self.check(pusher, &ops)?;
        self.receipts
            .insert((pusher, counter), stands.then(|| ops.clone()));
        if stands {
            self.queue(pusher, counter, ops);
        }
        Ok(stands)
    }

    /// A row's cells in the keys that stand now: its deleted keys in order, then its inserted
    /// keys with their chars.
    fn cells(&self, pusher: Writer, ops: &[Op]) -> Out<Vec<(bool, Run, i64)>> {
        let own = self.writers.get(&pusher);
        let mut read = ChosenSet::default();
        let mut out = Vec::new();
        for op in ops {
            let insert = matches!(op, Op::Insert { .. });
            for span in op.spans() {
                let span = sequence::chunk::text::Span {
                    run: match own {
                        Some(own) => resolve(&span.run, &[own]).map_err(fault)?,
                        None => Run::clone(&span.run),
                    },
                    off: span.off,
                    len: span.len,
                };
                for piece in self
                    .field
                    .maps
                    .current(&span, u32::MAX, &mut read)
                    .map_err(fault)?
                {
                    for k in 0..piece.len {
                        out.push((
                            insert,
                            Run::clone(&piece.run),
                            piece.off + i64::try_from(k).unwrap_or(0),
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    pub(super) fn idle(&self) -> bool {
        self.queued.is_empty() && self.ready.is_empty()
    }

    /// One fold of every queued row, in commit order.
    pub(super) fn fold(&mut self) -> Out<Folded> {
        let rows = if self.lag {
            std::mem::replace(&mut self.ready, std::mem::take(&mut self.queued))
        } else {
            std::mem::take(&mut self.queued)
        };
        let owns: Vec<u32> = rows
            .iter()
            .map(|(writer, _, _)| self.writers.admit(*writer))
            .collect();
        let field = &mut self.field;
        let mut fold = Fold::new(
            Content::Text,
            field.router.clone(),
            &field.maps,
            &mut field.store,
        );
        for ((_, _, ops), own) in rows.iter().zip(&owns) {
            for op in ops {
                fold.step(op, &[*own]).map_err(fault)?;
            }
        }
        let folded = fold
            .finish(&field.bound, &mut field.next, field.version)
            .map_err(fault)?;
        let written = folded.chunks.clone();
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
        }
        field.rekeys += folded.maps.len();
        field.router = folded.router.clone();
        field.version += 1;
        self.folds += 1;
        let answer = Folded {
            records: rows
                .into_iter()
                .zip(owns)
                .map(|((writer, counter, ops), own)| (own, writer, counter, ops))
                .collect(),
            made: folded.maps,
            router: folded.router,
            chunks: written,
        };
        self.log.push(answer.clone());
        Ok(answer)
    }
}

pub(super) struct Device {
    pub(super) field: Chars,
    pub(super) writer: Writer,
    pub(super) offline: bool,
    /// The folds of the deployment's log it has applied.
    pub(super) landed: usize,
    /// What its store holds past the last durable commit, and the folds it had landed then.
    pub(super) durable: Saved,
    pub(super) durable_landed: usize,
    /// The records of its call on the wire.
    pub(super) wire: HashSet<i64>,
    pub(super) snapshots: Vec<Vec<u32>>,
}

/// What a run's devices authored, by identity.
#[derive(Default)]
pub(super) struct Ledger {
    pub(super) inserted: FxHashMap<u32, (usize, i64)>,
    pub(super) deleted: Vec<(u32, usize, i64)>,
    pub(super) refused: FxHashSet<(usize, i64)>,
}

/// A run's switches: the contract's, and the controls a lane 7 config can turn on.
#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a world's independent switches, each a config axis"
)]
pub(super) struct Config {
    pub(super) devices: usize,
    pub(super) rounds: usize,
    pub(super) refuse: f64,
    pub(super) multi: bool,
    pub(super) offline: f64,
    pub(super) fold_every: usize,
    pub(super) limit: usize,
    pub(super) bound: usize,
    pub(super) ghost_sent: bool,
    pub(super) controls: storage::held::Controls,
    /// A crash a call: before its fence, or after the wire.
    pub(super) crash: f64,
    /// Deletes' share of edits.
    pub(super) deletes: f64,
    /// A row folds one fold after it was queued.
    pub(super) lag: bool,
    /// build5.md §7's candidate: a delete-only first send skips the fence.
    pub(super) skip_deletes: bool,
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
    pub(super) reopened: usize,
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
            + self.reopened
            > 0
    }
}

#[derive(Default)]
pub(super) struct Counts {
    pub(super) calls: usize,
    pub(super) records: usize,
    pub(super) refused: usize,
    pub(super) rekeys: usize,
    pub(super) row_bytes: usize,
    pub(super) largest_row: usize,
    pub(super) gaps: u64,
    pub(super) passed: u64,
    pub(super) fenced: usize,
    pub(super) unfenced: usize,
    pub(super) crashed_before: usize,
    pub(super) crashed_after: usize,
    pub(super) reopened: usize,
    pub(super) resent: usize,
    pub(super) translated: usize,
}

type Shown = (char, Option<(Run, i64)>, bool);

/// Every cell in order but a gap's key, which a reopen places only where an unsent record's
/// anchor names it: its char, its key when keyed, and whether it is shown.
fn cells(field: &Chars) -> Vec<Shown> {
    let mut out = Vec::new();
    for piece in field
        .view
        .pieces()
        .filter(|piece| piece.state() != State::Gap)
    {
        for (k, c) in piece.text().chars().enumerate() {
            let key = field
                .view
                .key(piece)
                .map(|(run, off)| (Run::clone(run), off + i64::try_from(k).unwrap_or(0)));
            out.push((c, key, piece.hidden == 0));
        }
    }
    out
}

fn ids(text: &str) -> Vec<u32> {
    text.chars().map(char_id).collect()
}

pub(super) struct Contract {
    pub(super) deployment: Deployment,
    pub(super) devices: Vec<Device>,
    pub(super) ledger: Ledger,
    pub(super) random: Random,
    pub(super) next_id: u32,
    pub(super) seed_ids: Vec<u32>,
    pub(super) counts: Counts,
    pub(super) config: Config,
}

impl Contract {
    pub(super) fn new(config: Config, seed: u32, bound: Bound) -> Out<Self> {
        let mut text = String::new();
        let mut seed_ids = Vec::new();
        for id in 0..20 {
            seed_ids.push(id);
            text.push(id_char(id));
        }
        let mut deployment = Deployment::new(&text, bound)?;
        deployment.lag = config.lag;
        let mut devices = Vec::new();
        for index in 0..config.devices {
            let mut field = Chars::seed(&text).map_err(|error| held(&error))?;
            field.controls = config.controls;
            let durable = field.save().map_err(|error| held(&error))?;
            devices.push(Device {
                field,
                writer: writer(index + 1),
                offline: false,
                landed: 0,
                durable,
                durable_landed: 0,
                wire: HashSet::new(),
                snapshots: Vec::new(),
            });
        }
        Ok(Self {
            deployment,
            devices,
            ledger: Ledger::default(),
            random: Random::new(seed),
            next_id: 20,
            seed_ids,
            counts: Counts::default(),
            config,
        })
    }

    fn edit(&mut self, index: usize) -> Out<()> {
        let multi = self.config.multi;
        let roll = self.random.next();
        let shown = self
            .devices
            .get(index)
            .map_or_default(|device| usize::try_from(device.field.view.total().shown).unwrap_or(0));
        if roll < self.config.deletes && shown > 0 {
            let at = self.random.below(shown);
            let len = (if multi { 1 + self.random.below(3) } else { 1 }).min(shown - at);
            self.delete(index, at, len)
        } else {
            let at = self.random.below(shown + 1);
            let len = if multi { 1 + self.random.below(4) } else { 1 };
            self.insert(index, at, len)
        }
    }

    /// An authoring commit: durable, with every commit before it.
    fn snap(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        let snapshot = ids(&device.field.render());
        device.snapshots.push(snapshot);
        Self::harden(device)
    }

    fn harden(device: &mut Device) -> Out<()> {
        device.durable = device.field.save().map_err(|error| held(&error))?;
        device.durable_landed = device.landed;
        Ok(())
    }

    /// The device's process ends: it opens what its store made durable, and lands the folds
    /// past it.
    fn crash(&mut self, index: usize) -> Out<()> {
        let controls = self.config.controls;
        let device = self.devices.get_mut(index).ok_or("device")?;
        device.field = Chars::open(&device.durable).map_err(|error| held(&error))?;
        device.field.controls = controls;
        device.landed = device.durable_landed;
        device.wire.clear();
        if !device.offline {
            self.catch_up(index)?;
        }
        Ok(())
    }

    pub(super) fn delete(&mut self, index: usize, at: usize, len: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        let before = device.field.render();
        let counter = device
            .field
            .delete(
                u64::try_from(at).unwrap_or(0),
                u64::try_from(len).unwrap_or(0),
            )
            .map_err(|error| held(&error))?;
        for c in before.chars().skip(at).take(len) {
            self.ledger.deleted.push((char_id(c), index, counter));
        }
        self.snap(index)
    }

    pub(super) fn insert(&mut self, index: usize, at: usize, len: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        let mut text = String::new();
        let first = self.next_id;
        for _ in 0..len {
            text.push(id_char(self.next_id));
            self.next_id += 1;
        }
        let counter = device
            .field
            .insert(u64::try_from(at).unwrap_or(0), &text)
            .map_err(|error| held(&error))?;
        for id in first..self.next_id {
            self.ledger.inserted.insert(id, (index, counter));
        }
        self.snap(index)
    }

    /// Every device sends and the deployment folds until nothing is queued.
    pub(super) fn settle(&mut self) -> Out<()> {
        for index in 0..self.devices.len() {
            self.online(index)?;
        }
        for _ in 0..100_000 {
            for index in 0..self.devices.len() {
                self.send(index)?;
            }
            let pending = self
                .devices
                .iter()
                .any(|device| !device.field.records.is_empty());
            if self.deployment.idle() && !pending {
                return Ok(());
            }
            self.fold()?;
        }
        Err("settle: the calls did not end".to_owned())
    }

    /// A device with nothing on the wire sends its next call: one sweep, the prefix that fits,
    /// each record checked.
    fn send(&mut self, index: usize) -> Out<()> {
        let skip_deletes = self.config.skip_deletes;
        let (limit, bound, refuse, ghost_sent) = (
            self.config.limit,
            self.config.bound,
            self.config.refuse,
            self.config.ghost_sent,
        );
        let device = self.devices.get_mut(index).ok_or("device")?;
        if device.offline || !device.wire.is_empty() {
            return Ok(());
        }
        let sweep = device
            .field
            .mint(limit, None)
            .map_err(|error| held(&error))?;
        self.counts.gaps += sweep.gaps;
        self.counts.passed += sweep.passed;
        let crash = self.config.crash;
        if crash > 0.0 && self.random.next() < crash / 2.0 {
            self.counts.crashed_before += 1;
            return self.crash(index);
        }
        let device = self.devices.get_mut(index).ok_or("device")?;
        let fences = if skip_deletes {
            sweep.base != device.field.offs
        } else {
            !sweep.minted.is_empty()
        };
        let count = if bound == 0 {
            limit
        } else {
            device.field.size(bound).map_err(|error| held(&error))?
        };
        let rows = device.field.send(count);
        if fences {
            Self::harden(device)?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        if fences {
            self.counts.fenced += 1;
            if crash > 0.0 {
                let opened = Chars::open(&device.durable).map_err(|error| held(&error))?;
                let same = cells(&opened) == cells(&device.field);
                self.counts.reopened += usize::from(!same);
            }
        } else {
            self.counts.unfenced += 1;
        }
        if ghost_sent {
            let sent: Vec<i64> = rows.iter().map(|(counter, _)| *counter).collect();
            for counter in sent {
                let deletes = device
                    .field
                    .records
                    .get(&counter)
                    .map_or_else(Vec::new, |record| record.deletes().to_vec());
                for delete in deletes {
                    for k in 0..delete.len {
                        let gone = device.field.view.piece(delete.handle + k).is_err();
                        if !gone {
                            device
                                .field
                                .view
                                .remove(delete.handle + k, 1)
                                .map_err(|error| held(&error))?;
                        }
                    }
                }
            }
        }
        self.counts.calls += 1;
        for (counter, ops) in rows {
            self.counts.records += 1;
            self.counts.row_bytes += Row { ops: ops.clone() }
                .encode(Row::OWN, Some(TIE))
                .map_err(fault)?
                .len();
            let refused = self.random.next() < refuse;
            if !self
                .deployment
                .receive(device.writer, counter, ops, refused)?
            {
                self.counts.refused += 1;
                self.ledger.refused.insert((index, counter));
                device
                    .field
                    .refuse(&[counter])
                    .map_err(|error| held(&error))?;
                continue;
            }
            device.wire.insert(counter);
        }
        if crash > 0.0 && self.random.next() < crash / 2.0 {
            self.counts.crashed_after += 1;
            return self.crash(index);
        }
        Ok(())
    }

    pub(super) fn deliver(device: &mut Device, folded: &Folded) -> Out<()> {
        let own = folded
            .records
            .iter()
            .find(|(_, writer, _, _)| *writer == device.writer)
            .map(|(own, _, _, _)| *own);
        let records: Vec<(u32, Option<i64>, &[Op])> = folded
            .records
            .iter()
            .map(|(own, writer, counter, ops)| {
                (
                    *own,
                    (*writer == device.writer).then_some(*counter),
                    ops.as_slice(),
                )
            })
            .collect();
        device
            .field
            .apply(&records, folded.made.clone(), folded.router.clone(), own)
            .map_err(|error| held(&error))?;
        for (_, writer, counter, _) in &folded.records {
            if *writer == device.writer {
                device
                    .field
                    .forget(*counter)
                    .map_err(|error| held(&error))?;
                device.wire.remove(counter);
            }
        }
        Ok(())
    }

    fn fold(&mut self) -> Out<()> {
        if self.deployment.idle() {
            return Ok(());
        }
        self.deployment.fold()?;
        for index in 0..self.devices.len() {
            if self
                .devices
                .get(index)
                .is_some_and(|device| !device.offline)
            {
                self.catch_up(index)?;
            }
        }
        Ok(())
    }

    /// Applies the folds past the last the device landed.
    fn catch_up(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        while let Some(folded) = self.deployment.log.get(device.landed) {
            Self::deliver(device, folded)?;
            device.landed += 1;
        }
        Ok(())
    }

    fn online(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        device.offline = false;
        self.catch_up(index)
    }

    pub(super) fn play(&mut self) -> Out<()> {
        for round in 0..self.config.rounds {
            for index in 0..self.devices.len() {
                let toggle = self.random.next();
                let offline = self.devices.get(index).is_some_and(|device| device.offline);
                if offline && toggle < 0.2 {
                    self.online(index)?;
                } else if !offline
                    && toggle < self.config.offline
                    && let Some(device) = self.devices.get_mut(index)
                    && device.wire.is_empty()
                {
                    device.offline = true;
                }
                self.edit(index)?;
            }
            for index in 0..self.devices.len() {
                self.send(index)?;
            }
            if round % self.config.fold_every.max(1) == 0 {
                self.fold()?;
            }
        }
        self.settle()
    }

    /// The identity oracle over the run's end.
    pub(super) fn judge(&self) -> Failures {
        let mut failures = Failures {
            honest: self.deployment.honest,
            claims: self.deployment.claims,
            reopened: self.counts.reopened,
            ..Failures::default()
        };
        let head = self.deployment.field.text();
        let final_ids = ids(&head.render());
        let mut position: FxHashMap<u32, usize> = FxHashMap::default();
        for (at, id) in final_ids.iter().enumerate() {
            if position.insert(*id, at).is_some() {
                failures.duplicated += 1;
            }
        }
        let deleted: FxHashSet<u32> = self
            .ledger
            .deleted
            .iter()
            .filter(|(_, device, counter)| !self.ledger.refused.contains(&(*device, *counter)))
            .map(|(id, _, _)| *id)
            .collect();
        let mut expected: FxHashSet<u32> = self.seed_ids.iter().copied().collect();
        for (id, (device, counter)) in &self.ledger.inserted {
            if !self.ledger.refused.contains(&(*device, *counter)) {
                expected.insert(*id);
            }
        }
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
            if device.field.render() != head.render() {
                failures.views += 1;
            }
            let mut keys = Vec::new();
            for piece in device.field.view.pieces() {
                if piece.hidden > 0 {
                    continue;
                }
                match device.field.view.key(piece) {
                    Some((run, off)) if piece.state() != State::Gap => {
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
        failures
    }
}

#[derive(Clone, Copy)]
struct Named {
    name: &'static str,
    config: Config,
}

const BOUND: Bound = Bound {
    bytes: 256,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

fn configs() -> Vec<Named> {
    let base = Config {
        devices: 5,
        rounds: 40,
        refuse: 0.0,
        multi: false,
        offline: 0.0,
        fold_every: 2,
        limit: 64,
        bound: 64 << 10,
        ghost_sent: false,
        controls: storage::held::Controls::default(),
        crash: 0.0,
        deletes: 0.3,
        lag: false,
        skip_deletes: false,
    };
    vec![
        Named {
            name: "plain",
            config: base,
        },
        Named {
            name: "typists: 10 writers, deletes 0.05",
            config: Config {
                devices: 10,
                deletes: 0.05,
                ..base
            },
        },
        Named {
            name: "refusing 0.15",
            config: Config {
                refuse: 0.15,
                ..base
            },
        },
        Named {
            name: "multi, refusing 0.10",
            config: Config {
                refuse: 0.10,
                multi: true,
                ..base
            },
        },
        Named {
            name: "offline 0.10, multi, refusing 0.05",
            config: Config {
                refuse: 0.05,
                multi: true,
                offline: 0.10,
                ..base
            },
        },
        Named {
            name: "crash 0.06, multi, refusing 0.05, offline 0.05",
            config: Config {
                refuse: 0.05,
                multi: true,
                offline: 0.05,
                crash: 0.06,
                ..base
            },
        },
        Named {
            name: "crash 0.20, deletes 0.6, folds a round late (delete-only sends, re-keys between)",
            config: Config {
                refuse: 0.05,
                multi: true,
                crash: 0.20,
                deletes: 0.6,
                fold_every: 1,
                lag: true,
                ..base
            },
        },
    ]
}

/// One config over `seeds` runs: the runs the oracle failed, with what failed in them.
fn config(named: &Named, seeds: u32) -> Out<(serde_json::Value, usize)> {
    let mut failed = 0;
    let mut total = Failures::default();
    let mut counts = Counts::default();
    for seed in 0..seeds {
        let mut contract = Contract::new(named.config, seed + 1, BOUND)?;
        let played = contract.play();
        let failures = match played {
            Ok(()) => contract.judge(),
            Err(_) => Failures {
                errors: 1,
                ..Failures::default()
            },
        };
        if failures.any() {
            failed += 1;
        }
        total.lost += failures.lost;
        total.duplicated += failures.duplicated;
        total.resurrected += failures.resurrected;
        total.order += failures.order;
        total.keys += failures.keys;
        total.views += failures.views;
        total.honest += failures.honest;
        total.errors += failures.errors;
        total.claims += failures.claims;
        total.reopened += failures.reopened;
        counts.fenced += contract.counts.fenced;
        counts.unfenced += contract.counts.unfenced;
        counts.crashed_before += contract.counts.crashed_before;
        counts.crashed_after += contract.counts.crashed_after;
        counts.resent += contract.deployment.resent;
        counts.translated += contract.deployment.translated;
        counts.calls += contract.counts.calls;
        counts.records += contract.counts.records;
        counts.refused += contract.counts.refused;
        counts.row_bytes += contract.counts.row_bytes;
        counts.gaps += contract.counts.gaps;
        counts.passed += contract.counts.passed;
        counts.rekeys += contract.deployment.field.rekeys;
        counts.largest_row = counts.largest_row.max(contract.deployment.largest_row);
    }
    let line = serde_json::json!({
        "held": "contract",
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
        "errors": total.errors,
        "claims": total.claims,
        "reopened": total.reopened,
        "fenced": counts.fenced,
        "unfenced": counts.unfenced,
        "unfencedShare": super::world::ratio(counts.unfenced, counts.fenced + counts.unfenced),
        "crashesBeforeFence": counts.crashed_before,
        "crashesAfterWire": counts.crashed_after,
        "resends": counts.resent,
        "resendsTranslated": counts.translated,
        "calls": counts.calls,
        "records": counts.records,
        "refused": counts.refused,
        "rekeys": counts.rekeys,
        "rowBytes/record": super::world::ratio(counts.row_bytes, counts.records),
        "gaps/call": super::world::ratio(usize::try_from(counts.gaps).unwrap_or(0), counts.calls),
        "passed/call": super::world::ratio(usize::try_from(counts.passed).unwrap_or(0), counts.calls),
        "largestRow": counts.largest_row,
    });
    Ok((line, failed))
}

/// build5.md §5's `EMPTY=root` case, scripted: a writer types until the seed's incarnation is
/// re-keyed away, deletes every char, then inserts into the empty view beside another writer's
/// insert. Answers its failures and whether the seed's incarnation was gone.
fn empty(root: bool) -> Out<(Failures, bool)> {
    let config = Config {
        devices: 2,
        fold_every: 1,
        limit: 64,
        bound: 64 << 10,
        controls: storage::held::Controls {
            root,
            ..storage::held::Controls::default()
        },
        ..Config::default()
    };
    let mut contract = Contract::new(config, 1, BOUND)?;
    for k in 0..20 {
        contract.insert(0, 20 + k * 10, 10)?;
        contract.settle()?;
    }
    let retired = !contract.deployment.field.router.holds(1);
    let shown = contract
        .devices
        .first()
        .map_or_default(|device| usize::try_from(device.field.view.total().shown).unwrap_or(0));
    contract.delete(0, 0, shown)?;
    contract.settle()?;
    let played = contract
        .insert(0, 0, 1)
        .and_then(|()| contract.insert(1, 0, 1))
        .and_then(|()| contract.settle());
    let failures = match played {
        Ok(()) => contract.judge(),
        Err(_) => Failures {
            errors: 1,
            ..Failures::default()
        },
    };
    Ok((failures, retired))
}

/// The contract configs, 0 failed runs each; or one control, which must fail at least one run.
pub(super) fn run(control: Option<&str>, seeds: u32) -> Out<()> {
    if control.is_none() || control == Some("root") {
        let root = control.is_some();
        let (failures, retired) = empty(root)?;
        println!(
            "{}",
            serde_json::json!({
                "held": "contract",
                "config": if root { "EMPTY=root (control)" } else { "empty view, scripted" },
                "seedIncarnationRetired": retired,
                "failed": usize::from(failures.any()),
                "failures": format!("{failures:?}"),
            })
        );
        if root {
            return if failures.any() {
                Ok(())
            } else {
                Err("chunk held contract: the control root failed nothing".to_owned())
            };
        }
        if failures.any() {
            return Err("chunk held contract: the empty-view case failed".to_owned());
        }
    }
    let mut named = configs();
    match control {
        None => {}
        Some("ghost") => {
            named.retain(|each| each.config.refuse > 0.0);
            for each in &mut named {
                each.config.ghost_sent = true;
            }
        }
        Some("visible") => {
            named.retain(|each| each.config.refuse > 0.0);
            for each in &mut named {
                each.config.controls.visible = true;
            }
        }
        Some("skip") => {
            named.retain(|each| each.config.crash > 0.0);
            for each in &mut named {
                each.config.skip_deletes = true;
            }
        }
        Some("adopt") => {
            for each in &mut named {
                each.config.controls.unadopted = true;
            }
        }
        Some(other) => return Err(format!("chunk held contract: no control {other}")),
    }
    let mut failed = 0;
    for each in &named {
        let (line, runs) = config(each, seeds)?;
        println!("{line}");
        failed += runs;
    }
    match (control, failed) {
        (None, 0) | (Some(_), 1..) => Ok(()),
        (None, _) => Err(format!("chunk held contract: {failed} failing runs")),
        (Some(control), 0) => Err(format!(
            "chunk held contract: the control {control} failed nothing"
        )),
    }
}
