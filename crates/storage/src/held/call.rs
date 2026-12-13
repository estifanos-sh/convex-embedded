//! docs/spec/fields/held.yaml, Minted

use std::collections::BTreeMap;

use sequence::Writer;
#[cfg(feature = "counters")]
use sequence::chunk::key::El;
use sequence::chunk::key::{Author, Key, Run, Tie};
use sequence::chunk::mint::mint;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::text::Span;

use super::Chars;
use super::record::{Pair, Phase};
use super::view::{Handle, State, lost};
use crate::error::StorageError;

#[derive(Clone, Debug, Default)]
pub struct Sweep {
    pub minted: Vec<i64>,
    pub keyed: Vec<Handle>,
    pub base: i64,
    pub passed: u64,
    pub gaps: u64,
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each control an independent switch a gate turns on alone"
)]
pub struct Controls {
    pub visible: bool,
    pub root: bool,
    pub unadopted: bool,
    pub writer: bool,
}

/// docs/spec/fields/log.yaml, Bounded
const ROW_DOCUMENT: usize = 512;

/// docs/spec/fields/held.yaml, Sized
pub(super) const RECORD_FRAME: usize = 33;

/// docs/spec/fields/held.yaml, Sized
pub const ROW_BOUND: usize = (1 << 20) - ROW_DOCUMENT;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn oversized(bytes: usize, bound: usize) -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!(
            "a collaborative record's row of {bytes} bytes is past the {bound}-byte document bound"
        ),
    )
}

impl Chars {
    /// docs/spec/fields/held.yaml, Minted
    pub fn mint(&mut self, limit: usize, writer: Option<Writer>) -> Result<Sweep, StorageError> {
        let mut sweep = Sweep {
            base: self.offs,
            ..Sweep::default()
        };
        let from = self.unsent();
        let chosen: Vec<i64> = self
            .records
            .range(from..)
            .filter(|(_, record)| record.stage.phase() != Phase::Sent)
            .take(limit)
            .filter(|(_, record)| record.stage.phase() == Phase::Local)
            .map(|(counter, _)| counter)
            .collect();
        let mut groups: Vec<(Option<Writer>, Vec<i64>)> = Vec::new();
        for counter in &chosen {
            let under = self
                .owners
                .of(*counter)
                .map_or(writer, |retired| Some(retired.writer));
            match groups.last_mut() {
                Some((held, group)) if *held == under => group.push(*counter),
                _ => groups.push((under, vec![*counter])),
            }
        }
        for (under, group) in &groups {
            let author = self.author_as(*under);
            self.key(group, author, &mut sweep)?;
        }
        for counter in &chosen {
            let row = self.row(*counter)?;
            let record = self
                .records
                .get_mut(counter)
                .ok_or_else(|| lost("record"))?;
            record.carried().row = row;
            record.stage.mint();
            self.unsaved.record(*counter);
            sweep.minted.push(*counter);
        }
        Ok(sweep)
    }

    /// docs/spec/fields/held.yaml, Minted
    pub(super) fn key(
        &mut self,
        chosen: &[i64],
        author: (Author, Tie),
        sweep: &mut Sweep,
    ) -> Result<(), StorageError> {
        let mut gaps: BTreeMap<u64, Vec<(u64, Handle)>> = BTreeMap::new();
        for counter in chosen {
            let record = self.records.get(counter).ok_or_else(|| lost("record"))?;
            for insert in record.inserts() {
                let end = insert.handle + insert.len;
                let mut handle = insert.handle;
                while handle < end {
                    let (items, keyed, piece, item) = self.view.gap(handle)?;
                    let n = (piece.len - item).min(end - handle);
                    if piece.keyed() {
                        for k in 0..n {
                            gaps.entry(keyed + u64::from(k))
                                .or_default()
                                .push((items + u64::from(k), handle + k));
                        }
                    } else {
                        gaps.entry(keyed)
                            .or_default()
                            .extend((0..n).map(|k| (items + u64::from(k), handle + k)));
                    }
                    handle += n;
                }
            }
        }
        for (gap, mut cells) in gaps.into_iter().rev() {
            cells.sort_unstable();
            self.key_gap(gap, &cells, author, sweep)?;
        }
        Ok(())
    }

    fn neighbour(&self, index: Option<u64>) -> Result<Option<(Run, i64)>, StorageError> {
        let Some((piece, item, _)) = index.and_then(|index| self.view.keyed_at(index)) else {
            return Ok(None);
        };
        let (run, off) = self.view.key(piece).ok_or_else(|| lost("keyed cell"))?;
        Ok(Some((Run::clone(run), off + i64::from(item))))
    }

    #[cfg(feature = "counters")]
    fn visible(&self, gap: u64) -> (Option<u64>, Option<u64>) {
        let hidden = |index: u64| {
            self.view
                .keyed_at(index)
                .is_some_and(|(piece, _, _)| piece.hidden > 0)
        };
        let mut left = gap.checked_sub(1);
        while let Some(index) = left.filter(|index| hidden(*index)) {
            left = index.checked_sub(1);
        }
        let mut right = gap;
        while hidden(right) {
            right += 1;
        }
        (left, Some(right))
    }

