//! docs/spec/fields/log.yaml, Unlanded: the unsent records a seed held, their ops rewritten onto
//! the landed log through one map from the seed's cells to the log's.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::rc::Rc;

use rustc_hash::FxHashMap;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Content, Edited};
use sequence::chunk::items::{Hung, ItemId};
use sequence::chunk::key::{Author, El, Inc, Key, Run, Tie, Who, resolve};
use sequence::chunk::list;
use sequence::chunk::map::Maps;
use sequence::chunk::mint::{Minted, mint};
use sequence::chunk::op::Op;
use sequence::chunk::pages::Pages;
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Span, Text, count};
use value::Value;

use super::write::{expected, spelled};
use super::{Containers, Docs, Draft, Head};
use crate::error::StorageError;
use crate::held::align::Snakes;
use crate::held::view::lost;

/// A container's cells in key order, each a char's or an item's key, and each run's stretches
/// by offset, so a key finds its cell.
#[derive(Default)]
struct Cells {
    segs: Vec<(Run, i64, usize)>,
    starts: Vec<usize>,
    runs: FxHashMap<Run, Vec<(i64, usize, usize)>>,
    len: usize,
}

impl Cells {
    fn push(&mut self, run: &Run, off: i64, len: usize) {
        if len == 0 {
            return;
        }
        match self.segs.last_mut() {
            Some((last, from, held)) if **last == **run && *from + count(*held) == off => {
                *held += len;
            }
            _ => {
                self.starts.push(self.len);
                self.segs.push((Run::clone(run), off, len));
            }
        }
        let stretches = self.runs.entry(Run::clone(run)).or_default();
        match stretches.last_mut() {
            Some((from, held, first))
                if *from + count(*held) == off && *first + *held == self.len =>
            {
                *held += len;
            }
            _ => stretches.push((off, len, self.len)),
        }
        self.len += len;
    }

    fn sorted(mut self) -> Self {
        for stretches in self.runs.values_mut() {
            stretches.sort_unstable_by_key(|(off, _, _)| *off);
        }
        self
    }

    fn of(text: &Text) -> Self {
        let mut cells = Self::default();
        for seg in &text.segs {
            cells.push(&seg.run, seg.off, seg.len);
        }
        cells.sorted()
    }

    /// The key of cell `cell`.
    fn key(&self, cell: usize) -> Option<(&Run, i64)> {
        let at = self
            .starts
            .partition_point(|start| *start <= cell)
            .checked_sub(1)?;
        let (run, off, len) = self.segs.get(at)?;
        let within = cell - self.starts.get(at)?;
        (within < *len).then(|| (run, off + count(within)))
    }

    /// The cell of the key `run` and `off`, none where no cell holds it.
    fn cell(&self, run: &Run, off: i64) -> Option<usize> {
        let stretches = self.runs.get(run)?;
        let at = stretches
            .partition_point(|(from, _, _)| *from <= off)
            .checked_sub(1)?;
        let (from, len, first) = stretches.get(at)?;
        let within = usize::try_from(off - from).ok()?;
        (within < *len).then_some(first + within)
    }
}

/// A key on the log, none where the log holds no image of one.
type Image = Option<(Run, i64)>;

/// A key a record minted over the seed: the seed cells before it, and once its record is
/// rewritten, the key it takes on the log.
struct Own {
    gap: usize,
    image: Image,
    parent: Hung,
}

/// One container's map from the seed to the log.
struct Lane {
    seed: Cells,
    log: Cells,
    /// Each seed cell's log cell, where the two values hold one char or item alike.
    image: Vec<Option<u32>>,
    /// The nearest seed cell at or before each that the log keeps in order, and the nearest at
    /// or after each, one past the last answering none: what an insert lands between.
    before: Vec<Option<u32>>,
    after: Vec<Option<u32>>,
    /// The seed's items by id, and the log's ids by cell.
    ids: FxHashMap<ItemId, usize>,
    logged: Vec<ItemId>,
    /// The keys the records minted, in the seed's key order, and each run's by offset.
    own: Vec<Own>,
    by: FxHashMap<Run, Vec<(i64, usize)>>,
    /// Those a rewritten record took to the log.
    done: BTreeSet<usize>,
    /// The log's router, which a key minted on it is minted through.
    router: Router,
    /// A list's or a tree's lane on a log born from another value, whose items pair by exact
    /// identity alone.
    foreign: bool,
    /// On such a log, an item of the log no seed item pairs with, which may be one a seed item
    /// with no pair names, changed since: an op naming that seed item, or a key placed right
    /// after it, is refused.
    stray: bool,
    siblings: Option<Siblings>,
}

/// docs/spec/fields/log.yaml, Unlanded
#[derive(Default)]
struct Siblings {
    groups: FxHashMap<Hung, Group>,
    seeded: Vec<ItemId>,
    done: FxHashMap<Hung, BTreeSet<usize>>,
}

#[derive(Default)]
struct Group {
    cells: Vec<u32>,
    anchored: Vec<u32>,
}

/// docs/spec/fields/log.yaml, Unlanded: every container's map from the seed to the landed log.
pub(super) struct Rekey {
    addresses: Vec<Vec<String>>,
    lanes: Vec<Lane>,
}

/// The landed log a re-key reads: the heads its answer carried by address, read in place, which
/// the field then jumps to.
pub(super) struct Theirs<'a> {
    pub(super) heads: &'a [(Vec<String>, Head)],
    pub(super) foreign: bool,
    /// The index the view holds the writer's own items under and the one a bare hold named them
    /// under (docs/spec/fields/log.yaml, Born).
    pub(super) bare: Option<(u32, u32)>,
}

/// A container's chunks in its router's order, and that router.
struct Laid<'a> {
    router: &'a Router,
    chunks: Vec<&'a Chunk>,
}

impl<'a> Laid<'a> {
    fn docs(docs: &'a Docs) -> Self {
        Self {
            router: &docs.router,
            chunks: docs
                .router
                .entries()
                .iter()
                .filter_map(|entry| docs.chunks.get(&entry.inc))
                .collect(),
        }
    }

