//! docs/spec/sync/keys.yaml, Borne

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use storage::StorageError;

use super::keys::unfiled_row;

pub(crate) type Carrier = (String, String);

/// docs/spec/sync/keys.yaml, Borne
struct Pushed {
    counter: u64,
    inserts: Vec<Carrier>,
}

/// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/sealer.yaml, Owes
#[derive(Default)]
pub(crate) struct Queue {
    read: Option<i64>,
    pushes: BTreeMap<i64, Pushed>,
    rows: BTreeSet<Carrier>,
    /// docs/spec/sync/keys.yaml, Borne
    unrooted: BTreeMap<i64, Vec<Carrier>>,
}

impl Queue {
    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn caught(
        &mut self,
        store: &storage::Step<'_>,
        audience: &dyn Fn(&str) -> bool,
    ) -> Result<(), StorageError> {
        let envelope = store.remote().envelope();
        // docs/spec/storage/outbox.md, Reconcile
        let last = envelope.last()?.map(|(seq, _)| seq);
        if self.read.zip(last).is_some_and(|(read, last)| last < read) {
            *self = Self::default();
        }
        let front = envelope
            .whole(Bound::Unbounded)?
            .map(|queued| queued.push.commit_seq);
        while let Some(entry) = self.pushes.first_entry() {
            if front.is_some_and(|front| *entry.key() >= front) {
                break;
            }
            let (seq, gone) = entry.remove_entry();
            for row in &gone.inserts {
                self.rows.remove(row);
            }
            self.unrooted.remove(&seq);
        }
        let mut previous = self.read.max(front.map(|front| front - 1));
        while let Some(queued) =
            envelope.whole(previous.map_or(Bound::Unbounded, Bound::Excluded))?
        {
            let seq = queued.push.commit_seq;
            let inserts: Vec<Carrier> = queued
                .push
                .inserts
                .into_iter()
                .map(|insert| (insert.table, insert.local_id))
                .collect();
            let unrooted: Vec<Carrier> = inserts
                .iter()
                .filter(|(table, _)| audience(table))
                .cloned()
                .collect();
            if !unrooted.is_empty() {
                self.unrooted.insert(seq, unrooted);
            }
            self.rows.extend(inserts.iter().cloned());
            self.pushes.insert(
                seq,
                Pushed {
                    counter: queued.push.counter,
                    inserts,
                },
            );
            previous = Some(seq);
        }
        self.read = previous;
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn holds(&self, carrier: &Carrier) -> bool {
        self.rows.contains(carrier)
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn unrooted(
        &mut self,
        store: &storage::Step<'_>,
        prepared: &BTreeSet<(&str, &str)>,
    ) -> Result<Option<u64>, StorageError> {
        let mut emptied = Vec::new();
        let mut found = None;
        for (seq, rows) in &mut self.unrooted {
            let mut unrooted = false;
            let mut unfiled = Vec::with_capacity(rows.len());
            for (table, row) in rows.iter() {
                let held = unfiled_row(store, table, row)?;
                unrooted |= held && !prepared.contains(&(table.as_str(), row.as_str()));
                unfiled.push(held);
            }
            let mut unfiled = unfiled.into_iter();
            rows.retain(|_| unfiled.next().unwrap_or(true));
            if rows.is_empty() {
                emptied.push(*seq);
            }
            if unrooted {
                found = self.pushes.get(seq).map(|pushed| pushed.counter);
                break;
            }
        }
        for seq in emptied {
            self.unrooted.remove(&seq);
        }
        Ok(found)
    }
}
