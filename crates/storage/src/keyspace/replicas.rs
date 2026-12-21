//! docs/spec/storage/layout.md, Replicas

use super::Keys;
use super::table::Table;
use crate::error::StorageError;
use crate::store::views::replica::{Admitted, Replica};

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Fresh, Sealed
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplicaRecord {
    pub(crate) id: [u8; 16],
    pub(crate) root: [u8; 16],
    pub(crate) marker: bool,
    /// docs/spec/fields/ids.yaml, Owner
    pub(crate) key: Option<[u8; 32]>,
    pub(crate) retired: Vec<Retired>,
    /// docs/spec/storage/outbox.md, Named
    pub(crate) named: Vec<Named>,
}

/// docs/spec/storage/outbox.md, Named
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) id: [u8; 16],
    pub(crate) admitted: Admitted,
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
const HEAD: usize = 37 + KEY;
const RETIRED: usize = 41 + KEY;
const NAMED: usize = 17 + KEY;

fn key_write(out: &mut Vec<u8>, key: Option<&[u8; 32]>) {
    out.push(u8::from(key.is_some()));
    out.extend_from_slice(key.unwrap_or(&[0; 32]));
}

fn key_read(bytes: &[u8]) -> Result<Option<[u8; 32]>, StorageError> {
    match (
        bytes.first(),
        <[u8; 32]>::try_from(bytes.get(1..KEY).unwrap_or_default()),
    ) {
        (Some(0), Ok(key)) if key == [0; 32] => Ok(None),
        (Some(1), Ok(key)) => Ok(Some(key)),
        _ => Err(ReplicaRecord::refused("holds an unknown key")),
    }
}

impl Retired {
    pub(crate) const fn replica(&self) -> Replica {
        Replica {
            id: self.id,
            key: self.key,
        }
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
            named: Vec::new(),
        }
    }

    pub(crate) const fn replica(&self) -> Replica {
        Replica {
            id: self.id,
            key: self.key,
        }
    }

    pub(crate) fn writer_of(&self, commit_seq: i64) -> Replica {
        self.retired_of(commit_seq)
            .map_or_else(|| self.replica(), Retired::replica)
    }

    pub(crate) fn retired_of(&self, commit_seq: i64) -> Option<&Retired> {
        self.retired
            .iter()
            .find(|retired| commit_seq <= retired.through)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(HEAD + RETIRED * self.retired.len() + NAMED * self.named.len());
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.root);
        out.push(u8::from(self.marker));
        key_write(&mut out, self.key.as_ref());
        out.extend_from_slice(
            &u32::try_from(self.retired.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for retired in &self.retired {
            out.extend_from_slice(&retired.id);
            out.extend_from_slice(&retired.through.to_be_bytes());
            out.push(u8::from(retired.sealed));
            out.extend_from_slice(&retired.draw.to_be_bytes());
            out.extend_from_slice(&retired.from.to_be_bytes());
            key_write(&mut out, retired.key.as_ref());
        }
        for named in &self.named {
            out.extend_from_slice(&named.id);
            let (admitted, key) = match named.admitted {
                Admitted::Never => (0, None),
                Admitted::Under(key) => (1, key),
            };
            out.push(admitted);
            key_write(&mut out, key.as_ref());
        }
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let (Some(head), Some(rest)) = (bytes.get(..HEAD), bytes.get(HEAD..)) else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        let (Ok(id), Ok(root), Some(&marker), Some(key), Ok(count)) = (
            <[u8; 16]>::try_from(head.get(..16).unwrap_or_default()),
            <[u8; 16]>::try_from(head.get(16..32).unwrap_or_default()),
            head.get(32),
            head.get(33..33 + KEY),
            <[u8; 4]>::try_from(head.get(33 + KEY..).unwrap_or_default()),
        ) else {
            return Err(Self::refused(&format!("has invalid width {}", bytes.len())));
        };
        if id == [0; 16] || root == [0; 16] {
            return Err(Self::refused("is all zero"));
        }
        if marker > 1 {
            return Err(Self::refused("holds an unknown marker"));
        }
        let key = key_read(key)?;
        let (retiring, naming) = usize::try_from(u32::from_be_bytes(count))
            .ok()
            .and_then(|count| count.checked_mul(RETIRED))
            .and_then(|width| rest.split_at_checked(width))
            .ok_or_else(|| Self::refused(&format!("has invalid width {}", bytes.len())))?;
        let ((entries, []), (entered, [])) =
            (retiring.as_chunks::<RETIRED>(), naming.as_chunks::<NAMED>())
        else {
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
                key: key_read(entry.get(41..).unwrap_or_default())?,
            });
        }
        let mut named = Vec::with_capacity(entered.len());
        for entry in entered {
            let (Ok(id), Some(&admitted)) = (
                <[u8; 16]>::try_from(entry.get(..16).unwrap_or_default()),
                entry.get(16),
            ) else {
                return Err(Self::refused("names a replica of invalid width"));
            };
            let key = key_read(entry.get(17..).unwrap_or_default())?;
            let admitted = match (admitted, key) {
                (0, None) => Admitted::Never,
                (1, key) => Admitted::Under(key),
                _ => return Err(Self::refused("names a replica of an unknown admission")),
            };
            named.push(Named { id, admitted });
        }
        Ok(Self {
            id,
            root,
            marker: marker == 1,
            key,
            retired,
            named,
        })
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(what: &str) -> StorageError {
        StorageError::corrupt("replica record", what.to_owned())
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