    fn head(head: &'a Head) -> Self {
        let by: FxHashMap<Inc, &Chunk> =
            head.chunks.iter().map(|chunk| (chunk.inc, chunk)).collect();
        Self {
            router: &head.router,
            chunks: head
                .router
                .entries()
                .iter()
                .filter_map(|entry| by.get(&entry.inc).copied())
                .collect(),
        }
    }

    /// The container's text in its router's order.
    fn joined(&self) -> Text {
        Text {
            segs: Pages::joined(self.chunks.iter().map(|chunk| &chunk.text.segs)),
        }
    }
}

impl Rekey {
    /// The map from `seed`'s cells to `theirs`, read once: each text's chars by the alignment of
    /// the two texts ([`aligned`]), each list's and tree's items by exact identity ([`paired`]),
    /// and the keys `records` minted over the seed in its key order, each beside the index the
    /// seed's head holds its writer's cells under.
    pub(super) fn new(
        seed: &Containers,
        theirs: &Theirs<'_>,
        records: &[(&Draft, u32, (Author, Tie))],
        kept: &[(&Draft, u32)],
        snakes: &mut Snakes,
    ) -> Result<Self, StorageError> {
        let head = |address: &[String]| {
            theirs
                .heads
                .iter()
                .find(|(held, _)| *held == address)
                .map(|(_, head)| head)
        };
        let retie = if theirs.foreign {
            None
        } else {
            seed.ties(
                seed.containers
                    .values()
                    .filter(|held| matches!(held.content, Content::Text | Content::Marks))
                    .filter_map(|held| head(&held.address)),
            )
        };
        let mut lanes = Vec::with_capacity(seed.containers.len());
        for held in seed.containers.values() {
            let (address, content, ours) = (&held.address, &held.content, &held.head);
            let mine = Laid::docs(ours);
            // A container the answer does not carry stays the seed's through the jump.
            let (now, foreign, maps) = match head(address) {
                Some(head) => (Laid::head(head), theirs.foreign, head.maps.as_slice()),
                None => (Laid::docs(ours), false, &[][..]),
            };
            let mut lane = match content {
                Content::Text | Content::Marks => {
                    let mut through = ours.maps.clone();
                    for map in maps {
                        through.insert(map.clone());
                    }
                    #[cfg(feature = "counters")]
                    let _aligning = crate::Phase::enter("rekey: chars");
                    Lane::chars((&mine, &now), retie, (!foreign).then_some(&through), snakes)?
                }
                Content::List | Content::Tree => {
                    #[cfg(feature = "counters")]
                    let _pairing = crate::Phase::enter("rekey: items");
                    snakes.counted.aligned += 1;
                    let tree = (*content == Content::Tree).then_some(ours);
                    Lane::items((&mine, &now), (foreign, tree), theirs.bare)
                }
                Content::Keyed => Lane::new(Cells::default(), Cells::default(), Vec::new()),
            };
            #[cfg(feature = "counters")]
            let _minting = crate::Phase::enter("rekey: minted");
            lane.router = now.router.clone();
            lane.minted(address, &ours.router, records, kept)?;
            lanes.push(lane);
        }
        Ok(Self {
            addresses: seed
                .containers
                .values()
                .map(|held| held.address.clone())
                .collect(),
            lanes,
        })
    }

    /// `record`'s ops on the log: each key or id it names taken through the map, each key it
    /// minted minted again on the log under `author` from `counter`, its own keys read under
    /// `own`, the index the head holds its writer's cells under; or its refusal, which leaves the
    /// map as it stood.
    pub(super) fn record(
        &mut self,
        record: &Draft,
        (own, author): (u32, (Author, Tie)),
        counter: &mut i64,
    ) -> Result<Vec<Edited>, StorageError> {
        let mut keyed = Vec::new();
        let rewritten = self.rewrite(record, (own, author), counter, &mut keyed);
        if rewritten.is_err() {
            for (lane, at) in keyed {
                if let Some(lane) = self.lanes.get_mut(lane) {
                    lane.done.remove(&at);
                    if let Some(siblings) = &mut lane.siblings
                        && let Some(own) = lane.own.get(at)
                        && let Some(done) = siblings.done.get_mut(&own.parent)
                    {
                        done.remove(&at);
                    }
                    if let Some(own) = lane.own.get_mut(at) {
                        own.image = None;
                    }
                }
            }
        }
        rewritten
    }

    fn rewrite(
        &mut self,
        record: &Draft,
        (own, author): (u32, (Author, Tie)),
        counter: &mut i64,
        keyed: &mut Vec<(usize, usize)>,
    ) -> Result<Vec<Edited>, StorageError> {
        let mut out = Vec::with_capacity(record.edits.len());
        let mut commands = 0;
        for edited in &record.edits {
            let at = self
                .addresses
                .iter()
                .position(|address| *address == edited.address)
                .ok_or_else(|| lost("container"))?;
            let lane = self.lanes.get_mut(at).ok_or_else(|| lost("container"))?;
            let mut ops = Vec::with_capacity(edited.ops.len());
            for op in &edited.ops {
                let mut op = owned(op, own)?;
                expected(&mut op, &mut |id| lane.held(id, own));
                let mut placed = Vec::new();
                let rewritten = lane.op(&op, (author, counter), &mut placed);
                keyed.extend(placed.into_iter().map(|own| (at, own)));
                if let Some(op) = rewritten? {
                    ops.push(op);
                }
            }
            commands += ops.len();
            if !ops.is_empty() {
                out.push(Edited {
                    address: edited.address.clone(),
                    ops,
                });
            }
        }
        if commands > value::Limits::RECORD_COMMANDS {
            return Err(StorageError::crowded());
        }
        Ok(out)
    }
}

impl Lane {
    fn new(seed: Cells, log: Cells, image: Vec<Option<u32>>) -> Self {
        Self {
            seed,
            log,
            image,
            before: Vec::new(),
            after: Vec::new(),
            ids: FxHashMap::default(),
            logged: Vec::new(),
            own: Vec::new(),
            by: FxHashMap::default(),
            done: BTreeSet::new(),
            router: Router::new(Vec::new()),
            foreign: false,
            stray: false,
            siblings: None,
        }
    }

