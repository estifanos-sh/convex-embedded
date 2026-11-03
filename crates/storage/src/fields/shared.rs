//! A text on the device over the v2 engine (docs/spec/storage/fields/checkpoints.md, Lineage),
//! plain or with marks: its canonical version is the shared tree the feed builds, with this
//! replica's unexpired overrides and own-authored-delete marks on its own items, held as order and
//! view pages (and a rich text's mark view pages) under a generation (`Paged`); its pending records
//! are their resolved edits, standing on their base and the records before them. The overlay a
//! handler reads is the canonical version with every pending record folded on, as the deployment
//! folds a writer's in-flight records for `B`, kept while records are pending as the pages it does
//! not share with the canonical version (`Meta::overlay`): an edit writes its pending record and
//! the overlay's pages it changed, and a reopen reads the overlay's pages. An answer page applies
//! each entry to the overlay as to the canonical version, and lands the replica's own record where
//! its fold already stands (`Text::promote`): a placement never reads a later item's origins
//! (docs/spec/fields/conflicts.yaml, Commutes), so a fold is the same whichever of it and an entry
//! came first. What takes a record out otherwise (a refusal, a Head, a snapshot, a reclaim) folds
//! the overlay again.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashSet;

use sequence::v2::lane::Lane;
use sequence::v2::rope::Rope;
use sequence::v2::text::Lists;
use sequence::v2::{Hashes, Key, Mint, Nodes, OpForm, Placing, Roots, Tag, Text, TextOp, FOLD};
use sequence::{v2, Diff, Entry, Kind, Own, Writer};
use value::Value;

use super::engine;
use super::meta::{Drawn, Meta, Pending};
use super::paged::Paged;
use super::prefix::Prefix;
use super::records::Records;
use super::renames::Renames;
use super::steps::{Item, Step};
use super::writes::Writes;
use super::{Fed, Folding, Standing};
use crate::error::StorageError;
use crate::keyspace::search::Moved;
use crate::keyspace::Keys;

/// A text's one container.
const CONTAINER: u32 = 0;

#[cold]
#[inline(never)]
fn broken(what: &str) -> StorageError {
    StorageError::Invariant(format!("a text field: {what}"))
}

#[cold]
#[inline(never)]
fn refused(refusal: &value::Refusal) -> StorageError {
    StorageError::Invariant(format!("a snapshot page: {refusal}"))
}

/// A snapshot being installed an answer page at a time: its pages are written under the field's
/// next generation as they arrive, and the newest version they were written at is kept, which
/// the field's own writes then pass.
struct Stage {
    answer: Vec<u8>,
    seq: u64,
    version: u64,
}

/// Where `showed` last stopped: the version it replays on, the newest record it placed, the
/// lowest bound of a refused record it placed, and the text it reached.
struct Replay {
    on: u64,
    through: Option<u64>,
    bound: u64,
    text: Text,
}

pub(crate) struct Shared {
    pub(crate) meta: Meta,
    pub(crate) records: Records,
    /// Whether it is a text with marks.
    rich: bool,
    canonical: Text,
    overlay: Text,
    /// The steps logged past the checkpoint the canonical version has yet to replay, from and
    /// through: a read the kept overlay answers never reads them.
    behind: Option<(u64, u64)>,
    /// Whether the overlay was read from the pages the store keeps it in, which it then reads
    /// the rest of its order from; else it shares the canonical version's.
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
    /// The canonical version's rows this operation's checkpoint retired: the overlay drawn now
    /// stops reading them, since the next step deletes them.
    retired: FxHashSet<Key>,
}

/// The overrides and own-authored-delete marks a text's order holds, which its container index
/// lists for its frame and its expiry.
fn index(text: &mut Text) -> Result<(), StorageError> {
    (text.overrides, text.marks) = Lane::indexed(&text.order).map_err(engine)?;
    Ok(())
}

