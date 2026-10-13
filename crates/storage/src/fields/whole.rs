//! A field of any kind but a plain text on the device (protocol §4.1, §4.4): its canonical state
//! whole, as the inline bounds keep it (`fits`: 1 MiB, 8,192 items), the canonical entries since
//! the oldest base a pending record stands on, and the canonical state at each such base. The
//! overlay is canonical(S) with the live pending records folded in through their lanes (§2.8): a
//! record authored on a refused one's prediction is doomed and leaves the overlay, though it
//! stays pending until it settles and its base stays pinned. Each answer page applies its ops by
//! visible rank, every expected id checked, and checks the field's root once.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use sequence::{Diff, Edit, Entry, Fix, Lanes, Own, Pager, Row, State, Writer, VIEW};
use value::Value;

use super::codec::Codec;
use super::meta::{Meta, Pending};
use super::text::{engine, Prefix};
use super::writes::Writes;
use super::Fed;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn broken(what: &str) -> StorageError {
    StorageError::Invariant(format!("a field: {what}"))
}

#[cold]
#[inline(never)]
fn refused(refusal: &value::Refusal) -> StorageError {
    StorageError::Invariant(format!("a field's stored bytes: {refusal}"))
}

/// A field of a kind other than plain text, resident.
pub(crate) struct Whole {
    pub(crate) meta: Meta,
    canonical: State,
    /// The canonical entries past the oldest base a pending record stands on, in seq order.
    rows: Vec<Row>,
    /// The canonical state at each base a pending record stands on.
    bases: BTreeMap<u64, State>,
    view: State,
}

impl Whole {
    /// The field `meta` describes, read from the store.
    pub(crate) fn open(
        keys: &Keys<'_>,
        prefix: &Prefix,
        meta: Meta,
        writer: Option<Writer>,
    ) -> Result<Self, StorageError> {
        let canonical = match keys.read(&prefix.state)? {
            Some(bytes) => {
                Codec::read_state(&meta.kind, &bytes).map_err(|error| refused(&error))?
            }
            None => State::new(meta.kind.clone()),
        };
        let mut rows = Vec::new();
        let mut failed = None;
        Self::scan(
            keys,
            &prefix.rows,
            &mut |_, bytes| match Codec::read_row(bytes) {
                Ok(row) => rows.push(row),
                Err(error) => failed = Some(refused(&error)),
            },
        )?;
        let mut bases = BTreeMap::new();
        Self::scan(
            keys,
            &prefix.bases,
            &mut |seq, bytes| match Codec::read_state(&meta.kind, bytes) {
                Ok(state) => {
                    bases.insert(seq, state);
                }
                Err(error) => failed = Some(refused(&error)),
            },
        )?;
        if let Some(failed) = failed {
            return Err(failed);
        }
        let view = canonical.clone();
        let mut field = Self {
            meta,
            canonical,
            rows,
            bases,
            view,
        };
        field.view = field.fold(writer, &|_| true)?.0;
        Ok(field)
    }

    /// Hands each entry under `prefix`, keyed by a seq, to `visit`.
    fn scan(
        keys: &Keys<'_>,
        prefix: &[u8],
        visit: &mut dyn FnMut(u64, &[u8]),
    ) -> Result<(), StorageError> {
        keys.visit(
            Bound::Included(prefix),
            Bound::Excluded(Prefix::end(prefix).as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| {
                let seq = key
                    .get(prefix.len()..)
                    .and_then(|rest| <[u8; 8]>::try_from(rest).ok())
                    .map_or(0, u64::from_be_bytes);
                visit(seq, bytes);
            },
        )
    }

    /// The overlay as a handler reads it.
    pub(crate) fn overlay(&self) -> Value {
        self.view.render(&[])
    }

    pub(crate) fn canonical(&self) -> Value {
        self.canonical.render(&[])
    }

    pub(crate) fn root(&self) -> [u8; 32] {
        Pager::default().root(&self.canonical)
    }

    /// The pending records the overlay folds: every one but those authored, transitively, on a
    /// refused record's prediction, whose ranks mean nothing without it (§2.8).
    fn live(&self) -> Vec<(u64, &Pending)> {
        let mut doomed: BTreeSet<u64> = self.meta.refused.iter().copied().collect();
        let mut live = Vec::new();
        for (counter, pending) in &self.meta.pending {
            if pending.deps.iter().any(|dep| doomed.contains(dep)) {
                doomed.insert(*counter);
            } else {
                live.push((*counter, pending));
            }
        }
        live
    }

    /// The seq the branch starts past (§4.4's floor fixpoint): below every given record's base,
    /// and every base an own entry it replays as authored stood on.
    fn chain<'p>(&self, pending: impl Iterator<Item = &'p Pending>) -> Option<u64> {
        let mut chain = pending.map(|held| held.base).min()?;
        for row in self.rows.iter().rev() {
            if row.seq <= chain {
                break;
            }
            if let Some(own) = &row.own {
                chain = chain.min(own.base);
            }
        }
        Some(chain)
    }

