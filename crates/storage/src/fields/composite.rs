//! A field of any kind but a plain text on the device, over the v2 engine's field
//! (docs/spec/storage/fields/checkpoints.md, Lineage): its canonical version is the field the feed
//! builds, every container with this replica's unexpired overrides and own-authored-delete marks on
//! its own items, held as pages under a generation (`Paged`) and named by its directory; its
//! pending records are their resolved edits, standing on their base and the records before them.
//! The overlay a handler reads is the canonical version with every pending record folded on, as the
//! deployment folds a writer's in-flight records for `B`, kept while records are pending as a
//! text's is (`shared`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use sequence::v2::{Field, Hashes, Key, Mint, Nodes, Placing, Tag, FOLD};
use sequence::{v2, Diff, Entry, Kind, Own, Writer};
use value::Value;

use super::engine;
use super::meta::{Drawn, Meta, Pending};
use super::paged::{Fresh, Paged};
use super::prefix::Prefix;
use super::records::Records;
use super::renames::Renames;
use super::steps::{Item, Step};
use super::writes::Writes;
use super::{Fed, Folding, Standing};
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
    StorageError::Invariant(format!("a snapshot page: {refusal}"))
}

/// A snapshot being installed an answer page at a time, as a text's is (`shared::Stage`).
struct Stage {
    answer: Vec<u8>,
    seq: u64,
    version: u64,
}

/// Where `showed` last stopped, as a text's (`shared::Replay`).
struct Replay {
    on: u64,
    through: Option<u64>,
    bound: u64,
    field: Field,
}

pub(crate) struct Composite {
    pub(crate) meta: Meta,
    pub(crate) records: Records,
    canonical: Field,
    /// Whether the canonical version is read: a field opened on the overlay the store keeps
    /// reads it only once an operation needs it (`unread`), so a read or a write on that overlay
    /// opens one version, not two.
    read: bool,
    overlay: Field,
    /// Whether the overlay was read from the pages the store keeps it in, which it then reads
    /// the rest of its orders from; else it shares the canonical version's.
    drawn: bool,
    stage: Option<Stage>,
    /// The meta as the store last held it: an operation that leaves it writes nothing of it.
    saved: Vec<u8>,
    /// After-images rendered for a read, by the pending record that has no after-image kept:
    /// an after-image never changes while its record is pending, so each is replayed once.
    shown: BTreeMap<u64, Option<Value>>,
    /// The last local write's after-image, only until a refold: a refold may omit refused
    /// predecessors without changing the canonical version the write was authored on.
    tip: Option<u64>,
    /// The writer whose pending records the overlay folds once it is read again, when a step
    /// left it to fold.
    folding: Folding,
    standing: Standing,
    replay: Option<Replay>,
    /// The canonical pages this operation's checkpoint wrote: an overlay drawn in the same
    /// operation reads those it shares from here, since the store holds them only once it commits.
    written: FxHashMap<Key, Arc<Fresh>>,
    /// The canonical version's rows this operation's checkpoint retired: the overlay drawn now
    /// stops reading them, since the next step deletes them.
    retired: FxHashSet<Key>,
}

impl Composite {
    /// The field `meta` describes, read from the store: its overlay, once read, from the pages
    /// the store keeps it in, else its pending records folded on its canonical version, which is
    /// read from its pages once an operation needs it (`unread`).
    pub(crate) fn open(meta: Meta, writer: Option<Writer>) -> Result<Self, StorageError> {
        let kept = meta
            .overlay
            .as_ref()
            .is_some_and(|drawn| drawn.version == meta.version);
        let records = Records::new(meta.tally);
        let saved = meta.encode();
        // Stands in for both versions until `unread` reads the canonical one and `ready` draws the
        // overlay, before either is read.
        let canonical = Field::new(&Kind::Value).map_err(engine)?;
        let mut field = Self {
            meta,
            records,
            overlay: canonical.clone(),
            canonical,
            read: false,
            drawn: false,
            stage: None,
            saved,
            shown: BTreeMap::new(),
            tip: None,
            folding: Folding::Folded,
            standing: Standing::Stored,
            replay: None,
            written: FxHashMap::default(),
            retired: FxHashSet::default(),
        };
        match writer {
            Some(writer) if kept => field.folding = Folding::Kept(writer),
            _ => field.fold(writer),
        }
        Ok(field)
    }

