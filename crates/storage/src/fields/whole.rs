//! A field of any kind but a plain text on the device (protocol §4.1, §4.4): its canonical state
//! whole, as the inline bounds keep it (`fits`: 1 MiB, 8,192 items), the canonical entries since
//! the oldest base a record it keeps stands on, and the canonical state at each such base. The
//! overlay is canonical(S) with the live pending records folded in through their lanes (§2.8): a
//! record authored on a refused one's prediction is doomed and leaves the overlay, though it
//! stays pending until it settles and its base stays pinned. Each answer page applies its ops by
//! visible rank, every expected id checked, and checks the field's root once.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ops::Bound;

use sequence::{Diff, Edit, Entry, Fix, Lanes, Own, Pager, Path, Row, State, Writer, VIEW};
use value::Value;

use super::codec::Codec;
use super::meta::{Meta, Pending};
use super::records::Records;
use super::renames::Renames;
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

/// A field of a kind other than plain text, resident: beside its canonical state, the records it
/// keeps, and the overlay with the repairs its fold made, kept current as records are authored.
pub(crate) struct Whole {
    pub(crate) meta: Meta,
    canonical: State,
    /// The canonical entries past the oldest base a record it keeps stands on, in seq order.
    rows: Vec<Row>,
    /// The canonical state at each base a record it keeps stands on.
    bases: BTreeMap<u64, State>,
    pub(crate) records: Records,
    view: State,
    /// Remembers what the overlay's root hashed, so each record's view root rehashes only what
    /// changed since the last: the paths the records authored since then wrote, or everything once
    /// the overlay is folded again (`None`).
    pager: Pager,
    touched: Option<Vec<Path>>,
    fixes: Vec<Fix>,
    stage: Option<Stage>,
}