    fn own(writer: Writer, counter: u64, pending: &Pending) -> Own {
        Own {
            counter,
            base: pending.base,
            clock: pending.clock,
            writer,
            edits: pending.edits.clone(),
            fixes: pending.fixes.clone(),
        }
    }

    /// canonical(S) with the live pending records `keep` admits folded in, and the repairs the
    /// fold made.
    /// A record whose prediction names what the fold no longer holds (the record it stood on
    /// went another way) leaves the overlay as a doomed one does, and the fold runs again
    /// without it: at most once a pending record.
    fn fold(
        &self,
        writer: Option<Writer>,
        keep: &dyn Fn(u64) -> bool,
    ) -> Result<(State, Vec<Fix>), StorageError> {
        let mut skip = BTreeSet::new();
        loop {
            match self.attempt(writer, keep, &skip)? {
                Ok(folded) => return Ok(folded),
                Err(counter) => {
                    skip.insert(counter);
                }
            }
        }
    }

    /// One fold, or the pending record it could not place.
    fn attempt(
        &self,
        writer: Option<Writer>,
        keep: &dyn Fn(u64) -> bool,
        skip: &BTreeSet<u64>,
    ) -> Result<Result<(State, Vec<Fix>), u64>, StorageError> {
        let live: Vec<(u64, &Pending)> = self
            .live()
            .into_iter()
            .filter(|(counter, _)| keep(*counter) && !skip.contains(counter))
            .collect();
        let (Some(writer), Some(floor)) = (writer, self.chain(live.iter().map(|(_, held)| *held)))
        else {
            return Ok(Ok((self.canonical.clone(), Vec::new())));
        };
        let start = self
            .bases
            .get(&floor)
            .ok_or_else(|| broken("no pinned base"))?;
        let mut lanes = Lanes::new(start, writer);
        for row in self.rows.iter().filter(|row| row.seq > floor) {
            lanes.row(row);
        }
        let mut state = self.canonical.clone();
        let mut fixes = Vec::new();
        let mut scratch = Vec::new();
        for (counter, pending) in live {
            let folded = lanes.integrate(
                &mut state,
                &Self::own(writer, counter, pending),
                VIEW + counter,
                true,
                Some(None),
                &mut scratch,
                &mut fixes,
            );
            match folded {
                Ok(()) => {}
                Err(sequence::Error::Mismatch(_)) => return Ok(Err(counter)),
                Err(error) => return Err(engine(error)),
            }
        }
        Ok(Ok((state, fixes)))
    }

