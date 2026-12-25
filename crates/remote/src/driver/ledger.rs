//! docs/spec/sync/driver.yaml, Follow

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use value::Value;

use super::scope::Key;

const PAGINATION: &str = "paginationOpts";
/// docs/spec/sync/remote.yaml, Positioned
pub(super) const CURSOR: &str = "/paginationOpts/cursor";

/// docs/spec/sync/remote.yaml, Later
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct List(value::Digest);

impl List {
    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn of(function: &str, args: &Value) -> Self {
        let mut hash = value::Hasher::new(value::Domain::SUBSCRIPTION_KEY);
        hash.bytes(function.as_bytes());
        if let Value::Object(args) = args {
            let pagination = args.get(PAGINATION);
            let paged = usize::from(pagination.is_some());
            hash.fixed(&[2, u8::from(paged == 1)]).object(
                args.len() - paged,
                &mut args.iter().filter(|(name, _)| *name != PAGINATION),
            );
            if let Some(id) = pagination.and_then(|pagination| pagination.get("id")) {
                hash.fixed(&[4]).value(id);
            }
        } else {
            hash.fixed(&[3]).value(args);
        }
        Self(hash.finish())
    }
}

/// docs/spec/sync/remote.yaml, Positioned
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Endpoint {
    End(String),
    Last(String),
}

/// docs/spec/sync/remote.yaml, Positioned
pub(super) type Place = (List, Endpoint);

/// docs/spec/sync/remote.yaml, Later
struct Later {
    wants: Place,
    stage: Stage,
}

/// docs/spec/sync/remote.yaml, Later
enum Stage {
    New,
    Parked(u64),
    /// docs/spec/sync/remote.yaml, Orphaned
    Refused,
}

/// docs/spec/sync/remote.yaml, Later
#[derive(Default)]
struct Dues {
    numbers: BTreeSet<u64>,
    seeking: BTreeSet<(u64, Key)>,
    waiting: BTreeSet<(u64, Key)>,
}

impl Dues {
    /// docs/spec/sync/pages.yaml, Order
    const fn waits(&mut self, wants: &Endpoint) -> &mut BTreeSet<(u64, Key)> {
        match wants {
            Endpoint::End(_) => &mut self.seeking,
            Endpoint::Last(_) => &mut self.waiting,
        }
    }
}

/// docs/spec/sync/driver.yaml, Follow
struct Filed {
    number: u64,
    /// docs/spec/sync/remote.yaml, Later
    list: Option<List>,
}

/// docs/spec/fields/log.yaml, Unshown
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Obligation {
    /// docs/spec/sync/remote.yaml, Opened
    Entry(Key),
    Page(Arc<str>),
    /// docs/spec/fields/log.yaml, Unshown
    Named(Arc<str>),
}

/// docs/spec/sync/driver.yaml, Follow
#[derive(Default)]
pub(super) struct Ledger {
    newest: u64,
    filed: BTreeMap<Obligation, Filed>,
    owed: BTreeSet<u64>,
    /// docs/spec/fields/log.yaml, Unshown
    named: BTreeSet<u64>,
    /// docs/spec/sync/driver.yaml, Follow
    moved: BTreeSet<Arc<str>>,
    /// docs/spec/sync/remote.yaml, Later
    lists: BTreeMap<List, Dues>,
    later: BTreeMap<Key, Later>,
    wanted: BTreeMap<Place, BTreeSet<Key>>,
    /// docs/spec/sync/remote.yaml, Strayed
    sent: BTreeMap<Key, Place>,
    sends: BTreeMap<Place, BTreeSet<Key>>,
    new: BTreeSet<Key>,
    alone: BTreeSet<List>,
    spent: BTreeSet<List>,
}

