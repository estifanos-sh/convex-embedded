//! What each pending record's fold read of a keyed container by the name it touched, ordered by the
//! record's rank: a landed record and a pending one below it disagree only where they touch one
//! name, or a prefix, in an order that matters (docs/spec/sync/peers.yaml, Released).

use std::collections::BTreeSet;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use sequence::chunk::fold::{Doc, Touch};
use sequence::chunk::items::ItemId;

use super::containers::Rank;
use super::record::Dot;

type Readers = BTreeSet<(Rank, Dot)>;

#[derive(Default)]
struct Named {
    puts: Readers,
    sums: Readers,
    reads: Readers,
}

/// How the pending records stand on one name, which decides what a head change to it does to the
/// view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Standing {
    /// No pending record touched it: the view shows the head's.
    Free,
    /// A pending record overwrites it: the view shows what the last leaves, whatever the head
    /// holds.
    Put,
    /// Pending records only add to it: the view shows the head's sum and theirs.
    Sums,
    /// Pending records only read it to decide: the view shows the head's entry when it stands.
    Reads,
    /// Pending records add to it and read it.
    Mixed,
}

/// A read this index keeps, of a keyed container.
#[derive(Clone, Debug)]
pub(super) enum Reading {
    Name(Arc<[u8]>, Touch),
    Scan,
    Item(ItemId),
}

