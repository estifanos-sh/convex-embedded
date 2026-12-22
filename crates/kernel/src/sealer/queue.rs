//! docs/spec/sync/keys.yaml, Borne

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use storage::StorageError;

use super::keys::{Keys, unfiled_row};

pub(crate) type Carrier = (String, String);

/// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/sealer.yaml, Owes
#[derive(Default)]
pub(crate) struct Queue {
    read: Option<i64>,
    pushes: BTreeMap<i64, Vec<Carrier>>,
    rows: BTreeSet<Carrier>,
    /// docs/spec/sync/keys.yaml, Borne
    unrooted: BTreeMap<i64, Vec<Carrier>>,
    /// docs/spec/sync/keys.yaml, Added: the rows each push deletes, whose removals wait on the
    /// deployment's copy going with the push's settlement.
    deleted: BTreeMap<i64, Vec<Carrier>>,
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
        let mut previous = self.read;
        while let Some(queued) =
            envelope.whole(previous.map_or(Bound::Unbounded, Bound::Excluded))?
        {
            let seq = queued.push.commit_seq;
            let deleted: Vec<Carrier> = queued
                .push
                .after_images
                .iter()
                .filter_map(|image| match image {
                    storage::push::Image::Deleted { table, row_id } => {
                        Some((table.clone(), row_id.clone()))
                    }
                    storage::push::Image::Value { .. } => None,
                })
                .collect();
            if !deleted.is_empty() {
                self.deleted.insert(seq, deleted);
            }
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
            self.pushes.insert(seq, inserts);
            previous = Some(seq);
        }
        self.read = previous;
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/push.yaml, Settles
    pub(crate) fn settled(&mut self, seq: i64, keys: Option<&mut Keys>) {
        let rows = self.pushes.remove(&seq).unwrap_or_default();
        for row in &rows {
            self.rows.remove(row);
        }
        self.unrooted.remove(&seq);
        let deleted = self.deleted.remove(&seq).unwrap_or_default();
        // docs/spec/storage/ids.md, Settled: the rows the push filed, which its debts read;
        // docs/spec/sync/keys.yaml, Added: and the rows it deleted, a removal's wait
        if let Some(keys) = keys {
            for (table, row) in rows.iter().chain(&deleted) {
                keys.wake_row(table, row);
            }
        }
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
            let mut unrooted = Vec::with_capacity(rows.len());
            for (table, row) in rows.iter() {
                // docs/spec/sync/keys.yaml, Borne
                unrooted.push(
                    !prepared.contains(&(table.as_str(), row.as_str()))
                        && unfiled_row(store, table, row)?,
                );
            }
            let mut kept = unrooted.iter();
            rows.retain(|_| kept.next().copied().unwrap_or(true));
            let unrooted = unrooted.contains(&true);
            if rows.is_empty() {
                emptied.push(*seq);
            }
            if !unrooted {
                continue;
            }
            found = store
                .remote()
                .envelope()
                .whole(Bound::Included(*seq))?
                .filter(|queued| queued.push.commit_seq == *seq)
                .map(|queued| queued.push.counter);
            if found.is_some() {
                break;
            }
            emptied.push(*seq);
        }
        for seq in emptied {
            self.unrooted.remove(&seq);
        }
        Ok(found)
    }
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/keys.yaml, Borne
#[cfg(feature = "counters")]
#[derive(Default)]
pub struct Carriers(Queue);

#[cfg(feature = "counters")]
impl Carriers {
    /// docs/spec/sync/keys.yaml, Borne
    pub fn unrooted(
        &mut self,
        store: &storage::EmbeddedStore,
        audience: &str,
        prepared: &[(String, String)],
    ) -> Result<Option<u64>, StorageError> {
        let prepared = prepared
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        crate::broken::stepped(store, |step| {
            self.0.caught(step, &|table| table == audience)?;
            self.0.unrooted(step, &prepared)
        })
    }
}