impl Shared {
    /// The field `meta` describes, read from the store: its canonical version from its pages; its
    /// overlay, once read, from the pages the store keeps it in, else its pending records folded
    /// on.
    pub(crate) fn open(
        keys: &Keys<'_>,
        prefix: &Prefix,
        meta: Meta,
        writer: Option<Writer>,
    ) -> Result<Self, StorageError> {
        let rich = matches!(meta.kind, Kind::Rich);
        let canonical = Self::version(
            (keys, prefix),
            &meta,
            (&meta.tops, Some(&meta.lists)),
            meta.checkpoint,
            meta.checkpoint,
        )?;
        let behind = (meta.version > meta.checkpoint).then_some((meta.checkpoint, meta.version));
        let kept = meta
            .overlay
            .as_ref()
            .is_some_and(|drawn| drawn.version == meta.version);
        let records = Records::new(meta.tally);
        let saved = meta.encode();
        let mut field = Self {
            meta,
            records,
            rich,
            overlay: canonical.clone(),
            canonical,
            behind,
            drawn: false,
            stage: None,
            saved,
            shown: BTreeMap::new(),
            tip: None,
            folding: Folding::Folded,
            standing: Standing::Stored,
            replay: None,
            retired: FxHashSet::default(),
        };
        match writer {
            Some(writer) if kept => field.folding = Folding::Kept(writer),
            _ => field.fold(writer),
        }
        Ok(field)
    }