    /// A text's lane: each char the alignment of the seed's text and the log's keeps takes the
    /// log's key, each an anchor, for the alignment keeps them in order.
    fn chars(
        (ours, now): (&Laid<'_>, &Laid<'_>),
        retie: Option<(Tie, Tie)>,
        maps: Option<&Maps>,
        snakes: &mut Snakes,
    ) -> Result<Self, StorageError> {
        let (seed, landed) = (ours.joined(), now.joined());
        let keyed = match (maps, retie) {
            (Some(_), Some((from, to))) => Some(retied(&seed, from, to)?),
            _ => None,
        };
        let lookup = maps.map(|maps| (keyed.as_ref().unwrap_or(&seed), maps));
        let matched = aligned(&seed, lookup, &landed, snakes)?;
        let (seed, log) = (Cells::of(&seed), Cells::of(&landed));
        let mut image = vec![None; seed.len];
        for (from, at, len) in matched {
            for k in 0..len {
                if let Some(slot) = image.get_mut(from + k) {
                    *slot = u32::try_from(at + k).ok();
                }
            }
        }
        let anchors: Vec<bool> = image.iter().map(Option::is_some).collect();
        let mut lane = Self::new(seed, log, image);
        lane.anchored(&anchors);
        Ok(lane)
    }

    /// A list's or a tree's lane: on a log born from the seed's value, or from one that named its
    /// items by the `_id`s the log placed, an item pairs with the log's of its id, read as the
    /// items stream past, none collected; on one born from another value, by [`paired`]. The
    /// pairs the longest run of them in order keeps anchor an insert, the rest move.
    fn items(
        (ours, now): (&Laid<'_>, &Laid<'_>),
        (foreign, tree): (bool, Option<&Docs>),
        bare: Option<(u32, u32)>,
    ) -> Self {
        let nodes: FxHashMap<ItemId, Option<ItemId>> = tree
            .iter()
            .flat_map(|docs| docs.ids.values())
            .flat_map(|ids| ids.entries.iter())
            .filter_map(|entry| Some((entry.id, entry.node.as_ref()?.parent)))
            .collect();
        let held = |laid: &Laid<'_>| {
            laid.chunks
                .iter()
                .filter_map(|chunk| chunk.items.as_ref())
                .map(|items| items.list.len())
                .sum::<usize>()
        };
        let (logs, seeds) = (held(now), held(ours));
        let mut log = Cells::default();
        let mut logged = Vec::with_capacity(logs);
        let mut at: FxHashMap<ItemId, u32> = FxHashMap::with_capacity_and_hasher(
            if foreign { 0 } else { logs },
            rustc_hash::FxBuildHasher,
        );
        let mut theirs = Vec::new();
        for (span, item) in list::forward(&now.chunks, 0) {
            log.push(&span.run, span.off, 1);
            if foreign {
                theirs.push(item);
            } else if let Ok(cell) = u32::try_from(logged.len()) {
                at.insert(item.id, cell);
            }
            logged.push(item.id);
        }
        let mut seed = Cells::default();
        let mut ids = FxHashMap::with_capacity_and_hasher(seeds, rustc_hash::FxBuildHasher);
        let mut image = Vec::with_capacity(seeds);
        let mut mine = Vec::new();
        let mut parents = Vec::with_capacity(if tree.is_some() { seeds } else { 0 });
        for (cell, (span, item)) in list::forward(&ours.chunks, 0).enumerate() {
            seed.push(&span.run, span.off, 1);
            ids.insert(item.id, cell);
            if tree.is_some() {
                let parent = nodes.get(&item.id).copied().flatten();
                parents.push((parent.map_or(Hung::Root, Hung::Under), item.id));
            }
            let spelled = bare.and_then(|bare| spelled(item.id, bare));
            // The head holds an unindexed writer's items under `UNINDEXED`, or its member index in
            // a peer session; its records name them `Who::OWN`.
            if spelled.is_some() {
                let own = ItemId {
                    author: Author::new(Who::OWN, item.id.author.minter()),
                    counter: item.id.counter,
                };
                ids.insert(own, cell);
            }
            if foreign {
                mine.push(item);
            } else {
                image.push(at.get(&spelled.unwrap_or(item.id)).copied());
            }
        }
        drop(at);
        let image = if foreign {
            paired(&mine, &theirs)
        } else {
            image
        };
        let (anchors, siblings) = if tree.is_some() {
            let (anchors, siblings) = Siblings::new(&image, parents);
            (anchors, Some(siblings))
        } else {
            (ordered_pairs(&image), None)
        };
        let stray = foreign && image.iter().flatten().count() < logged.len();
        let mut lane = Self::new(seed.sorted(), log.sorted(), image);
        lane.ids = ids;
        lane.logged = logged;
        lane.foreign = foreign;
        lane.stray = stray;
        lane.siblings = siblings;
        lane.anchored(&anchors);
        lane
    }

    fn anchored(&mut self, anchors: &[bool]) {
        let n = anchors.len();
        self.before = Vec::with_capacity(n);
        let mut last = None;
        for (cell, anchor) in anchors.iter().enumerate() {
            if *anchor {
                last = u32::try_from(cell).ok();
            }
            self.before.push(last);
        }
        self.after = vec![None; n + 1];
        let mut next = None;
        for (cell, anchor) in anchors.iter().enumerate().rev() {
            if *anchor {
                next = u32::try_from(cell).ok();
            }
            if let Some(slot) = self.after.get_mut(cell) {
                *slot = next;
            }
        }
    }

    /// The keys `records` and `kept` minted at `address`, in the seed's key order through
    /// `router`, each with the seed cells before it (docs/spec/sync/reclaim.yaml, Wait).
    fn minted(
        &mut self,
        address: &[String],
        router: &Router,
        records: &[(&Draft, u32, (Author, Tie))],
        kept: &[(&Draft, u32)],
    ) -> Result<(), StorageError> {
        let mut keys: Vec<(Run, i64, Hung, bool)> = Vec::new();
        for (edited, own, sent) in records
            .iter()
            .map(|(record, own, _)| (*record, *own, false))
            .chain(kept.iter().map(|(record, own)| (*record, *own, true)))
            .flat_map(|(record, own, sent)| {
                record.edits.iter().map(move |edited| (edited, own, sent))
            })
            .filter(|(edited, _, _)| edited.address == address)
        {
            for op in &edited.ops {
                let parent = self.siblings.as_ref().map_or(Hung::List, |siblings| {
                    siblings.parent(op, &mut |id| {
                        self.held(id, own);
                        self.ids.get(id).copied()
                    })
                });
                for span in placements(op) {
                    let run = resolve(&span.run, &[own]).map_err(crate::fields::engine)?;
                    for k in 0..span.len {
                        let off = span.off + count(k);
                        if !(sent && self.seed.cell(&run, off).is_some()) {
                            keys.push((Run::clone(&run), off, parent, sent));
                        }
                    }
                }
            }
        }
        if keys.is_empty() {
            return Ok(());
        }
        let mut failed = false;
        keys.sort_by(|(a, x, _, _), (b, y, _, _)| {
            router
                .cmp(&Key::char(a, *x), &Key::char(b, *y))
                .unwrap_or_else(|_| {
                    failed = true;
                    Ordering::Equal
                })
        });
        keys.dedup_by(|(a, x, _, _), (b, y, _, _)| **a == **b && x == y);
        if failed {
            return Err(lost("a minted key"));
        }
        self.own = Vec::with_capacity(keys.len());
        let mut floor = 0;
        for (run, off, parent, sent) in keys {
            let gap = self.gap(router, &run, off, floor)?;
            floor = gap;
            let at = self.own.len();
            self.by.entry(Run::clone(&run)).or_default().push((off, at));
            let image =
                (sent && self.log.cell(&run, off).is_some()).then(|| (Run::clone(&run), off));
            if image.is_some() {
                self.done.insert(at);
                if let Some(siblings) = &mut self.siblings
                    && parent != Hung::List
                {
                    siblings.done.entry(parent).or_default().insert(at);
                }
            }
            self.own.push(Own { gap, image, parent });
        }
        for offs in self.by.values_mut() {
            offs.sort_unstable_by_key(|(off, _)| *off);
        }
        Ok(())
    }

    /// The seed cells before the key `run` and `off`, at least `floor`.
    fn gap(
        &self,
        router: &Router,
        run: &Run,
        off: i64,
        floor: usize,
    ) -> Result<usize, StorageError> {
        let key = Key::char(run, off);
        let (mut lo, mut hi) = (floor, self.seed.len);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (at, from) = self.seed.key(mid).ok_or_else(|| lost("a seed cell"))?;
            let order = router
                .cmp(&Key::char(at, from), &key)
                .map_err(crate::fields::engine)?;
            if order == Ordering::Less {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    }

    fn mint_at(&self, run: &Run, off: i64) -> Option<usize> {
        let offs = self.by.get(run)?;
        let at = offs.binary_search_by_key(&off, |(held, _)| *held).ok()?;
        offs.get(at).map(|(_, own)| *own)
    }

    fn seed_image(&self, cell: u32) -> Option<(Run, i64)> {
        let at = self
            .image
            .get(usize::try_from(cell).ok()?)
            .copied()
            .flatten()?;
        let (run, off) = self.log.key(usize::try_from(at).ok()?)?;
        Some((Run::clone(run), off))
    }

    /// The log key of the key `run` and `off` names: a seed cell's image, or the key a rewritten
    /// record took for one it minted; none where the log holds no image of it.
    fn image_of(&self, run: &Run, off: i64) -> Option<(Run, i64)> {
        if let Some(cell) = self.seed.cell(run, off) {
            return self.seed_image(u32::try_from(cell).ok()?);
        }
        let own = self.own.get(self.mint_at(run, off)?)?;
        own.image.clone()
    }

    /// What a minted stretch from own key `first` to `last` lands between on the log: the
    /// nearest key before it with an image, the seed's kept in order or a rewritten record's,
    /// and the nearest after it. A key lands right after the one before it ([`Lane::next`]), so
    /// on a foreign log holding a stray that key being a seed item with no pair, whose place on
    /// the log is unknown, refuses the stretch rather than land it after an earlier one.
    fn anchors(&self, first: usize, last: usize) -> Result<(Image, Image), StorageError> {
        let gap = |at: usize| self.own.get(at).map_or_default(|own| own.gap);
        let image = |at: usize| self.own.get(at).and_then(|own| own.image.clone());
        let below =
            |cells: &[u32], at: usize| cells.partition_point(|cell| (*cell as usize) < gap(at));
        let (prior, seed_before, own_before, seed_after, own_after) = match &self.siblings {
            Some(siblings)
                if let Some(parent) = self.own.get(first).map(|own| own.parent)
                    && parent != Hung::List
                    && self.own.get(last).map(|own| own.parent) == Some(parent) =>
            {
                let (all, cells) = siblings
                    .groups
                    .get(&parent)
                    .map_or((&[][..], &[][..]), |group| {
                        (group.cells.as_slice(), group.anchored.as_slice())
                    });
                let done = siblings.done.get(&parent);
                let before = below(cells, first);
                (
                    below(all, first)
                        .checked_sub(1)
                        .and_then(|at| all.get(at))
                        .map(|cell| *cell as usize),
                    before.checked_sub(1).and_then(|at| cells.get(at)).copied(),
                    done.and_then(|done| done.range(..first).next_back())
                        .copied(),
                    cells.get(below(cells, last)).copied(),
                    done.and_then(|done| done.range(last + 1..).next()).copied(),
                )
            }
            _ => {
                let after = gap(first).checked_sub(1);
                (
                    after,
                    after.and_then(|cell| self.before.get(cell).copied().flatten()),
                    self.done.range(..first).next_back().copied(),
                    self.after.get(gap(last)).copied().flatten(),
                    self.done.range(last + 1..).next().copied(),
                )
            }
        };
        if self.stray
            && let Some(cell) = prior
            && own_before.is_none_or(|own| gap(own) <= cell)
            && self.image.get(cell).is_some_and(Option::is_none)
        {
            return Err(unpaired());
        }
        let left = match (seed_before, own_before) {
            (Some(cell), Some(own)) if gap(own) > cell as usize => image(own),
            (Some(cell), _) => self.seed_image(cell),
            (None, Some(own)) => image(own),
            (None, None) => None,
        };
        let right = match (seed_after, own_after) {
            (Some(cell), Some(own)) if gap(own) <= cell as usize => image(own),
            (Some(cell), _) => self.seed_image(cell),
            (None, Some(own)) => image(own),
            (None, None) => None,
        };
        Ok((left, right))
    }

    /// The nearer of `right` and the log's first cell after `left` (its first where `left` is
    /// none), so a key minted between `left` and it lands right after `left`: [`mint`] between two
    /// keys others' cells stand between places it anywhere among them.
    fn next(&self, left: Option<&(Run, i64)>, right: Image) -> Result<Image, StorageError> {
        let (mut lo, mut hi) = (0, self.log.len);
        if let Some((run, off)) = left {
            let left = Key::char(run, *off);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let (at, from) = self.log.key(mid).ok_or_else(|| lost("a log cell"))?;
                let order = self
                    .router
                    .cmp(&Key::char(at, from), &left)
                    .map_err(crate::fields::engine)?;
                if order == Ordering::Greater {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
        }
        let after = lo;
        let Some((run, off)) = self.log.key(after) else {
            return Ok(right);
        };
        let nearer = match &right {
            Some((held, at)) => {
                self.router
                    .cmp(&Key::char(run, off), &Key::char(held, *at))
                    .map_err(crate::fields::engine)?
                    == Ordering::Less
            }
            None => true,
        };
        Ok(if nearer {
            Some((Run::clone(run), off))
        } else {
            right
        })
    }

    /// A stretch a record minted, minted again on the log between what it lands between.
    fn place(
        &mut self,
        span: &Span,
        (author, counter): ((Author, Tie), &mut i64),
        placed: &mut Vec<usize>,
    ) -> Result<Span, StorageError> {
        let last = span.off + count(span.len.max(1)) - 1;
        let (Some(first), Some(end)) = (
            self.mint_at(&span.run, span.off),
            self.mint_at(&span.run, last),
        ) else {
            return Err(lost("a minted key"));
        };
        let (left, right) = self.anchors(first, end)?;
        let right = self.next(left.as_ref(), right)?;
        let Minted { run, off } = mint(
            left.as_ref()
                .map(|(run, off)| Key::char(run, *off))
                .as_ref(),
            right
                .as_ref()
                .map(|(run, off)| Key::char(run, *off))
                .as_ref(),
            span.len,
            author,
            counter,
            &self.router,
        )
        .map_err(crate::fields::engine)?;
        for k in 0..span.len {
            let Some(at) = self.mint_at(&span.run, span.off + count(k)) else {
                continue;
            };
            if let Some(own) = self.own.get_mut(at) {
                own.image = Some((Run::clone(&run), off + count(k)));
            }
            self.done.insert(at);
            if let Some(siblings) = &mut self.siblings
                && let Some(parent) = self.own.get(at).map(|own| own.parent)
                && parent != Hung::List
            {
                siblings.done.entry(parent).or_default().insert(at);
            }
            placed.push(at);
        }
        Ok(Span {
            run,
            off,
            len: span.len,
        })
    }

    /// The log keys `spans` name, each stretch of consecutive ones a span; none for a key the
    /// log holds no image of.
    fn mapped(&self, spans: &[Span]) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        for span in spans {
            for k in 0..span.len {
                let Some((run, off)) = self.image_of(&span.run, span.off + count(k)) else {
                    continue;
                };
                match out.last_mut() {
                    Some(last) if *last.run == *run && last.off + count(last.len) == off => {
                        last.len += 1;
                    }
                    _ => out.push(Span { run, off, len: 1 }),
                }
            }
        }
        out
    }

    fn held(&self, id: &mut ItemId, own: u32) -> bool {
        let named = ItemId {
            author: Author::new(Who::Index(own), id.author.minter()),
            counter: id.counter,
        };
        let moved = id.author.who() == Who::OWN && self.ids.contains_key(&named);
        if moved {
            *id = named;
        }
        moved
    }

    /// The log's id of the item `id` names: a seed item's image, none where the log no longer
    /// holds it or, on a log born from another value, holds no pair of it; an id a record minted
    /// as it is.
    fn image_id(&self, id: &ItemId) -> Option<ItemId> {
        let Some(cell) = self.ids.get(id) else {
            return Some(*id);
        };
        self.image
            .get(*cell)
            .copied()
            .flatten()
            .and_then(|at| self.logged.get(usize::try_from(at).ok()?))
            .copied()
    }

    /// [`Lane::image_id`] for an op on the item, refused where a log born from another value
    /// holds no pair of it and a stray, a drop included: the stray may be the item changed
    /// since, which no pair names, so dropping nothing would lose the drop. Where every item of
    /// the log pairs, the log no longer holds it and the op is one of nothing.
    fn id(&self, id: &ItemId) -> Result<Option<ItemId>, StorageError> {
        match self.image_id(id) {
            None if self.stray => Err(unpaired()),
            image => Ok(image),
        }
    }

    /// The log's id of the parent `id` names, the seed's own where the log no longer holds it, so
    /// the fold judges a node placed under it; refused on a log born from another value, whose
    /// ids the seed's do not name.
    fn parent(&self, id: Option<ItemId>) -> Result<Option<ItemId>, StorageError> {
        id.map(|id| match self.image_id(&id) {
            Some(image) => Ok(image),
            None if self.foreign => Err(unpaired()),
            None => Ok(id),
        })
        .transpose()
    }

    /// `op` on the log; none where it names nothing the log holds an image of.
    fn op(
        &mut self,
        op: &Op,
        (author, counter): ((Author, Tie), &mut i64),
        placed: &mut Vec<usize>,
    ) -> Result<Option<Op>, StorageError> {
        let mut place = |lane: &mut Self, spans: &[Span]| -> Result<Vec<Span>, StorageError> {
            spans
                .iter()
                .map(|span| lane.place(span, (author, &mut *counter), placed))
                .collect()
        };
        Ok(match op {
            Op::Insert { spans, text } => Some(Op::Insert {
                spans: place(self, spans)?,
                text: text.clone(),
            }),
            Op::Delete { spans } => {
                let spans = self.mapped(spans);
                (!spans.is_empty()).then_some(Op::Delete { spans })
            }
            Op::Mark { key, value, spans } => {
                let spans = self.mapped(spans);
                (!spans.is_empty()).then(|| Op::Mark {
                    key: key.clone(),
                    value: value.clone(),
                    spans,
                })
            }
            Op::Put { spans, items } => Some(Op::Put {
                spans: place(self, spans)?,
                items: items.clone(),
            }),
            Op::Drop { id } => self.id(id)?.map(|id| Op::Drop { id }),
            Op::Move { id, span } => match self.id(id)? {
                Some(id) => {
                    let span = place(self, std::slice::from_ref(span))?
                        .pop()
                        .ok_or_else(|| lost("a move's key"))?;
                    Some(Op::Move { id, span })
                }
                None => None,
            },
            Op::Set { id, key, value } => self.id(id)?.map(|id| Op::Set {
                id,
                key: key.clone(),
                value: value.clone(),
            }),
            Op::Nest {
                parent,
                spans,
                items,
            } => {
                let parent = self.parent(*parent)?;
                Some(Op::Nest {
                    parent,
                    spans: place(self, spans)?,
                    items: items.clone(),
                })
            }
            Op::Hang { id, parent, span } => match self.id(id)? {
                Some(id) => {
                    let parent = self.parent(*parent)?;
                    let span = place(self, std::slice::from_ref(span))?
                        .pop()
                        .ok_or_else(|| lost("a hang's key"))?;
                    Some(Op::Hang { id, parent, span })
                }
                None => None,
            },
            Op::Keyed {
                item: Some(id),
                path,
                edit,
            } => self.id(id)?.map(|id| Op::Keyed {
                item: Some(id),
                path: path.clone(),
                edit: edit.clone(),
            }),
            Op::Keyed { item: None, .. } => Some(op.clone()),
            Op::Ahead(inner) => self
                .op(inner, (author, counter), placed)?
                .map(|inner| Op::Ahead(Box::new(inner))),
        })
    }
}