impl Ledger {
    /// docs/spec/sync/driver.yaml, Follow
    pub(super) const fn newest(&self) -> u64 {
        self.newest
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn answered(&self, through: u64) -> bool {
        self.owed.first().is_none_or(|oldest| *oldest > through)
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(super) fn heard(&self, through: u64) -> bool {
        self.named.first().is_none_or(|oldest| *oldest > through)
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn file(&mut self, obligation: Obligation, list: &dyn Fn() -> List) {
        #[cfg(feature = "counters")]
        crate::OBLIGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.filed.contains_key(&obligation) {
            return;
        }
        self.newest += 1;
        let number = self.newest;
        let list = match obligation {
            Obligation::Entry(_) | Obligation::Page(_) => {
                let list = list();
                self.owed.insert(number);
                self.lists.entry(list).or_default().numbers.insert(number);
                Some(list)
            }
            Obligation::Named(_) => {
                self.named.insert(number);
                None
            }
        };
        self.filed.insert(obligation, Filed { number, list });
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn end(&mut self, obligation: &Obligation) {
        #[cfg(feature = "counters")]
        crate::OBLIGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(Filed { number, list }) = self.filed.remove(obligation) else {
            return;
        };
        match obligation {
            Obligation::Entry(_) | Obligation::Page(_) => self.owed.remove(&number),
            Obligation::Named(_) => self.named.remove(&number),
        };
        if let Some(list) = list {
            self.drop_number(list, number);
        }
    }

    fn drop_number(&mut self, list: List, number: u64) {
        if let Some(dues) = self.lists.get_mut(&list) {
            dues.numbers.remove(&number);
        }
        self.look(list);
    }

    /// docs/spec/sync/remote.yaml, Later
    fn look(&mut self, list: List) {
        let (mut alone, mut spent) = (false, false);
        if let Some(dues) = self.lists.get(&list) {
            #[cfg(feature = "counters")]
            crate::LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let oldest = dues.numbers.first();
            let passed = |first: Option<&(u64, Key)>| {
                first.is_some_and(|(through, _)| oldest.is_none_or(|oldest| oldest > through))
            };
            alone = passed(dues.seeking.first());
            spent = passed(dues.waiting.first());
            if oldest.is_none() && dues.seeking.is_empty() && dues.waiting.is_empty() {
                self.lists.remove(&list);
            }
        }
        for (lists, holds) in [(&mut self.alone, alone), (&mut self.spent, spent)] {
            if holds {
                lists.insert(list);
            } else {
                lists.remove(&list);
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn wait(&mut self, key: &Key, wants: Place) {
        if self.later.contains_key(key) {
            return;
        }
        let list = wants.0;
        self.wanted
            .entry(wants.clone())
            .or_default()
            .insert(key.clone());
        self.new.insert(key.clone());
        self.later.insert(
            key.clone(),
            Later {
                wants,
                stage: Stage::New,
            },
        );
        if let Some(filed) = self.filed.get_mut(&Obligation::Entry(key.clone()))
            && filed.list.take().is_some()
        {
            let number = filed.number;
            self.drop_number(list, number);
        }
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn begin(&mut self) {
        while let Some(key) = self.new.pop_first() {
            let Some(later) = self.later.get_mut(&key) else {
                continue;
            };
            later.stage = Stage::Parked(self.newest);
            let list = later.wants.0;
            let dues = self.lists.entry(list).or_default();
            dues.waits(&later.wants.1).insert((self.newest, key));
            self.look(list);
        }
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn settles(&self) -> bool {
        !(self.new.is_empty() && self.alone.is_empty() && self.spent.is_empty())
    }

    /// docs/spec/sync/remote.yaml, Later, Orphaned
    pub(super) fn reach(&mut self, place: &Place, holds: bool) -> BTreeSet<Key> {
        #[cfg(feature = "counters")]
        crate::LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut keys = self.wanted.get(place).cloned().unwrap_or_default();
        if !holds {
            keys.retain(|key| !self.refused(key));
        }
        for key in &keys {
            self.leave(key);
        }
        keys
    }

    /// docs/spec/sync/remote.yaml, Orphaned
    pub(super) fn refused(&self, key: &Key) -> bool {
        matches!(
            self.later.get(key),
            Some(Later {
                stage: Stage::Refused,
                ..
            })
        )
    }

    /// docs/spec/sync/remote.yaml, Strayed
    pub(super) fn send(&mut self, key: &Key, to: Option<Place>) {
        if self.sent.get(key) == to.as_ref() {
            return;
        }
        let was = match to {
            Some(to) => {
                self.sends
                    .entry(to.clone())
                    .or_default()
                    .insert(key.clone());
                self.sent.insert(key.clone(), to)
            }
            None => self.sent.remove(key),
        };
        if let Some(was) = was
            && let Some(keys) = self.sends.get_mut(&was)
        {
            keys.remove(key);
            if keys.is_empty() {
                self.sends.remove(&was);
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Strayed
    pub(super) fn sent(&self, place: &Place) -> Option<&BTreeSet<Key>> {
        self.sends.get(place)
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn alone(&mut self) -> Vec<Key> {
        let mut keys = Vec::new();
        for list in &self.alone {
            if let Some(dues) = self.lists.get(list) {
                let oldest = dues.numbers.first();
                keys.extend(
                    dues.seeking
                        .iter()
                        .take_while(|(through, _)| oldest.is_none_or(|oldest| oldest > through))
                        .map(|(_, key)| key.clone()),
                );
            }
        }
        for key in &keys {
            self.leave(key);
        }
        keys
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn spent(&self) -> Option<Key> {
        let dues = self.lists.get(self.spent.first()?)?;
        dues.waiting.first().map(|(_, key)| key.clone())
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn refuse(&mut self, key: &Key) {
        self.unwait(key, Stage::Refused);
    }

    fn unwait(&mut self, key: &Key, stage: Stage) -> Option<List> {
        #[cfg(feature = "counters")]
        crate::LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let later = self.later.get_mut(key)?;
        let list = later.wants.0;
        match std::mem::replace(&mut later.stage, stage) {
            Stage::New => {
                self.new.remove(key);
            }
            Stage::Parked(through) => {
                if let Some(dues) = self.lists.get_mut(&list) {
                    dues.waits(&later.wants.1).remove(&(through, key.clone()));
                }
                self.look(list);
            }
            Stage::Refused => {}
        }
        Some(list)
    }

    /// docs/spec/sync/remote.yaml, Later
    pub(super) fn leave(&mut self, key: &Key) {
        let Some(list) = self.unwait(key, Stage::Refused) else {
            return;
        };
        if let Some(later) = self.later.remove(key)
            && let Some(keys) = self.wanted.get_mut(&later.wants)
        {
            keys.remove(key);
            if keys.is_empty() {
                self.wanted.remove(&later.wants);
            }
        }
        if let Some(filed) = self.filed.get_mut(&Obligation::Entry(key.clone()))
            && filed.list.is_none()
        {
            filed.list = Some(list);
            self.lists
                .entry(list)
                .or_default()
                .numbers
                .insert(filed.number);
            self.look(list);
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn moved(&mut self, page_id: &Arc<str>) {
        self.moved.insert(Arc::clone(page_id));
    }

    pub(super) fn next(&mut self) -> Option<Arc<str>> {
        self.moved.pop_first()
    }
}
