//! docs/spec/fields/log.yaml, Unlanded: the alignment a started answer's re-key of a seed reads,
//! between the seed's value and the log's.

use std::rc::Rc;

use rustc_hash::FxHashSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::key::Run;
use sequence::chunk::op::Op;
use sequence::chunk::router::Router;
use sequence::chunk::text::{Span, count};

use super::Chars;
use super::record::{Answer, Delete, Phase, Target, Version};
use super::view::{Handle, State, lost};
use crate::error::StorageError;

/// The fewest symbols' deletes and inserts that take one sequence to another, by Myers'
/// bisection in linear space (Myers, "An O(ND) Difference Algorithm and Its Variations", 1986,
/// §4b, as diff-match-patch's `diff_bisect` runs it): its cost is the two sequences' length times
/// the symbols they differ by, and its memory their length. A symbol is a text's char.
#[derive(Default)]
pub(super) struct Snakes {
    forward: Vec<isize>,
    backward: Vec<isize>,
    pub(super) counted: Counted,
}

/// What a seeded re-key's alignment did, which [`Folds`](crate::held::Folds) sums.
#[derive(Default)]
pub(super) struct Counted {
    pub(super) aligned: u64,
    pub(super) keyed: u64,
    pub(super) span: u64,
    pub(super) edits: u64,
    pub(super) steps: u64,
}

impl Counted {
    /// What it counted, summed into the view's `folds`.
    pub(super) fn add(&self, folds: &mut crate::held::Folds) {
        folds.aligned += self.aligned;
        folds.keyed += self.keyed;
        folds.span += self.span;
        folds.edits += self.edits;
        folds.steps += self.steps;
    }
}

impl Snakes {
    /// Each stretch `ours` and `theirs` keep, from their offsets in the seed and in the log,
    /// pushed onto `matched` as the seed's symbol, the log's, and its length, in no order.
    pub(super) fn align(
        &mut self,
        (ours, mine): (&[u32], usize),
        (theirs, landed): (&[u32], usize),
        matched: &mut Vec<(usize, usize, usize)>,
    ) {
        let whole = ours.len() + theirs.len();
        let mut kept = 0;
        let mut pending = vec![(0, ours.len(), 0, theirs.len())];
        while let Some((mut lo, mut hi, mut from, mut to)) = pending.pop() {
            let same =
                |at: usize, by: usize| ours.get(at).is_some() && ours.get(at) == theirs.get(by);
            let head = (0..(hi - lo).min(to - from))
                .take_while(|i| same(lo + i, from + i))
                .count();
            kept += head;
            if head > 0 {
                matched.push((mine + lo, landed + from, head));
                (lo, from) = (lo + head, from + head);
            }
            let tail = (0..(hi - lo).min(to - from))
                .take_while(|i| same(hi - 1 - i, to - 1 - i))
                .count();
            kept += tail;
            if tail > 0 {
                matched.push((mine + hi - tail, landed + to - tail, tail));
                (hi, to) = (hi - tail, to - tail);
            }
            if lo == hi || from == to {
                continue;
            }
            let Some((across, down)) = self.split(
                ours.get(lo..hi).unwrap_or_default(),
                theirs.get(from..to).unwrap_or_default(),
            ) else {
                continue;
            };
            pending.push((lo, lo + across, from, from + down));
            pending.push((lo + across, hi, from + down, to));
        }
        self.counted.span += whole as u64;
        self.counted.edits += (whole - 2 * kept) as u64;
    }

