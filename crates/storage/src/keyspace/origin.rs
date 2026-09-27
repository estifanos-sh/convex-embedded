//! The origin log, which outlives every generation:
//!
//! - records: `[Origin][generation][identity][kind][record key]` → flags, payload and its hash;
//! - payloads: `[OriginPayload][hash]` → the bytes a record names by hash;
//! - reachable: `[OriginReachable][hash]` → empty, the hashes a payload sweep has marked, with
//!   the empty hash as the mark that a sweep began.

use std::ops::Bound;

use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::OriginRecord;

/// A record as a payload sweep reads it: its key, which orders the sweep, and what it references.
pub(crate) struct Reference {
    pub(crate) key: Vec<u8>,
    pub(crate) kind: i64,
    pub(crate) flags: i64,
    pub(crate) payload: Vec<u8>,
}

fn record_decode(
    identity_key: String,
    kind: i64,
    record_key: Vec<u8>,
    bytes: &[u8],
) -> Result<OriginRecord, StorageError> {
    let mut values = Values::new(bytes);
    Ok(OriginRecord {
        identity_key,
        kind,
        record_key,
        flags: values.int()?,
        payload: values.bytes()?.to_vec(),
        payload_hash: values.bytes()?.to_vec(),
    })
}

impl Keys<'_> {
    fn origin_generation(&self, generation: i64) -> Key {
        self.table(Table::Origin).int(generation)
    }

    fn origin_key(&self, generation: i64, identity: &str, kind: i64, record_key: &[u8]) -> Key {
        self.origin_generation(generation)
            .text(identity)
            .int(kind)
            .bytes(record_key)
    }

    pub(crate) fn origin_write(&mut self, generation: i64, record: &OriginRecord) {
        let key = self
            .origin_key(
                generation,
                &record.identity_key,
                record.kind,
                &record.record_key,
            )
            .into_bytes();
        let value = Record::default()
            .int(record.flags)
            .bytes(&record.payload)
            .bytes(&record.payload_hash);
        self.write(key, value.into_bytes());
    }

    pub(crate) fn origin_delete(
        &mut self,
        generation: i64,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) {
        let key = self
            .origin_key(generation, identity, kind, record_key)
            .into_bytes();
        self.delete(key);
    }

    pub(crate) fn origin_read(
        &mut self,
        generation: i64,
        identity: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<OriginRecord>, StorageError> {
        let key = self.origin_key(generation, identity, kind, record_key);
        self.read(key.as_bytes())?
            .map(|bytes| record_decode(identity.to_owned(), kind, record_key.to_vec(), &bytes))
            .transpose()
    }

    /// Up to `limit` of `generation`'s records strictly after `after`, in key order.
    pub(crate) fn origin_page(
        &mut self,
        generation: i64,
        after: (&str, i64, &[u8]),
        limit: usize,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let prefix = self.origin_generation(generation);
        let after = self
            .origin_key(generation, after.0, after.1, after.2)
            .into_bytes();
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let identity = fields.text()?;
                let kind = fields.int()?;
                let record_key = fields.bytes()?;
                out.push(record_decode(identity, kind, record_key, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Deletes up to `limit` of `generation`'s records of `kind`, or of every kind; answers how
    /// many.
    pub(crate) fn origin_delete_page(
        &mut self,
        generation: i64,
        kind: Option<i64>,
        limit: usize,
    ) -> Result<usize, StorageError> {
        let prefix = self.origin_generation(generation);
        let mut doomed = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let identity = fields.text()?;
                let held = fields.int()?;
                if kind.is_none_or(|kind| kind == held) {
                    doomed.push((identity, held, fields.bytes()?));
                }
                Ok(doomed.len() < limit)
            },
        )?;
        for (identity, held, record_key) in &doomed {
            self.origin_delete(generation, identity, *held, record_key);
        }
        Ok(doomed.len())
    }

    /// Whether `generation` holds a record of `kind`.
    pub(crate) fn origin_kind_has(
        &mut self,
        generation: i64,
        kind: i64,
    ) -> Result<bool, StorageError> {
        let prefix = self.origin_generation(generation);
        let mut held = false;
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                fields.text()?;
                held = fields.int()? == kind;
                Ok(!held)
            },
        )?;
        Ok(held)
    }

    /// Deletes every record `identity` holds, in every generation: one seek finds each
    /// generation the log holds.
    pub(crate) fn origin_identity_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        let table = self.table(Table::Origin);
        let end = table.end();
        let mut from = table.as_bytes().to_vec();
        loop {
            let mut generation = None;
            self.visit(
                Bound::Included(&from),
                Bound::Excluded(&end),
                lsm::Order::Asc,
                1,
                &mut |key, _| {
                    generation = Some(Fields::new(key, table.as_bytes().len()).int());
                },
            )?;
            let Some(generation) = generation.transpose()? else {
                return Ok(());
            };
            let scope = self.origin_generation(generation);
            self.clear(&scope.clone().text(identity));
            from = scope.end();
        }
    }

    /// Up to `limit` records of every generation strictly after the key `after`, in key order;
    /// the record at `after` alone when `at` is set.
    pub(crate) fn origin_references(
        &mut self,
        after: &[u8],
        at: bool,
        limit: usize,
    ) -> Result<Vec<Reference>, StorageError> {
        let table = self.table(Table::Origin);
        let mut out = Vec::new();
        if at {
            if let Some(bytes) = self.read(after)? {
                let mut fields = Fields::new(after, table.as_bytes().len());
                fields.int()?;
                fields.text()?;
                let kind = fields.int()?;
                let mut values = Values::new(&bytes);
                out.push(Reference {
                    key: after.to_vec(),
                    kind,
                    flags: values.int()?,
                    payload: values.bytes()?.to_vec(),
                });
            }
            return Ok(out);
        }
        let after = (!after.is_empty()).then_some(after);
        self.range(
            &table,
            after,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let mut key = table.as_bytes().to_vec();
                key.extend_from_slice(fields.rest());
                fields.int()?;
                fields.text()?;
                let kind = fields.int()?;
                let mut values = Values::new(value);
                out.push(Reference {
                    key,
                    kind,
                    flags: values.int()?,
                    payload: values.bytes()?.to_vec(),
                });
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// How many records of `kind` the log holds, in every generation.
    #[cfg(feature = "testkit")]
    pub(crate) fn origin_count(&mut self, kind: i64) -> Result<usize, StorageError> {
        let table = self.table(Table::Origin);
        let mut count = 0;
        self.range(
            &table,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                fields.int()?;
                fields.text()?;
                count += usize::from(fields.int()? == kind);
                Ok(true)
            },
        )?;
        Ok(count)
    }

    pub(crate) fn origin_payload_write(&mut self, hash: &[u8], bytes: &[u8]) {
        let key = self.table(Table::OriginPayload).bytes(hash).into_bytes();
        self.write(key, bytes.to_vec());
    }

    pub(crate) fn origin_payload_read(
        &mut self,
        hash: &[u8],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.table(Table::OriginPayload).bytes(hash);
        self.read(key.as_bytes())
    }

    pub(crate) fn origin_reachable_clear(&mut self) {
        let prefix = self.table(Table::OriginReachable);
        self.clear(&prefix);
    }

    /// Marks `hash` reachable; the empty hash marks that a sweep began.
    pub(crate) fn origin_reachable_write(&mut self, hash: &[u8]) {
        let key = self.table(Table::OriginReachable).bytes(hash).into_bytes();
        self.write(key, Vec::new());
    }

    pub(crate) fn origin_reachable_has(&mut self, hash: &[u8]) -> Result<bool, StorageError> {
        let key = self.table(Table::OriginReachable).bytes(hash);
        Ok(self.read(key.as_bytes())?.is_some())
    }

    /// Deletes up to `limit` payloads no mark reaches; answers how many.
    pub(crate) fn origin_unreachable_delete(
        &mut self,
        limit: usize,
    ) -> Result<usize, StorageError> {
        let hashes = self.origin_unreachable(limit)?;
        for hash in &hashes {
            let key = self.table(Table::OriginPayload).bytes(hash).into_bytes();
            self.delete(key);
        }
        Ok(hashes.len())
    }

    /// Up to `limit` payload hashes no mark reaches.
    pub(crate) fn origin_unreachable(
        &mut self,
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StorageError> {
        let prefix = self.table(Table::OriginPayload);
        let mut hashes = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                hashes.push(fields.bytes()?);
                Ok(true)
            },
        )?;
        let mut out = Vec::new();
        for hash in hashes {
            if out.len() == limit {
                break;
            }
            if !self.origin_reachable_has(&hash)? {
                out.push(hash);
            }
        }
        Ok(out)
    }
}
