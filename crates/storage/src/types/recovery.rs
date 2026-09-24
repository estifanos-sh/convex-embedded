use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::doc::MergeFieldKind;
use super::mutation::MergeEffectStatus;
use crate::field::MergeField;
use crate::StorageError;

/// How many groups of each settlement a field holds at its epoch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupCounts {
    pub pending: u64,
    pub accepted: u64,
    pub applied: u64,
    pub rejected: u64,
}

/// What a field needs before its history can be retained or repaired: the first that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldDisposition {
    /// A manifest disclosed without its history; nothing here can be exported.
    Unheld,
    /// It holds groups the deployment refused; they stay until a terminal policy removes them.
    Rejected,
    /// It holds groups the deployment has not yet applied.
    Pending,
    /// Every group it holds is applied.
    Settled,
}

impl FieldDisposition {
    fn of(held: bool, groups: GroupCounts) -> Self {
        if !held {
            Self::Unheld
        } else if groups.rejected > 0 {
            Self::Rejected
        } else if groups.pending > 0 || groups.accepted > 0 {
            Self::Pending
        } else {
            Self::Settled
        }
    }
}

/// One merge field as the recovery inventory reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldInventory {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub version: i64,
    pub held: bool,
    pub groups: GroupCounts,
    /// Operations the field holds but cannot render.
    pub inert: u64,
    pub disposition: FieldDisposition,
}

impl FieldInventory {
    pub(crate) fn new(
        manifest: &super::MergeFieldManifest,
        groups: GroupCounts,
        inert: u64,
    ) -> Self {
        Self {
            table: manifest.table.clone(),
            row_id: manifest.row_id.clone(),
            field: manifest.field.clone(),
            kind: manifest.kind,
            epoch: manifest.epoch,
            version: manifest.version,
            held: manifest.held,
            groups,
            inert,
            disposition: FieldDisposition::of(manifest.held, groups),
        }
    }
}

/// Resumption position for [`InventoryPage`]: the last field a page reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryCursor {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

/// One bounded page of the recovery inventory, in table, row, field order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryPage {
    pub entries: Vec<FieldInventory>,
    pub cursor: Option<InventoryCursor>,
    pub is_done: bool,
}

/// One group a cut carries, verbatim as the repository holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutGroup {
    pub effect_id: String,
    pub status: String,
    pub append_cursor: Option<String>,
    pub hash: String,
    #[serde(with = "hex_bytes")]
    pub payload: Vec<u8>,
}

/// The stored checkpoint a cut's tail stands on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutCheckpoint {
    pub hash: String,
    pub through_cursor: Option<String>,
    #[serde(with = "hex_bytes")]
    pub bytes: Vec<u8>,
}

/// An immutable, self-describing snapshot of one field's canonical history at one read.
///
/// `state` is the checkpoint the stored checkpoint and the acknowledged `tail` fold to; `drafts`
/// are the groups beside that history — pending and rejected — carried for inspection and never
/// restored. `digest` covers every other member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldCut {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub version: i64,
    pub accepted_cursor: Option<String>,
    /// The accepted frontier: the clock the canonical history reaches.
    #[serde(with = "hex_bytes")]
    pub clock: Vec<u8>,
    pub checkpoint: Option<CutCheckpoint>,
    pub tail: Vec<CutGroup>,
    pub drafts: Vec<CutGroup>,
    #[serde(with = "hex_bytes")]
    pub state: Vec<u8>,
    pub digest: String,
}

impl FieldCut {
    /// The digest over every member but itself, in its canonical JSON.
    fn digested(&self) -> Result<String, StorageError> {
        let mut body = serde_json::to_value(self).map_err(cut_error)?;
        if let Some(object) = body.as_object_mut() {
            object.remove("digest");
        }
        let bytes = serde_json::to_vec(&body).map_err(cut_error)?;
        Ok(merge::bytes::hex(&Sha256::digest(bytes)))
    }

    pub(crate) fn seal(mut self) -> Result<Self, StorageError> {
        self.digest = self.digested()?;
        Ok(self)
    }