/// `op` with each key it names under this writer's name (`Who::OWN`) under `own`, the index the
/// head holds its cells under, as a fold reads a record's keys: a record written over cells of
/// its own the head holds (a bare hold's records folded into it, docs/spec/fields/log.yaml,
/// Unlanded) finds them where they stand. Item ids keep the name ([`spelled`]).
fn owned(op: &Op, own: u32) -> Result<Op, StorageError> {
    let mut op = op.clone();
    for span in op.spans_mut() {
        span.run = resolve(&span.run, &[own]).map_err(crate::fields::engine)?;
    }
    Ok(op)
}

/// The keys `op` mints: an insert's chars, a put's or a nest's items, a move's or a hang's one.
fn placements(op: &Op) -> &[Span] {
    match op {
        Op::Insert { spans, .. } | Op::Put { spans, .. } | Op::Nest { spans, .. } => spans,
        Op::Move { span, .. } | Op::Hang { span, .. } => std::slice::from_ref(span),
        Op::Ahead(inner) => placements(inner),
        Op::Delete { .. }
        | Op::Mark { .. }
        | Op::Drop { .. }
        | Op::Set { .. }
        | Op::Keyed { .. } => &[],
    }
}

/// docs/spec/fields/log.yaml, Unlanded: each seed item's log item on a log born from another
/// value, whose ids name that value's places, paired only by exact identity: its whole value but
/// `_id` and `parent`, where no other item of either side holds that value.
fn paired(
    mine: &[&sequence::chunk::items::Item],
    theirs: &[&sequence::chunk::items::Item],
) -> Vec<Option<u32>> {
    let mut image = vec![None; mine.len()];
    let mut slots: FxHashMap<u64, usize> = FxHashMap::default();
    let mut reps: Vec<&Value> = Vec::new();
    let mut chain: Vec<Option<usize>> = Vec::new();
    let mut held: Vec<[(usize, usize); 2]> = Vec::new();
    for (side, items) in [mine, theirs].into_iter().enumerate() {
        for (cell, item) in items.iter().enumerate() {
            let next = held.len();
            let sum = class_sum(&item.value);
            let mut slot = next;
            let mut at = slots.get(&sum).copied();
            while let Some(found) = at {
                if reps
                    .get(found)
                    .is_some_and(|rep| same_class(rep, &item.value))
                {
                    slot = found;
                    break;
                }
                at = chain.get(found).copied().flatten();
            }
            if slot == next {
                chain.push(slots.insert(sum, next));
                reps.push(&item.value);
                held.push([(0, 0); 2]);
            }
            if let Some((count, at)) = held.get_mut(slot).and_then(|both| both.get_mut(side)) {
                *count += 1;
                *at = cell;
            }
        }
    }
    for [(ours, from), (logs, at)] in &held {
        if *ours == 1
            && *logs == 1
            && let Some(slot) = image.get_mut(*from)
        {
            *slot = u32::try_from(*at).ok();
        }
    }
    image
}

