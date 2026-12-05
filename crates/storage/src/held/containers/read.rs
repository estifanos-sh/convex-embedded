//! The reads the view traces, and its reads of a client's base and edits.

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::record::{Dot, Mutation};
use crate::held::session;
use crate::held::view::lost;
#[cfg(feature = "counters")]
use rustc_hash::FxHashMap;
#[cfg(feature = "counters")]
use sequence::chunk::fold::Content;
use sequence::chunk::fold::{self, Edited};
use sequence::chunk::items::Index;
#[cfg(feature = "counters")]
use sequence::chunk::items::{Ids, ItemId};
use sequence::chunk::key::Who;
use sequence::chunk::keyed::Directory;
#[cfg(feature = "counters")]
use sequence::chunk::keyed::{Slot, Slots};
use sequence::chunk::op::Op;
use sequence::chunk::router::Router;
use std::sync::Arc;
use value::Value;

use super::{Base, Containers, Docs, Draft, Kept, Rank, Shown, Traces, merge};
#[cfg(feature = "counters")]
use super::{Room, Tables};

impl Containers {
    /// The documents each record's fold read, kept beside it.
    pub(super) fn note(&mut self, traced: &Traces) {
        for run in traced.docs.chunk_by(|a, b| a.0 == b.0) {
            let Some(&(dot, _, _)) = run.first() else {
                continue;
            };
            let readings = run
                .iter()
                .filter(|(_, _, doc)| Reading::decode(doc).is_some())
                .count();
            let rank = self.rank_of(dot);
            let placed = self.placed_at(dot);
            let reads = run.len() - readings;
            let readings = if self.pending(dot).is_some() {
                readings
            } else {
                0
            };
            #[cfg(feature = "counters")]
            let reserving = crate::Phase::enter("note: reserve");
            self.readers.reserve(rank, dot, reads, readings);
            #[cfg(feature = "counters")]
            drop(reserving);
            for &(_, at, doc) in run {
                match Reading::decode(&doc) {
                    Some(reading) => self.note_reading(dot, at, reading),
                    None => self.readers.note(rank, dot, (at, doc), placed),
                }
            }
        }
        for (dot, _, range) in &traced.spans {
            if self.pending(*dot).is_some() {
                let rank = self.rank_of(*dot);
                self.readers.reserve(rank, *dot, 0, range.len());
            }
        }
        for (dot, at, name, touch) in traced.each() {
            if self.pending(dot).is_some() {
                let name = self.shared(at, name);
                self.note_reading(dot, at, Reading::Name(name, touch));
            }
        }
    }

    /// `name` of container `at` as the fine index or the resets keep it, shared with every record
    /// that touched or reset it before, kept once.
    pub(super) fn shared(&self, at: usize, name: &Arc<[u8]>) -> Arc<[u8]> {
        let held = self
            .fine
            .held(at, name)
            .or_else(|| self.frames.resets.names.held((at, false), name));
        Arc::clone(held.unwrap_or(name))
    }

    /// `traced`, noted, emptied and kept for the next fold: its buffers keep their capacity, so a
    /// placement allocates none for what its fold read.
    pub(super) fn recycle(&mut self, mut traced: Box<Traces>) {
        traced.empty();
        self.traces = Some(traced);
    }

    pub(super) fn note_reading(&mut self, dot: Dot, at: usize, reading: Reading) {
        if let Some(rank) = self.pending(dot).map(|record| self.rank(record))
            && let Some((rank, (at, reading))) = self.readers.note_reading(rank, dot, at, reading)
        {
            self.fine.file(rank, dot, *at, reading);
        }
    }

    /// The documents a record's fold read, no longer kept beside it: the kept `unnoted` buffer
    /// holds them until the next record leaves.
    pub(super) fn unnote(&mut self, dot: Dot) {
        self.folds.items.loose.remove(&dot);
        self.unnoted.clear();
        let Some((rank, readings)) = self.readers.unnote(dot, &mut self.unnoted) else {
            return;
        };
        for (at, reading) in &readings {
            self.fine.unfile(rank, dot, *at, reading);
        }
    }

