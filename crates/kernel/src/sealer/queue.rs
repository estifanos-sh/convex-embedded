//! docs/spec/sync/keys.yaml, Borne

use std::collections::{BTreeMap, BTreeSet};

use storage::StorageError;
use storage::push::Image;

use super::keys::{Keys, unfiled_row};

pub(crate) type Carrier = (String, String);

/// docs/spec/sync/keys.yaml, Borne
pub(crate) type Tabled<'t> = &'t dyn Fn(&str) -> bool;

/// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/sealer.yaml, Owes
#[derive(Default)]
pub(crate) struct Queue {
    read: Option<i64>,
    /// docs/spec/storage/lsm.yaml, Versioned
    caught: Option<([u8; 16], u64)>,
    pushes: BTreeMap<i64, Vec<Carrier>>,
    rows: BTreeSet<Carrier>,
    /// docs/spec/sync/keys.yaml, Borne
    unrooted: BTreeMap<i64, Vec<Carrier>>,
    /// docs/spec/sync/keys.yaml, Removed
    deleted: BTreeMap<i64, Vec<Carrier>>,
}

impl Queue {
    /// docs/spec/sync/keys.yaml, Borne, Preceded
    pub(crate) fn caught(
        &mut self,
        store: &storage::Step<'_>,
        (audience, owes): (Tabled<'_>, Tabled<'_>),
    ) -> Result<(), StorageError> {
        let writes = store.writes();
        let version = writes.version()?;
        if Some(version) == self.caught {
            return Ok(());
        }
        // docs/spec/storage/outbox.md, Reconcile
        let last = writes.last()?.map(storage::CommitSeq::cast_signed);
        if self.read.zip(last).is_some_and(|(read, last)| last < read) {
            *self = Self::default();
        }
        let mut previous = self.read;
        while let Some((found, record)) = writes.after(previous.map(i64::cast_unsigned))? {
            let seq = found.cast_signed();
            let push = record.push;
            let deleted: Vec<Carrier> = push
                .after_images
                .into_iter()
                .filter_map(|image| match image {
                    Image::Deleted { table, row_id } => Some((table, row_id)),
                    Image::Value { .. } => None,
                })
                .filter(|(table, _)| owes(table))
                .collect();
            if !deleted.is_empty() {
                self.deleted.insert(seq, deleted);
            }
            // docs/spec/sync/keys.yaml, Borne
            let inserts: Vec<Carrier> = push
                .inserts
                .into_iter()
                .filter(|insert| owes(&insert.table))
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
            if !inserts.is_empty() {
                self.rows.extend(inserts.iter().cloned());
                self.pushes.insert(seq, inserts);
            }
            previous = Some(seq);
        }
        self.read = previous;
        self.caught = Some(version);
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/push.yaml, Settles
    pub(crate) fn settled(&mut self, seq: i64, keys: Option<&mut Keys>) -> Vec<Carrier> {
        let rows = self.pushes.remove(&seq).unwrap_or_default();
        for row in &rows {
            self.rows.remove(row);
        }
        self.unrooted.remove(&seq);
        let deleted = self.deleted.remove(&seq).unwrap_or_default();
        // docs/spec/storage/ids.md, Settled; docs/spec/sync/keys.yaml, Added
        if let Some(keys) = keys {
            for (table, row) in rows.iter().chain(&deleted) {
                keys.wake_row(table, row);
            }
        }
        rows
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn inserting(&self, carriers: &BTreeSet<&Carrier>) -> Option<i64> {
        (self.pushes.iter()).find_map(|(seq, rows)| {
            rows.iter()
                .any(|row| carriers.contains(row))
                .then_some(*seq)
        })
    }

    /// docs/spec/sync/keys.yaml, Preceded
    pub(crate) fn deleting(&self, store: &storage::Step<'_>) -> Result<Option<u64>, StorageError> {
        let Some(seq) = self.deleted.keys().next() else {
            return Ok(None);
        };
        counter(store, *seq)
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
            found = counter(store, *seq)?;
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

/// docs/spec/sync/keys.yaml, Borne
fn counter(store: &storage::Step<'_>, seq: i64) -> Result<Option<u64>, StorageError> {
    let seq = seq.cast_unsigned();
    Ok(store
        .writes()
        .after(seq.checked_sub(1))?
        .filter(|(found, _)| *found == seq)
        .map(|(_, record)| record.push.counter))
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
            self.0.caught(
                step,
                (&|table| table == audience, &|table| table == audience),
            )?;
            self.0.unrooted(step, &prepared)
        })
    }
}