/// A sum of an item's whole value but `_id` and `parent`, folded without building it.
fn class_sum(value: &Value) -> u64 {
    let mut sum = value::Writer::summing();
    match value {
        Value::Object(fields) if fields.get("_id").is_some() || fields.get("parent").is_some() => {
            for (key, field) in fields
                .iter()
                .filter(|(key, _)| *key != "_id" && *key != "parent")
            {
                sum.str(key);
                field.write(&mut sum);
            }
        }
        other => other.write(&mut sum),
    }
    sum.summed()
}

/// Whether two values have one [`class`]. A NaN is unequal to itself though the encoding holds
/// every NaN as one, so an unequal pair is settled by the encoding.
fn same_class(a: &Value, b: &Value) -> bool {
    let keep = |key: &&str| *key != "_id" && *key != "parent";
    let equal = match (a, b) {
        (Value::Object(left), Value::Object(right)) => {
            let mut left = left.iter().filter(|(key, _)| keep(key));
            let mut right = right.iter().filter(|(key, _)| keep(key));
            loop {
                match (left.next(), right.next()) {
                    (None, None) => break true,
                    (Some((lk, lv)), Some((rk, rv))) if lk == rk && lv == rv => {}
                    _ => break false,
                }
            }
        }
        _ => a == b,
    };
    equal || class(a) == class(b)
}