    /// Reads the canonical version from its pages, unless read already.
    fn unread(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<(), StorageError> {
        if !self.read {
            self.canonical = Self::version(
                (keys, prefix),
                &self.meta,
                (&self.meta.tops, Some(&self.meta.lists)),
                self.meta.checkpoint,
                self.meta.version,
            )?;
            self.read = true;
        }
        Ok(())
    }

    /// Canonical version `to`: the checkpoint at `from` its `tops` name, read from its pages,
    /// with the steps logged past it through `to` replayed. With the checkpoint's `lists` its
    /// orders are read only where a step reaches (`Field::lazy`); without, as a pending record's
    /// older checkpoint keeps none, whole.
    fn version(
        (keys, prefix): (&Keys<'_>, &Prefix),
        meta: &Meta,
        (tops, lists): (&[u8], Option<&[u8]>),
        from: u64,
        to: u64,
    ) -> Result<Field, StorageError> {
        let paged = Paged::new(keys, prefix, meta.generation);
        let mut field = match (tops.is_empty(), lists.filter(|lists| !lists.is_empty())) {
            (true, _) => Field::new(&meta.kind),
            (false, Some(lists)) => Field::lazy(&meta.kind, &paged, tops, lists),
            (false, None) => Field::open(&meta.kind, &paged, tops),
        }
        .map_err(engine)?;
        for step in Step::read(keys, prefix, from, to)? {
            Self::replay(&mut field, &paged, &step).map_err(engine)?;
        }
        Ok(field)
    }

    /// One logged step on `field`, as its answer page applied it.
    fn replay(field: &mut Field, nodes: &dyn Nodes, step: &Step) -> Result<(), sequence::Error> {
        for item in &step.items {
            match item {
                Item::Apply { seq, owner, ops } => {
                    for (index, op) in ops.iter().enumerate() {
                        let tag = Tag::new(*seq, u32::try_from(index).unwrap_or(u32::MAX));
                        field.reach(nodes, |field| field.apply(op, tag, *owner))?;
                    }
                }
                Item::Place {
                    placing,
                    minter,
                    clock,
                    edits,
                } => {
                    field.reach(nodes, |field| {
                        field.place(edits, placing, &mut Mint::new(*minter, *clock))
                    })?;
                }
            }
        }
        if let Some(writer) = step.author {
            field.reach(nodes, |field| field.expire(writer, step.pin))?;
        }
        field.reach(nodes, |field| field.purge(step.pin))
    }

    /// The pages the canonical version reads its orders from.
    fn pages<'a, 'k>(&self, keys: &'a Keys<'k>, prefix: &'a Prefix) -> Paged<'a, 'k> {
        Paged::new(keys, prefix, self.meta.generation)
    }

    /// The pages the overlay reads its orders from: the store's kept overlay over the canonical
    /// version's once drawn from it, else the canonical version's, whose layout it shares.
    fn reader<'a, 'k>(&self, keys: &'a Keys<'k>, prefix: &'a Prefix) -> Paged<'a, 'k> {
        match (&self.meta.overlay, self.drawn) {
            (Some(drawn), true) => Paged::overlay(keys, prefix, self.meta.generation, drawn.stamp),
            _ => self.pages(keys, prefix),
        }
    }

    /// The overlay's view root.
    fn root(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<[u8; 32], StorageError> {
        let reader = self.reader(keys, prefix);
        self.overlay
            .reach(&reader, |field| field.root(&mut Hashes::default()))
            .map_err(engine)
    }

    /// The canonical version's view root.
    fn canonical_root(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<[u8; 32], StorageError> {
        self.unread((keys, prefix))?;
        let pages = self.pages(keys, prefix);
        self.canonical
            .reach(&pages, |field| field.root(&mut Hashes::default()))
            .map_err(engine)
    }

    /// The overlay again, once an operation reads it ([`Self::ready`]): what changes it between
    /// reads, a run of refusals or answer pages, folds it once.
    fn fold(&mut self, writer: Option<Writer>) {
        self.folding = Folding::Due(writer);
        self.standing = Standing::Apart;
        self.tip = None;
    }

    /// Folds the overlay a step left to fold.
    fn ready(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<(), StorageError> {
        match std::mem::replace(&mut self.folding, Folding::Folded) {
            Folding::Due(writer) => {
                self.standing = Standing::Apart;
                self.refold((keys, prefix), writer)
            }
            Folding::Kept(writer) => self.reopen((keys, prefix), writer),
            Folding::Folded => Ok(()),
        }
    }

    /// The overlay again: the canonical version with every pending record folded on in counter
    /// order, each on its writer's branch at its own floor, as the deployment folds them for a
    /// later record's `B`. A record whose edits name what the overlay does not hold stood on a
    /// record that left; it stays out.
    fn refold(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
    ) -> Result<(), StorageError> {
        // A clone keeps the digests its source holds, so the canonical version is hashed before
        // it is cloned: an answer's root check and the overlay then hash each page once, where a
        // clone of an unhashed version left the overlay and the canonical version to hash the same
        // pages apart.
        self.canonical_root((keys, prefix))?;
        self.overlay = self.canonical.clone();
        self.drawn = false;
        self.tip = None;
        let Some(writer) = writer else {
            return Ok(());
        };
        self.records.whole(keys, prefix)?;
        let pages = self.pages(keys, prefix);
        let folded = Self::fold_on((&mut self.overlay, &pages), &self.records, writer, 0)?;
        self.meta.past = self.meta.past.saturating_add(folded);
        Ok(())
    }

    /// The overlay the store keeps, read from its pages, with the records past it folded on.
    fn reopen(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
    ) -> Result<(), StorageError> {
        let Some(drawn) = &self.meta.overlay else {
            return Err(broken("a kept overlay"));
        };
        let paged = Paged::overlay(keys, prefix, self.meta.generation, drawn.stamp);
        let base = if drawn.lists.is_empty() {
            Field::open(&self.meta.kind, &paged, &drawn.tops)
        } else {
            Field::lazy(&self.meta.kind, &paged, &drawn.tops, &drawn.lists)
        }
        .map_err(engine)?;
        let from = drawn.through + 1;
        self.overlay = base;
        self.drawn = true;
        let Some((newest, _)) = self.records.tally().newest else {
            return Ok(());
        };
        if from > newest {
            return Ok(());
        }
        drop(self.records.range(keys, prefix, from, newest)?);
        let folded = Self::fold_on((&mut self.overlay, &paged), &self.records, writer, from)?;
        self.meta.past = self.meta.past.saturating_add(folded);
        if self.standing == Standing::Stored {
            self.standing = Standing::Edited;
        }
        Ok(())
    }

    /// As a text's fold (`Shared::fold_on`): every pending record from counter `from` on onto
    /// `overlay` in one walk (`Field::reach_each`); a record whose edits do not hold stays out.
    fn fold_on(
        (overlay, nodes): (&mut Field, &dyn Nodes),
        records: &Records,
        writer: Writer,
        from: u64,
    ) -> Result<u64, StorageError> {
        let held: Vec<(u64, &Pending)> = records
            .held()
            .filter(|(counter, held)| *counter >= from && held.pending())
            .collect();
        let weight = held
            .iter()
            .map(|(_, held)| u64::try_from(held.edits.len()).unwrap_or(u64::MAX))
            .sum();
        overlay
            .reach_each(nodes, held.len(), &mut |field, at| {
                let Some(&(counter, held)) = held.get(at) else {
                    return Ok(());
                };
                let resolved = held.resolved()?;
                field
                    .place(
                        &resolved,
                        &Self::placing(writer, counter, held),
                        &mut Mint::new(writer, held.clock),
                    )
                    .map(drop)
            })
            .map_err(engine)?;
        Ok(weight)
    }

    /// Where pending record `counter` folds: at its own floor, as it was placed when authored and
    /// as a later record's `B` folds it.
    const fn placing(writer: Writer, counter: u64, held: &Pending) -> Placing {
        Placing {
            writer,
            base: held.base,
            pin: held.pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        }
    }

    /// What the device showed once it authored each pending record of `counters`, as a text's
    /// (`shared::showed`), a replay carrying on from where the last one stopped.
    fn showed(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let mut out = Vec::with_capacity(counters.len());
        for &wanted in counters {
            let Some(first) = self.records.pending(keys, prefix, wanted)? else {
                out.push(None);
                continue;
            };
            let on = first.authored;
            let mut replay = match self.replay.take() {
                Some(replay)
                    if replay.on == on
                        && replay.through.is_some_and(|through| through < wanted)
                        && wanted <= replay.bound =>
                {
                    replay
                }
                _ => {
                    let field = if on == self.meta.version {
                        self.unread((keys, prefix))?;
                        self.canonical.clone()
                    } else {
                        let (tops, from) = (first.tops.clone(), first.from);
                        Self::version((keys, prefix), &self.meta, (&tops, None), from, on)?
                    };
                    Replay {
                        on,
                        through: None,
                        bound: u64::MAX,
                        field,
                    }
                }
            };
            let mut image = None;
            let pages = self.pages(keys, prefix);
            let start = replay.through.map_or(0, |through| through + 1);
            for (at, held) in self.records.range(keys, prefix, start, wanted)? {
                if held.settled.is_some_and(|settled| settled <= on) {
                    continue;
                }
                if let Some(bound) = held.refused {
                    if bound < wanted {
                        continue;
                    }
                    replay.bound = replay.bound.min(bound);
                }
                let mut placed = replay.field.clone();
                let placing = Self::placing(writer, at, held);
                let resolved = held.resolved().map_err(engine)?;
                match placed.reach(&pages, |field| {
                    field.place(&resolved, &placing, &mut Mint::new(writer, held.clock))
                }) {
                    Ok(_) => {
                        replay.field = placed;
                        if at == wanted {
                            image = Self::rendered(&mut replay.field, &pages)?;
                        }
                    }
                    Err(sequence::Error::Mismatch(_)) => {}
                    Err(error) => return Err(engine(error)),
                }
            }
            replay.through = Some(wanted);
            out.push(image);
            self.replay = Some(replay);
        }
        Ok(out)
    }

    /// Before a step that a lazy after-image cannot stand across (a record that leaves, a reclaim
    /// renaming ids, a snapshot replacing the pages), every pending record that has no
    /// after-image kept, but those the step resolves (`gone`), keeps the one the device showed,
    /// none when its fold no longer holds: a record left without one would still name the
    /// checkpoint the step reclaims.
    fn keep(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        gone: &dyn Fn(u64) -> bool,
    ) -> Result<(), StorageError> {
        let Some(writer) = writer else {
            return Ok(());
        };
        let lacking: Vec<u64> = self
            .records
            .all(keys, prefix)?
            .filter(|(counter, held)| held.pending() && held.image.is_none() && !gone(*counter))
            .map(|(counter, _)| counter)
            .collect();
        self.render((keys, prefix), writer, &lacking)?;
        for counter in lacking {
            if let Some(image) = self.shown.remove(&counter) {
                self.records
                    .update((keys, prefix, staged), counter, &mut |held| {
                        held.image = Some(image.clone());
                    })?;
            }
        }
        Ok(())
    }

    /// The oldest checkpoint a pending record without a kept after-image stands on: its pages
    /// stay, and so do the steps logged past it.
    fn retained(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Option<u64>, StorageError> {
        // The checkpoints records stand on only rise with their counters: the oldest pending
        // record without a kept after-image stands on the oldest of them.
        let Some(bare) = self.records.tally().bare else {
            return Ok(None);
        };
        Ok(self.records.get(keys, prefix, bare)?.map(|held| held.from))
    }

    /// Drop every record no pending record's after-image replays (`Records::prune`).
    fn prune(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
    ) -> Result<(), StorageError> {
        self.records.prune((keys, prefix, staged))?;
        let shown: Vec<u64> = self.shown.keys().copied().collect();
        for counter in shown {
            if self
                .records
                .pending(keys, prefix, counter)?
                .is_none_or(|held| held.image.is_some())
            {
                self.shown.remove(&counter);
            }
        }
        Ok(())
    }

    pub(crate) const fn installing(&self) -> bool {
        self.stage.is_some()
    }

    /// The overlay as the field holds it and as a fold of every pending record gives it again.
    #[cfg(feature = "bench")]
    pub(crate) fn parity(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
    ) -> Result<super::Parity, StorageError> {
        let stored = matches!(self.folding, Folding::Kept(_));
        let mut out = Vec::with_capacity(2);
        for _ in 0..2 {
            self.ready((keys, prefix))?;
            let root = self.root((keys, prefix))?;
            let reader = self.reader(keys, prefix);
            self.overlay.read(&reader).map_err(engine)?;
            out.push((self.overlay.value().map_err(engine)?, root));
            self.fold(writer);
        }
        let folded = out.pop().ok_or_else(|| broken("a folded overlay"))?;
        let kept = out.pop().ok_or_else(|| broken("a kept overlay"))?;
        Ok(super::Parity {
            stored,
            checkpoint: self.meta.checkpoint,
            kept,
            folded,
        })
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        self.ready((keys, prefix))?;
        let reader = self.reader(keys, prefix);
        self.overlay.read(&reader).map_err(engine)?;
        self.overlay.value().map_err(engine)
    }

    pub(crate) fn canonical(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        self.unread((keys, prefix))?;
        let pages = self.pages(keys, prefix);
        self.canonical.read(&pages).map_err(engine)?;
        self.canonical.value().map_err(engine)
    }

    /// The writes an operation leaves once it succeeds: the overlay's pages it changed, and its
    /// meta, when it changed.
    pub(crate) fn finish(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.keep_overlay((keys, prefix), staged)?;
        self.written.clear();
        self.meta.tally = self.records.tally();
        let meta = self.meta.encode();
        if meta != self.saved {
            staged.put(prefix.meta.clone(), meta.clone());
            self.saved = meta;
        }
        Ok(())
    }

    /// The overlay's pages written or cleared, as a text's (`shared::keep_overlay`): an overlay
    /// standing a version on is written again at once, past every row the canonical version
    /// retired.
    fn keep_overlay(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        let retired = std::mem::take(&mut self.retired);
        if self.standing == Standing::Stored {
            return Ok(());
        }
        let held = self.records.count() > 0 && matches!(self.folding, Folding::Folded);
        let moved = self.standing == Standing::Moved && self.meta.overlay.is_some();
        if (!held || self.standing == Standing::Apart) && self.meta.overlay.take().is_some() {
            prefix.clear(Prefix::overlay(self.meta.generation), staged);
            // An overlay stands apart only once folded again from the canonical version, so a
            // drawn one still folded holds no pending record: it is the canonical version again.
            if self.drawn && matches!(self.folding, Folding::Folded) {
                self.folding = Folding::Due(None);
            }
        }
        self.standing = Standing::Stored;
        if !held {
            self.meta.past = 0;
            return Ok(());
        }
        if !moved && self.meta.past < self.meta.weight {
            return Ok(());
        }
        let stamp = self.meta.overlay.as_ref().map_or(0, |drawn| drawn.stamp) + 1;
        let reader = self.reader(keys, prefix);
        self.overlay
            .reach(&reader, |field| field.root(&mut Hashes::default()))
            .map_err(engine)?;
        let mut paged = Paged::overlay(keys, prefix, self.meta.generation, stamp);
        paged.reading(&self.written);
        let tops = if moved {
            if !retired.is_empty() {
                self.overlay.unshare(&|key| retired.contains(key));
            }
            self.overlay
                .persist(&mut paged, &mut Hashes::default())
                .map_err(engine)?
        } else {
            let mut overlay = self.overlay.clone();
            if !retired.is_empty() {
                overlay.unshare(&|key| retired.contains(key));
            }
            let tops = overlay
                .persist(&mut paged, &mut Hashes::default())
                .map_err(engine)?;
            if self.meta.past < paged.weight() {
                self.meta.weight = paged.weight();
                return Ok(());
            }
            self.overlay = overlay;
            tops
        };
        self.meta.weight = paged.weight();
        paged.close(staged);
        self.drawn = true;
        self.meta.overlay = Some(Drawn {
            version: self.meta.version,
            stamp,
            tops,
            lists: self.overlay.lists(),
            through: self
                .records
                .tally()
                .newest
                .map_or(0, |(counter, _)| counter),
        });
        self.meta.past = 0;
        Ok(())
    }

    /// The handler's write of `written`: the write law's changes from the overlay, resolved on
    /// it (its `B`: the canonical version and the records before it), applied as they resolve,
    /// and kept as pending record `counter`. Answers the record's edits, none when `written`
    /// is the overlay.
    pub(crate) fn edit(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<v2::Edit>>, StorageError> {
        self.ready((keys, prefix))?;
        let reader = self.reader(keys, prefix);
        self.overlay.whole(&reader).map_err(engine)?;
        let mut changes = Diff::edits(&self.overlay, written, writer, clock).map_err(engine)?;
        if changes.is_empty() {
            return Ok(None);
        }
        Mint::renumber(&mut changes, writer, clock);
        if self.standing == Standing::Stored {
            self.standing = Standing::Edited;
        }
        let pin = self.floor();
        let placing = Placing {
            writer,
            base: self.meta.seq,
            pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        };
        self.tip = None;
        let reader = self.reader(keys, prefix);
        let resolved = self
            .overlay
            .reach(&reader, |field| {
                field.resolve(changes.clone(), &placing, &mut Mint::new(writer, clock))
            })
            .map_err(engine)?;
        if resolved.is_empty() {
            return Ok(None);
        }
        let edits = Pending::encoded(&resolved);
        let weight = u64::try_from(edits.len()).unwrap_or(u64::MAX);
        self.records.put(
            (keys, prefix, staged),
            counter,
            Pending {
                base: self.meta.seq,
                pin,
                clock,
                edits,
                authored: self.meta.version,
                tops: self.meta.tops.clone(),
                from: self.meta.checkpoint,
                ..Pending::default()
            },
        )?;
        self.meta.past += weight;
        self.tip = Some(counter);
        Ok(Some(resolved))
    }

    /// Each pending record of `counters`' after-image, oldest first: the one kept with it,
    /// else what the device showed (`showed`), read only when it is archived; `None` for one
    /// the field holds no such pending record for.
    pub(crate) fn images(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        if let Some(writer) = writer {
            self.render((keys, prefix), writer, counters)?;
        }
        let mut out = Vec::with_capacity(counters.len());
        for counter in counters {
            out.push(match self.records.pending(keys, prefix, *counter)? {
                Some(Pending {
                    image: Some(image), ..
                }) => image.clone(),
                Some(_) => self.shown.get(counter).cloned().flatten(),
                None => None,
            });
        }
        Ok(out)
    }

    /// Renders into `shown` the after-image of each pending record of `counters` that has none
    /// kept or rendered, all in one pass (`showed`).
    fn render(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<(), StorageError> {
        let mut lacking = BTreeSet::new();
        for counter in counters {
            if !self.shown.contains_key(counter)
                && self
                    .records
                    .pending(keys, prefix, *counter)?
                    .is_some_and(|held| held.image.is_none())
            {
                lacking.insert(*counter);
            }
        }
        let mut lacking: Vec<u64> = lacking.into_iter().collect();
        if let Some(tip) = self.tip.filter(|tip| lacking.last() == Some(tip)) {
            lacking.pop();
            let reader = self.reader(keys, prefix);
            self.shown
                .insert(tip, Self::rendered(&mut self.overlay, &reader)?);
        }
        let rendered = self.showed((keys, prefix), writer, &lacking)?;
        self.shown.extend(lacking.into_iter().zip(rendered));
        Ok(())
    }

    /// What `field` renders, none when its render crosses Convex's nesting bound, which merges of
    /// writes each within it can reach: no revision can hold such an after-image, so it stays in
    /// memory alone and its record readable.
    fn rendered(field: &mut Field, nodes: &dyn Nodes) -> Result<Option<Value>, StorageError> {
        field.read(nodes).map_err(engine)?;
        match field.value() {
            Ok(value) => Ok(Some(value)),
            Err(sequence::Error::Limit(_)) => Ok(None),
            Err(error) => Err(engine(error)),
        }
    }

    /// A record that settled without merging leaves the overlay, and the records that named its
    /// ids with it, kept while an after-image replays it (`Records::refuse`). Answers whether it
    /// was pending here.
    pub(crate) fn refuse(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if !self.records.refuse((keys, prefix, staged), counter)? {
            return Ok(false);
        }
        self.prune((keys, prefix, staged))?;
        self.fold(writer);
        Ok(true)
    }

    /// Records `moved` mint from new clocks (each counter with its first clock), and every id
    /// they minted is renamed by `renames`, in their edits and so in the overlay they fold to. A
    /// reclaim's fresh writer also takes the frame of the writer it replaces, in the canonical
    /// version, which is a canonical step of its own.
    pub(crate) fn reclock(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        // What each record showed, kept before its ids are renamed: a reclaim's moves name the
        // writer the device showed them under.
        let showed = renames.writers().map_or(writer, |(from, _)| Some(from));
        self.keep((keys, prefix, staged), showed, &|_| false)?;
        self.replay = None;
        self.prune((keys, prefix, staged))?;
        let clocks: BTreeMap<u64, u64> = moved.iter().copied().collect();
        for counter in self.records.counters(keys, prefix)? {
            let Some(held) = self.records.pending(keys, prefix, counter)? else {
                continue;
            };
            let mut resolved = held.resolved().map_err(engine)?;
            renames.resolved(&mut resolved);
            let mut edits = Some(Pending::encoded(&resolved));
            self.records
                .update((keys, prefix, staged), counter, &mut |held| {
                    if let Some(edits) = edits.take() {
                        held.edits = edits;
                    }
                    if let Some(clock) = clocks.get(&counter) {
                        held.clock = *clock;
                    }
                })?;
        }
        if let Some((from, to)) = renames.writers() {
            self.unread((keys, prefix))?;
            self.canonical.reclaim(from, to);
            self.persist(keys, prefix, staged)?;
        }
        self.fold(writer);
        Ok(())
    }

    /// The floor a record authored now takes: the seq the device holds, which its own base is, or
    /// lower, the floor of a pending record its `B` folds, since that record is placed at its own
    /// floor.
    fn floor(&self) -> u64 {
        self.records
            .floor()
            .map_or(self.meta.seq, |pin| pin.min(self.meta.seq))
    }

    /// The pin this replica's records hold the field at (docs/spec/fields/pins.yaml, Carried): the
    /// lowest floor a pending record's `B` folds a record at, else the seq the device holds.
    pub(crate) fn pin(&self) -> u64 {
        self.records.floor().unwrap_or(self.meta.seq)
    }

    /// Write the canonical version's changed pages at the field's next version and its tops to
    /// the meta: one canonical step, and a checkpoint. The steps logged before it go but those
    /// a pending record's after-image replays.
    fn persist(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.unread((keys, prefix))?;
        self.meta.version += 1;
        self.canonical_root((keys, prefix))?;
        let mut paged = Paged::new(keys, prefix, self.meta.generation);
        paged.stamp(self.meta.version);
        self.meta.tops = self
            .canonical
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        self.shed(keys, prefix, paged.retired())?;
        self.meta.lists = self.canonical.lists();
        // A field's first checkpoint writes every page it holds, which no later checkpoint
        // does: weighing the log against it would let the log grow with the whole value. A
        // later one writes the pages each step it covers changed, which for a step placing items
        // that hold texts outweigh its bytes many times over: weighed whole, each log would
        // outgrow the one before it, with the field's history; weighed a step at a time, it
        // stays the length the steps' own weight sets.
        self.meta.cost = if self.meta.checkpoint == 0 {
            0
        } else {
            paged.weight()
                / self
                    .meta
                    .version
                    .saturating_sub(self.meta.checkpoint)
                    .max(1)
        };
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.written.extend(paged.written());
        self.retired.extend(paged.retired().iter().cloned());
        let retained = self.retained((keys, prefix))?;
        Step::clear(prefix, staged, retained.unwrap_or(self.meta.version));
        paged.finish(staged, retained)
    }

    /// Before the rows a checkpoint retired are deleted, the fields held beside the canonical
    /// version that may still share them read in each path to them (`Field::reach_rows`): the
    /// overlay, while it stands folded, and the version a replay stopped at. A list item or
    /// sibling list still waiting in the directory names none of them: a checkpoint retires only
    /// pages the steps it covers rewrote, and the overlay took each of those entries itself,
    /// restoring what they touched, or was folded again from the canonical version.
    fn shed(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        retired: &[Key],
    ) -> Result<(), StorageError> {
        if retired.is_empty() {
            return Ok(());
        }
        if matches!(self.folding, Folding::Folded) {
            let reader = self.reader(keys, prefix);
            self.overlay.reach_rows(&reader, retired).map_err(engine)?;
        }
        if let Some(replay) = &mut self.replay {
            let pages = Paged::new(keys, prefix, self.meta.generation);
            replay.field.reach_rows(&pages, retired).map_err(engine)?;
        }
        Ok(())
    }

    /// One answer page's step: logged past the checkpoint while the steps since it weigh less
    /// than it did, else written as the next checkpoint. A step weighs its bytes and the page
    /// bytes its answer `read` replaying the steps before it and projecting, which every later
    /// open reads again until a checkpoint.
    fn step(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        (step, read): (&Step, u64),
    ) -> Result<(), StorageError> {
        if self.meta.logged >= self.meta.cost {
            return self.persist(keys, prefix, staged);
        }
        self.meta.version += 1;
        self.meta.logged += step.put(prefix, staged, self.meta.version) + read;
        Ok(())
    }

    /// Install one answer page of canonical entries, as a text's are (`shared::answer`):
    /// this replica's own records placed as its sequencer placed them, a Head entry for one of
    /// them as the deployment wrote it, every other entry applied by its ids, drops taken out
    /// at their seq; the root after the last entry checked, the overrides the replica's pin has
    /// passed expired, the runs it has passed purged, and the version written as one step.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
    ) -> Result<Fed, StorageError> {
        let read = keys.pages.bytes();
        self.unread((keys, prefix))?;
        let mut own = Vec::new();
        let mut root = None;
        if author.is_some() && self.records.count() > 0 {
            self.ready((keys, prefix))?;
        }
        // Another writer's entry moves what the overlay renders; only a page of the replica's
        // own records is compared, root against root, before and after it.
        let shown = if self
            .records
            .echoes((keys, prefix), author, entries, self.meta.seq)?
        {
            self.ready((keys, prefix))?;
            Some(self.root((keys, prefix))?)
        } else {
            None
        };
        let mut step = Step {
            author,
            ..Step::default()
        };
        // The records this replica's own entries and Heads name, held for `entry` to read.
        if let Some(writer) = author {
            for entry in entries.iter().filter(|entry| entry.seq > self.meta.seq) {
                if entry.writer == writer {
                    self.records.get(keys, prefix, entry.counter)?;
                }
                if let Some((_, counter)) = entry.head_of.filter(|(of, _)| *of == writer) {
                    self.records.get(keys, prefix, counter)?;
                }
            }
        }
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
            let pages = (self.pages(keys, prefix), self.reader(keys, prefix));
            match self.entry(
                (&pages.0, &pages.1),
                author,
                entry,
                heads,
                (&mut own, &mut step.items),
            ) {
                Ok(()) => {}
                Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                Err(error) => return Err(engine(error)),
            }
            self.meta.seq = entry.seq;
            root = Some(entry.root);
        }
        let seq = self.meta.seq;
        let applied = |own, moved| Fed::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
            moved,
        };
        // An answer page ends at a batch's last entry, the one that carries the root.
        let Some(root) = root else {
            return Ok(applied(own, false));
        };
        let Some(root) = root else {
            return Ok(Fed::Mismatch(
                "an answer page that ends inside a batch".to_owned(),
            ));
        };
        if self.canonical_root((keys, prefix))? != root {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        // Placed at the version this step writes: kept while an after-image folds it.
        let version = self.meta.version + 1;
        for counter in &own {
            self.records
                .update((keys, prefix, staged), *counter, &mut |held| {
                    held.settled = Some(version);
                })?;
        }
        let (pages, reader) = (self.pages(keys, prefix), self.reader(keys, prefix));
        step.pin = self.raise((&pages, &reader), author)?;
        self.step(keys, prefix, staged, (&step, keys.pages.bytes() - read))?;
        self.prune((keys, prefix, staged))?;
        if self.records.count() == 0 && matches!(self.folding, Folding::Folded) {
            self.overlay = self.canonical.clone();
        }
        let moved = match shown {
            Some(shown) => {
                self.ready((keys, prefix))?;
                self.root((keys, prefix))? != shown
            }
            None => true,
        };
        Ok(applied(own, moved))
    }

    /// One canonical entry on the canonical version.
    fn entry(
        &mut self,
        pages: (&dyn Nodes, &dyn Nodes),
        author: Option<Writer>,
        entry: &Entry,
        heads: &BTreeMap<u64, Own>,
        (own, items): (&mut Vec<u64>, &mut Vec<Item>),
    ) -> Result<(), sequence::Error> {
        let Some(writer) = author else {
            return self.apply(
                pages,
                entry,
                (author, entry.head_of.map(|(of, _)| of)),
                items,
            );
        };
        if entry.writer == writer {
            if let Some(held) = self.records.holding(entry.counter) {
                own.push(entry.counter);
                let placing = Placing {
                    writer,
                    base: held.base,
                    pin: held.pin,
                    seq: entry.seq,
                    own: true,
                    names: true,
                };
                let (edits, clock) = (held.resolved()?, held.clock);
                self.own(pages.0, &edits, &placing, (writer, clock), entry)?;
                self.promote(pages.1, entry, author);
                items.push(Item::Place {
                    placing,
                    minter: writer,
                    clock,
                    edits,
                });
                return Ok(());
            }
        }
        if let Some((of, counter)) = entry.head_of.filter(|(of, _)| *of == writer) {
            let floor = self.records.holding(counter).map(|held| held.pin);
            if floor.is_some() || self.meta.headed(counter) {
                own.push(counter);
            }
            self.fold(author);
            if let Some(head) = heads
                .get(&entry.seq)
                .filter(|head| !head.resolved.is_empty())
            {
                let placing = Placing {
                    writer: of,
                    base: head.base,
                    pin: floor.unwrap_or(head.base),
                    seq: entry.seq,
                    own: true,
                    names: true,
                };
                self.own(
                    pages.0,
                    &head.resolved,
                    &placing,
                    (head.writer, head.clock),
                    entry,
                )?;
                items.push(Item::Place {
                    placing,
                    minter: head.writer,
                    clock: head.clock,
                    edits: head.resolved.clone(),
                });
                return Ok(());
            }
        }
        self.apply(
            pages,
            entry,
            (author, entry.head_of.map(|(of, _)| of)),
            items,
        )
    }

    /// This writer's own record or Head placed on its branch, which must give the entry's ops.
    fn own(
        &mut self,
        nodes: &dyn Nodes,
        edits: &[v2::Edit],
        placing: &Placing,
        (minter, clock): (Writer, u64),
        entry: &Entry,
    ) -> Result<(), sequence::Error> {
        let placed = self.canonical.reach(nodes, |field| {
            field.place(edits, placing, &mut Mint::new(minter, clock))
        })?;
        let same = placed.len() == entry.resolved.len()
            && placed
                .iter()
                .zip(&entry.resolved)
                .all(|((path, placed), op)| op.path == *path && op.form == placed.op);
        if same {
            Ok(())
        } else {
            Err(sequence::Error::mismatch(
                "an own record placed apart from its entry",
            ))
        }
    }

    /// The pin an answer page leaves the field at, as a text's (`shared::raise`): on the overlay
    /// as well while it stands folded, which then stands a version on.
    fn raise(
        &mut self,
        (pages, reader): (&dyn Nodes, &dyn Nodes),
        author: Option<Writer>,
    ) -> Result<u64, StorageError> {
        let pin = self.pin();
        let kept = matches!(self.folding, Folding::Folded);
        if let Some(writer) = author {
            self.canonical
                .reach(pages, |field| field.expire(writer, pin))
                .map_err(engine)?;
            if kept {
                self.overlay
                    .reach(reader, |field| field.expire(writer, pin))
                    .map_err(engine)?;
            }
        }
        self.canonical
            .reach(pages, |field| field.purge(pin))
            .map_err(engine)?;
        if kept {
            self.overlay
                .reach(reader, |field| field.purge(pin))
                .map_err(engine)?;
            self.tip = None;
            if self.standing != Standing::Apart {
                self.standing = Standing::Moved;
            }
        } else {
            self.fold(author);
        }
        Ok(pin)
    }

    /// This replica's own record `entry` placed: the overlay promotes what its fold placed, and
    /// folds again when the fold stands apart from the entry (`Field::promote`).
    fn promote(&mut self, nodes: &dyn Nodes, entry: &Entry, author: Option<Writer>) {
        if !matches!(self.folding, Folding::Folded) {
            return;
        }
        if self
            .overlay
            .reach(nodes, |field| {
                field.promote(
                    &entry.resolved,
                    entry.writer,
                    FOLD + entry.counter,
                    entry.seq,
                )
            })
            .is_err()
        {
            self.fold(author);
        }
    }

    /// Another writer's entry by its ids, on the overlay as well while it stands folded, which
    /// folds again when an op does not apply there (an item a fold moved since, say).
    fn apply(
        &mut self,
        (pages, reader): (&dyn Nodes, &dyn Nodes),
        entry: &Entry,
        (author, owner): (Option<Writer>, Option<Writer>),
        items: &mut Vec<Item>,
    ) -> Result<(), sequence::Error> {
        let mut kept = matches!(self.folding, Folding::Folded);
        for (index, op) in entry.resolved.iter().enumerate() {
            let tag = Tag::new(entry.seq, u32::try_from(index).unwrap_or(u32::MAX));
            let apply = |field: &mut Field| field.apply(op, tag, owner);
            self.canonical.reach(pages, apply)?;
            if kept
                && (self
                    .overlay
                    .reach(reader, |field| field.splits(op))
                    .unwrap_or(true)
                    || self.overlay.reach(reader, apply).is_err())
            {
                self.fold(author);
                kept = false;
            }
        }
        items.push(Item::Apply {
            seq: entry.seq,
            owner,
            ops: entry.resolved.clone(),
        });
        Ok(())
    }

    /// Stage one page of snapshot answer `answer` at `seq`, as a text's is
    /// (`shared::stage`): the last page names the version's field tops and its root; the field
    /// is opened from the staged pages and its root checked, then the field switches to the new
    /// generation; the records it holds (`held`) leave and the rest fold on it.
    #[expect(clippy::too_many_arguments, reason = "an answer page's whole place")]
    pub(crate) fn stage(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        last: Option<([u8; 32], &[u8])>,
        held: &[u64],
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let next = Prefix::next(self.meta.generation);
        if self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.answer != answer || stage.seq != seq)
        {
            prefix.clear(next, staged);
            self.stage = Some(Stage {
                answer: answer.to_vec(),
                seq,
                version: 0,
            });
        }
        let stage = self.stage.as_mut().ok_or_else(|| broken("a stage"))?;
        let mut staging = Paged::new(keys, prefix, next);
        for bytes in pages {
            let mut reader = value::Reader::new(bytes);
            let key = v2::Key::read(&mut reader).map_err(|refusal| refused(&refusal))?;
            let rest = reader.rest();
            let page = match key.position.tree {
                v2::Tree::Order => {
                    v2::Page::Order(v2::OrderPage::decode(rest).map_err(|it| refused(&it))?)
                }
                v2::Tree::View | v2::Tree::Marks | v2::Tree::Directory | v2::Tree::Starts => {
                    v2::Page::View(v2::ViewPage::decode(rest).map_err(|it| refused(&it))?)
                }
            };
            stage.version = stage.version.max(key.version);
            staging.put(key, page).map_err(super::engine)?;
        }
        let Some((root, tops)) = last else {
            staging.writes.append(staged);
            return Ok(Ok(None));
        };
        let stage = self.stage.take().ok_or_else(|| broken("a stage"))?;
        let mut field = match Field::open(&self.meta.kind, &staging, tops) {
            Ok(field) => field,
            Err(sequence::Error::Mismatch(what) | sequence::Error::Store(what)) => {
                prefix.clear(next, staged);
                return Ok(Err(what));
            }
            Err(error) => return Err(engine(error)),
        };
        field.rehash();
        if field.root(&mut Hashes::default()).map_err(engine)? != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        field.file(&mut staging).map_err(engine)?;
        self.keep((keys, prefix, staged), writer, &|counter| {
            held.contains(&counter)
        })?;
        self.replay = None;
        let old = self.meta.generation;
        if self.meta.overlay.take().is_some() {
            prefix.clear(Prefix::overlay(old), staged);
        }
        self.meta.generation = next;
        self.meta.seq = seq;
        self.meta.tops = tops.to_vec();
        self.meta.lists = field.lists();
        self.meta.version = self.meta.version.max(stage.version).max(seq);
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = 0;
        Step::clear(prefix, staged, u64::MAX);
        staging.stamp(self.meta.version);
        staging.drop_generation(old);
        staging.finish(staged, None)?;
        self.canonical = field;
        self.read = true;
        let mut out = Vec::new();
        for counter in held {
            if self.records.pending(keys, prefix, *counter)?.is_some() {
                self.records.remove((keys, prefix, staged), *counter)?;
                out.push(*counter);
            } else if self.meta.headed(*counter) {
                out.push(*counter);
            }
        }
        self.prune((keys, prefix, staged))?;
        self.fold(writer);
        Ok(Ok(Some(out)))
    }
}