    /// The history a cut carries folded into its canonical state: its checkpoint, then its tail.
    pub(crate) fn fold(
        kind: MergeFieldKind,
        checkpoint: Option<&CutCheckpoint>,
        tail: &[CutGroup],
    ) -> Result<Vec<u8>, StorageError> {
        let mut field = MergeField::default();
        if let Some(checkpoint) = checkpoint {
            field.admit_checkpoint(kind, &checkpoint.bytes)?;
        }
        for group in tail {
            field.admit_hydrated(kind, &group.payload)?;
        }
        Ok(field.checkpoint_bytes())
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// A cut whose digest, hashes, statuses, group epochs, and state all agree with the history
    /// it carries; any other bytes refuse.
    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let cut: Self = serde_json::from_slice(bytes).map_err(cut_error)?;
        if cut.digested()? != cut.digest {
            return Err(refused("digest does not cover its contents"));
        }
        if cut.epoch < 0 || cut.version < 1 {
            return Err(refused("epoch or version is out of range"));
        }
        let epoch = cut.epoch.to_string();
        let canonical = |group: &CutGroup| {
            matches!(
                MergeEffectStatus::decode(&group.status),
                Some(MergeEffectStatus::Applied | MergeEffectStatus::Accepted)
            )
        };
        let draft = |group: &CutGroup| {
            matches!(
                MergeEffectStatus::decode(&group.status),
                Some(MergeEffectStatus::Pending | MergeEffectStatus::Rejected)
            )
        };
        if !cut.tail.iter().all(canonical) || !cut.drafts.iter().all(draft) {
            return Err(refused("a group sits on the wrong side of its settlement"));
        }
        let frames = cut
            .checkpoint
            .iter()
            .map(|checkpoint| {
                if merge::bytes::hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
                    return Err(refused("checkpoint hash does not match its bytes"));
                }
                merge::checkpoint::Checkpoint::decode(&checkpoint.bytes)
                    .map(|decoded| {
                        decoded
                            .frames()
                            .iter()
                            .map(|frame| frame.to_vec())
                            .collect()
                    })
                    .map_err(|_| refused("checkpoint is not framed"))
            })
            .collect::<Result<Vec<Vec<Vec<u8>>>, StorageError>>()?
            .into_iter()
            .flatten()
            .chain(
                cut.tail
                    .iter()
                    .chain(&cut.drafts)
                    .map(|group| group.payload.clone()),
            );
        for frame in frames {
            let group =
                merge::decode_group(&frame).map_err(|_| refused("a group is not canonical"))?;
            if group.epoch != epoch {
                return Err(refused("a group belongs to another epoch"));
            }
        }
        if !cut
            .tail
            .iter()
            .chain(&cut.drafts)
            .all(|group| merge::bytes::hex(&Sha256::digest(&group.payload)) == group.hash)
        {
            return Err(refused("a group hash does not match its payload"));
        }
        if Self::fold(cut.kind, cut.checkpoint.as_ref(), &cut.tail)? != cut.state {
            return Err(refused("state is not the fold of its history"));
        }
        Ok(cut)
    }

    /// The restore this cut asks for: its canonical state, named by its hash.
    #[must_use]
    pub fn restore(&self) -> super::MergeRestore {
        super::MergeRestore {
            row: super::RowKey {
                table: self.table.clone(),
                document_id: self.row_id.clone(),
            },
            field: self.field.clone(),
            kind: self.kind,
            clear: false,
            hash: Some(merge::bytes::hex(&Sha256::digest(&self.state))),
            bytes: Some(self.state.clone()),
        }
    }
}

fn cut_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("field cut is malformed: {error}"))
}

fn refused(reason: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("field cut refused: {reason}"))
}

mod hex_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&merge::bytes::hex(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.len() % 2 != 0 {
            return Err(serde::de::Error::custom("odd hex length"));
        }
        (0..text.len())
            .step_by(2)
            .map(|at| {
                u8::from_str_radix(text.get(at..at + 2).unwrap_or("zz"), 16)
                    .map_err(serde::de::Error::custom)
            })
            .collect()
    }
}