    /// Record `dot` ranks `rank` from now on, in the read index and the fine one alike.
    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) {
        self.unkeep();
        if let Some((was, readings)) = self.readers.refile(dot, rank) {
            for (at, reading) in readings {
                self.fine.unfile(was, dot, *at, reading);
                self.fine.file(rank, dot, *at, reading);
            }
        }
    }

    /// Container `at`'s router, index and directory in the view: the head's, each entry of a
    /// document the view holds as the view's fold writes it (docs/spec/fields/log.yaml, Paged:
    /// a device's fold writes no new incarnation, so the head names every document it holds);
    /// none when it holds no document of the container.
    pub(super) fn reshape(&mut self, at: usize) -> Result<(), StorageError> {
        let head = self.head.get(at).ok_or_else(|| lost("container"))?;
        let view = self.view.get_mut(at).ok_or_else(|| lost("container"))?;
        if view.chunks.is_empty() && view.ids.is_empty() && view.slots.is_empty() {
            view.router = Router::default();
            view.index = Index::default();
            view.directory = Directory::default();
            return Ok(());
        }
        let mut router = head.router.clone();
        for (inc, chunk) in &view.chunks {
            let chars = u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX);
            router
                .entry(*inc, |entry| {
                    entry.version = 0;
                    entry.chars = chars;
                })
                .map_err(crate::fields::engine)?;
        }
        let mut index = head.index.clone();
        for (number, ids) in &view.ids {
            let entries = u32::try_from(ids.entries.len()).unwrap_or(u32::MAX);
            index
                .shelf(*number, |counted| {
                    counted.version = 0;
                    counted.entries = entries;
                })
                .map_err(crate::fields::engine)?;
        }
        let mut directory = head.directory.clone();
        for (number, slots) in &view.slots {
            let entries = u32::try_from(slots.entries.len()).unwrap_or(u32::MAX);
            directory
                .shelf(*number, |filed| {
                    filed.version = 0;
                    filed.entries = entries;
                })
                .map_err(crate::fields::engine)?;
        }
        view.router = router;
        view.index = index;
        view.directory = directory;
        Ok(())
    }

    /// Whether its view moved since this last answered, once what moved under it folds again: a
    /// fold wrote it, or a document of it went back to the head's. A landing moves the head,
    /// which its sequence shows.
    pub fn moved(&mut self) -> Result<bool, StorageError> {
        self.fresh()?;
        Ok(self.shifted.take())
    }

    /// Its row may not show its view: the next pass that names it renders it.
    pub fn stale(&self) {
        self.shifted.set(true);
    }

    /// The field's plain value as the device shows it: head ⊕ pending.
    pub fn read(&mut self) -> Result<Value, StorageError> {
        self.fresh()?;
        fold::render(&self.kind, &self.shown(&self.view)).map_err(crate::fields::engine)
    }

    /// The field's plain value as `client`'s base at `version` shows it ([`Containers::base`]).
    pub fn based(&mut self, version: u64, client: u32) -> Result<Value, StorageError> {
        self.fresh()?;
        let windowed = self.base(version, client)?;
        fold::render(&self.kind, &self.under(windowed)).map_err(crate::fields::engine)
    }

    /// The field's value as the deployment last answered it.
    pub fn head_value(&self) -> Result<Value, StorageError> {
        fold::render(&self.kind, &self.shown(&[])).map_err(crate::fields::engine)
    }

    /// Whether `client` sees a call of `of` committed at `sequence` in its base at `version`.
    pub(super) const fn sees(version: u64, client: u32, of: u32, sequence: u64) -> bool {
        sequence <= version || of == client
    }

    /// B(`version`, `client`) (build5.md §9.1) laid on the view: the window's containers folded
    /// again, the rest the view's (`lean/Embedded/Rebase.lean`, `rebase_window`), kept for the
    /// client's next call past the same version (docs/spec/fields/base.yaml, Device). Whether the
    /// call has a window: one with none is the view's, and allocates nothing. A kept base takes
    /// the records laid since, in rank order past every one it folded, while none of them widens
    /// its window; anything else that moved under it dropped it ([`Containers::unkeep`]), and it
    /// is folded again.
    pub(super) fn base(&mut self, version: u64, client: u32) -> Result<bool, StorageError> {
        if self.window(version, client) == 0 {
            if self.kept.as_ref().is_some_and(|kept| kept.client == client) {
                self.kept = None;
            }
            return Ok(false);
        }
        if let Some(mut kept) = self.kept.take()
            && kept.version == version
            && kept.client == client
            && self.extend(&mut kept)?
        {
            self.kept = Some(kept);
            return Ok(true);
        }
        let kept = self.rebase(version, client)?;
        self.folds.rebased += 1;
        self.kept = Some(Box::new(kept));
        Ok(true)
    }

    /// `kept` past the records laid since it stood, each one its client sees that edits its
    /// window folded over it: whether it took them all, none widening the window, ranking below
    /// a record it folded or refused by the fold.
    fn extend(&self, kept: &mut Kept) -> Result<bool, StorageError> {
        let laid: Vec<&Draft> = self
            .records
            .values()
            .rev()
            .take_while(|record| record.sequence > kept.at)
            .collect();
        let mut window = kept.base.window.clone();
        let mut records = Vec::with_capacity(laid.len());
        let mut last = kept.last;
        for record in laid.into_iter().rev() {
            let seen = Self::sees(kept.version, kept.client, record.client, record.sequence);
            if seen && !self.edits_in(record, &window) {
                continue;
            }
            let rank = self.rank(record);
            if self.spread(record, &mut window) || (seen && last.is_some_and(|last| rank <= last)) {
                return Ok(false);
            }
            if seen {
                last = Some(rank);
                records.push(record);
            }
        }
        if !records.is_empty()
            && self
                .fold_into(
                    &kept.base.before,
                    &[],
                    &mut kept.base.over,
                    &records,
                    &mut Traces::default(),
                )?
                .is_some()
        {
            return Ok(false);
        }
        kept.base.folded = records.len() as u64;
        kept.at = self.sequence;
        kept.last = last;
        Ok(true)
    }

    /// B(`version`, `client`) folded from the head. The window holds each container a landing
    /// past `version` changed, and those of every record a landing past it folded or the client
    /// did not see, closed so that a record the client saw edits only the window's containers or
    /// none. Each of those is taken back over the head, newest landing first, a sequence
    /// container's by the ops that undo it and a keyed one's by the docs it replaced, and over
    /// that every record the client saw that edits one, in rank order.
    fn rebase(&self, version: u64, client: u32) -> Result<Kept, StorageError> {
        let (base, last) = self.taken(version, &|record| {
            Self::sees(version, client, record.client, record.sequence)
        })?;
        Ok(Kept {
            version,
            client,
            at: self.sequence,
            last,
            base,
        })
    }

    /// The containers as they stood at sequence `version` to the records `seen` names: the head
    /// taken back over every landing past it and the records it names folded over that, those
    /// pending and those that left since, as [`Containers::rebase`] lays them; and the rank of
    /// the last it folded.
    pub(super) fn taken(
        &self,
        version: u64,
        seen: &dyn Fn(&Draft) -> bool,
    ) -> Result<(Base, Option<Rank>), StorageError> {
        let mut base = Base {
            over: vec![Docs::default(); self.head.len()],
            before: Vec::new(),
            window: vec![false; self.head.len()],
            folded: 0,
        };
        let landings = || self.retained.range(version + 1..);
        let landed =
            || landings().flat_map(|(_, landing)| landing.folded.iter().map(|record| &**record));
        let pending = || {
            self.records
                .values()
                .chain(self.foreign.values().filter(|record| !record.hidden))
        };
        for (_, landing) in landings() {
            let changed = landing.replaced.iter().map(|(at, _)| *at);
            for at in changed.chain(landing.undo.iter().map(|each| each.at)) {
                if let Some(slot) = base.window.get_mut(at) {
                    *slot = true;
                }
            }
        }
        for record in landed()
            .filter(|record| seen(record))
            .chain(pending().filter(|record| !seen(record)))
        {
            self.spread(record, &mut base.window);
        }
        let mut grew = true;
        while grew {
            grew = false;
            for record in pending().filter(|record| seen(record)) {
                if self.edits_in(record, &base.window) {
                    grew |= self.spread(record, &mut base.window);
                }
            }
        }
        let mut undo: Vec<Vec<Op>> = vec![Vec::new(); self.head.len()];
        for (_, landing) in landings().rev() {
            for (at, docs) in &landing.replaced {
                if let Some(slot) = base.over.get_mut(*at) {
                    merge(slot, docs);
                }
            }
            for each in &landing.undo {
                if let Some(slot) = undo.get_mut(each.at) {
                    slot.extend(each.ops(&self.kinds)?.iter().cloned());
                }
            }
        }
        let edits: Vec<Edited> = self
            .addresses
            .iter()
            .zip(undo)
            .filter(|(_, ops)| !ops.is_empty())
            .map(|(address, ops)| Edited {
                address: address.clone(),
                ops,
            })
            .collect();
        base.before = base
            .over
            .iter()
            .zip(&self.head)
            .map(|(over, head)| {
                (!over.router.entries().is_empty()).then(|| Docs {
                    maps: head.maps.before(&over.router),
                    ..Docs::default()
                })
            })
            .collect();
        let undone = Draft::new(0, Mutation::default(), 0, 0, edits);
        let mut records: Vec<&Draft> = landed()
            .chain(pending())
            .filter(|record| seen(record) && self.edits_in(record, &base.window))
            .collect();
        records.sort_by_key(|record| self.rank(record));
        base.folded = records.len() as u64;
        let last = records.last().map(|record| self.rank(record));
        records.insert(0, &undone);
        self.fold_into(
            &base.before,
            &[],
            &mut base.over,
            &records,
            &mut Traces::default(),
        )?;
        Ok((base, last))
    }

    /// The kept base no longer stands: the head, a landing past it, or a pending record's rank,
    /// ops or place moved.
    pub(super) fn unkeep(&mut self) {
        self.kept = None;
    }

    /// The call's base counted, when its window held a container.
    pub(super) fn counted(&mut self, windowed: bool) {
        if let (true, Some(kept)) = (windowed, &self.kept)
            && kept.base.window.contains(&true)
        {
            self.folds.bases += 1;
            self.folds.based += kept.base.folded;
            self.folds.pending += (self.records.len() + self.foreign.len()) as u64;
        }
    }

    /// Whether `record` edits a container of `window`.
    fn edits_in(&self, record: &Draft, window: &[bool]) -> bool {
        record.edits.iter().any(|edited| {
            self.addresses
                .iter()
                .position(|address| *address == edited.address)
                .is_some_and(|at| window.get(at).copied().unwrap_or_default())
        })
    }

    /// Every container `record` edits joins `window`: whether one was not in it.
    fn spread(&self, record: &Draft, window: &mut [bool]) -> bool {
        let mut grew = false;
        for edited in &record.edits {
            let at = self
                .addresses
                .iter()
                .position(|address| *address == edited.address);
            if let Some(slot) = at.and_then(|at| window.get_mut(at)) {
                grew |= !*slot;
                *slot = true;
            }
        }
        grew
    }

    /// The containers as the kept base shows them when `windowed`: each of its window from its
    /// fold over the head, the rest from the view.
    pub(super) fn under(&self, windowed: bool) -> Shown<'_> {
        let base = self
            .kept
            .as_ref()
            .filter(|_| windowed)
            .map(|kept| &kept.base);
        self.over(base)
    }

    /// The containers as `base` shows them: each of its window from its fold over the head, the
    /// rest from the view.
    pub(super) fn over<'a>(&'a self, base: Option<&'a Base>) -> Shown<'a> {
        let mut shown = self.stacked(&|at| match base {
            Some(base) if base.window.get(at).copied().unwrap_or_default() => {
                [base.over.get(at), None]
            }
            _ => [self.view.get(at), None],
        });
        // A window's router may be one a landing took the container back to, which the head's
        // maps have since retired past (docs/spec/fields/log.yaml, Repointed): a key of it is
        // read through the maps of that router's time.
        for (at, was) in base.iter().flat_map(|base| {
            base.before
                .iter()
                .enumerate()
                .filter(|(at, _)| base.window.get(*at).copied().unwrap_or_default())
        }) {
            if let (Some(was), Some(maps)) = (was, shown.maps.get_mut(at)) {
                *maps = &was.maps;
            }
        }
        shown
    }

    /// The landings past `version` and the other clients' calls committed past it: when there are
    /// any, the kernel runs the handler again on [`Containers::write`] (build5.md §9.3).
    /// Records commit in counter order at rising sequences, so those past `version` are a
    /// suffix of them, the only ones it steps over.
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        let mut stepped = 0;
        let committed = self
            .records
            .values()
            .rev()
            .take_while(|record| record.sequence > version)
            .inspect(|_| stepped += 1)
            .filter(|record| !Self::sees(version, client, record.client, record.sequence))
            .count();
        self.windowed.set(self.windowed.get() + stepped);
        let placed = self
            .foreign
            .values()
            .filter(|record| !record.hidden && record.sequence > version)
            .count();
        self.retained.range(version + 1..).count() + committed + placed
    }

    pub(super) fn edits(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Vec<Edited>, StorageError> {
        let author = self.author();
        let mut offs = self.offs;
        self.fresh()?;
        let followed = self.followed(written)?;
        let written = followed.as_ref().unwrap_or(written);
        let windowed = self.base(version, client)?;
        self.counted(windowed);
        let mut edits = fold::diff(
            &self.kind,
            &self.under(windowed),
            written,
            author,
            &mut offs,
            false,
        )
        .map_err(crate::fields::engine)?;
        self.offs = offs;
        if self.own.is_none() {
            let own = Who::Index(self.own_index());
            for edited in &mut edits {
                for op in &mut edited.ops {
                    session::rename(op, &mut |who| if who == own { Who::OWN } else { who });
                }
            }
        }
        Ok(edits)
    }

    /// The field's value as one fold of every pending record again over the head shows it, and how
    /// many index entries of the field's trees and names of its keyed containers the view holds
    /// apart from that fold (a node's parent or its heights; a name's entry or floor): what a
    /// gate holds the view to.
    #[cfg(feature = "counters")]
    pub fn refolded(&self) -> Result<(Value, usize), StorageError> {
        let mut over = vec![Docs::default(); self.head.len()];
        self.fold_into(&[], &[], &mut over, &self.ranked(), &mut Traces::default())?;
        let (shown, again) = (self.shown(&self.view), self.shown(&over));
        let mut apart = 0;
        for (at, content) in self.contents.iter().enumerate() {
            if *content == Content::Keyed {
                let slots = |docs: Option<&Vec<&Slots>>| -> FxHashMap<Arc<[u8]>, Slot> {
                    docs.into_iter()
                        .flatten()
                        .flat_map(|slots| slots.entries.iter())
                        .map(|slot| (Arc::clone(&slot.name), slot.clone()))
                        .collect()
                };
                let (held, folded) = (slots(shown.slots.get(at)), slots(again.slots.get(at)));
                apart += held
                    .iter()
                    .filter(|(name, slot)| folded.get(*name) != Some(*slot))
                    .count();
                apart += folded
                    .keys()
                    .filter(|name| !held.contains_key(*name))
                    .count();
            }
            if *content != Content::Tree {
                continue;
            }
            let nodes = |ids: Option<&Vec<&Ids>>| -> FxHashMap<ItemId, Option<sequence::chunk::items::Node>> {
                ids.into_iter()
                    .flatten()
                    .flat_map(|ids| ids.entries.iter())
                    .map(|placed| (placed.id, placed.node.clone()))
                    .collect()
            };
            let (held, folded) = (nodes(shown.ids.get(at)), nodes(again.ids.get(at)));
            apart += held
                .iter()
                .filter(|(id, node)| folded.get(*id) != Some(*node))
                .count();
            apart += folded.keys().filter(|id| !held.contains_key(*id)).count();
        }
        let value = fold::render(&self.kind, &again).map_err(crate::fields::engine)?;
        Ok((value, apart))
    }

    /// The pending tables as allocated, for the bench's floor (`arch/held-floor.md`): the placed
    /// records' and the read index's hashed tables, and the entries of the rank order and the
    /// unsaved records.
    #[cfg(feature = "counters")]
    pub fn tables(&self) -> Tables {
        Tables {
            placed: Room {
                capacity: self.foreign.capacity(),
                slot: size_of::<(Dot, Draft)>(),
            },
            reads: self.readers.room(),
            ranks: size_of::<(Rank, Dot)>(),
            unsaved: size_of::<Dot>(),
        }
    }

    /// What [`Containers::write`] folds again before its diff, alone: what a gate counts apart.
    #[cfg(feature = "counters")]
    pub fn freshen(&mut self) -> Result<(), StorageError> {
        self.fresh()
    }

    /// The diff [`Containers::write`] folds, alone and minting nothing: what a gate counts apart
    /// from its fold.
    #[cfg(feature = "counters")]
    pub fn diffed(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Vec<Edited>, StorageError> {
        let offs = self.offs;
        let edits = self.edits(written, version, client);
        self.offs = offs;
        edits
    }
}
