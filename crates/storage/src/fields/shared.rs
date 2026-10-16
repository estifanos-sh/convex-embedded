//! A text on the device over the v2 engine (architecture v2 §6), plain or with marks: its
//! canonical version is the shared tree the feed builds, with this replica's unexpired overrides
//! and own-authored-delete marks on its own items, held as order and view pages (and a rich
//! text's mark view pages) under a generation (`Paged`); its pending
//! records are their resolved edits, standing on their base and the records before them. The
//! overlay a handler reads is the canonical version with every pending record folded on, in
//! memory only, as the deployment folds a writer's in-flight records for `B`: so an edit writes
//! its pending record and nothing else of the field, and a reopen folds them again.

use std::collections::{BTreeMap, BTreeSet};

use sequence::v2::lane::Lane;
use sequence::v2::{Hashes, Mint, OpForm, Placing, Roots, Tag, Text, Under, FOLD};
use sequence::{v2, Diff, Entry, Kind, Own, Writer};
use value::Value;

use super::engine;
use super::meta::{Meta, Pending};
use super::paged::Paged;
use super::prefix::Prefix;
use super::records::Records;
use super::renames::Renames;
use super::steps::{Item, Step};
use super::writes::Writes;
use super::Fed;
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

pub(crate) struct Shared {
    pub(crate) meta: Meta,
    pub(crate) records: Records,
    /// Whether it is a text with marks.
    rich: bool,
    canonical: Text,
    overlay: Text,
    stage: Option<Stage>,
    /// The meta as the store last held it: an operation that leaves it writes nothing of it.
    saved: Vec<u8>,
    /// After-images rendered for a read, by the pending record that has no after-image kept:
    /// an after-image never changes while its record is pending, so each is replayed once.
    shown: BTreeMap<u64, Option<Value>>,
    /// The newest pending record when the overlay holds it as authored, on the canonical version
    /// it was authored on: the overlay is its after-image.
    tip: Option<u64>,
}

/// The overrides and own-authored-delete marks a text's order holds, which its container index
/// lists for its frame and its expiry.
fn index(text: &mut Text) -> Result<(), StorageError> {
    (text.overrides, text.marks) = Lane::indexed(&text.order).map_err(engine)?;
    Ok(())
}

/// The window an edit from `before` to `after` changed, widened over the alphanumeric characters
/// beside it, so its tokens are the same whatever lies outside it.
fn window(before: &str, after: &str) -> Option<(String, String)> {
    let prefix = before
        .char_indices()
        .zip(after.chars())
        .find(|((_, old), new)| old != new)
        .map_or_else(|| before.len().min(after.len()), |((at, _), _)| at);
    let room = before.len().min(after.len()) - prefix;
    let suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(room)
        .take_while(|(old, new)| old == new)
        .count();
    let mut suffix = suffix;
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    if prefix == before.len() && prefix == after.len() {
        return None;
    }
    let from = before[..prefix]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric())
        .last()
        .map_or(prefix, |(at, _)| at);
    let tail = &before[before.len() - suffix..];
    let widen = tail
        .char_indices()
        .find(|(_, ch)| !ch.is_alphanumeric())
        .map_or(tail.len(), |(at, _)| at);
    let to = |text: &str| text.len() - suffix + widen;
    Some((
        before[from..to(before)].to_owned(),
        after[from..to(after)].to_owned(),
    ))
}