    /// Where a shortest edit of `ours` into `theirs`, which share no first and no last char,
    /// crosses its middle, as a place in each strictly inside them; none when they share no char.
    fn split(&mut self, ours: &[u32], theirs: &[u32]) -> Option<(usize, usize)> {
        let (wide, tall) = (ours.len().cast_signed(), theirs.len().cast_signed());
        let most = (wide + tall + 1) / 2;
        let width = (2 * most).cast_unsigned();
        let delta = wide - tall;
        let front = delta % 2 != 0;
        self.forward.clear();
        self.forward.resize(width, -1);
        self.backward.clear();
        self.backward.resize(width, -1);
        let at = |v: &[isize], k: isize| v.get((most + k).cast_unsigned()).copied().unwrap_or(-1);
        let set = |v: &mut [isize], k: isize, x: isize| {
            if let Some(slot) = v.get_mut((most + k).cast_unsigned()) {
                *slot = x;
            }
        };
        let char_of = |chars: &[u32], at: isize| chars.get(at.cast_unsigned()).copied();
        let next = |v: &[isize], k: isize, step: isize| {
            if k == -step || (k != step && at(v, k - 1) < at(v, k + 1)) {
                at(v, k + 1)
            } else {
                at(v, k - 1) + 1
            }
        };
        set(&mut self.forward, 1, 0);
        set(&mut self.backward, 1, 0);
        let (mut start, mut end, mut back_start, mut back_end) = (0, 0, 0, 0);
        for step in 0..most {
            let mut diagonal = -step + start;
            while diagonal <= step - end {
                self.counted.steps += 1;
                let mut across = next(&self.forward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide && down < tall && char_of(ours, across) == char_of(theirs, down)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.forward, diagonal, across);
                if across > wide {
                    end += 2;
                } else if down > tall {
                    start += 2;
                } else if front {
                    let reached = at(&self.backward, delta - diagonal);
                    if reached != -1 && across >= wide - reached {
                        return inside((across, down), (wide, tall));
                    }
                }
                diagonal += 2;
            }
            let mut diagonal = -step + back_start;
            while diagonal <= step - back_end {
                self.counted.steps += 1;
                let mut across = next(&self.backward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide
                    && down < tall
                    && char_of(ours, wide - across - 1) == char_of(theirs, tall - down - 1)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.backward, diagonal, across);
                if across > wide {
                    back_end += 2;
                } else if down > tall {
                    back_start += 2;
                } else if !front {
                    let ahead = at(&self.forward, delta - diagonal);
                    if ahead != -1 && ahead >= wide - across {
                        return inside((ahead, ahead - (delta - diagonal)), (wide, tall));
                    }
                }
                diagonal += 2;
            }
        }
        None
    }
}

/// A split strictly inside both texts, so each half is shorter than the whole.
fn inside((across, down): (isize, isize), (wide, tall): (isize, isize)) -> Option<(usize, usize)> {
    let whole = (across <= 0 && down <= 0) || (across >= wide && down >= tall);
    let within = across >= 0 && down >= 0 && across <= wide && down <= tall;
    (!whole && within).then(|| (across.cast_unsigned(), down.cast_unsigned()))
}

impl Snakes {
    /// The stretches `ours` and `theirs` keep across their whole length, as the seed's symbol,
    /// the log's, and its length, in order.
    pub(super) fn whole(&mut self, ours: &[u32], theirs: &[u32]) -> Vec<(usize, usize, usize)> {
        let mut matched = Vec::new();
        self.counted.aligned += 1;
        self.align((ours, 0), (theirs, 0), &mut matched);
        matched.sort_unstable();
        matched
    }
}

