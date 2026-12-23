//! docs/spec/fields/base.yaml, Device

use crate::error::StorageError;
use crate::held::fine::Lookup;
use crate::held::record::{Dot, Mutation, Place};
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

use super::{Base, Containers, Docs, Draft, Kept, Layer, Rank, Shown, Traces, merge};
#[cfg(feature = "counters")]
use super::{Room, Tables};
use std::collections::{BTreeMap, BTreeSet};

impl Containers {
    pub(super) fn note(&mut self, traced: &Traces) {
        for run in traced.docs.chunk_by(|a, b| a.0 == b.0) {
            let Some(&(dot, _, _)) = run.first() else {
                continue;
            };
            let readings = run
                .iter()
                .filter(|(_, _, doc)| Lookup::decode(doc).is_some())
                .count();
            let rank = self.rank_of(dot);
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
                match Lookup::decode(&doc) {
                    Some(reading) => self.note_reading(dot, at, reading),
                    None => self.readers.note(rank, dot, (at, doc)),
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
                self.note_reading(dot, at, Lookup::Name(name, touch));
            }
        }
    }

    pub(super) fn shared(&self, at: usize, name: &Arc<[u8]>) -> Arc<[u8]> {
        Arc::clone(self.fine.held(at, name).unwrap_or(name))
    }

    pub(super) fn recycle(&mut self, mut traced: Box<Traces>) {
        traced.empty();
        self.traces = Some(traced);
    }