/// An item's whole value but `_id` and `parent`.
fn class(value: &Value) -> Vec<u8> {
    match value {
        Value::Object(fields) if fields.get("_id").is_some() || fields.get("parent").is_some() => {
            let mut held = value::Object::with_capacity(fields.len());
            for (key, field) in fields.iter() {
                if key != "_id" && key != "parent" {
                    held.insert(key, field.clone());
                }
            }
            Value::Object(held).encode()
        }
        other => other.encode(),
    }
}

/// The pairs of `image` the longest run of them in the log's order keeps, by patience: what an
/// insert may land between, for a pair others moved out of order anchors nothing.
fn ordered_pairs(image: &[Option<u32>]) -> Vec<bool> {
    let mut tails: Vec<(u32, u32)> = Vec::new();
    let mut back: Vec<Option<u32>> = vec![None; image.len()];
    for (cell, at) in image
        .iter()
        .enumerate()
        .filter_map(|(cell, at)| Some((u32::try_from(cell).ok()?, (*at)?)))
    {
        let place = tails.partition_point(|(held, _)| *held < at);
        if let Some(slot) = back.get_mut(cell as usize) {
            *slot = place
                .checked_sub(1)
                .and_then(|before| tails.get(before))
                .map(|(_, from)| *from);
        }
        match tails.get_mut(place) {
            Some(tail) => *tail = (at, cell),
            None => tails.push((at, cell)),
        }
    }
    let mut anchors = vec![false; image.len()];
    let mut at = tails.last().map(|(_, cell)| *cell);
    while let Some(cell) = at {
        if let Some(slot) = anchors.get_mut(cell as usize) {
            *slot = true;
        }
        at = back.get(cell as usize).copied().flatten();
    }
    anchors
}

