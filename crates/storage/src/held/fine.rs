//! What each pending record's fold read of a keyed container by the name it touched, ordered by the
//! record's rank: a landed record and a pending one below it disagree only where they touch one
//! name, or a prefix, in an order that matters (docs/spec/sync/peers.yaml, Released).

use std::collections::BTreeSet;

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

#[derive(Default)]
pub(super) struct Fine {
    names: FxHashMap<(usize, u64), Named>,
    /// The records that stripped a prefix, by container.
    scans: FxHashMap<usize, Readers>,
    /// The records that wrote an item's entry, by container.
    items: FxHashMap<(usize, ItemId), Readers>,
    /// Every record that read a name or a prefix, by container.
    all: FxHashMap<usize, Readers>,
    held: FxHashMap<Dot, (Rank, Vec<(usize, Doc)>)>,
}

impl Fine {
    /// Whether `doc` is a read this index keeps.
    pub(super) const fn keeps(doc: &Doc) -> bool {
        matches!(doc, Doc::Name(..) | Doc::Scan | Doc::Item(_))
    }

    pub(super) fn clear(&mut self) {
        self.names.clear();
        self.scans.clear();
        self.items.clear();
        self.all.clear();
        self.held.clear();
    }

    pub(super) fn note(&mut self, rank: Rank, dot: Dot, at: usize, doc: Doc) {
        self.file(rank, dot, at, &doc);
        self.held
            .entry(dot)
            .or_insert((rank, Vec::new()))
            .1
            .push((at, doc));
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

    pub(super) fn dots(&self) -> Vec<Dot> {
        self.held.keys().copied().collect()
    }

    fn file(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Doc) {
        match doc {
            Doc::Name(hash, touch) => {
                let named = self.names.entry((at, *hash)).or_default();
                match touch {
                    Touch::Put => named.puts.insert((rank, dot)),
                    Touch::Sum => named.sums.insert((rank, dot)),
                    Touch::Read => named.reads.insert((rank, dot)),
                };
            }
            Doc::Scan => {
                self.scans.entry(at).or_default().insert((rank, dot));
            }
            Doc::Item(id) => {
                self.items.entry((at, *id)).or_default().insert((rank, dot));
                return;
            }
            _ => return,
        }
        self.all.entry(at).or_default().insert((rank, dot));
    }

    fn unfile(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Doc) {
        match doc {
            Doc::Name(hash, touch) => {
                if let Some(named) = self.names.get_mut(&(at, *hash)) {
                    match touch {
                        Touch::Put => named.puts.remove(&(rank, dot)),
                        Touch::Sum => named.sums.remove(&(rank, dot)),
                        Touch::Read => named.reads.remove(&(rank, dot)),
                    };
                    if named.puts.is_empty() && named.sums.is_empty() && named.reads.is_empty() {
                        self.names.remove(&(at, *hash));
                    }
                }
            }
            Doc::Scan => {
                if let Some(scans) = self.scans.get_mut(&at) {
                    scans.remove(&(rank, dot));
                }
            }
            Doc::Item(id) => {
                if let Some(writers) = self.items.get_mut(&(at, *id)) {
                    writers.remove(&(rank, dot));
                    if writers.is_empty() {
                        self.items.remove(&(at, *id));
                    }
                }
                return;
            }
            _ => return,
        }
        if let Some(all) = self.all.get_mut(&at) {
            all.remove(&(rank, dot));
        }
    }

    /// Whether a pending record below `rank` wrote item `id`'s entry in container `at`.
    pub(super) fn written(&self, at: usize, id: ItemId, rank: Rank) -> bool {
        self.items
            .get(&(at, id))
            .and_then(Readers::first)
            .is_some_and(|(held, _)| *held < rank)
    }

    /// Whether a pending record read `hash` in container `at`, or stripped a prefix there.
    pub(super) fn read(&self, at: usize, hash: u64) -> bool {
        self.names.contains_key(&(at, hash))
            || self.scans.get(&at).is_some_and(|scans| !scans.is_empty())
    }

    /// Whether no pending record stripped a prefix in container `at`.
    pub(super) fn whole(&self, at: usize) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
    }

    /// Whether a pending record above `rank` overwrites `hash` in container `at`, so what ranks
    /// below it never shows.
    pub(super) fn shadowed(&self, at: usize, hash: u64, rank: Rank) -> bool {
        self.names
            .get(&(at, hash))
            .and_then(|named| named.puts.last())
            .is_some_and(|(held, _)| *held > rank)
    }

    /// How the pending records stand on `hash` in container `at`.
    pub(super) fn standing(&self, at: usize, hash: u64) -> Standing {
        let Some(named) = self.names.get(&(at, hash)) else {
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

    /// Whether every pending record that read `hash` in container `at` only added to it.
    pub(super) fn sums(&self, at: usize, hash: u64) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
            && self
                .names
                .get(&(at, hash))
                .is_none_or(|named| named.puts.is_empty() && named.reads.is_empty())
    }

    /// Whether a pending record below `rank` read what a record landed at `rank` touched in a
    /// way the two do not commute in: two adds commute, and a record above `rank` that overwrites
    /// the name leaves what the pending records below it did to it unseen.
    pub(super) fn disagrees(&self, at: usize, rank: Rank, doc: &Doc) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        match doc {
            Doc::Scan => below(self.all.get(&at)),
            Doc::Name(hash, touch) => {
                let named = self.names.get(&(at, *hash));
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
                        below(Some(&named.puts))
                            || below(Some(&named.sums))
                            || below(Some(&named.reads))
                    }
                }
            }
            _ => false,
        }
    }
}