impl Chars {
    /// docs/spec/fields/log.yaml, Unlanded: a started answer born from another value than the
    /// seed's lands on it. Its chunks `chunks`, in the order `router` ranks them, key that value's
    /// chars, and none of the seed's keys names one of them: each char the alignment of the two
    /// texts keeps takes the log's key ([`Snakes`]), so the records keyed on it name the log's
    /// char, and each it does not leaves the view. A record's delete of one is a delete of
    /// nothing; an unsent insert after one follows the nearest cell before it that stands, as its
    /// record saw it. A record minted on the seed and unsent goes back to its anchors (C6), one
    /// on the wire keeps its row for the push to judge, the chars of both local again, and a
    /// gap's key leaves as a char the alignment does not keep: no key of the seed stays, and the
    /// view takes `router`, so every key it holds is of an incarnation its router ranks. A seed
    /// key and a log key can be one key naming different chars, so every record's row is written
    /// again with the head, its anchors and deletes naming the log's keys: a reopen places them on
    /// the chars the view held (docs/spec/principles.yaml, `NoLoss`). The answer then lands as on a
    /// seed of its own value (docs/spec/fields/log.yaml, Reseeded).
    #[expect(clippy::too_many_lines, reason = "docs/spec/fields/log.yaml, Reseeded")]
    pub fn realign(
        &mut self,
        router: &Router,
        chunks: &[Chunk],
        seeded: Option<Version>,
    ) -> Result<(), StorageError> {
        let minted: Vec<(i64, Phase, bool, Answer)> = self
            .records
            .iter()
            .filter(|(_, record)| record.stage.phase() != Phase::Local)
            .map(|(counter, record)| {
                (
                    counter,
                    record.stage.phase(),
                    record.pair().replaced(seeded),
                    record.stage.answer(),
                )
            })
            .collect();
        for (counter, phase, replaced, answer) in minted {
            match (phase, replaced, answer) {
                (Phase::Sent, true, Answer::Answered) => self.fold(counter)?,
                (Phase::Sent, false, _) => self.unkey(counter)?,
                _ => self.release(counter)?,
            }
        }
        let mut cells: Vec<Handle> = Vec::new();
        let mut ours: Vec<u32> = Vec::new();
        let mut gaps: Vec<Handle> = Vec::new();
        for piece in self.view.pieces() {
            if !piece.keyed() {
                continue;
            }
            if piece.state() != State::Head {
                gaps.extend(piece.first..piece.first + piece.len);
                continue;
            }
            for (k, c) in (0..piece.len).zip(piece.text().chars()) {
                cells.push(piece.first + k);
                ours.push(u32::from(c));
            }
        }
        let mut ordered: Vec<&Chunk> = chunks.iter().collect();
        ordered.sort_by_key(|chunk| router.rank(chunk.inc).unwrap_or(usize::MAX));
        let mut keys: Vec<(&Run, i64)> = Vec::new();
        let mut theirs: Vec<u32> = Vec::new();
        for chunk in &ordered {
            for seg in &chunk.text.segs {
                for (off, c) in (seg.off..).zip(seg.text.chars()) {
                    keys.push((&seg.run, off));
                    theirs.push(u32::from(c));
                }
            }
        }
        let mut snakes = Snakes::default();
        let mut landed: Vec<Option<usize>> = vec![None; cells.len()];
        for (from, at, len) in snakes.whole(&ours, &theirs) {
            for k in 0..len {
                if let Some(slot) = landed.get_mut(from + k) {
                    *slot = Some(at + k);
                }
            }
            self.work.rekeyed += len as u64;
        }
        let gone: FxHashSet<Handle> = cells
            .iter()
            .zip(&landed)
            .filter(|(_, at)| at.is_none())
            .map(|(cell, _)| *cell)
            .chain(gaps.iter().copied())
            .collect();
        let mut run: Option<(Handle, usize, &Run, i64)> = None;
        for (cell, at) in cells.iter().zip(&landed) {
            let Some((key, off)) = at.and_then(|at| keys.get(at)) else {
                continue;
            };
            match &mut run {
                Some((first, len, held, from))
                    if *first + count32(*len) == *cell
                        && Rc::ptr_eq(held, key)
                        && *from + count(*len) == *off =>
                {
                    *len += 1;
                }
                _ => {
                    if let Some((first, len, held, from)) = run.take() {
                        self.view.rekey(first, len, held, from)?;
                    }
                    run = Some((*cell, 1, key, *off));
                }
            }
        }
        if let Some((first, len, held, from)) = run {
            self.view.rekey(first, len, held, from)?;
        }
        self.view.router = router.clone();
        self.unsaved.routed();
        self.unsaved.changed(1);
        for chunk in &ordered {
            self.unsaved.changed(chunk.inc);
        }
        if !gone.is_empty() {
            // docs/spec/mutations/revisions.yaml, Shown
            self.freeze(i64::MIN);
            cells.extend(gaps);
            self.unhold(&cells, &gone)?;
        }
        self.unsaved
            .records_from(self.records.iter().map(|(counter, _)| counter));
        Ok(())
    }