impl Reading {
    /// The read a document names, when this index keeps it.
    pub(super) const fn decode(doc: &Doc) -> Option<Self> {
        match doc {
            Doc::Scan => Some(Self::Scan),
            Doc::Item(id) => Some(Self::Item(*id)),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Fine {
    names: FxHashMap<usize, FxHashMap<Arc<[u8]>, Named>>,
    /// The records that stripped a prefix, by container.
    scans: FxHashMap<usize, Readers>,
    /// The records that wrote an item's entry, by container.
    items: FxHashMap<(usize, ItemId), Readers>,
    /// Every record that read a name or a prefix, by container.
    all: FxHashMap<usize, Readers>,
    held: FxHashMap<Dot, (Rank, Vec<(usize, Reading)>)>,
}

impl Fine {
    pub(super) fn clear(&mut self) {
        self.names.clear();
        self.scans.clear();
        self.items.clear();
        self.all.clear();
        self.held.clear();
    }

    pub(super) fn note(&mut self, rank: Rank, dot: Dot, at: usize, doc: Reading) {
        self.file(rank, dot, at, &doc);
        self.held
            .entry(dot)
            .or_insert((rank, Vec::new()))
            .1
            .push((at, doc));
    }

    /// `dot`, ranked `rank`, touched `name` in container `at`: the name is shared with every
    /// record that touched it before, kept once.
    pub(super) fn note_name(
        &mut self,
        rank: Rank,
        dot: Dot,
        at: usize,
        name: &Arc<[u8]>,
        touch: Touch,
    ) {
        let names = self.names.entry(at).or_default();
        let shared = if let Some((held, _)) = names.get_key_value(&**name) {
            Arc::clone(held)
        } else {
            names.insert(Arc::clone(name), Named::default());
            Arc::clone(name)
        };
        self.note(rank, dot, at, Reading::Name(shared, touch));
    }

    pub(super) fn unnote(&mut self, dot: Dot) {
        let Some((rank, reads)) = self.held.remove(&dot) else {
            return;
        };
        for (at, doc) in &reads {
            self.unfile(rank, dot, *at, doc);
        }
    }

    /// `dot` ranks `rank` from now on.
    pub(super) fn refile(&mut self, dot: Dot, rank: Rank) {
        let Some((was, reads)) = self.held.remove(&dot) else {
            return;
        };
        if was == rank {
            self.held.insert(dot, (was, reads));
            return;
        }
        for (at, doc) in &reads {
            self.unfile(was, dot, *at, doc);
            self.file(rank, dot, *at, doc);
        }
        self.held.insert(dot, (rank, reads));
    }

    /// Every item `id` renames put as the item it renames (docs/spec/sync/peers.yaml, Indexed);
    /// answers the items and reads it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let mut walked = self.items.len();
        let moved: Vec<(usize, ItemId)> = self
            .items
            .keys()
            .filter(|(_, item)| id(*item).is_some())
            .copied()
            .collect();
        for (at, item) in moved {
            if let (Some(writers), Some(now)) = (self.items.remove(&(at, item)), id(item)) {
                self.items.entry((at, now)).or_default().extend(writers);
            }
        }
        for (_, reads) in self.held.values_mut() {
            walked += reads.len();
            for (_, reading) in reads.iter_mut() {
                if let Reading::Item(item) = reading
                    && let Some(now) = id(*item)
                {
                    *item = now;
                }
            }
        }
        walked
    }

    pub(super) fn dots(&self) -> Vec<Dot> {
        self.held.keys().copied().collect()
    }

    fn file(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Reading) {
        match doc {
            Reading::Name(name, touch) => {
                let named = self
                    .names
                    .entry(at)
                    .or_default()
                    .entry(Arc::clone(name))
                    .or_default();
                match touch {
                    Touch::Put => named.puts.insert((rank, dot)),
                    Touch::Sum => named.sums.insert((rank, dot)),
                    Touch::Read => named.reads.insert((rank, dot)),
                };
            }
            Reading::Scan => {
                self.scans.entry(at).or_default().insert((rank, dot));
            }
            Reading::Item(id) => {
                self.items.entry((at, *id)).or_default().insert((rank, dot));
                return;
            }
        }
        self.all.entry(at).or_default().insert((rank, dot));
    }

    fn unfile(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Reading) {
        match doc {
            Reading::Name(name, touch) => {
                if let Some(names) = self.names.get_mut(&at) {
                    if let Some(named) = names.get_mut(&**name) {
                        match touch {
                            Touch::Put => named.puts.remove(&(rank, dot)),
                            Touch::Sum => named.sums.remove(&(rank, dot)),
                            Touch::Read => named.reads.remove(&(rank, dot)),
                        };
                        if named.puts.is_empty() && named.sums.is_empty() && named.reads.is_empty()
                        {
                            names.remove(&**name);
                        }
                    }
                    if names.is_empty() {
                        self.names.remove(&at);
                    }
                }
            }
            Reading::Scan => {
                if let Some(scans) = self.scans.get_mut(&at) {
                    scans.remove(&(rank, dot));
                }
            }
            Reading::Item(id) => {
                if let Some(writers) = self.items.get_mut(&(at, *id)) {
                    writers.remove(&(rank, dot));
                    if writers.is_empty() {
                        self.items.remove(&(at, *id));
                    }
                }
                return;
            }
        }
        if let Some(all) = self.all.get_mut(&at) {
            all.remove(&(rank, dot));
        }
    }

    /// The item entries pending record `dot`'s fold wrote, by container, at the rank it holds.
    pub(super) fn wrote(&self, dot: Dot) -> impl Iterator<Item = (Rank, usize, ItemId)> + '_ {
        self.held.get(&dot).into_iter().flat_map(|(rank, reads)| {
            reads.iter().filter_map(move |(at, doc)| match doc {
                Reading::Item(id) => Some((*rank, *at, *id)),
                Reading::Name(..) | Reading::Scan => None,
            })
        })
    }

    /// Whether a pending record below `rank` wrote item `id`'s entry in container `at`.
    /// The pending records that wrote `id`'s entry in container `at`, least rank first.
    pub(super) fn writers(&self, at: usize, id: &ItemId) -> impl Iterator<Item = (Rank, Dot)> + '_ {
        self.items.get(&(at, *id)).into_iter().flatten().copied()
    }

    /// Whether pending record `ranked` wrote item `id`'s entry in container `at`.
    pub(super) fn wrote_entry(&self, at: usize, id: &ItemId, ranked: (Rank, Dot)) -> bool {
        self.items
            .get(&(at, *id))
            .is_some_and(|writers| writers.contains(&ranked))
    }