    pub(super) fn note_reading(&mut self, dot: Dot, at: usize, reading: Lookup) {
        if let Some(rank) = self.pending(dot).map(|record| self.rank(record))
            && let Some((rank, (at, reading))) = self.readers.note_reading(rank, dot, at, reading)
        {
            self.fine.file(rank, dot, *at, reading);
        }
    }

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

    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) {
        self.unkeep();
        if let Some((was, readings)) = self.readers.refile(dot, rank) {
            for (at, reading) in readings {
                self.fine.unfile(was, dot, *at, reading);
                self.fine.file(rank, dot, *at, reading);
            }
        }
    }

    /// docs/spec/fields/log.yaml, Paged
    pub(super) fn reshape(&mut self, at: usize) -> Result<(), StorageError> {
        let head = &self
            .containers
            .get(&at)
            .ok_or_else(|| lost("container"))?
            .head;
        let view = self.view.entry(at).or_default();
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

    /// docs/spec/fields/held.yaml, Moved
    pub fn moved(&mut self) -> Result<bool, StorageError> {
        self.fresh()?;
        Ok(self.shifted.take())
    }

    /// docs/spec/fields/held.yaml, Moved
    pub fn stale(&self) {
        self.shifted.set(true);
    }

    /// docs/spec/fields/log.yaml, Viewed
    pub fn read(&mut self) -> Result<Value, StorageError> {
        self.fresh()?;
        fold::render(&self.kind, &self.shown(&self.view)).map_err(crate::fields::engine)
    }

    /// docs/spec/fields/base.yaml, Device
    pub fn based(&mut self, version: u64, client: u32) -> Result<Value, StorageError> {
        self.fresh()?;
        let windowed = self.base(version, client)?;
        fold::render(&self.kind, &self.under(windowed)).map_err(crate::fields::engine)
    }

    /// docs/spec/fields/base.yaml, Device
    pub(super) const fn sees(version: u64, client: u32, of: u32, sequence: u64) -> bool {
        sequence <= version || of == client
    }

    /// docs/spec/fields/base.yaml, Device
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

    /// docs/spec/fields/base.yaml, Device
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
                    &Layer::new(),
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

    /// docs/spec/fields/merge.yaml, Last; docs/spec/fields/base.yaml, Device
    pub(super) fn visible<'a>(
        &self,
        records: Vec<&'a Draft>,
        pending: bool,
    ) -> Vec<(Rank, &'a Draft)> {
        let mut ranked: Vec<(Rank, &Draft)> = records
            .into_iter()
            .map(|record| (record.frame_rank(), record))
            .collect();
        let mut own: Vec<&mut (Rank, &Draft)> = ranked
            .iter_mut()
            .filter(|(_, record)| record.dot().place == Place::Own)
            .collect();
        own.sort_unstable_by_key(|(_, record)| std::cmp::Reverse(record.counter));
        let mut lender = None;
        for entry in own {
            if entry.1.room().is_some() {
                lender = Some(entry.0);
                continue;
            }
            let above = pending
                .then(|| self.records.above(entry.1.counter))
                .flatten();
            if let Some(rank) = lender.into_iter().chain(above).min() {
                entry.0 = rank;
            }
        }
        ranked
    }

    /// docs/spec/fields/base.yaml, Device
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

    /// docs/spec/fields/base.yaml, Device
    pub(super) fn taken(
        &self,
        version: u64,
        seen: &dyn Fn(&Draft) -> bool,
    ) -> Result<(Base, Option<Rank>), StorageError> {
        let mut base = Base {
            over: Layer::new(),
            before: Layer::new(),
            window: BTreeSet::new(),
            folded: 0,
        };
        let landings = || self.retained.range(version + 1..);
        let landed =
            || landings().flat_map(|(_, landing)| landing.folded.iter().map(|record| &**record));
        let pending = || self.records.values().chain(self.foreign.values());
        for (_, landing) in landings() {
            let changed = landing.replaced.iter().map(|(at, _)| *at);
            base.window
                .extend(changed.chain(landing.undo.iter().map(|each| each.at)));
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
        let mut undo: BTreeMap<usize, Vec<Op>> = BTreeMap::new();
        for (_, landing) in landings().rev() {
            for (at, docs) in &landing.replaced {
                merge(base.over.entry(*at).or_default(), docs);
                undo.remove(at);
            }
            for each in &landing.undo {
                let kind = self.containers.get(&each.at).map(|held| &held.kind);
                undo.entry(each.at)
                    .or_default()
                    .extend(each.ops(kind)?.iter().cloned());
            }
        }
        let edits: Vec<Edited> = undo
            .into_iter()
            .filter(|(_, ops)| !ops.is_empty())
            .filter_map(|(at, ops)| {
                Some(Edited {
                    address: self.containers.get(&at)?.address.clone(),
                    ops,
                })
            })
            .collect();
        base.before = base
            .over
            .iter()
            .filter(|(_, over)| !over.router.entries().is_empty())
            .filter_map(|(at, over)| {
                let head = &self.containers.get(at)?.head;
                Some((
                    *at,
                    Docs {
                        maps: head.maps.before(&over.router),
                        ..Docs::default()
                    },
                ))
            })
            .collect();
        let undone = Draft::new(0, Mutation::default(), 0, 0, edits);
        let visible = landed().chain(pending()).filter(|record| seen(record));
        let mut ranked: Vec<(Rank, &Draft)> = self
            .visible(visible.collect(), false)
            .into_iter()
            .filter(|(_, record)| self.edits_in(record, &base.window))
            .collect();
        ranked.sort_by_key(|(rank, record)| (*rank, record.dot()));
        base.folded = ranked.len() as u64;
        let last = ranked.last().map(|(rank, _)| *rank);
        let records: Vec<&Draft> = std::iter::once(&undone)
            .chain(ranked.into_iter().map(|(_, record)| record))
            .collect();
        self.fold_into(
            &base.before,
            &Layer::new(),
            &mut base.over,
            &records,
            &mut Traces::default(),
        )?;
        Ok((base, last))
    }

    /// docs/spec/fields/base.yaml, Device
    pub(super) fn unkeep(&mut self) {
        self.kept = None;
    }

    pub(super) fn counted(&mut self, windowed: bool) {
        if let (true, Some(kept)) = (windowed, &self.kept)
            && !kept.base.window.is_empty()
        {
            self.folds.bases += 1;
            self.folds.based += kept.base.folded;
            self.folds.pending += (self.records.len() + self.foreign.len()) as u64;
        }
    }

    fn edits_in(&self, record: &Draft, window: &BTreeSet<usize>) -> bool {
        record.edits.iter().any(|edited| {
            self.slot_in(record, edited)
                .is_some_and(|at| window.contains(&at))
        })
    }

    fn spread(&self, record: &Draft, window: &mut BTreeSet<usize>) -> bool {
        let mut grew = false;
        for edited in &record.edits {
            if let Some(at) = self.slot_in(record, edited) {
                grew |= window.insert(at);
            }
        }
        grew
    }

    pub(super) fn under(&self, windowed: bool) -> Shown<'_> {
        let base = self
            .kept
            .as_ref()
            .filter(|_| windowed)
            .map(|kept| &kept.base);
        self.over(base)
    }

    pub(super) fn over<'a>(&'a self, base: Option<&'a Base>) -> Shown<'a> {
        let mut shown = self.stacked(&|at| match base {
            Some(base) if base.window.contains(&at) => [base.over.get(&at), None],
            _ => [self.view.get(&at), None],
        });
        // docs/spec/fields/log.yaml, Repointed
        for (at, was) in base.iter().flat_map(|base| {
            base.before
                .iter()
                .filter(|(at, _)| base.window.contains(at))
        }) {
            if let Some(viewed) = shown.views.get_mut(at) {
                viewed.maps = &was.maps;
            }
        }
        shown
    }

    /// docs/spec/fields/base.yaml, Device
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
            .placed_at
            .range((version.saturating_add(1), Dot::own(i64::MIN))..)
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

    #[cfg(feature = "counters")]
    pub fn refolded(&self) -> Result<(Value, usize), StorageError> {
        let mut over = Layer::new();
        self.fold_into(
            &Layer::new(),
            &Layer::new(),
            &mut over,
            &self.ranked(),
            &mut Traces::default(),
        )?;
        let (shown, again) = (self.shown(&self.view), self.shown(&over));
        let mut apart = 0;
        for (at, held) in &self.containers {
            let content = &held.content;
            if *content == Content::Keyed {
                let slots = |docs: Option<&Vec<&Slots>>| -> FxHashMap<Arc<[u8]>, Slot> {
                    docs.into_iter()
                        .flatten()
                        .flat_map(|slots| slots.entries.iter())
                        .map(|slot| (Arc::clone(&slot.name), slot.clone()))
                        .collect()
                };
                let (held, folded) = (
                    slots(shown.views.get(at).map(|viewed| &viewed.slots)),
                    slots(again.views.get(at).map(|viewed| &viewed.slots)),
                );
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
            let (held, folded) = (
                nodes(shown.views.get(at).map(|viewed| &viewed.ids)),
                nodes(again.views.get(at).map(|viewed| &viewed.ids)),
            );
            apart += held
                .iter()
                .filter(|(id, node)| folded.get(*id) != Some(*node))
                .count();
            apart += folded.keys().filter(|id| !held.contains_key(*id)).count();
        }
        let value = fold::render(&self.kind, &again).map_err(crate::fields::engine)?;
        Ok((value, apart))
    }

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

    #[cfg(feature = "counters")]
    pub fn freshen(&mut self) -> Result<(), StorageError> {
        self.fresh()
    }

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