impl Shared {
    /// The field `meta` describes, read from the store: its canonical version from its pages,
    /// then its pending records folded on.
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
            &meta.tops,
            meta.checkpoint,
            meta.version,
        )?;
        let records = Records::open(keys, prefix)?;
        let saved = meta.encode();
        let mut field = Self {
            meta,
            records,
            rich,
            overlay: canonical.clone(),
            canonical,
            stage: None,
            saved,
            shown: BTreeMap::new(),
            tip: None,
        };
        field.fold(writer)?;
        Ok(field)
    }

    /// Canonical version `to`: the checkpoint at `from` its `tops` name, read from its pages,
    /// with the steps logged past it through `to` replayed.
    fn version(
        (keys, prefix): (&Keys<'_>, &Prefix),
        meta: &Meta,
        tops: &[u8],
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
        let mut text = Text::open(CONTAINER, &paged, &roots, (Vec::new(), Vec::new()), rich)
            .map_err(engine)?;
        index(&mut text)?;
        for step in Step::read(keys, prefix, from, to)? {
            Self::replay(&mut text, &step)?;
        }
        Ok(text)
    }

    /// One logged step on `text`, as its answer page applied it.
    fn replay(text: &mut Text, step: &Step) -> Result<(), StorageError> {
        for item in &step.items {
            match item {
                Item::Apply { seq, owner, ops } => {
                    for (index, op) in ops.iter().enumerate() {
                        let tag = Tag::new(*seq, u32::try_from(index).unwrap_or(u32::MAX));
                        text.apply(&op.form, tag, *owner).map_err(engine)?;
                    }
                }
                Item::Place { placing, edits, .. } => {
                    Self::place(text, edits, placing).map_err(engine)?;
                }
            }
        }
        if let Some(writer) = step.author {
            text.expire(writer, step.pin).map_err(engine)?;
        }
        Self::purge(text, step.pin)
    }

    /// The overlay again: the canonical version with every pending record folded on in counter
    /// order, each on its writer's branch at its own base, as the deployment folds them for a
    /// later record's `B`. A record whose edits name an id the overlay does not hold stood on a
    /// record that left; it stays out.
    fn fold(&mut self, writer: Option<Writer>) -> Result<(), StorageError> {
        self.overlay = self.canonical.clone();
        self.tip = None;
        let Some(writer) = writer else {
            return Ok(());
        };
        let mut tip = None;
        for (counter, held) in self.records.all() {
            if !held.pending() {
                continue;
            }
            let mut next = self.overlay.clone();
            match Self::place(
                &mut next,
                &held.resolved,
                &Self::placing(writer, counter, held),
            ) {
                Ok(_) => {
                    self.overlay = next;
                    tip = (held.authored == self.meta.version).then_some(counter);
                }
                Err(sequence::Error::Mismatch(_)) => tip = None,
                Err(error) => return Err(engine(error)),
            }
        }
        self.tip = tip;
        Ok(())
    }

    /// Where pending record `counter` folds: at its own floor, as it was placed when authored and
    /// as a later record's `B` folds it (§3.5).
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
    /// past it, with every record pending then folded on through it. A record placed since was
    /// pending then; one placed at or before that version is in it. None when its own fold no
    /// longer holds. The records authored on one version share one replay, so a record is
    /// folded once a version, never once for each record after it.
    fn showed(
        &self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let mut out = Vec::with_capacity(counters.len());
        let mut from = 0;
        while from < counters.len() {
            let Some(first) = self.records.pending(counters[from]) else {
                out.push(None);
                from += 1;
                continue;
            };
            let on = first.authored;
            let mut to = from + 1;
            while counters.get(to).is_some_and(|counter| {
                self.records
                    .pending(*counter)
                    .is_some_and(|held| held.authored == on)
            }) {
                to += 1;
            }
            let mut text = if on == self.meta.version {
                self.canonical.clone()
            } else {
                Self::version((keys, prefix), &self.meta, &first.tops, first.from, on)?
            };
            let mut wanted = counters[from..to].iter().peekable();
            for (at, held) in self.records.all() {
                let Some(next) = wanted.peek() else {
                    break;
                };
                if held.settled.is_some_and(|settled| settled <= on) {
                    continue;
                }
                let shown = at == **next;
                let mut placed = text.clone();
                match Self::place(
                    &mut placed,
                    &held.resolved,
                    &Self::placing(writer, at, held),
                ) {
                    Ok(_) => {
                        text = placed;
                        if shown {
                            out.push(Some(text.value().map_err(engine)?));
                        }
                    }
                    Err(sequence::Error::Mismatch(_)) if shown => out.push(None),
                    Err(sequence::Error::Mismatch(_)) => {}
                    Err(error) => return Err(engine(error)),
                }
                if shown {
                    wanted.next();
                }
            }
            from = to;
        }
        Ok(out)
    }

    /// Before a step that a lazy after-image cannot stand across (a record that leaves, a reclaim
    /// renaming ids, a snapshot replacing the pages), every pending record that has no
    /// after-image kept, but those the step resolves (`gone`), keeps the one the device showed.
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
            .all()
            .filter(|(counter, held)| held.pending() && held.image.is_none() && !gone(*counter))
            .map(|(counter, _)| counter)
            .collect();
        self.render((keys, prefix), writer, &lacking)?;
        for counter in lacking {
            if let Some(Some(image)) = self.shown.remove(&counter) {
                self.records.update(prefix, staged, counter, &mut |held| {
                    held.image = Some(image.clone());
                });
            }
        }
        Ok(())
    }

    /// The oldest checkpoint a pending record without a kept after-image stands on: its pages
    /// stay, and so do the steps logged past it.
    fn retained(&self) -> Option<u64> {
        self.records
            .all()
            .filter(|(_, held)| held.pending() && held.image.is_none())
            .map(|(_, held)| held.from)
            .min()
    }

    /// Drop every placed record no pending record's after-image folds: one placed at or before
    /// the version every later pending record without a kept image was authored on.
    fn prune(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let mut lowest = u64::MAX;
        let mut gone = Vec::new();
        for (counter, held) in self.records.all().rev() {
            match held.settled {
                None if held.image.is_none() => lowest = lowest.min(held.authored),
                Some(settled) if settled <= lowest => gone.push(counter),
                _ => {}
            }
        }
        for counter in gone {
            self.records.remove(prefix, staged, counter);
        }
        let records = &self.records;
        self.shown.retain(|counter, _| {
            records
                .pending(*counter)
                .is_some_and(|held| held.image.is_none())
        });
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

    /// The items the canonical version holds that no longer render.
    pub(crate) fn tombstones(&self) -> u64 {
        self.canonical.order.total() - self.canonical.order.visible()
    }

    /// What the text holds resident: its canonical version's weight; the overlay shares its
    /// pages but for what pending records change.
    pub(crate) fn weight(&self) -> usize {
        self.canonical.weight()
    }

    pub(crate) fn idle(&self) -> bool {
        self.records.count() == 0 && self.stage.is_none()
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(&self) -> Result<Value, StorageError> {
        self.overlay.value().map_err(engine)
    }

    pub(crate) fn canonical(&self) -> Result<Value, StorageError> {
        self.canonical.value().map_err(engine)
    }

    /// The text the overlay renders, which a search index reads.
    pub(crate) fn rendered(&self) -> Result<String, StorageError> {
        self.overlay.render().map_err(engine)
    }

    /// What the rendered text did between `before` and now, for a search index over it.
    pub(crate) fn moved(&self, before: Option<&str>) -> Option<Moved> {
        let after = self.overlay.render().ok()?;
        let window = window(before?, &after)?;
        Some(Moved::Edits(vec![window]))
    }

    /// The writes an operation leaves once it succeeds: its meta, when it changed.
    pub(crate) fn finish(&mut self, prefix: &Prefix, staged: &mut Writes) {
        let meta = self.meta.encode();
        if meta != self.saved {
            staged.put(prefix.meta.clone(), meta.clone());
            self.saved = meta;
        }
    }

    /// The handler's write of `written`: its changes from the overlay resolved on it (its `B`:
    /// the canonical version and the records before it), applied as they resolve, and kept as
    /// pending record `counter`, which is all the store writes of the field. Answers the
    /// record's edits, none when `written` is the overlay.
    pub(crate) fn edit(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Option<Vec<v2::Edit>>, StorageError> {
        let changes = match written {
            _ if self.rich => {
                let marks = self.overlay.marks().map_err(engine)?;
                Diff::rich_changes(
                    ((self.overlay.chunks(), self.overlay.chunks_rev()), &marks),
                    written,
                )
                .map_err(engine)?
            }
            Value::String(written) => {
                Diff::text_changes((self.overlay.chunks(), self.overlay.chunks_rev()), written)
            }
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
        let mut mint = Mint::new(writer, clock);
        self.tip = None;
        let edits = self
            .overlay
            .resolve(changes, &placing, &mut mint)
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
        self.records.put(
            prefix,
            staged,
            counter,
            Pending {
                base: self.meta.seq,
                pin,
                clock,
                resolved: resolved.clone(),
                authored: self.meta.version,
                tops: self.meta.tops.clone(),
                from: self.meta.checkpoint,
                ..Pending::default()
            },
        );
        self.tip = Some(counter);
        Ok(Some(resolved))
    }

    /// Each pending record of `counters`' after-image (§2.7), oldest first: the one kept with it,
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
        Ok(counters
            .iter()
            .map(|counter| match self.records.pending(*counter) {
                Some(Pending {
                    image: Some(image), ..
                }) => Some(image.clone()),
                Some(_) => self.shown.get(counter).cloned().flatten(),
                None => None,
            })
            .collect())
    }

    /// Renders into `shown` the after-image of each pending record of `counters` that has none
    /// kept or rendered, all in one pass (`showed`).
    fn render(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Writer,
        counters: &[u64],
    ) -> Result<(), StorageError> {
        let lacking: Vec<u64> = counters
            .iter()
            .copied()
            .filter(|counter| {
                !self.shown.contains_key(counter)
                    && self
                        .records
                        .pending(*counter)
                        .is_some_and(|held| held.image.is_none())
            })
            .collect::<BTreeSet<u64>>()
            .into_iter()
            .collect();
        let mut lacking = lacking;
        if let Some(tip) = self.tip.filter(|tip| lacking.last() == Some(tip)) {
            lacking.pop();
            self.shown
                .insert(tip, Some(self.overlay.value().map_err(engine)?));
        }
        let rendered = self.showed((keys, prefix), writer, &lacking)?;
        self.shown.extend(lacking.into_iter().zip(rendered));
        Ok(())
    }

    /// A record that settled without merging leaves the overlay, and the records that named its
    /// ids with it. Answers whether it was pending here.
    pub(crate) fn refuse(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        writer: Option<Writer>,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.records.pending(counter).is_none() {
            return Ok(false);
        }
        self.keep((keys, prefix, staged), writer, &|held| held == counter)?;
        self.records.remove(prefix, staged, counter);
        self.prune(prefix, staged);
        self.fold(writer)?;
        Ok(true)
    }

    /// Records `moved` mint from new clocks (each counter with its first clock), and every id
    /// they minted is renamed by `renames`, in their edits and so in the overlay they fold to. A
    /// reclaim's fresh writer also takes the frame of the writer it replaces, in the canonical
    /// version, which is a canonical step of its own (§3.5).
    pub(crate) fn reclock(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        writer: Option<Writer>,
        moved: &[(u64, u64)],
        renames: &Renames,
    ) -> Result<(), StorageError> {
        // What each record showed, kept before its ids are renamed and its frame reclaimed.
        let showed = renames.writers().map_or(writer, |(from, _)| Some(from));
        self.keep((keys, prefix, staged), showed, &|_| false)?;
        self.prune(prefix, staged);
        let clocks: BTreeMap<u64, u64> = moved.iter().copied().collect();
        for counter in self.records.counters() {
            self.records.update(prefix, staged, counter, &mut |held| {
                renames.resolved(&mut held.resolved);
                if let Some(clock) = clocks.get(&counter) {
                    held.clock = *clock;
                }
            });
        }
        if let Some((from, to)) = renames.writers() {
            self.canonical.reclaim(from, to);
            self.persist(keys, prefix, staged)?;
        }
        self.fold(writer)
    }

    /// The floor a record authored now takes: the seq the device holds, which its own base is, or
    /// lower, the floor of a pending record its `B` folds, since that record is placed at its own
    /// floor (§3.5).
    fn floor(&self) -> u64 {
        self.records
            .all()
            .filter(|(_, held)| held.pending())
            .map(|(_, held)| held.pin)
            .min()
            .unwrap_or(self.meta.seq)
            .min(self.meta.seq)
    }

    /// The pin this replica's records hold the field at (§8.1): the lowest base a pending
    /// record's `B` folds a record at (its `pin`), else the seq the device holds. An override
    /// placed past it can still decide where a pending record's fold sits, so it stays on both
    /// sides; one at or below it decides nothing any pending or later record reads (§3.5).
    pub(crate) fn pin(&self) -> u64 {
        self.records
            .all()
            .filter(|(_, held)| held.pending())
            .map(|(_, held)| held.pin)
            .min()
            .unwrap_or(self.meta.seq)
    }

    /// Write the canonical version's changed pages at the field's next version and its tops to
    /// the meta: one canonical step.
    fn persist(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        self.meta.version += 1;
        let mut paged = Paged::new(keys, prefix, self.meta.generation);
        paged.stamp(self.meta.version);
        let roots = self
            .canonical
            .persist(&mut paged, &mut Hashes::default())
            .map_err(engine)?;
        self.meta.tops = roots.encode();
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = paged.weight();
        let retained = self.retained();
        Step::clear(prefix, staged, retained.unwrap_or(self.meta.version));
        paged.finish(staged, retained)
    }

    /// One answer page's step: logged past the checkpoint while the steps since it weigh less
    /// than it did, else written as the next checkpoint.
    fn step(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        step: &Step,
    ) -> Result<(), StorageError> {
        if self.meta.logged >= self.meta.cost {
            return self.persist(keys, prefix, staged);
        }
        self.meta.version += 1;
        self.meta.logged += step.put(prefix, staged, self.meta.version);
        Ok(())
    }

    /// Install one answer page of canonical entries (§6.2): this replica's own records placed as
    /// its sequencer placed them, on its branch, which leaves its overrides; a Head entry for one
    /// of them as the deployment wrote it, as its own; every other entry applied by its ids;
    /// drops taken out at their seq. The root after the last entry is checked, the overrides
    /// this replica's pin has passed expire, and the version is written as one step. A page
    /// that does not continue the field, or whose ids or root do not hold, writes nothing, and
    /// the caller drops this resident copy.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
        heads: &BTreeMap<u64, Own>,
    ) -> Result<Fed, StorageError> {
        let mut own = Vec::new();
        let mut root = None;
        let mut step = Step {
            author,
            ..Step::default()
        };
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
            let placed = match self.entry(author, entry, heads, (&mut own, &mut step.items)) {
                Ok(()) => Ok(()),
                Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                Err(error) => Err(engine(error)),
            };
            placed?;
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
            });
        };
        let Some(root) = root else {
            return Ok(Fed::Mismatch(
                "an answer page that ends inside a batch".to_owned(),
            ));
        };
        if self
            .canonical
            .root(&mut Hashes::default())
            .map_err(engine)?
            != root
        {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        // Placed at the version this step writes: kept while an after-image folds it.
        let version = self.meta.version + 1;
        for counter in &own {
            self.records.update(prefix, staged, *counter, &mut |held| {
                held.settled = Some(version);
            });
        }
        let pin = self.pin();
        if let Some(writer) = author {
            self.canonical.expire(writer, pin).map_err(engine)?;
        }
        Self::purge(&mut self.canonical, pin)?;
        step.pin = pin;
        self.step(keys, prefix, staged, &step)?;
        self.prune(prefix, staged);
        self.fold(author)?;
        Ok(Fed::Applied {
            seq,
            own,
            archived: crate::types::AuthoritativeApplyResult::default(),
        })
    }

    /// Purge every dropped run no pending or later record of this replica can read (§8.3): its
    /// drop and its `named` watermark at or below the replica's pin, and no override carrying or
    /// naming it (FIX 3). A record standing below either may name it, or fold against an item
    /// its contraction would re-parent; every later one stands past both. The descent visits
    /// only subtrees holding dropped runs, which are few once each is purged.
    fn purge(text: &mut Text, pin: u64) -> Result<(), StorageError> {
        let mut overridden = BTreeSet::new();
        for held in &text.overrides {
            overridden.insert(held.first);
            if let Under::After(id) = held.under {
                overridden.insert(id);
            }
        }
        let order = &mut text.order;
        let mut at = 0;
        loop {
            let total = order.total();
            let Some(found) = order
                .find(
                    at,
                    total,
                    &|summary| summary.dropped > 0,
                    &|run| run.dropped.is_some(),
                    false,
                )
                .map_err(engine)?
            else {
                return Ok(());
            };
            let spot = order
                .seek(found)
                .map_err(engine)?
                .ok_or_else(|| broken("a dropped run past the order"))?;
            let len = spot.run.len - spot.offset;
            let first = spot.id();
            let named = (0..len).any(|offset| overridden.contains(&first.add(offset)));
            let ready = spot.run.dropped.is_some_and(|dropped| dropped <= pin)
                && spot.run.named <= pin
                && !named;
            if ready {
                order.purge(&first, len).map_err(engine)?;
                at = found;
            } else {
                at = found + u64::from(len);
            }
        }
    }

    /// One canonical entry on the canonical version.
    fn entry(
        &mut self,
        author: Option<Writer>,
        entry: &Entry,
        heads: &BTreeMap<u64, Own>,
        (own, items): (&mut Vec<u64>, &mut Vec<Item>),
    ) -> Result<(), sequence::Error> {
        if entry.resolved.is_empty() && !entry.ops.is_empty() {
            return Err(sequence::Error::mismatch("an entry a text does not hold"));
        }
        let Some(writer) = author else {
            return self.apply(entry, entry.head_of.map(|(of, _)| of), items);
        };
        if entry.writer == writer {
            if let Some(held) = self.records.pending(entry.counter) {
                own.push(entry.counter);
                let placing = Placing {
                    writer,
                    base: held.base,
                    pin: held.pin,
                    seq: entry.seq,
                    own: true,
                    names: true,
                };
                let (edits, clock) = (held.resolved.clone(), held.clock);
                self.own(&edits, &placing, entry)?;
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
            let floor = self.records.pending(counter).map(|held| held.pin);
            if floor.is_some() {
                own.push(counter);
            }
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
                self.own(&head.resolved, &placing, entry)?;
                items.push(Item::Place {
                    placing,
                    minter: head.writer,
                    clock: head.clock,
                    edits: head.resolved.clone(),
                });
                return Ok(());
            }
        }
        self.apply(entry, entry.head_of.map(|(of, _)| of), items)
    }

    /// This writer's own record or Head placed on its branch, which must give the entry's ops.
    fn own(
        &mut self,
        edits: &[v2::Edit],
        placing: &Placing,
        entry: &Entry,
    ) -> Result<(), sequence::Error> {
        let placed = Self::place(&mut self.canonical, edits, placing)?;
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

    /// Another writer's entry by its ids: inserts right after their left, deletes as intervals,
    /// drops out of every view from its seq on.
    fn apply(
        &mut self,
        entry: &Entry,
        owner: Option<Writer>,
        items: &mut Vec<Item>,
    ) -> Result<(), sequence::Error> {
        for (index, op) in entry.resolved.iter().enumerate() {
            let tag = Tag::new(entry.seq, u32::try_from(index).unwrap_or(u32::MAX));
            self.canonical.apply(&op.form, tag, owner)?;
        }
        items.push(Item::Apply {
            seq: entry.seq,
            owner,
            ops: entry.resolved.clone(),
        });
        Ok(())
    }

    /// Stage one page of snapshot answer `answer` at `seq` (§6.2): each item is a page's key and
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
        let next = self.meta.generation.wrapping_add(1);
        if self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.answer != answer || stage.seq != seq)
        {
            // A new answer clears whatever an earlier one staged (P5).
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
                v2::Tree::View | v2::Tree::Marks | v2::Tree::Directory => {
                    v2::Page::View(v2::ViewPage::decode(rest).map_err(|it| refused(&it))?)
                }
            };
            stage.version = stage.version.max(key.version);
            staging.put(key, page);
        }
        let Some((root, tops)) = last else {
            staging.writes.append(staged);
            return Ok(Ok(None));
        };
        let stage = self.stage.take().ok_or_else(|| broken("a stage"))?;
        let roots = Roots::decode(tops).map_err(|refusal| refused(&refusal))?;
        let opened = Text::open(
            CONTAINER,
            &staging,
            &roots,
            (Vec::new(), Vec::new()),
            self.rich,
        );
        let mut text = match opened {
            Ok(text) => text,
            Err(sequence::Error::Mismatch(what) | sequence::Error::Store(what)) => {
                prefix.clear(next, staged);
                return Ok(Err(what));
            }
            Err(error) => return Err(engine(error)),
        };
        if text.root(&mut Hashes::default()).map_err(engine)? != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        index(&mut text)?;
        self.keep((keys, prefix, staged), writer, &|counter| {
            held.contains(&counter)
        })?;
        let old = self.meta.generation;
        self.meta.generation = next;
        self.meta.seq = seq;
        self.meta.tops = tops.to_vec();
        self.meta.version = self.meta.version.max(stage.version).max(seq);
        self.meta.checkpoint = self.meta.version;
        self.meta.logged = 0;
        self.meta.cost = 0;
        Step::clear(prefix, staged, u64::MAX);
        staging.stamp(self.meta.version);
        staging.drop_generation(old);
        staging.finish(staged, None)?;
        self.canonical = text;
        let mut out = Vec::new();
        for counter in held {
            if self.records.pending(*counter).is_some() {
                self.records.remove(prefix, staged, *counter);
                out.push(*counter);
            }
        }
        self.prune(prefix, staged);
        self.fold(writer)?;
        Ok(Ok(Some(out)))
    }
}
