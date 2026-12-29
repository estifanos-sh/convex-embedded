//! docs/spec/sync/sealer.yaml, Asked

use std::collections::BTreeMap;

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
