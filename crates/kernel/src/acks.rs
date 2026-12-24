//! docs/spec/runtime/kernel.yaml, Acked

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, VecDeque};

use storage::{Named, Namers};

use crate::calls::CallId;

/// docs/spec/runtime/kernel.yaml, Acked
#[derive(Debug, Default)]
pub(crate) struct Acks {
    /// docs/spec/runtime/tabs.yaml, Carried
    pages: BTreeMap<u32, String>,
    records: BTreeMap<u32, Record>,
    /// docs/spec/runtime/tabs.yaml, Leave, Carried
    away: BTreeMap<String, Vec<u64>>,
    calls: BTreeMap<CallId, u64>,
    /// docs/spec/storage/outbox.md, Parked, Reconcile
    opening: Vec<u64>,
    partition: String,
    names: BTreeMap<u64, Holders>,
    /// docs/spec/runtime/kernel.yaml, Acked, Passed
    moved: BTreeMap<u64, bool>,
}

/// docs/spec/runtime/kernel.yaml, Acked
#[derive(Debug)]
struct Record {
    applied: u64,
    handed: VecDeque<u64>,
}

#[derive(Debug, Default)]
struct Holders {
    count: u32,
    pages: Vec<String>,
}

impl Acks {
    /// docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn open(&mut self, partition: &str) {
        if self.partition != partition {
            *self = Self {
                partition: partition.to_owned(),
                pages: std::mem::take(&mut self.pages),
                ..Self::default()
            };
        }
        self.moved = self.names.keys().map(|landing| (*landing, true)).collect();
    }

    /// docs/spec/runtime/tabs.yaml, Carried
    pub(crate) fn adopt(&mut self, kept: Vec<(u64, Vec<String>)>) -> Vec<String> {
        let mut awaited: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for (landing, pages) in kept {
            self.name(landing, None, true);
            self.opening.push(landing);
            for page in pages {
                awaited.entry(page).or_default().push(landing);
            }
        }
        awaited.retain(|page, _| {
            !self.away.contains_key(page) && !self.pages.values().any(|here| here == page)
        });
        for (page, landings) in &awaited {
            for landing in landings {
                self.name(*landing, Some(page), true);
            }
        }
        let pages = awaited.keys().cloned().collect();
        self.away.extend(awaited);
        pages
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn reconciled(&mut self) {
        for landing in std::mem::take(&mut self.opening) {
            self.unname(landing, None);
        }
    }

    /// docs/spec/storage/outbox.md, Crossed; docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn emptied(&mut self) {
        *self = Self {
            partition: std::mem::take(&mut self.partition),
            pages: std::mem::take(&mut self.pages),
            ..Self::default()
        };
    }

    pub(crate) fn moved(&mut self) -> Vec<Named> {
        std::mem::take(&mut self.moved)
            .into_iter()
            .map(|(landing, held)| Named {
                landing,
                by: self.names.get(&landing).map(|holders| Namers {
                    pages: holders.pages.clone(),
                    held,
                }),
            })
            .collect()
    }

    pub(crate) fn handed(&mut self, client: u32, landed: u64) {
        // docs/spec/runtime/kernel.yaml, Released
        if client == 0 {
            return;
        }
        match self.records.entry(client) {
            Entry::Vacant(record) => {
                record.insert(Record {
                    applied: landed,
                    handed: VecDeque::new(),
                });
            }
            Entry::Occupied(mut record) => {
                let record = record.get_mut();
                if landed <= record.handed.back().copied().unwrap_or(record.applied) {
                    return;
                }
                record.handed.push_back(landed);
            }
        }
        let page = self.pages.get(&client).cloned();
        self.name(landed, page.as_ref(), false);
    }

    /// docs/spec/runtime/tabs.yaml, Suspended, Carried
    pub(crate) fn attached(&mut self, client: u32, page: Option<&String>, landed: Option<u64>) {
        let away = page.and_then(|page| self.away.remove(page));
        let stands = landed.or_else(|| away.as_ref()?.first().copied());
        if let Some(applied) = stands {
            let held = away.as_ref().is_some_and(|away| away.contains(&applied));
            self.name(applied, page, held);
            self.records.insert(
                client,
                Record {
                    applied,
                    handed: VecDeque::new(),
                },
            );
        }
        for landing in away.into_iter().flatten() {
            self.unname(landing, page);
        }
        if let Some(page) = page {
            self.pages.insert(client, page.clone());
        }
    }

    pub(crate) fn applied(&mut self, client: u32, landed: u64) {
        let Some(record) = self.records.get_mut(&client) else {
            return;
        };
        let passed = record.handed.partition_point(|handed| *handed <= landed);
        let mut left: Vec<u64> = record.handed.drain(..passed).collect();
        let Some(applied) = left.pop() else {
            return;
        };
        left.push(std::mem::replace(&mut record.applied, applied));
        let page = self.pages.get(&client).cloned();
        for landing in left {
            self.unname(landing, page.as_ref());
        }
    }

    /// docs/spec/runtime/tabs.yaml, Leave
    pub(crate) fn leave(&mut self, client: u32) {
        let page = self.pages.remove(&client);
        let Some(Record { applied, handed }) = self.records.remove(&client) else {
            return;
        };
        for landing in handed {
            self.unname(landing, page.as_ref());
        }
        match page {
            Some(page) if !self.pages.values().any(|here| *here == page) => {
                self.away.entry(page).or_default().push(applied);
            }
            page => self.unname(applied, page.as_ref()),
        }
    }

    /// docs/spec/runtime/tabs.yaml, Carried
    pub(crate) fn ended(&mut self, page: &String) {
        let here: Vec<u32> = self
            .pages
            .extract_if(.., |_, here| *here == *page)
            .map(|(client, _)| client)
            .collect();
        let landings: Vec<u64> = here
            .iter()
            .filter_map(|client| self.records.get(client))
            .flat_map(|record| record.handed.iter().chain([&record.applied]).copied())
            .collect();
        for landing in landings {
            self.name(landing, None, true);
            self.unname(landing, Some(page));
        }
        for landing in self.away.remove(page).into_iter().flatten() {
            self.unname(landing, Some(page));
        }
    }

    pub(crate) fn named(&mut self, call: CallId, landed: u64, held: bool) {
        self.name(landed, None, held);
        if let Some(was) = self.calls.insert(call, landed) {
            self.unname(was, None);
        }
    }

    pub(crate) fn settled(&mut self, call: CallId) {
        if let Some(landed) = self.calls.remove(&call) {
            self.unname(landed, None);
        }
    }

    fn name(&mut self, landing: u64, page: Option<&String>, held: bool) {
        let holders = self.names.entry(landing).or_default();
        holders.count += 1;
        holders.pages.extend(page.cloned());
        if holders.count == 1 || page.is_some() {
            *self.moved.entry(landing).or_default() |= held;
        }
    }

    fn unname(&mut self, landing: u64, page: Option<&String>) {
        let Some(holders) = self.names.get_mut(&landing) else {
            return;
        };
        holders.count -= 1;
        let at = page.and_then(|page| holders.pages.iter().position(|held| held == page));
        if let Some(at) = at {
            holders.pages.swap_remove(at);
        }
        if holders.count == 0 || at.is_some() {
            self.moved.entry(landing).or_default();
        }
        if holders.count == 0 {
            self.names.remove(&landing);
        }
    }
}