    /// Whether a pending record above `rank` wrote item `id`'s entry in container `at`.
    pub(super) fn written_above(&self, at: usize, id: &ItemId, rank: Rank) -> bool {
        self.items
            .get(&(at, *id))
            .and_then(BTreeSet::last)
            .is_some_and(|(held, _)| *held > rank)
    }

    pub(super) fn written(&self, at: usize, id: ItemId, rank: Rank) -> bool {
        self.items
            .get(&(at, id))
            .and_then(Readers::first)
            .is_some_and(|(held, _)| *held < rank)
    }

    fn named(&self, at: usize, name: &[u8]) -> Option<&Named> {
        self.names.get(&at).and_then(|names| names.get(name))
    }

    /// Whether a pending record read `name` in container `at`, or stripped a prefix there.
    pub(super) fn read(&self, at: usize, name: &[u8]) -> bool {
        self.named(at, name).is_some() || self.scans.get(&at).is_some_and(|scans| !scans.is_empty())
    }

    /// Whether no pending record stripped a prefix in container `at`.
    pub(super) fn whole(&self, at: usize) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
    }

    /// Whether a pending record above `rank` overwrites `name` in container `at`, so what ranks
    /// below it never shows.
    pub(super) fn shadowed(&self, at: usize, name: &[u8], rank: Rank) -> bool {
        self.named(at, name)
            .and_then(|named| named.puts.last())
            .is_some_and(|(held, _)| *held > rank)
    }

    /// The pending record ranked last of those whose fold overwrote `name` in container `at`.
    pub(super) fn last_put(&self, at: usize, name: &[u8]) -> Option<Dot> {
        self.named(at, name)
            .and_then(|named| named.puts.last())
            .map(|(_, dot)| *dot)
    }

    /// How the pending records stand on `name` in container `at`.
    pub(super) fn standing(&self, at: usize, name: &[u8]) -> Standing {
        let Some(named) = self.named(at, name) else {
            return Standing::Free;
        };
        match (
            named.puts.is_empty(),
            named.sums.is_empty(),
            named.reads.is_empty(),
        ) {
            (false, _, _) => Standing::Put,
            (true, false, true) => Standing::Sums,
            (true, true, false) => Standing::Reads,
            (true, false, false) => Standing::Mixed,
            (true, true, true) => Standing::Free,
        }
    }

    /// Whether every pending record that read `name` in container `at` only added to it.
    pub(super) fn sums(&self, at: usize, name: &[u8]) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
            && self
                .named(at, name)
                .is_none_or(|named| named.puts.is_empty() && named.reads.is_empty())
    }

    /// Whether a pending record below `rank` read what a record landed at `rank` touched in a
    /// way the two do not commute in: two adds commute, and a record above `rank` that overwrites
    /// the name leaves what the pending records below it did to it unseen.
    pub(super) fn disagrees(&self, at: usize, rank: Rank, doc: &Reading) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        match doc {
            Reading::Scan => below(self.all.get(&at)),
            Reading::Name(name, touch) => self.disagrees_name(at, rank, name, *touch),
            Reading::Item(_) => false,
        }
    }

    /// [`Fine::disagrees`] of `name`, as a record landed at `rank` touched it.
    pub(super) fn disagrees_name(&self, at: usize, rank: Rank, name: &[u8], touch: Touch) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        let named = self.named(at, name);
        if named
            .and_then(|named| named.puts.last())
            .is_some_and(|(held, _)| *held > rank)
        {
            return false;
        }
        if below(self.scans.get(&at)) {
            return true;
        }
        let Some(named) = named else {
            return false;
        };
        match touch {
            Touch::Sum => below(Some(&named.puts)) || below(Some(&named.reads)),
            Touch::Put | Touch::Read => {
                below(Some(&named.puts)) || below(Some(&named.sums)) || below(Some(&named.reads))
            }
        }
    }
}
