//! docs/spec/storage/layout.md, Replicas

use super::Keys;
use super::table::Table;
use crate::error::StorageError;

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Fresh, Sealed
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplicaRecord {
    pub(crate) id: [u8; 16],
    pub(crate) root: [u8; 16],
    pub(crate) marker: bool,
    pub(crate) retired: Vec<Retired>,
}

/// docs/spec/sync/reclaim.yaml, Sealed; docs/spec/sync/peers.yaml, Stamp
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Retired {
    pub(crate) id: [u8; 16],
    pub(crate) through: i64,
    pub(crate) sealed: bool,
    pub(crate) draw: u64,
    pub(crate) from: u64,
}

const HEAD: usize = 33;
const RETIRED: usize = 41;

impl ReplicaRecord {
    pub(crate) const fn new(id: [u8; 16], root: [u8; 16]) -> Self {
        Self {
            id,
            root,
            marker: false,
            retired: Vec::new(),
        }
    }

    pub(crate) fn writer_of(&self, commit_seq: i64) -> [u8; 16] {
        self.retired_of(commit_seq)
            .map_or(self.id, |retired| retired.id)
    }

    pub(crate) fn retired_of(&self, commit_seq: i64) -> Option<&Retired> {
        self.retired
            .iter()
            .find(|retired| commit_seq <= retired.through)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD + RETIRED * self.retired.len());
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.root);
        out.push(u8::from(self.marker));
        for retired in &self.retired {
            out.extend_from_slice(&retired.id);
            out.extend_from_slice(&retired.through.to_be_bytes());
            out.push(u8::from(retired.sealed));
            out.extend_from_slice(&retired.draw.to_be_bytes());
            out.extend_from_slice(&retired.from.to_be_bytes());
        }
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let (Some(head), Some(rest)) = (bytes.get(..HEAD), bytes.get(HEAD..)) else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        let (Ok(id), Ok(root), Some(&marker)) = (
            <[u8; 16]>::try_from(head.get(..16).unwrap_or_default()),
            <[u8; 16]>::try_from(head.get(16..32).unwrap_or_default()),
            head.get(32),
        ) else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        if id == [0; 16] || root == [0; 16] {
            return Err(Self::refused("is all zero"));
        }
        if marker > 1 {
            return Err(Self::refused("holds an unknown marker"));
        }
        let (entries, []) = rest.as_chunks::<RETIRED>() else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        let mut retired = Vec::with_capacity(entries.len());
        for entry in entries {
            let (Ok(id), Ok(through), Some(&sealed), Ok(draw), Ok(from)) = (
                <[u8; 16]>::try_from(entry.get(..16).unwrap_or_default()),
                <[u8; 8]>::try_from(entry.get(16..24).unwrap_or_default()),
                entry.get(24),
                <[u8; 8]>::try_from(entry.get(25..33).unwrap_or_default()),
                <[u8; 8]>::try_from(entry.get(33..41).unwrap_or_default()),
            ) else {
                return Err(Self::refused("names a retired writer of invalid width"));
            };
            if sealed > 1 {
                return Err(Self::refused("names a retired writer of an unknown seal"));
            }
            retired.push(Retired {
                id,
                through: i64::from_be_bytes(through),
                sealed: sealed == 1,
                draw: u64::from_be_bytes(draw),
                from: u64::from_be_bytes(from),
            });
        }
        Ok(Self {
            id,
            root,
            marker: marker == 1,
            retired,
        })
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(what: &str) -> StorageError {
        StorageError::IncompatibleStore(format!(
            "durable replica identity {what}; the store was preserved"
        ))
    }
}

impl Keys<'_> {
    pub(crate) fn replica_read(
        &mut self,
        identity: &str,
    ) -> Result<Option<ReplicaRecord>, StorageError> {
        let key = self.scoped(Table::Replicas, identity)?;
        self.decoded(key, ReplicaRecord::decode)
    }

    pub(crate) fn replica_write(
        &mut self,
        identity: &str,
        replica: &ReplicaRecord,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::Replicas, identity)?.into_bytes();
        self.write(key, replica.encode());
        Ok(())
    }

    pub(crate) fn replicas_after(
        &mut self,
        after: &str,
        bytes: usize,
    ) -> Result<Vec<(String, ReplicaRecord)>, StorageError> {
        let prefix = self.table(Table::Replicas);
        let after = self.scoped(Table::Replicas, after)?.into_bytes();
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            prefix,
            Some(&after),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let identity = keys.identity_of(&mut fields)?;
                held = held.saturating_add(identity.len() + value.len());
                out.push((identity, ReplicaRecord::decode(value)?));
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }
}