    /// The handler's write on the device: the edits from the overlay to `written`, minting
    /// `writer`'s clock from `clock`, kept as pending record `counter`. Answers them, none when
    /// `written` is the overlay.
    pub(crate) fn edit(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<Edit>>, StorageError> {
        let (view, fixes) = self.fold(Some(writer), &|_| true)?;
        let edits = Diff::edits(&view, written, writer, clock).map_err(engine)?;
        if edits.is_empty() {
            return Ok(None);
        }
        let deps = self.live().iter().map(|(held, _)| *held).collect();
        let seq = self.meta.seq;
        if !self.bases.contains_key(&seq) {
            staged.put(
                Prefix::at(&prefix.bases, seq),
                Codec::state(&self.canonical),
            );
            self.bases.insert(seq, self.canonical.clone());
        }
        self.meta.pending.insert(
            counter,
            Pending {
                base: seq,
                clock,
                edits: edits.clone(),
                fixes,
                deps,
                ..Pending::default()
            },
        );
        self.view = self.fold(Some(writer), &|_| true)?.0;
        Ok(Some(edits))
    }

    /// The field as the device rendered it right after pending record `counter`'s write.
    fn image(&self, writer: Option<Writer>, counter: u64) -> Result<Value, StorageError> {
        Ok(self.fold(writer, &|held| held <= counter)?.0.render(&[]))
    }

    /// A record that settled without merging leaves the pending set, its after-image archived;
    /// every pending record authored on its prediction leaves the overlay. Answers whether it
    /// was pending here.
    pub(crate) fn refuse(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if !self.meta.pending.contains_key(&counter) {
            return Ok(false);
        }
        let image = self.image(writer, counter)?;
        self.meta.pending.remove(&counter);
        self.meta.refused.push(counter);
        staged.put(prefix.archived(counter), image.encode());
        self.meta.archived += 1;
        self.forget(prefix, staged);
        self.view = self.fold(writer, &|_| true)?.0;
        Ok(true)
    }

    /// Pending record `counter`, never sent, leaves the pending set and the overlay. Answers
    /// whether it was pending here.
    pub(crate) fn withdraw(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.meta.pending.remove(&counter).is_none() {
            return Ok(false);
        }
        self.forget(prefix, staged);
        self.view = self.fold(writer, &|_| true)?.0;
        Ok(true)
    }

    /// Drops what no branch can start from again: the bases below the floor and the entries at
    /// or below it, and the refusals no pending record stands on.
    fn forget(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let deps: BTreeSet<u64> = self
            .meta
            .pending
            .values()
            .flat_map(|held| held.deps.iter().copied())
            .collect();
        self.meta.refused.retain(|counter| deps.contains(counter));
        let floor = self
            .chain(self.meta.pending.values())
            .unwrap_or(self.meta.seq);
        let gone: Vec<u64> = self.bases.range(..floor).map(|(seq, _)| *seq).collect();
        for seq in gone {
            self.bases.remove(&seq);
            staged.delete(Prefix::at(&prefix.bases, seq));
        }
        if self.meta.pending.is_empty() {
            for seq in std::mem::take(&mut self.bases).into_keys() {
                staged.delete(Prefix::at(&prefix.bases, seq));
            }
        }
        let kept = self.rows.partition_point(|row| row.seq <= floor);
        for row in self.rows.drain(..kept) {
            staged.delete(Prefix::at(&prefix.rows, row.seq));
        }
    }

    /// Install one answer page of canonical entries (§4.1): apply each entry's ops by visible
    /// rank, checking expected ids, and check the root after the last. A page that does not
    /// continue the field, or whose ids or root do not hold, writes nothing, and the caller drops
    /// this resident copy.
    pub(crate) fn answer(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
    ) -> Result<Fed, StorageError> {
        let mut own = Vec::new();
        let mut root = None;
        let mut rows = Vec::new();
        for entry in entries {
            if entry.seq <= self.meta.seq {
                continue;
            }
            if entry.seq != self.meta.seq + 1 {
                return Ok(Fed::Gap {
                    holds: self.meta.seq,
                    answer: entry.seq,
                });
            }
            for (index, canon) in (0u32..).zip(&entry.ops) {
                match self.canonical.apply(canon, (entry.seq, index)) {
                    Ok(()) => {}
                    Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                    Err(error) => return Err(engine(error)),
                }
            }
            let mine = match author {
                Some(writer) if writer == entry.writer => self
                    .meta
                    .pending
                    .remove(&entry.counter)
                    .map(|pending| Self::own(writer, entry.counter, &pending)),
                _ => None,
            };
            if mine.is_some() {
                own.push(entry.counter);
            } else if !self.meta.pending.is_empty() {
                self.meta.moved = true;
            }
            rows.push(Row {
                seq: entry.seq,
                writer: entry.writer,
                counter: entry.counter,
                ops: entry.ops.clone(),
                own: mine,
            });
            self.meta.seq = entry.seq;
            root = Some(entry.root);
        }
        let seq = self.meta.seq;
        let Some(root) = root else {
            return Ok(Fed::Applied { seq, own });
        };
        if Pager::default().root(&self.canonical) != root {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        staged.put(prefix.state.clone(), Codec::state(&self.canonical));
        for row in rows {
            staged.put(Prefix::at(&prefix.rows, row.seq), Codec::row(&row));
            self.rows.push(row);
        }
        self.forget(prefix, staged);
        self.view = self.fold(author, &|_| true)?.0;
        Ok(Fed::Applied { seq, own })
    }
}
