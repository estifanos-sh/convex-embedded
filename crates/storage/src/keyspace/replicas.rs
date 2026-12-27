//! docs/spec/storage/layout.md, Replicas

use super::Keys;
use super::codec::{Record, space};
use super::names::Kind;
use super::table::Table;
use super::writes::Partition;
use crate::error::StorageError;
use crate::types::Replica;

space!(Replicas = Table::Replicas, Partition => ReplicaRecord);

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Fresh, Sealed
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplicaRecord {
    pub(crate) id: [u8; 16],
    pub(crate) root: [u8; 16],
    pub(crate) marker: bool,
    /// docs/spec/fields/ids.yaml, Owner
    pub(crate) key: Option<[u8; 32]>,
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
    /// docs/spec/fields/ids.yaml, Owner
    pub(crate) key: Option<[u8; 32]>,
}

const KEY: usize = 33;
const HEAD: usize = 33 + KEY;
const RETIRED: usize = 41 + KEY;

fn key_write(out: &mut Vec<u8>, key: Option<&[u8; 32]>) {
    out.push(u8::from(key.is_some()));
    out.extend_from_slice(key.unwrap_or(&[0; 32]));
}

fn key_read([tag, key @ ..]: [u8; KEY]) -> Option<[u8; 32]> {
    (tag == 1).then_some(key)
}

fn take<const N: usize>(
    bytes: &mut &[u8],
    short: &dyn Fn() -> StorageError,
) -> Result<[u8; N], StorageError> {
    let (head, rest) = bytes.split_first_chunk().ok_or_else(short)?;
    *bytes = rest;
    Ok(*head)
}

impl Retired {
    pub(crate) const fn replica(&self) -> Replica {
        Replica {
            id: self.id,
            key: self.key,
        }
    }

    fn decode(mut bytes: &[u8]) -> Result<Self, StorageError> {
        let rest = &mut bytes;
        let short = || ReplicaRecord::refused("names a retired writer of invalid width");
        Ok(Self {
            id: take(rest, &short)?,
            through: i64::from_be_bytes(take(rest, &short)?),
            sealed: take(rest, &short)? == [1],
            draw: u64::from_be_bytes(take(rest, &short)?),
            from: u64::from_be_bytes(take(rest, &short)?),
            key: key_read(take(rest, &short)?),
        })
    }
}

impl ReplicaRecord {
    pub(crate) const fn new(id: [u8; 16], root: [u8; 16]) -> Self {
        Self {
            id,
            root,
            marker: false,
            key: None,
            retired: Vec::new(),
        }
    }

    pub(crate) const fn replica(&self) -> Replica {
        Replica {
            id: self.id,
            key: self.key,
        }
    }

    pub(crate) fn writer_of(&self, commit_seq: i64) -> Replica {
        self.retired
            .iter()
            .find(|retired| commit_seq <= retired.through)
            .map_or_else(|| self.replica(), Retired::replica)
    }

    /// docs/spec/sync/reclaim.yaml, Sealed; docs/spec/sync/peers.yaml, Stamp
    pub(crate) fn retire(
        &mut self,
        writer: Replica,
        through: i64,
        sealed: bool,
        fields: &crate::fields::Replica,
    ) {
        self.retired.push(Retired {
            id: writer.id,
            through,
            sealed,
            draw: fields.draw,
            from: fields.base - fields.drawn,
            key: writer.key,
        });
    }

    /// docs/spec/sync/reclaim.yaml, Fresh, Rotate
    pub(crate) fn succeed(
        &mut self,
        next: Replica,
        through: i64,
        sealed: bool,
        fields: &crate::fields::Replica,
    ) {
        self.retire(self.replica(), through, sealed, fields);
        self.id = next.id;
        self.key = next.key;
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(what: &str) -> StorageError {
        StorageError::corrupt("replica record", what.to_owned())
    }
}

impl Record for ReplicaRecord {
    fn encode(&self, out: &mut Vec<u8>) {
        out.reserve(HEAD + RETIRED * self.retired.len());
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.root);
        out.push(u8::from(self.marker));
        key_write(out, self.key.as_ref());
        for retired in &self.retired {
            out.extend_from_slice(&retired.id);
            out.extend_from_slice(&retired.through.to_be_bytes());
            out.push(u8::from(retired.sealed));
            out.extend_from_slice(&retired.draw.to_be_bytes());
            out.extend_from_slice(&retired.from.to_be_bytes());
            key_write(out, retired.key.as_ref());
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let width = || Self::refused(&format!("has invalid width {}", bytes.len()));
        let mut rest = bytes;
        let id = take(&mut rest, &width)?;
        let root = take(&mut rest, &width)?;
        let marker = take(&mut rest, &width)? == [1];
        let key = key_read(take(&mut rest, &width)?);
        if id == [0; 16] || root == [0; 16] {
            return Err(Self::refused("is all zero"));
        }
        let record = Self {
            id,
            root,
            marker,
            key,
            retired: rest
                .as_chunks::<RETIRED>()
                .0
                .iter()
                .map(|entry| Retired::decode(entry))
                .collect::<Result<_, _>>()?,
        };
        let mut spelled = Vec::new();
        record.encode(&mut spelled);
        if spelled != bytes {
            return Err(Self::refused("is not spelled as it is written"));
        }
        Ok(record)
    }
}

impl Keys<'_> {
    pub(crate) fn replica_read(
        &mut self,
        identity: &str,
    ) -> Result<Option<ReplicaRecord>, StorageError> {
        let partition = self.ordinal(Kind::Identity, identity)?;
        self.get::<Replicas>(&partition)
    }

    pub(crate) fn replica_write(
        &mut self,
        identity: &str,
        replica: &ReplicaRecord,
    ) -> Result<(), StorageError> {
        let partition = self.ordinal(Kind::Identity, identity)?;
        self.put::<Replicas>(&partition, replica);
        Ok(())
    }

    pub(crate) fn replicas_after(
        &mut self,
        after: &str,
        bytes: usize,
    ) -> Result<Vec<(String, ReplicaRecord)>, StorageError> {
        let prefix = self.table(Table::Replicas);
        let after = self.scoped(Table::Replicas, after)?.into_bytes();
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            prefix,
            Some(&after),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let identity = self.identity_of(&mut fields)?;
                held = held.saturating_add(identity.len() + value.len());
                out.push((identity, ReplicaRecord::decode(value)?));
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }
}
