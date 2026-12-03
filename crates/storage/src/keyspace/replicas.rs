//! Each identity's replica: `[Replicas][identity]` → its id's bytes, its root's, its marker's
//! byte, then each retired writer's id, the commit sequence of its last queued record, whether
//! a call naming it sealed was answered, the draw its frames went under and the frame its record
//! 0 took less one.

use super::Keys;
use super::table::Table;
use crate::error::StorageError;

/// An identity's replica: the id it pushes under now, the root it was first minted as, its
/// marker (docs/spec/storage/durability.md, Marker) and the writers a fresh one succeeded whose
/// records the queue may still hold (docs/spec/sync/reclaim.yaml, Fresh), or whose rows a field
/// may still hold (docs/spec/sync/reclaim.yaml, Sealed). A rotation (a reclaim) changes the id and
/// keeps the root, and the deployment binds the id prefixes a replica inserts under to its root,
/// so they keep authoring across a reclaim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplicaRecord {
    pub(crate) id: [u8; 16],
    pub(crate) root: [u8; 16],
    pub(crate) marker: bool,
    pub(crate) retired: Vec<Retired>,
}

/// A writer a fresh one succeeded at an open or a rotation: every queued record at or below
/// `through`, a commit sequence, that no earlier retired writer holds is its, for it retired
/// before the fresh writer wrote anything; a rotation's holds none. Once `sealed`, as a rotation's
/// is from the start, it stays only while a field holds a row of it
/// (docs/spec/sync/reclaim.yaml, Sealed). Its record `counter` keeps the frame its commit took,
/// `(draw, from + counter + 1)`, whatever draw the store frames under now
/// (docs/spec/sync/peers.yaml, Stamp).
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

    /// The writer the queued record committed at `commit_seq` was written under.
    pub(crate) fn writer_of(&self, commit_seq: i64) -> [u8; 16] {
        self.retired_of(commit_seq)
            .map_or(self.id, |retired| retired.id)
    }

    /// The retired writer the queued record committed at `commit_seq` is, none for the current
    /// writer's.
    pub(crate) fn retired_of(&self, commit_seq: i64) -> Option<&Retired> {
        self.retired
            .iter()
            .find(|retired| commit_seq <= retired.through)
    }

    /// The writer whose frames went under `draw`, the current one's while it is `current`: each
    /// fresh writer frames under a draw past its predecessor's (docs/spec/sync/peers.yaml, Stamp).
    pub(crate) fn drew(&self, draw: u64, current: u64) -> [u8; 16] {
        if draw == current {
            return self.id;
        }
        self.retired
            .iter()
            .rev()
            .find(|retired| retired.draw == draw)
            .map_or(self.id, |retired| retired.id)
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

    /// The identities after `after` with their replicas, in identity order, until they reach
    /// `bytes` (at least one).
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
