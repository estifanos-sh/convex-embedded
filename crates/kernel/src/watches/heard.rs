//! docs/spec/queries/watches.yaml, Unreturned

use std::borrow::Borrow;
use std::collections::BTreeSet;
use std::hash::Hash;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use storage::RowKey;

use super::scope::Watch;

#[derive(Default)]
pub(super) struct Filed {
    results: Vec<Arc<str>>,
    pages: Vec<u64>,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) moved: BTreeSet<RowKey>,
    pub(super) withheld: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct Heard {
    edits: FxHashMap<Arc<str>, BTreeSet<Watch>>,
    results: FxHashMap<Arc<str>, BTreeSet<Watch>>,
    pages: FxHashMap<u64, BTreeSet<Watch>>,
    unread: BTreeSet<Watch>,
}

impl Heard {
    pub(super) fn edits(&mut self, watch: Watch, filings: impl Iterator<Item = (Arc<str>, bool)>) {
        for (id, filed) in filings {
            if filed {
                self.edits.entry(id).or_default().insert(watch);
            } else {
                leave(&mut self.edits, &*id, watch);
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn results(&mut self, watch: Watch, filed: &mut Filed, ids: Vec<Arc<str>>) {
        refile(&mut self.results, watch, &filed.results, &ids);
        filed.results = ids;
    }

    pub(super) fn pages(&mut self, watch: Watch, filed: &mut Filed, mut pages: Vec<u64>) {
        self.unread.remove(&watch);
        pages.sort_unstable();
        pages.dedup();
        refile(&mut self.pages, watch, &filed.pages, &pages);
        filed.pages = pages;
    }

    pub(super) fn unread(&mut self, watch: Watch) {
        self.unread.insert(watch);
    }

    pub(super) fn unread_watches(&self) -> impl Iterator<Item = Watch> + '_ {
        self.unread.iter().copied()
    }

    pub(super) fn unfile<'a>(
        &mut self,
        watch: Watch,
        filed: &mut Filed,
        edits: impl Iterator<Item = &'a str>,
    ) {
        for id in edits {
            leave(&mut self.edits, id, watch);
        }
        self.results(watch, filed, Vec::new());
        self.pages(watch, filed, Vec::new());
    }

    pub(super) fn row(&self, id: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.edits
            .get(id)
            .into_iter()
            .chain(self.results.get(id))
            .flatten()
            .copied()
    }

    pub(super) fn page(&self, page: u64) -> impl Iterator<Item = Watch> + '_ {
        self.pages.get(&page).into_iter().flatten().copied()
    }

    pub(super) fn withholds(&self) -> bool {
        !self.pages.is_empty() || !self.unread.is_empty()
    }

    pub(super) fn holders(&self) -> impl Iterator<Item = Watch> + '_ {
        self.pages.values().flatten().chain(&self.unread).copied()
    }
}

fn refile<K: Ord + Hash + Clone>(
    map: &mut FxHashMap<K, BTreeSet<Watch>>,
    watch: Watch,
    held: &[K],
    now: &[K],
) {
    let (mut held, mut now) = (held.iter().peekable(), now.iter().peekable());
    loop {
        match (held.peek(), now.peek()) {
            (None, None) => break,
            (Some(gone), None) => {
                leave(map, *gone, watch);
                held.next();
            }
            (None, Some(came)) => {
                map.entry((*came).clone()).or_default().insert(watch);
                now.next();
            }
            (Some(gone), Some(came)) => match gone.cmp(came) {
                std::cmp::Ordering::Less => {
                    leave(map, *gone, watch);
                    held.next();
                }
                std::cmp::Ordering::Greater => {
                    map.entry((*came).clone()).or_default().insert(watch);
                    now.next();
                }
                std::cmp::Ordering::Equal => {
                    held.next();
                    now.next();
                }
            },
        }
    }
}

fn leave<K, Q>(map: &mut FxHashMap<K, BTreeSet<Watch>>, key: &Q, watch: Watch)
where
    K: Borrow<Q> + Hash + Eq,
    Q: Hash + Eq + ?Sized,
{
    if let Some(watches) = map.get_mut(key) {
        watches.remove(&watch);
        if watches.is_empty() {
            map.remove(key);
        }
    }
}