    /// The overlay the store holds, read from its pages and the canonical version's it shares.
    fn drawn(
        (keys, prefix): (&Keys<'_>, &Prefix),
        meta: &Meta,
        drawn: &Drawn,
    ) -> Result<Text, StorageError> {
        let roots = Roots::decode(&drawn.tops).map_err(|refusal| refused(&refusal))?;
        let paged = Paged::overlay(keys, prefix, meta.generation, drawn.stamp);
        Text::paged(
            CONTAINER,
            &paged,
            &roots,
            Self::lists(&drawn.lists)?,
            matches!(meta.kind, Kind::Rich),
        )
        .map_err(engine)
    }

    /// The overrides and marks a version's `lists` hold beside its tops: none before its first
    /// checkpoint.
    fn lists(bytes: &[u8]) -> Result<Lists, StorageError> {
        if bytes.is_empty() {
            return Ok(Default::default());
        }
        Text::read_lists(bytes).map_err(|refusal| refused(&refusal))
    }

    /// The pages the canonical version reads its order from.
    fn pages<'a, 'k>(&self, keys: &'a Keys<'k>, prefix: &'a Prefix) -> Paged<'a, 'k> {
        Paged::new(keys, prefix, self.meta.generation)
    }

    /// The pages the overlay reads its order from: the store's kept overlay over the canonical
    /// version's once drawn from it, else the canonical version's, whose layout it shares.
    fn reader<'a, 'k>(&self, keys: &'a Keys<'k>, prefix: &'a Prefix) -> Paged<'a, 'k> {
        match (&self.meta.overlay, self.drawn) {
            (Some(drawn), true) => Paged::overlay(keys, prefix, self.meta.generation, drawn.stamp),
            _ => self.pages(keys, prefix),
        }
    }

    /// Canonical version `to`: the checkpoint at `from` its `tops` name, read from its pages,
    /// with the steps logged past it through `to` replayed. With the checkpoint's `lists` its
    /// order is read only where a step reaches; without, as an older checkpoint keeps none, whole.
    fn version(
        (keys, prefix): (&Keys<'_>, &Prefix),
        meta: &Meta,
        (tops, lists): (&[u8], Option<&[u8]>),
        from: u64,
        to: u64,
    ) -> Result<Text, StorageError> {
        let roots = if tops.is_empty() {
            Roots::default()
        } else {
            Roots::decode(tops).map_err(|refusal| refused(&refusal))?
        };
        let paged = Paged::new(keys, prefix, meta.generation);
        let rich = matches!(meta.kind, Kind::Rich);
        let mut text = if let Some(lists) = lists {
            Text::paged(CONTAINER, &paged, &roots, Self::lists(lists)?, rich).map_err(engine)?
        } else {
            let mut text =
                Text::open(CONTAINER, &paged, &roots, Default::default(), rich).map_err(engine)?;
            index(&mut text)?;
            text
        };
        for step in Step::read(keys, prefix, from, to)? {
            Self::replay(&mut text, &paged, &step).map_err(engine)?;
        }
        Ok(text)
    }

    /// The canonical version with the steps logged past its checkpoint replayed, once an
    /// operation reads it.
    fn caught(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<(), StorageError> {
        let Some((from, to)) = self.behind.take() else {
            return Ok(());
        };
        let pages = self.pages(keys, prefix);
        for step in Step::read(keys, prefix, from, to)? {
            Self::replay(&mut self.canonical, &pages, &step).map_err(engine)?;
        }
        Ok(())
    }

    /// One logged step on `text`, as its answer page applied it.
    fn replay(text: &mut Text, nodes: &dyn Nodes, step: &Step) -> Result<(), sequence::Error> {
        for item in &step.items {
            match item {
                Item::Apply { seq, owner, ops } => {
                    for (index, op) in ops.iter().enumerate() {
                        let tag = Tag::new(*seq, u32::try_from(index).unwrap_or(u32::MAX));
                        text.reach(nodes, |text| text.apply(&op.form, tag, *owner))?;
                    }
                }
                Item::Place { placing, edits, .. } => {
                    text.reach(nodes, |text| Self::place(text, edits, placing))?;
                }
            }
        }
        if let Some(writer) = step.author {
            text.reach(nodes, |text| text.expire(writer, step.pin))?;
        }
        Self::purge(text, nodes, step.pin)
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
    /// order, each on its writer's branch at its own base, as the deployment folds them for a
    /// later record's `B`. A record whose edits name an id the overlay does not hold stood on a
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
        self.caught((keys, prefix))?;
        let pages = self.pages(keys, prefix);
        self.canonical.project(&pages).map_err(engine)?;
        self.canonical
            .root(&mut Hashes::default())
            .map_err(engine)?;
        self.overlay = self.canonical.clone();
        self.drawn = false;
        self.tip = None;
        let Some(writer) = writer else {
            return Ok(());
        };
        self.records.whole(keys, prefix)?;
        let folded = Self::fold_on(
            (&mut self.overlay, &pages),
            &self.records,
            &self.canonical,
            writer,
            0,
        )?;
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
        let base = Self::drawn((keys, prefix), &self.meta, drawn)?;
        let from = drawn.through + 1;
        self.overlay = base.clone();
        self.drawn = true;
        let Some((newest, _)) = self.records.tally().newest else {
            return Ok(());
        };
        if from > newest {
            return Ok(());
        }
        drop(self.records.range(keys, prefix, from, newest)?);
        let reader = self.reader(keys, prefix);
        let folded = Self::fold_on(
            (&mut self.overlay, &reader),
            &self.records,
            &base,
            writer,
            from,
        )?;
        self.meta.past = self.meta.past.saturating_add(folded);
        if self.standing == Standing::Stored {
            self.standing = Standing::Edited;
        }
        Ok(())
    }

    /// Fold every pending record from counter `from` on onto `overlay`, which stands on `base`
    /// with the records before it folded on. Each is placed on the overlay itself until one does
    /// not hold: the overlay is then folded again from `base` without it, and every later record
    /// placed on a copy it can drop.
    fn fold_on(
        (overlay, nodes): (&mut Text, &dyn Nodes),
        records: &Records,
        base: &Text,
        writer: Writer,
        from: u64,
    ) -> Result<u64, StorageError> {
        let mut weight = 0;
        let mut placed = Vec::new();
        let mut careful = false;
        for (counter, held) in records.held() {
            if counter < from || !held.pending() {
                continue;
            }
            weight += u64::try_from(held.edits.len()).unwrap_or(u64::MAX);
            let placing = Self::placing(writer, counter, held);
            let resolved = held.resolved().map_err(engine)?;
            let place = |text: &mut Text| Self::place(text, &resolved, &placing);
            let outcome = if careful {
                let mut next = overlay.clone();
                let outcome = next.reach(nodes, place);
                if outcome.is_ok() {
                    *overlay = next;
                }
                outcome
            } else {
                overlay.reach(nodes, place)
            };
            match outcome {
                Ok(_) => {
                    placed.push(counter);
                }
                Err(sequence::Error::Mismatch(_)) => {
                    if !careful {
                        careful = true;
                        *overlay = base.clone();
                        for at in &placed {
                            if let Some(held) = records.holding(*at) {
                                let placing = Self::placing(writer, *at, held);
                                let resolved = held.resolved().map_err(engine)?;
                                overlay
                                    .reach(nodes, |text| Self::place(text, &resolved, &placing))
                                    .map_err(engine)?;
                            }
                        }
                    }
                }
                Err(error) => return Err(engine(error)),
            }
        }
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

    /// What the device showed once it authored each pending record of `counters`, oldest first:
    /// the canonical version it was authored on, read from its pages when the field has moved
    /// past it, with every record pending then folded on through it, a refused one among them
    /// while the record is within its bound. A record placed since was pending then; one placed
    /// at or before that version is in it. None when its own fold no longer holds. A replay
    /// carries on from where the last one stopped while it stands on the same version and
    /// places the same refused records, so a record is folded once a version, never once for
    /// each record after it.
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
                    let text = if on == self.meta.version {
                        self.caught((keys, prefix))?;
                        self.canonical.clone()
                    } else {
                        let (tops, from) = (first.tops.clone(), first.from);
                        Self::version((keys, prefix), &self.meta, (&tops, None), from, on)?
                    };
                    Replay {
                        on,
                        through: None,
                        bound: u64::MAX,
                        text,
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
                let mut placed = replay.text.clone();
                let resolved = held.resolved().map_err(engine)?;
                let placing = Self::placing(writer, at, held);
                match placed.reach(&pages, |text| Self::place(text, &resolved, &placing)) {
                    Ok(_) => {
                        replay.text = placed;
                        if at == wanted {
                            replay.text.read(&pages).map_err(engine)?;
                            image = Some(replay.text.value().map_err(engine)?);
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

    /// Place a record's edits on `text`: the canonical ops they become.
    fn place(
        text: &mut Text,
        edits: &[v2::Edit],
        placing: &Placing,
    ) -> Result<Vec<OpForm>, sequence::Error> {
        let mut op = 0;
        let mut out = Vec::new();
        for edit in edits {
            out.extend(
                text.place(&edit.form, placing, &mut op)?
                    .into_iter()
                    .map(|placed| placed.op),
            );
        }
        Ok(out)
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
            self.read((keys, prefix))?;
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

    /// The overlay's view root.
    fn root(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<[u8; 32], StorageError> {
        let reader = self.reader(keys, prefix);
        self.overlay.project(&reader).map_err(engine)?;
        self.overlay.root(&mut Hashes::default()).map_err(engine)
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        self.ready((keys, prefix))?;
        self.read((keys, prefix))?;
        self.overlay.value().map_err(engine)
    }

    /// The overlay read whole, for a read of the whole text: an operation that renders nothing
    /// reads only the pages it reaches (`Text::paged`).
    fn read(&mut self, (keys, prefix): (&Keys<'_>, &Prefix)) -> Result<(), StorageError> {
        let reader = self.reader(keys, prefix);
        self.overlay.read(&reader).map_err(engine)
    }

    pub(crate) fn canonical(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Value, StorageError> {
        self.caught((keys, prefix))?;
        let pages = self.pages(keys, prefix);
        self.canonical.read(&pages).map_err(engine)?;
        self.canonical.value().map_err(engine)
    }

    /// The text the overlay renders, as a version a clone shares: what a search index compares
    /// the text an operation leaves against.
    pub(crate) fn rendered(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
    ) -> Result<Rope, StorageError> {
        self.ready((keys, prefix))?;
        self.read((keys, prefix))?;
        Ok(self.overlay.content().clone())
    }

    /// What the rendered text did since `before`, for a search index over it: the window that
    /// tells them apart, widened over the alphanumeric scalars beside it, so its tokens are the
    /// same whatever lies outside it.
    pub(crate) fn moved(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        before: Option<&Rope>,
    ) -> Result<Option<Moved>, StorageError> {
        self.ready((keys, prefix))?;
        self.read((keys, prefix))?;
        Ok(before
            .and_then(|before| {
                self.overlay
                    .content()
                    .window(before, &|scalar| scalar.is_alphanumeric())
            })
            .map(|window| Moved::Edits(vec![window])))
    }

    /// The writes an operation leaves once it succeeds: the overlay's pages it changed, and its
    /// meta, when it changed.
    pub(crate) fn finish(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.keep_overlay((keys, prefix), staged)?;
        self.meta.tally = self.records.tally();
        let meta = self.meta.encode();
        if meta != self.saved {
            staged.put(prefix.meta.clone(), meta.clone());
            self.saved = meta;
        }
        Ok(())
    }

    /// Writes the overlay's pages it does not share with the canonical version once it moved
    /// apart from the one the store keeps, or once the folds of the records past that one weigh
    /// as much as its pages did, while a record is pending; else clears the kept one. One an answer
    /// moved a version on is written again at once, past every row the canonical version retired.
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
        self.overlay.project(&reader).map_err(engine)?;
        let mut paged = Paged::overlay(keys, prefix, self.meta.generation, stamp);
        let roots = if moved {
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
            let roots = overlay
                .persist(&mut paged, &mut Hashes::default())
                .map_err(engine)?;
            if self.meta.past < paged.weight() {
                self.meta.weight = paged.weight();
                return Ok(());
            }
            self.overlay = overlay;
            roots
        };
        self.meta.weight = paged.weight();
        paged.close(staged);
        self.drawn = true;
        self.meta.overlay = Some(Drawn {
            version: self.meta.version,
            stamp,
            tops: roots.encode(),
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

    /// The handler's write of `written`: its changes from the overlay resolved on it (its `B`:
    /// the canonical version and the records before it), applied as they resolve, and kept as
    /// pending record `counter`, which is all the store writes of the field. Answers the
    /// record's edits, none when `written` is the overlay.
    pub(crate) fn edit(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<v2::Edit>>, StorageError> {
        self.ready((keys, prefix))?;
        self.read((keys, prefix))?;
        let changes = match written {
            _ if self.rich => {
                let marks = self.overlay.marks().map_err(engine)?;
                Diff::rich_changes(
                    (
                        (
                            self.overlay.scalars(),
                            self.overlay.chunks(),
                            self.overlay.chunks_rev(),
                        ),
                        &marks,
                    ),
                    written,
                )
                .map_err(engine)?
            }
            Value::String(written) => Diff::text_changes(
                (
                    self.overlay.scalars(),
                    self.overlay.chunks(),
                    self.overlay.chunks_rev(),
                ),
                written,
            )
            .map_err(engine)?,
            _ => {
                return Err(StorageError::InvalidArgument(
                    "a text field's value is a string".to_owned(),
                ))
            }
        };
        if changes.is_empty() {
            return Ok(None);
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
        if self.standing == Standing::Stored {
            self.standing = Standing::Edited;
        }
        let reader = self.reader(keys, prefix);
        let edits = self
            .overlay
            .reach(&reader, |text| {
                text.resolve(changes.clone(), &placing, &mut Mint::new(writer, clock))
            })
            .map_err(engine)?;
        if edits.is_empty() {
            return Ok(None);
        }
        let resolved: Vec<v2::Edit> = edits
            .into_iter()
            .map(|form| v2::Edit {
                path: Vec::new(),
                form,
            })
            .collect();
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
            self.read((keys, prefix))?;
            self.shown
                .insert(tip, Some(self.overlay.value().map_err(engine)?));
        }
        let rendered = self.showed((keys, prefix), writer, &lacking)?;
        self.shown.extend(lacking.into_iter().zip(rendered));
        Ok(())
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
        // A text renders no id, so a record's after-image stands across its ids' renames; only
        // a reclaimed frame, which the canonical versions before it do not hold, needs each kept
        // first.
        if let Some((from, _)) = renames.writers() {
            self.keep((keys, prefix, staged), Some(from), &|_| false)?;
        }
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
            self.caught((keys, prefix))?;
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
    /// lowest base a pending record's `B` folds a record at (its `pin`), else the seq the device
    /// holds. An override placed past it can still decide where a pending record's fold sits, so it
    /// stays on both sides; one at or below it decides nothing any pending or later record reads.
    pub(crate) fn pin(&self) -> u64 {
        self.records.floor().unwrap_or(self.meta.seq)
    }

    /// Write the canonical version's changed pages at the field's next version and its tops to
    /// the meta: one canonical step.
    fn persist(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.caught((keys, prefix))?;
        self.meta.version += 1;
        let mut paged = Paged::new(keys, prefix, self.meta.generation);
        self.canonical.project(&paged).map_err(engine)?;
        paged.stamp(self.meta.version);
        let roots = self
            .canonical
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        self.shed(keys, prefix, paged.retired())?;
        self.meta.tops = roots.encode();
        self.meta.lists = self.canonical.lists();
        // A field's first checkpoint writes every page it holds, which no later checkpoint
        // does: weighing the log against it would let the log grow with the whole value.
        self.meta.cost = if self.meta.checkpoint == 0 {
            0
        } else {
            paged.weight()
        };
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.retired.extend(paged.retired().iter().cloned());
        let retained = self.retained((keys, prefix))?;
        Step::clear(prefix, staged, retained.unwrap_or(self.meta.version));
        paged.finish(staged, retained)
    }

    /// Before the rows a checkpoint retired are deleted, the texts held beside the canonical
    /// version that may still share them read in each path to them (`Text::reach_rows`): the
    /// overlay, while it stands folded, and the version a replay stopped at.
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
            replay.text.reach_rows(&pages, retired).map_err(engine)?;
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

    /// Install one answer page of canonical entries: this replica's own records placed as
    /// its sequencer placed them, on its branch, which leaves its overrides; a Head entry for one
    /// of them as the deployment wrote it, as its own; every other entry applied by its ids;
    /// drops taken out at their seq. The overlay takes each entry as well: another writer's
    /// applied, an own record's landed where its fold stands. The root after the last entry is
    /// checked, the overrides this replica's pin has passed expire on both, and the version is
    /// written as one step. A page that does not continue the field, or whose ids or root do not
    /// hold, writes nothing, and the caller drops this resident copy.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
    ) -> Result<Fed, StorageError> {
        let (read, mut own, mut root) = (keys.pages.bytes(), Vec::new(), None);
        self.caught((keys, prefix))?;
        if author.is_some() && self.records.count() > 0 {
            self.ready((keys, prefix))?;
        }
        // Another writer's entry moves what the overlay renders; only a page of the replica's
        // own records is compared, root against root, before and after it.
        let shown = if self
            .records
            .echoes((keys, prefix), author, entries, self.meta.seq)?
        {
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
        // An answer page ends at a batch's last entry, the one that carries the root.
        let Some(root) = root else {
            return Ok(Fed::Applied {
                seq,
                own,
                archived: crate::types::AuthoritativeApplyResult::default(),
                moved: false,
            });
        };
        let Some(root) = root else {
            return Ok(Fed::Mismatch(
                "an answer page that ends inside a batch".to_owned(),
            ));
        };
        let pages = self.pages(keys, prefix);
        self.canonical.project(&pages).map_err(engine)?;
        let held = self
            .canonical
            .root(&mut Hashes::default())
            .map_err(engine)?;
        if held != root {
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
        let reader = self.reader(keys, prefix);
        step.pin = self.raise((&pages, &reader), author)?;
        self.step(keys, prefix, staged, (&step, keys.pages.bytes() - read))?;
        self.prune((keys, prefix, staged))?;
        let moved = match shown {
            Some(shown) => {
                self.ready((keys, prefix))?;
                self.root((keys, prefix))? != shown
            }
            None => true,
        };
        Ok(Fed::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
            moved,
        })
    }

    /// Purge every dropped run no pending or later record of this replica can read: its
    /// drop and its `named` watermark at or below the replica's pin, and no override carrying or
    /// naming it (docs/spec/fields/drops.yaml, Purge). A record standing below either may name it, or
    /// fold against an item its contraction would re-parent; every later one stands past both. The
    /// descent visits only subtrees holding dropped runs, which are few once each is purged.
    fn purge(text: &mut Text, nodes: &dyn Nodes, pin: u64) -> Result<(), sequence::Error> {
        text.reach(nodes, |text| text.purge(pin)).map(|_| ())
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
                self.own(pages.0, &edits, &placing, entry)?;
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
                self.own(pages.0, &head.resolved, &placing, entry)?;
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
        entry: &Entry,
    ) -> Result<(), sequence::Error> {
        let placed = self
            .canonical
            .reach(nodes, |text| Self::place(text, edits, placing))?;
        let same = placed.len() == entry.resolved.len()
            && placed
                .iter()
                .zip(&entry.resolved)
                .all(|(placed, op)| op.form == *placed);
        if same {
            Ok(())
        } else {
            Err(sequence::Error::mismatch(
                "an own record placed apart from its entry",
            ))
        }
    }

    /// The pin an answer page leaves the field at: the overrides it has passed expire and the drops
    /// it has passed are purged, on the overlay as well while it stands folded, which then stands a
    /// version on; an overlay not folded is folded again.
    fn raise(
        &mut self,
        (pages, reader): (&dyn Nodes, &dyn Nodes),
        author: Option<Writer>,
    ) -> Result<u64, StorageError> {
        let pin = self.pin();
        let kept = matches!(self.folding, Folding::Folded);
        if let Some(writer) = author {
            self.canonical
                .reach(pages, |text| text.expire(writer, pin))
                .map_err(engine)?;
            if kept {
                self.overlay
                    .reach(reader, |text| text.expire(writer, pin))
                    .map_err(engine)?;
            }
        }
        Self::purge(&mut self.canonical, pages, pin).map_err(engine)?;
        if kept {
            Self::purge(&mut self.overlay, reader, pin).map_err(engine)?;
            self.tip = None;
            if self.standing != Standing::Apart {
                self.standing = Standing::Moved;
            }
        } else {
            self.fold(author);
        }
        Ok(pin)
    }

    /// This replica's own record `entry` placed: the overlay lands it where its fold stands,
    /// and folds again when it does not hold it, a record whose fold stayed out.
    fn promote(&mut self, nodes: &dyn Nodes, entry: &Entry, author: Option<Writer>) {
        if !matches!(self.folding, Folding::Folded) {
            return;
        }
        let ops: Vec<(u32, &OpForm)> = (0u32..)
            .zip(entry.resolved.iter().map(|op| &op.form))
            .collect();
        if self
            .overlay
            .reach(nodes, |text| {
                text.promote(&ops, entry.writer, FOLD + entry.counter, entry.seq)
            })
            .is_err()
        {
            self.fold(author);
        }
    }

    /// Another writer's entry by its ids: inserts right after their left, deletes as intervals,
    /// drops out of every view from its seq on; on the overlay as well while it stands folded.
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
            let apply = |text: &mut Text| text.apply(&op.form, tag, owner);
            self.canonical.reach(pages, apply)?;
            if kept && self.overridden(&op.form) {
                self.fold(author);
                kept = false;
            }
            if kept {
                self.overlay.reach(reader, apply)?;
            }
        }
        items.push(Item::Apply {
            seq: entry.seq,
            owner,
            ops: entry.resolved.clone(),
        });
        Ok(())
    }

    /// docs/spec/fields/conflicts.yaml, Commutes
    fn overridden(&self, op: &OpForm) -> bool {
        matches!(op, OpForm::Text(TextOp::Insert { .. }))
            && self
                .overlay
                .overrides
                .iter()
                .any(|held| held.placed.seq >= FOLD)
    }

    /// Stage one page of snapshot answer `answer` at `seq`: each item is a page's key and
    /// the page, written under the field's next generation. The last page names the version's
    /// tops (`roots`) and its view root: the version is opened from the staged pages and its
    /// root checked, then the field switches to the new generation, the old one listed for the
    /// next step's reclaim; the records it holds (`held`) leave and the rest fold on it. Answers,
    /// on the last page, the records it holds, or `Err` with a root that did not check, the
    /// staged generation cleared.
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
            // A new answer clears whatever an earlier one staged.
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
        let roots = Roots::decode(tops).map_err(|refusal| refused(&refusal))?;
        let opened = Text::open(CONTAINER, &staging, &roots, Default::default(), self.rich);
        let mut text = match opened {
            Ok(text) => text,
            Err(sequence::Error::Mismatch(what) | sequence::Error::Store(what)) => {
                prefix.clear(next, staged);
                return Ok(Err(what));
            }
            Err(error) => return Err(engine(error)),
        };
        text.rehash();
        if text.root(&mut Hashes::default()).map_err(engine)? != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        index(&mut text)?;
        text.file(&mut staging).map_err(engine)?;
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
        self.meta.lists = text.lists();
        self.meta.version = self.meta.version.max(stage.version).max(seq);
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = 0;
        Step::clear(prefix, staged, u64::MAX);
        staging.stamp(self.meta.version);
        staging.drop_generation(old);
        staging.finish(staged, None)?;
        self.canonical = text;
        self.behind = None;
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