    #[cfg(feature = "counters")]
    fn rooted(
        &self,
        mut made: sequence::chunk::mint::Minted,
        alone: bool,
    ) -> sequence::chunk::mint::Minted {
        if self.controls.root && alone {
            let mut run: Vec<El> = made.run.to_vec();
            if let Some(first) = run.first_mut() {
                *first = El::inc(1);
            }
            made.run = run.into();
        }
        made
    }

    fn key_gap(
        &mut self,
        gap: u64,
        cells: &[(u64, Handle)],
        author: (Author, Tie),
        sweep: &mut Sweep,
    ) -> Result<(), StorageError> {
        let (below, above) = (gap.checked_sub(1), Some(gap));
        #[cfg(feature = "counters")]
        let (below, above) = if self.controls.visible {
            self.visible(gap)
        } else {
            (below, above)
        };
        let left = self.neighbour(below)?;
        let right = self.neighbour(above)?;
        if let (Some(&(first, _)), Some(&(last, _))) = (cells.first(), cells.last()) {
            sweep.passed += last - first + 1 - cells.len() as u64;
        }
        sweep.gaps += 1;
        let left_key = left.as_ref().map(|(run, off)| Key::char(run, *off));
        let right_key = right.as_ref().map(|(run, off)| Key::char(run, *off));
        let made = mint(
            left_key.as_ref(),
            right_key.as_ref(),
            cells.len(),
            author,
            &mut self.offs,
            &self.view.router,
        )
        .map_err(crate::fields::engine)?;
        #[cfg(feature = "counters")]
        let made = self.rooted(made, left.is_none() && right.is_none());
        let mut k = 0;
        while let Some(&(_, handle)) = cells.get(k) {
            let (piece, item) = self.view.piece(handle)?;
            let run = cells
                .get(k..)
                .unwrap_or_default()
                .iter()
                .zip(handle..handle + (piece.len - item))
                .take_while(|((_, cell), next)| *cell == *next)
                .count();
            let off = made.off + i64::try_from(k).map_err(|_| lost("length"))?;
            self.view.rekey(handle, run, &made.run, off)?;
            self.view
                .change(handle, run, &mut |piece| piece.set_state(State::Own))?;
            sweep
                .keyed
                .extend(handle..handle + u32::try_from(run).map_err(|_| lost("length"))?);
            k += run;
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Minted
    fn row(&self, counter: i64) -> Result<Vec<Op>, StorageError> {
        let record = self.records.get(&counter).ok_or_else(|| lost("record"))?;
        let mut ops = Vec::new();
        let mut dels: Vec<Span> = Vec::new();
        for delete in record.deletes() {
            let end = delete.handle + delete.len;
            let mut handle = delete.handle;
            while handle < end {
                let Ok((piece, item)) = self.view.piece(handle) else {
                    handle += 1;
                    continue;
                };
                let n = (piece.len - item).min(end - handle);
                handle += n;
                let (run, off) = self
                    .view
                    .key(piece)
                    .ok_or_else(|| lost("key of a delete's target"))?;
                if piece.state() == State::Gap {
                    continue;
                }
                push(&mut dels, run, off + i64::from(item), n);
            }
        }
        if !dels.is_empty() {
            ops.push(Op::Delete { spans: dels });
        }
        for insert in record.inserts() {
            let mut spans: Vec<Span> = Vec::new();
            let end = insert.handle + insert.len;
            let mut handle = insert.handle;
            while handle < end {
                let (piece, item) = self.view.piece(handle)?;
                let n = (piece.len - item).min(end - handle);
                let (run, off) = self
                    .view
                    .key(piece)
                    .ok_or_else(|| lost("key of a minted char"))?;
                push(&mut spans, run, off + i64::from(item), n);
                handle += n;
            }
            ops.push(Op::Insert {
                spans,
                text: self.view.text(insert.handle, insert.len),
            });
        }
        Ok(ops)
    }

    /// docs/spec/fields/held.yaml, Sized
    pub fn size(&self, bound: usize) -> Result<usize, StorageError> {
        let mut bytes = 0;
        let mut taken = 0;
        for (counter, record) in self.records.range(self.unsent..) {
            match record.stage.phase() {
                Phase::Sent => continue,
                Phase::Local => break,
                Phase::Minted => {}
            }
            let row = Row {
                ops: record.row().to_vec(),
            }
            .encode(
                Row::OWN,
                Some(self.author_as(self.owners.writer_of(counter)).1),
            )
            .map_err(crate::fields::engine)?
            .len()
                + RECORD_FRAME;
            if bytes + row > bound {
                if taken == 0 {
                    return Err(oversized(row, bound));
                }
                break;
            }
            bytes += row;
            taken += 1;
        }
        Ok(taken)
    }

    /// docs/spec/fields/held.yaml, Reissued
    pub fn keep(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter)
            && record.stage.phase() == Phase::Sent
        {
            record.stage.mint();
            self.unsent = self.unsent.min(counter);
        }
    }

    /// docs/spec/fields/held.yaml, Released
    pub fn release(&mut self, counter: i64) -> Result<(), StorageError> {
        let Some(record) = self.records.get(&counter) else {
            return Ok(());
        };
        if record.stage.phase() == Phase::Local {
            return Ok(());
        }
        let inserts: Vec<(Handle, u32)> = record
            .inserts()
            .iter()
            .map(|insert| (insert.handle, insert.len))
            .collect();
        let mut anchors = Vec::with_capacity(inserts.len());
        let own: Vec<(Handle, Handle)> = inserts
            .iter()
            .map(|(handle, len)| (*handle, handle + len))
            .collect();
        for (handle, _) in &inserts {
            anchors.push(self.lead(*handle, counter, &own)?);
        }
        let record = self
            .records
            .get_mut(&counter)
            .ok_or_else(|| lost("record"))?;
        record.stage.release();
        self.unsent = self.unsent.min(counter);
        if let Some(pushed) = record.carried_mut() {
            pushed.row.clear();
            pushed.writer = None;
            pushed.pair = Pair::default();
        }
        for (insert, after) in record.inserts_mut().iter_mut().zip(anchors) {
            insert.follow(after);
        }
        self.unsaved
            .records_from(self.records.range(counter..).map(|(counter, _)| counter));
        for (handle, len) in inserts {
            let len = usize::try_from(len).map_err(|_| lost("length"))?;
            self.view.unkey(handle, len)?;
            self.view
                .change(handle, len, &mut |piece| piece.set_state(State::Own))?;
        }
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Reminted
    pub fn reminted(
        &mut self,
        counter: i64,
        rows: &[sequence::chunk::fold::Edited],
    ) -> Result<(), StorageError> {
        let ours = [sequence::chunk::fold::Edited {
            address: Vec::new(),
            ops: self
                .records
                .get(&counter)
                .ok_or_else(|| lost("record"))?
                .row()
                .to_vec(),
        }];
        let mut rows = rows.to_vec();
        super::containers::respelled(&mut rows, &ours);
        let row: Vec<Op> = rows.iter().flat_map(|edited| edited.ops.clone()).collect();
        let mut keys = row.iter().flat_map(|op| match op {
            Op::Insert { spans, .. } => spans.as_slice(),
            _ => &[],
        });
        let record = self.records.get(&counter).ok_or_else(|| lost("record"))?;
        let inserts: Vec<(Handle, u32)> = record
            .inserts()
            .iter()
            .map(|insert| (insert.handle, insert.len))
            .collect();
        let mut span: Option<Span> = None;
        for (handle, len) in inserts {
            let mut at = 0;
            while at < len {
                let next = match span.take() {
                    Some(left) if left.len > 0 => left,
                    _ => keys
                        .next()
                        .cloned()
                        .ok_or_else(|| lost("a receipt's key"))?,
                };
                let take = u32::try_from(next.len)
                    .map_err(|_| lost("length"))?
                    .min(len - at);
                let taken = usize::try_from(take).map_err(|_| lost("length"))?;
                self.view.rekey(handle + at, taken, &next.run, next.off)?;
                at += take;
                span = Some(Span {
                    run: Run::clone(&next.run),
                    off: next.off + sequence::chunk::text::count(taken),
                    len: next.len - taken,
                });
            }
        }
        let record = self
            .records
            .get_mut(&counter)
            .ok_or_else(|| lost("record"))?;
        if let Some(pushed) = record.carried_mut() {
            pushed.row = row;
        }
        self.unsaved.record(counter);
        let later: Vec<i64> = self
            .records
            .range(counter.saturating_add(1)..)
            .map(|(later, _)| later)
            .collect();
        for later in later {
            self.release(later)?;
        }
        Ok(())
    }

    pub fn send(&mut self, count: usize) -> Vec<(i64, Vec<Op>)> {
        let mut out = Vec::new();
        let from = self.unsent();
        for (counter, record) in self.records.range_mut(from..) {
            if out.len() == count || record.stage.phase() == Phase::Local {
                break;
            }
            if record.stage.phase() == Phase::Sent {
                continue;
            }
            record.stage.send();
            out.push((counter, record.row().to_vec()));
        }
        out
    }
}

impl Chars {
    /// docs/spec/fields/held.yaml, Stepped
    fn unsent(&mut self) -> i64 {
        let mut stepped = 0;
        let first = self
            .records
            .range(self.unsent..)
            .inspect(|_| stepped += 1)
            .find(|(_, record)| record.stage.phase() != Phase::Sent)
            .map_or(self.counter + 1, |(counter, _)| counter);
        self.work.stepped += stepped;
        self.unsent = first;
        first
    }
}

fn push(spans: &mut Vec<Span>, run: &Run, off: i64, n: u32) {
    if let Some(last) = spans.last_mut()
        && last.run == *run
        && last.off + i64::try_from(last.len).unwrap_or(i64::MAX) == off
    {
        last.len += n as usize;
        return;
    }
    spans.push(Span {
        run: Run::clone(run),
        off,
        len: n as usize,
    });
}