impl Siblings {
    fn new(image: &[Option<u32>], parents: Vec<(Hung, ItemId)>) -> (Vec<bool>, Self) {
        let mut groups: FxHashMap<Hung, Group> = FxHashMap::default();
        let mut seeded = Vec::with_capacity(parents.len());
        for (cell, (parent, id)) in (0..).zip(parents) {
            groups.entry(parent).or_default().cells.push(cell);
            seeded.push(id);
        }
        let mut anchors = vec![false; image.len()];
        for group in groups.values_mut() {
            let images: Vec<Option<u32>> = group
                .cells
                .iter()
                .map(|cell| image.get(*cell as usize).copied().flatten())
                .collect();
            for (cell, anchor) in group.cells.iter().zip(ordered_pairs(&images)) {
                if let Some(slot) = anchors.get_mut(*cell as usize) {
                    *slot = anchor;
                }
                if anchor {
                    group.anchored.push(*cell);
                }
            }
        }
        let siblings = Self {
            groups,
            seeded,
            ..Self::default()
        };
        (anchors, siblings)
    }

    fn parent(&self, op: &Op, cell: &mut dyn FnMut(&mut ItemId) -> Option<usize>) -> Hung {
        match op {
            Op::Nest {
                parent: Some(id), ..
            }
            | Op::Hang {
                parent: Some(id), ..
            } => {
                let mut id = *id;
                Hung::Under(
                    cell(&mut id)
                        .and_then(|cell| self.seeded.get(cell))
                        .copied()
                        .unwrap_or(id),
                )
            }
            Op::Nest { parent: None, .. } | Op::Hang { parent: None, .. } => Hung::Root,
            _ => Hung::List,
        }
    }
}

/// docs/spec/fields/log.yaml, Unlanded: each stretch of chars the seed's text and the log's
/// text `now` hold alike, as the seed's cell, the log's and its length, in order. Each char `now`
/// holds under the key the seed holds the char at its place by, as the log's first state keys it
/// (`lookup`'s text, through its maps), stands where it is the same character; between two that
/// stand, the fewest chars deleted and inserted take the seed's to `now`'s ([`Snakes`]), across
/// the whole text where the log holds none of those keys, as a log born from another value than
/// the seed's (`lookup` none) holds none.
fn aligned(
    seed: &Text,
    lookup: Option<(&Text, &Maps)>,
    now: &Text,
    snakes: &mut Snakes,
) -> Result<Vec<(usize, usize, usize)>, StorageError> {
    let ours: Vec<u32> = seed.render().chars().map(u32::from).collect();
    let theirs: Vec<u32> = now.render().chars().map(u32::from).collect();
    let same = |from: usize, landed: usize| {
        ours.get(from)
            .is_some_and(|char| theirs.get(landed) == Some(char))
    };
    let held = match lookup {
        Some((keyed, maps)) => {
            let segs: Vec<&Seg> = keyed.segs.iter().collect();
            shared(&segs, now, maps)?
        }
        None => Vec::new(),
    };
    let mut kept = Vec::new();
    for (landed, from, len) in held {
        let mut at = 0;
        while at < len {
            let start = at;
            while at < len && same(from + at, landed + at) {
                at += 1;
            }
            if at > start {
                kept.push((landed + start, from + start, at - start));
            }
            while at < len && !same(from + at, landed + at) {
                at += 1;
            }
        }
    }
    let mut matched = Vec::with_capacity(kept.len());
    snakes.counted.aligned += 1;
    let (mut s, mut n) = (0, 0);
    for (landed, from, len) in
        kept.into_iter()
            .chain(std::iter::once((theirs.len(), ours.len(), 0)))
    {
        if landed < n || from < s {
            continue;
        }
        snakes.align(
            (ours.get(s..from).unwrap_or_default(), s),
            (theirs.get(n..landed).unwrap_or_default(), n),
            &mut matched,
        );
        if len > 0 {
            matched.push((from, landed, len));
        }
        snakes.counted.keyed += len as u64;
        (s, n) = (from + len, landed + len);
    }
    matched.sort_unstable();
    Ok(matched)
}

