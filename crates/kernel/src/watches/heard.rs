//! docs/spec/queries/watches.yaml, Unreturned

use std::borrow::Borrow;
use std::collections::BTreeSet;
use std::hash::Hash;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use storage::RowKey;

use super::scope::Watch;
use crate::few::Few;

#[derive(Default)]
pub(super) struct Filed {
    results: Vec<Arc<str>>,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) moved: BTreeSet<RowKey>,
}

#[derive(Default)]
pub(super) struct Heard {
    edits: FxHashMap<Arc<str>, Few<Watch>>,
    results: FxHashMap<Arc<str>, Few<Watch>>,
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
    }

    pub(super) fn row(&self, id: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.edits
            .get(id)
            .into_iter()
            .chain(self.results.get(id))
            .flatten()
            .copied()
    }
}

fn refile<K: Ord + Hash + Clone>(
    map: &mut FxHashMap<K, Few<Watch>>,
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

fn leave<K, Q>(map: &mut FxHashMap<K, Few<Watch>>, key: &Q, watch: Watch)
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