/// A snapshot being installed an answer page at a time (§3.4): the state its ops have built so
/// far, which the field's inline bounds keep whole.
struct Stage {
    answer: Vec<u8>,
    seq: u64,
    state: State,
    index: u32,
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
            records: Records::open(keys, prefix)?,
            view,
            pager: Pager::remembering(),
            touched: None,
            fixes: Vec::new(),
            stage: None,
        };
        field.refresh(writer)?;
        Ok(field)
    }

    /// Hands each entry under `prefix`, keyed by a seq, to `visit`.
    fn scan(
        keys: &Keys<'_>,
        prefix: &[u8],
        visit: &mut dyn FnMut(u64, &[u8]),
    ) -> Result<(), StorageError> {
        let mut malformed = false;
        keys.visit(
            Bound::Included(prefix),
            Bound::Excluded(Prefix::end(prefix).as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| match key
                .get(prefix.len()..)
                .and_then(|rest| <[u8; 8]>::try_from(rest).ok())
            {
                Some(seq) => visit(u64::from_be_bytes(seq), bytes),
                None => malformed = true,
            },
        )?;
        if malformed {
            return Err(broken("a key past its seq"));
        }
        Ok(())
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

    /// The root of the view a record authored now stands on (§4.4): the overlay's visible root.
    pub(crate) fn view(&mut self) -> [u8; 32] {
        let root = match self.touched.take() {
            Some(touched) => self.pager.rehash(&self.view, &touched),
            None => self.pager.root(&self.view),
        };
        self.touched = Some(Vec::new());
        root
    }

    /// The field's next tick.
    const fn tick(&mut self) -> u64 {
        let tick = self.meta.tick;
        self.meta.tick += 1;
        tick
    }

    /// The pending records the overlay folds: every one but the doomed, those authored, directly
    /// or through others, on a refused record's prediction, whose ranks mean nothing without it
    /// (§2.8).
    fn live(&self) -> Vec<(u64, &Pending)> {
        self.records
            .all()
            .filter(|(_, held)| held.pending() && held.doomed.is_none())
            .collect()
    }

    /// The seq the branch starts past (§4.4's floor fixpoint): below every given record's base,
    /// and every base an own entry it replays as authored stood on.
    fn chain<'p>(&self, records: impl Iterator<Item = &'p Pending>) -> Option<u64> {
        let mut chain = records.map(|held| held.base).min()?;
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

    /// The overlay and its repairs, folded again from the canonical state.
    fn refresh(&mut self, writer: Option<Writer>) -> Result<(), StorageError> {
        let (view, fixes) = self.fold(writer, None, &self.live())?;
        self.view = view;
        self.fixes = fixes;
        self.touched = None;
        Ok(())
    }

    /// The canonical state at seq `at` (as it stands when `None`) with `records` folded in, and
    /// the repairs the fold made.
    /// A record whose prediction names what the fold no longer holds (the record it stood on
    /// went another way) leaves the fold as a doomed one does, and the fold runs again without
    /// it: at most once a record.
    fn fold(
        &self,
        writer: Option<Writer>,
        at: Option<u64>,
        records: &[(u64, &Pending)],
    ) -> Result<(State, Vec<Fix>), StorageError> {
        let mut skip = BTreeSet::new();
        loop {
            match self.attempt(writer, at, records, &skip)? {
                Ok(folded) => return Ok(folded),
                Err(counter) => {
                    skip.insert(counter);
                }
            }
        }
    }

    /// One fold, or the record it could not place.
    fn attempt(
        &self,
        writer: Option<Writer>,
        at: Option<u64>,
        records: &[(u64, &Pending)],
        skip: &BTreeSet<u64>,
    ) -> Result<Result<(State, Vec<Fix>), u64>, StorageError> {
        let records: Vec<(u64, &Pending)> = records
            .iter()
            .filter(|(counter, _)| !skip.contains(counter))
            .copied()
            .collect();
        let mut state = match at {
            Some(seq) => self
                .bases
                .get(&seq)
                .ok_or_else(|| broken("no pinned base"))?
                .clone(),
            None => self.canonical.clone(),
        };
        let (Some(writer), Some(floor)) =
            (writer, self.chain(records.iter().map(|(_, held)| *held)))
        else {
            return Ok(Ok((state, Vec::new())));
        };
        let start = self
            .bases
            .get(&floor)
            .ok_or_else(|| broken("no pinned base"))?;
        let mut lanes = Lanes::new(start, writer);
        for row in self
            .rows
            .iter()
            .filter(|row| row.seq > floor && at.is_none_or(|at| row.seq <= at))
        {
            lanes.row(row);
        }
        let mut fixes = Vec::new();
        let mut scratch = Vec::new();
        for (counter, pending) in records {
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
    /// `written` is the overlay. The record stands on the whole overlay, so it folds onto the
    /// overlay alone: the authoring costs the value and the record, never the records pending
    /// before it.
    pub(crate) fn edit(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<Edit>>, StorageError> {
        let edits = Diff::edits(&self.view, written, writer, clock).map_err(engine)?;
        if edits.is_empty() {
            return Ok(None);
        }
        let seq = self.meta.seq;
        if !self.bases.contains_key(&seq) {
            staged.put(
                Prefix::at(&prefix.bases, seq),
                Codec::state(&self.canonical),
            );
            self.bases.insert(seq, self.canonical.clone());
        }
        let authored = self.tick();
        let record = Pending {
            base: seq,
            clock,
            edits: edits.clone(),
            fixes: self.fixes.clone(),
            authored,
            ..Pending::default()
        };
        // Lanes pinned at the overlay hold it as their placeholders, so the record's ranks are
        // theirs and it renders as written, and the sequencer's laws settle it as any fold does.
        // Its stored repairs are already in the overlay, so this integration replays none.
        let mut view = self.view.clone();
        let mut fixes = Vec::new();
        Lanes::new(&self.view, writer)
            .integrate(
                &mut view,
                &Own {
                    fixes: Vec::new(),
                    ..Self::own(writer, counter, &record)
                },
                VIEW + counter,
                true,
                Some(None),
                &mut Vec::new(),
                &mut fixes,
            )
            .map_err(engine)?;
        if let Some(touched) = &mut self.touched {
            touched.extend(edits.iter().map(|edit| edit.path.clone()));
            touched.extend(fixes.iter().map(|fix| fix.path.clone()));
        }
        self.view = view;
        self.fixes.extend(fixes);
        self.records.put(prefix, staged, counter, record);
        Ok(Some(edits))
    }

    /// The field as the device rendered it right after record `counter`'s write: the canonical
    /// state it was authored on, with every record that stood in the overlay then and its own
    /// write folded in, whether or not those records have settled or been doomed since.
    fn image(&self, writer: Option<Writer>, counter: u64) -> Result<Value, StorageError> {
        let record = self
            .records
            .get(counter)
            .ok_or_else(|| broken("a record's after-image"))?;
        let mut records: Vec<(u64, &Pending)> = self
            .records
            .all()
            .take_while(|(held, _)| *held < counter)
            .filter(|(_, held)| held.stood(record.authored))
            .collect();
        records.push((counter, record));
        Ok(self
            .fold(writer, Some(record.base), &records)?
            .0
            .render(&[]))
    }

    /// Archives pending record `counter`'s after-image (§2.7). Answers whether it was pending
    /// here.
    fn archive(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.records.pending(counter).is_none() {
            return Ok(false);
        }
        let image = self.image(writer, counter)?;
        staged.put(prefix.archived(counter), image.encode());
        self.meta.archived += 1;
        Ok(true)
    }

    /// A record that settled without merging: its after-image archived, and, when it stood in
    /// the overlay, every pending record authored after it doomed, since each stood on its
    /// prediction. Answers whether it was pending here.
    pub(crate) fn refuse(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        let Some(record) = self.records.pending(counter) else {
            return Ok(false);
        };
        let live = record.doomed.is_none();
        let image = self.image(writer, counter)?;
        let tick = self.tick();
        self.records.update(prefix, staged, counter, &mut |held| {
            held.settled = Some(tick);
        });
        if live {
            let doomed: Vec<u64> = self
                .records
                .after(counter)
                .filter(|(_, held)| held.pending() && held.doomed.is_none())
                .map(|(held, _)| held)
                .collect();
            for held in doomed {
                self.records
                    .update(prefix, staged, held, &mut |held| held.doomed = Some(tick));
            }
        }
        staged.put(prefix.archived(counter), image.encode());
        self.meta.archived += 1;
        self.forget(prefix, staged);
        self.refresh(writer)?;
        Ok(true)
    }

    /// Records `moved` (each counter with its write's first clock as authored again) take
    /// their new clocks, and every id they minted is renamed in what they and the records after
    /// them name; the overlay is folded again.
    pub(crate) fn reclock(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        for (counter, clock) in moved {
            self.records.update(prefix, staged, *counter, &mut |held| {
                held.clock = *clock;
                renames.edits(&mut held.edits);
                renames.fixes(&mut held.fixes);
            });
        }
        self.refresh(writer)
    }

    /// Drops what nothing replays again: the settled records no pending record's after-image
    /// replays (each pending record authored after one and before it settled), the bases below
    /// the floor of what is left, and the entries at or below it.
    fn forget(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let mut oldest: Option<u64> = None;
        let mut gone = Vec::new();
        for (counter, held) in self.records.all().rev() {
            if held.pending() {
                oldest = Some(oldest.map_or(held.authored, |tick| tick.min(held.authored)));
            } else if oldest.is_none_or(|tick| held.settled.is_some_and(|settled| settled <= tick))
            {
                gone.push(counter);
            }
        }
        for counter in gone {
            self.records.remove(prefix, staged, counter);
        }
        let floor = self
            .chain(self.records.all().map(|(_, held)| held))
            .unwrap_or(self.meta.seq);
        let below: Vec<u64> = self.bases.range(..floor).map(|(seq, _)| *seq).collect();
        for seq in below {
            self.bases.remove(&seq);
            staged.delete(Prefix::at(&prefix.bases, seq));
        }
        if self.records.all().next().is_none() {
            for seq in std::mem::take(&mut self.bases).into_keys() {
                staged.delete(Prefix::at(&prefix.bases, seq));
            }
        }
        let kept = self.rows.partition_point(|row| row.seq <= floor);
        for row in self.rows.drain(..kept) {
            staged.delete(Prefix::at(&prefix.rows, row.seq));
        }
    }

    /// Stage one page of snapshot answer `answer` at `seq` (§3.4): each page an entry of the
    /// ops that build the field's visible state from empty, applied in order to a state held
    /// until the last page (`root` given), which checks `root` and installs it: the canonical
    /// state, its entries and bases dropped, and the pending records carried over (§2.7), those
    /// in `held` leaving and every other one authored again as written on the snapshot. Answers,
    /// on the last page, the records it holds, or `Err` with what did not check, nothing staged.
    #[expect(clippy::too_many_arguments, reason = "an answer page's whole place")]
    pub(crate) fn stage(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<[u8; 32]>,
        held: &[u64],
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        if self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.answer != answer || stage.seq != seq)
        {
            self.stage = Some(Stage {
                answer: answer.to_vec(),
                seq,
                state: State::new(self.meta.kind.clone()),
                index: 0,
            });
        }
        let stage = self.stage.as_mut().ok_or_else(|| broken("a stage"))?;
        for bytes in pages {
            let entry = Entry::decode(bytes).map_err(|refusal| refused(&refusal))?;
            for canon in &entry.ops {
                match stage.state.apply(canon, (seq, stage.index)) {
                    Ok(()) => stage.index += 1,
                    Err(sequence::Error::Mismatch(what)) => {
                        self.stage = None;
                        return Ok(Err(what));
                    }
                    Err(error) => return Err(engine(error)),
                }
            }
        }
        let Some(root) = root else {
            return Ok(Ok(None));
        };
        let Stage { state, .. } = self.stage.take().ok_or_else(|| broken("a stage"))?;
        if Pager::default().root(&state) != root {
            return Ok(Err("the snapshot's root".to_owned()));
        }
        staged.put(prefix.state.clone(), Codec::state(&state));
        staged.range(prefix.rows.clone(), Prefix::end(&prefix.rows));
        staged.range(prefix.bases.clone(), Prefix::end(&prefix.bases));
        self.rows.clear();
        self.bases.clear();
        self.canonical = state;
        self.meta.seq = seq;
        let placed: BTreeSet<u64> = held.iter().copied().collect();
        let pending: Vec<(u64, Pending)> = self
            .records
            .all()
            .filter(|(_, record)| record.pending())
            .map(|(counter, record)| (counter, record.clone()))
            .collect();
        self.records.clear(prefix, staged);
        let mut held = Vec::new();
        for (counter, record) in pending {
            if placed.contains(&counter) {
                held.push(counter);
                continue;
            }
            let authored = self.tick();
            self.records.put(
                prefix,
                staged,
                counter,
                Pending {
                    base: seq,
                    clock: record.clock,
                    edits: record.edits,
                    authored,
                    reauthored: true,
                    ..Pending::default()
                },
            );
        }
        if self.records.count() > 0 {
            staged.put(
                Prefix::at(&prefix.bases, seq),
                Codec::state(&self.canonical),
            );
            self.bases.insert(seq, self.canonical.clone());
        }
        self.refresh(writer)?;
        Ok(Ok(Some(held)))
    }

    /// Install one answer page of canonical entries (§4.1): apply each entry's ops by visible
    /// rank, checking expected ids, and check the root after the last. A page that does not
    /// continue the field, or whose ids or root do not hold, writes nothing, and the caller drops
    /// this resident copy. A Head entry for one of this replica's records is its branch's own, as
    /// the deployment wrote it (`heads`, by seq), as the deployment's `B` folds it for the
    /// writer's later records.
    pub(crate) fn answer(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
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
            // The deployment's write for a record of this replica it answered Head: the record,
            // shown as written until now, leaves for it.
            let mut head = None;
            if let (Some(writer), Some((of, counter))) = (author, entry.head_of) {
                if of == writer {
                    let written = heads
                        .get(&entry.seq)
                        .ok_or_else(|| broken("a Head entry without its record"))?;
                    // A record authored below a snapshot the device installed since stands on a
                    // state it no longer holds: its branch reads the entry as another writer's.
                    head = self
                        .bases
                        .contains_key(&written.base)
                        .then(|| written.clone());
                    if self.archive(prefix, staged, author, counter)? {
                        own.push(counter);
                        let tick = self.tick();
                        self.records.update(prefix, staged, counter, &mut |held| {
                            held.settled = Some(tick);
                        });
                    }
                }
            }
            let mine = match author {
                Some(writer) if writer == entry.writer => self
                    .records
                    .pending(entry.counter)
                    .map(|pending| Self::own(writer, entry.counter, pending)),
                _ => None,
            };
            if mine.is_some() {
                own.push(entry.counter);
                let tick = self.tick();
                self.records
                    .update(prefix, staged, entry.counter, &mut |held| {
                        held.settled = Some(tick);
                    });
            }
            rows.push(Row {
                seq: entry.seq,
                writer: entry.writer,
                counter: entry.counter,
                head_of: entry.head_of,
                ops: entry.ops.clone(),
                own: mine.or(head),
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
        self.refresh(author)?;
        Ok(Fed::Applied { seq, own })
    }
}
