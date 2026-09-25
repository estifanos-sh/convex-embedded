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
    /// It holds groups the deployment refused: terminal, retained, never replayed.
    Rejected,
    /// It holds groups authored at an epoch that has since ended: terminal, retained, never
    /// pushed.
    Stranded,
    /// It holds pending groups whose push outlived the deployment's replay window: the next push
    /// sends them as a fresh request.
    Expired,
    /// It holds groups the deployment has not yet applied.
    Pending,
    /// Every group it holds is applied.
    Settled,
}

impl FieldDisposition {
    fn of(held: bool, groups: GroupCounts, stranded: u64, expired: u64) -> Self {
        if !held {
            Self::Unheld
        } else if groups.rejected > 0 {
            Self::Rejected
        } else if stranded > 0 {
            Self::Stranded
        } else if expired > 0 {
            Self::Expired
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
    /// Groups held at an epoch other than the field's.
    pub stranded: u64,
    /// Pending groups whose push outlived the replay window.
    pub expired: u64,
    /// Operations the field holds but cannot render.
    pub inert: u64,
    pub disposition: FieldDisposition,
}

impl FieldInventory {
    pub(crate) fn new(
        manifest: &super::MergeFieldManifest,
        groups: GroupCounts,
        stranded: u64,
        expired: u64,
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
            stranded,
            expired,
            inert,
            disposition: FieldDisposition::of(manifest.held, groups, stranded, expired),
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
    pub epoch: i64,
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
    pub accepted_cursor: Option<String>,
    /// The accepted frontier: the clock the canonical history reaches.
    #[serde(with = "hex_bytes")]
    pub clock: Vec<u8>,
    pub checkpoint: Option<CutCheckpoint>,
    pub tail: Vec<CutGroup>,
    pub drafts: Vec<CutGroup>,
    /// Groups held at an epoch that has ended; never restored.
    pub stranded: Vec<CutGroup>,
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
        // A cut is one field's history, so its first group names the lineage every other must.
        let lineage = checkpoint
            .map(|checkpoint| checkpoint.bytes.as_slice())
            .into_iter()
            .chain(tail.iter().map(|group| group.payload.as_slice()))
            .find_map(|bytes| {
                let update = merge::Update::decode(bytes).ok()?;
                merge::decode_group(update.frames().first()?).ok()
            })
            .map_or([0; 32], |group| group.lineage);
        let mut field = MergeField::default().scoped(lineage);
        if let Some(checkpoint) = checkpoint {
            field.admit_checkpoint(kind, &checkpoint.bytes)?;
        }
        for group in tail {
            field.admit(kind, &group.payload)?;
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
        if cut.epoch < 0 {
            return Err(refused("epoch is out of range"));
        }
        if canonical_order(cut.tail.clone())? != cut.tail
            || canonical_order(cut.drafts.clone())? != cut.drafts
        {
            return Err(refused("its history is not in canonical order"));
        }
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
        if cut
            .tail
            .iter()
            .chain(&cut.drafts)
            .any(|group| group.epoch != cut.epoch)
            || cut.stranded.iter().any(|group| group.epoch == cut.epoch)
        {
            return Err(refused("a group belongs to another epoch"));
        }
        if let Some(checkpoint) = &cut.checkpoint {
            if merge::bytes::hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
                return Err(refused("checkpoint hash does not match its bytes"));
            }
            let frames = merge::checkpoint::Checkpoint::decode(&checkpoint.bytes)
                .map_err(|_| refused("checkpoint is not framed"))?;
            for frame in frames.frames() {
                named(frame, cut.epoch)?;
            }
        }
        for group in cut.tail.iter().chain(&cut.drafts).chain(&cut.stranded) {
            if merge::bytes::hex(&Sha256::digest(&group.payload)) != group.hash {
                return Err(refused("a group hash does not match its payload"));
            }
            named(&group.payload, group.epoch)?;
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
            recovery: true,
        }
    }
}

/// Groups in the one order every replica holding them agrees on: by causal height — one past the
/// deepest group its context reaches — then by group id. A group stands above everything its
/// context covers, so the order is topological, and it depends only on the groups themselves.
pub(crate) fn canonical_order(groups: Vec<CutGroup>) -> Result<Vec<CutGroup>, StorageError> {
    let mut keyed = groups
        .into_iter()
        .map(|group| {
            let decoded = merge::decode_group(&group.payload)
                .map_err(|_| refused("a group is not canonical"))?;
            let height = decoded
                .context
                .iter()
                .map(|leaf| leaf.terminal_height)
                .max()
                .map_or(1, |deepest| deepest.saturating_add(1));
            Ok(((height, decoded.id), group))
        })
        .collect::<Result<Vec<_>, StorageError>>()?;
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(keyed.into_iter().map(|(_, group)| group).collect())
}

/// A canonical group that names `epoch`.
fn named(frame: &[u8], epoch: i64) -> Result<(), StorageError> {
    let group = merge::decode_group(frame).map_err(|_| refused("a group is not canonical"))?;
    if group.epoch != epoch.to_string() {
        return Err(refused("a group belongs to another epoch"));
    }
    Ok(())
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