/// Each stretch of chars `now` holds under the keys the seed's `segs` hold them by, through
/// `maps`: the log's char, the seed's, and its length, in the log's order.
fn shared(
    segs: &[&Seg],
    now: &Text,
    maps: &Maps,
) -> Result<Vec<(usize, usize, usize)>, StorageError> {
    let mut held: FxHashMap<Run, Vec<(i64, usize, usize)>> = FxHashMap::default();
    let mut through = sequence::chunk::ChosenSet::default();
    let mut at = 0;
    for seg in segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        let pieces = maps
            .current(&span, u32::MAX, &mut through)
            .map_err(crate::fields::engine)?;
        if pieces.iter().map(|piece| piece.len).sum::<usize>() == seg.len {
            let mut from = at;
            for piece in pieces {
                held.entry(piece.run)
                    .or_default()
                    .push((piece.off, piece.len, from));
                from += piece.len;
            }
        }
        at += seg.len;
    }
    for ranges in held.values_mut() {
        ranges.sort_unstable();
    }
    let mut shared = Vec::new();
    let mut at = 0;
    for seg in &now.segs {
        if let Some(ranges) = held.get(&seg.run) {
            let first = ranges.partition_point(|(off, len, _)| off + count(*len) <= seg.off);
            for (off, len, from) in ranges.get(first..).unwrap_or_default() {
                if *off >= seg.end() {
                    break;
                }
                let (lo, hi) = ((*off).max(seg.off), (off + count(*len)).min(seg.end()));
                let gap = |a: i64, b: i64| usize::try_from(b - a).map_err(|_| lost("a char key"));
                shared.push((at + gap(seg.off, lo)?, from + gap(*off, lo)?, gap(lo, hi)?));
            }
        }
        at += seg.len;
    }
    shared.sort_unstable();
    Ok(shared)
}

impl Containers {
    /// The seed's keys as the log's first state keys them (docs/spec/fields/merge.yaml, Born):
    /// the tie the seed's own adoption minted under and the tie of the writer at the dictionary's
    /// index 0, which the log's first state of a value naming no `_id` adopts the row under, where
    /// they differ; none where they agree or either holds no char of that index, as a first state
    /// that reserved indices for the `_id`s its value names holds none. A seed of a row the first state rendered
    /// digests that row, its items' `_id`s with it, not the value the deployment adopted, so only
    /// the log names that writer's tie. A first state is a pure function of its value and that
    /// tie, which only the place its adoption mints reads, so the same value born under the other
    /// tie cuts its chunks alike and keys each char as the seed does under that place minted
    /// again ([`retied`]).
    fn ties<'a>(&self, texts: impl Iterator<Item = &'a Head>) -> Option<(Tie, Tie)> {
        let own = first_tie(
            self.containers
                .values()
                .filter(|held| matches!(held.content, Content::Text | Content::Marks))
                .flat_map(|held| held.head.chunks.values()),
        )?;
        let first = first_tie(texts.flat_map(|head| head.chunks.iter()))?;
        (own != first).then_some((own, first))
    }
}

/// The tie of the writer at the dictionary's index 0, as a key of a text among `chunks` holds it.
fn first_tie<'a>(mut chunks: impl Iterator<Item = &'a Chunk>) -> Option<Tie> {
    let first = Author::device(Who::Index(0));
    chunks
        .find_map(|chunk| {
            chunk
                .text
                .segs
                .iter()
                .flat_map(|seg| seg.run.iter())
                .find(|el| el.author() == Some(first))
        })
        .and_then(El::tie)
}

/// `text` with the place its adoption minted under the tie `from` minted under `to` instead: the
/// keys of the same value born under `to` ([`Containers::ties`]). A first state adopts a text
/// into its empty container as one run minted between no chars, whose place is the only one of
/// the writer at the dictionary's index 0, so it is that place minted again under the other tie
/// that each run holding it takes. The segments that share a run share its copy.
fn retied(text: &Text, from: Tie, to: Tie) -> Result<Text, StorageError> {
    let author = Author::device(Who::Index(0));
    let router = Router::new(vec![sequence::chunk::router::Entry {
        inc: 1,
        version: 0,
        chars: 0,
    }]);
    let placed = |tie: Tie| -> Result<Option<El>, StorageError> {
        let minted =
            mint(None, None, 1, (author, tie), &mut 0, &router).map_err(crate::fields::engine)?;
        Ok(minted.run.last().cloned())
    };
    let (Some(was), Some(now)) = (placed(from)?, placed(to)?) else {
        return Err(lost("a minted place"));
    };
    let mut last: Option<(Run, Run)> = None;
    let segs = text
        .segs
        .iter()
        .map(|seg| {
            let run = match &last {
                Some((before, after)) if Rc::ptr_eq(before, &seg.run) => Run::clone(after),
                _ => {
                    let after: Run = seg
                        .run
                        .iter()
                        .map(|el| if *el == was { now.clone() } else { el.clone() })
                        .collect();
                    last = Some((Run::clone(&seg.run), Run::clone(&after)));
                    after
                }
            };
            Seg {
                run,
                off: seg.off,
                len: seg.len,
                text: seg.text.clone(),
            }
        })
        .collect();
    Ok(Text { segs })
}

/// docs/spec/fields/log.yaml, Unlanded
#[cold]
#[optimize(size)]
#[inline(never)]
fn unpaired() -> StorageError {
    StorageError::Unsatisfiable(
        "an unsent write names, or places a key right after, an item the seed's value and the log's do not pair"
            .to_owned(),
    )
}
