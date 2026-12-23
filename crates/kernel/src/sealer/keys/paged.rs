//! docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Staged

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use storage::KeyringRecipient;
use value::{Limits, Value};

use super::{PAGE, unordered::Unordered};

/// docs/spec/sync/sealer.yaml, Asked
const STRIDE: u64 = PAGE.unsigned_abs() - 1;

/// docs/spec/sync/sealer.yaml, Asked
const AHEAD: u64 = Limits::DOCUMENTS_READ as u64 / PAGE.unsigned_abs();

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Default)]
pub(super) struct Paged {
    /// docs/spec/sync/keys.yaml, Anchored
    length: u64,
    /// docs/spec/sync/sealer.yaml, Needed
    named: Option<u64>,
    held: BTreeMap<u64, Value>,
    /// docs/spec/sync/keys.yaml, Sender
    pub(super) unordered: Unordered,
    /// docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    pub(super) visited: u64,
}

impl Paged {
    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn answered(&mut self, read: u64) -> u64 {
        self.length = self.length.max(read);
        self.length
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) const fn stood(&mut self, read: Option<u64>) {
        self.named = read;
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) const fn named(&self) -> Option<u64> {
        self.named
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn asked(&self, kept: u64) -> impl Iterator<Item = u64> + '_ {
        let first = kept.div_ceil(STRIDE).max(1);
        (first..first + AHEAD)
            .map(|page| page * STRIDE)
            .take_while(|from| from + 1 < self.length)
            .filter(|from| !self.held.contains_key(from))
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn hold(&mut self, from: u64, page: Value) {
        self.held.insert(from, page);
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn take(&mut self, kept: u64) -> Option<Value> {
        let tip = kept.checked_sub(1)?;
        while let Some(below) = self.held.first_entry()
            && *below.key() < tip
        {
            #[cfg(feature = "counters")]
            {
                self.visited += 1;
            }
            below.remove();
        }
        #[cfg(feature = "counters")]
        {
            self.visited += 1;
        }
        self.held.remove(&tip)
    }
}

/// docs/spec/sync/keys.yaml, Staged
pub(super) struct Unfiled {
    pub(super) at: usize,
    cuts: Vec<[u8; 32]>,
    rows: BTreeMap<[u8; 32], KeyringRecipient>,
    /// docs/spec/sync/keys.yaml, Staged
    waits: BTreeMap<Option<[u8; 32]>, usize>,
    /// docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    pub(super) visited: u64,
}

/// docs/spec/sync/keys.yaml, Staged
#[derive(Clone, Copy)]
pub(super) enum Cursor {
    /// docs/spec/sync/keys.yaml, Staged
    Whole,
    /// docs/spec/sync/keys.yaml, Staged
    After(Option<[u8; 32]>),
}

/// docs/spec/sync/keys.yaml, Staged
pub(super) enum Filed {
    Short,
    Whole(Vec<KeyringRecipient>),
    Apart,
}

impl Unfiled {
    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn new<'m>(
        at: usize,
        members: impl ExactSizeIterator<Item = &'m [u8; 32]>,
        walked: usize,
    ) -> Self {
        let last = members.len().saturating_sub(1);
        #[cfg(feature = "counters")]
        let walked = (walked + members.len()) as u64;
        #[cfg(not(feature = "counters"))]
        let _ = walked;
        let step = PAGE.unsigned_abs().try_into().unwrap_or(usize::MAX);
        let cuts: Vec<[u8; 32]> = members
            .enumerate()
            .filter(|(index, _)| (index + 1) % step == 0 && *index < last)
            .map(|(_, member)| *member)
            .collect();
        let waits = std::iter::once(None)
            .chain(cuts.iter().copied().map(Some))
            .zip(0..)
            .collect();
        Self {
            at,
            cuts,
            rows: BTreeMap::new(),
            waits,
            #[cfg(feature = "counters")]
            visited: walked,
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn asks(&self) -> impl Iterator<Item = Option<[u8; 32]>> + '_ {
        self.waits.keys().copied()
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn answered(
        &mut self,
        cursor: Cursor,
        page: Vec<KeyringRecipient>,
        done: bool,
    ) -> Filed {
        let last = page.last().map(|row| row.member);
        for row in page {
            #[cfg(feature = "counters")]
            {
                self.visited += 1;
            }
            match self.rows.entry(row.member) {
                Entry::Occupied(held) if *held.get() != row => return Filed::Apart,
                Entry::Occupied(_) => {}
                Entry::Vacant(free) => {
                    free.insert(row);
                }
            }
        }
        #[cfg(feature = "counters")]
        {
            self.visited += 1;
        }
        let after = match cursor {
            Cursor::Whole => {
                self.waits.clear();
                return Filed::Whole(std::mem::take(&mut self.rows).into_values().collect());
            }
            Cursor::After(after) => after,
        };
        if let Some(cut) = self.waits.remove(&after) {
            let next = self.cuts.get(cut);
            match last {
                _ if done => {}
                Some(last) if next.is_some_and(|next| *next <= last) => {}
                Some(last) if after.is_none_or(|after| after < last) => {
                    self.waits.insert(Some(last), cut);
                }
                _ => {
                    self.waits.insert(after, cut);
                }
            }
        }
        if !self.waits.is_empty() {
            return Filed::Short;
        }
        Filed::Whole(std::mem::take(&mut self.rows).into_values().collect())
    }
}