    /// The chars of the record `counter`, on the wire keyed on the seed, local again where they
    /// stand: its row goes as it was sent, for the push to judge, and names no key the view holds.
    fn unkey(&mut self, counter: i64) -> Result<(), StorageError> {
        let inserts: Vec<(Handle, u32)> = self
            .records
            .get(&counter)
            .ok_or_else(|| lost("record"))?
            .inserts()
            .iter()
            .map(|insert| (insert.handle, insert.len))
            .collect();
        self.unsaved.record(counter);
        for (handle, len) in inserts {
            self.view
                .unkey(handle, usize::try_from(len).map_err(|_| lost("length"))?)?;
        }
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn unhead_folded(&mut self, done: &[i64]) -> Result<(), StorageError> {
        let mut spans = Vec::new();
        for counter in done {
            let Some(record) = self.records.get(counter) else {
                continue;
            };
            for insert in record.inserts() {
                let (mut handle, end) = (insert.handle, insert.handle + insert.len);
                while handle < end {
                    let Ok((piece, item)) = self.view.piece(handle) else {
                        handle += 1;
                        continue;
                    };
                    let n = (piece.len - item).min(end - handle);
                    handle += n;
                    let Some((run, off)) =
                        self.view.key(piece).filter(|_| piece.state() == State::Own)
                    else {
                        continue;
                    };
                    let off = off + i64::from(item);
                    let len = usize::try_from(n).map_err(|_| lost("length"))?;
                    match spans.last_mut() {
                        Some(Span {
                            run: last,
                            off: at,
                            len: held,
                        }) if *last == *run
                            && i64::try_from(*held).is_ok_and(|held| *at + held == off) =>
                        {
                            *held += len;
                        }
                        _ => spans.push(Span {
                            run: Run::clone(run),
                            off,
                            len,
                        }),
                    }
                }
            }
        }
        if spans.is_empty() {
            return Ok(());
        }
        let own = self.own.unwrap_or(0);
        let router = self.view.router.clone();
        let ops = [Op::Delete { spans }];
        self.apply(&[(own, None, ops.as_slice())], Vec::new(), router, self.own)
    }

    /// docs/spec/fields/log.yaml, Unlanded: the record `counter` leaving as folded, where its
    /// chars are still the local ones [`Chars::unkey`] left: a record sent keyed on a seed of
    /// another value than the one the log was born from, which the push ran at head with its ops
    /// dropped, so none of its chars or deletes ever lands and it leaves as a refused one does,
    /// never standing in for a write the log did not take (docs/spec/principles.yaml,
    /// Deterministic). Each of the records `counters` so leaving leaves as one refusal of them
    /// all ([`Chars::refuse`]).
    pub fn unlanded(&mut self, counters: &[i64]) -> Result<(), StorageError> {
        self.refuse_where(counters, &|chars, record| {
            record.stage.phase() == Phase::Sent
                && record.inserts().iter().any(|insert| {
                    chars
                        .view
                        .piece(insert.handle)
                        .is_ok_and(|(piece, _)| !piece.keyed())
                })
        })
    }

    /// The seed's cells `gone` leave the view: each record's deletes of them go, and an unsent
    /// insert that followed one follows the nearest cell before it that is neither gone nor a
    /// later record's.
    fn unhold(&mut self, cells: &[Handle], gone: &FxHashSet<Handle>) -> Result<(), StorageError> {
        let mut first: Option<(Handle, usize)> = None;
        for cell in cells.iter().filter(|cell| gone.contains(cell)) {
            match &mut first {
                Some((at, len)) if *at + count32(*len) == *cell => *len += 1,
                _ => {
                    if let Some((at, len)) = first.take() {
                        self.view.remove(at, len)?;
                    }
                    first = Some((*cell, 1));
                }
            }
        }
        if let Some((at, len)) = first {
            self.view.remove(at, len)?;
        }
        self.dead.retain(&mut |cell| !gone.contains(cell));
        for landed in self.retained.values_mut() {
            landed
                .inserted
                .retain(|(cell, len)| !(*cell..*cell + *len).any(|cell| gone.contains(&cell)));
        }
        for record in self.records.values_mut() {
            let mut kept = Vec::with_capacity(record.deletes().len());
            for delete in record.deletes() {
                let mut from = None;
                for (k, cell) in (0..delete.len).zip(delete.handle..) {
                    match (gone.contains(&cell), from) {
                        (true, Some(start)) => {
                            kept.push(struck(delete, start, k));
                            from = None;
                        }
                        (false, None) => from = Some(k),
                        _ => {}
                    }
                }
                if let Some(start) = from {
                    kept.push(struck(delete, start, delete.len));
                }
            }
            record.set_deletes(kept);
        }
        self.follow(gone, i64::MIN)
    }
}

/// The cells `from..to` of `delete`, its target moved with them.
fn struck(delete: &Delete, from: u32, to: u32) -> Delete {
    let (by, len) = (from, u64::from(to - from));
    Delete {
        handle: delete.handle + by,
        len: to - from,
        target: match &delete.target {
            Target::Key(run, off, _) => Target::Key(Run::clone(run), off + i64::from(by), len),
            Target::Local(record, index, _) => Target::Local(*record, index + by, len),
        },
    }
}

fn count32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}
