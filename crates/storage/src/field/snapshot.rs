//! A revision's snapshot, judged against the history its field holds before a restore reinstates
//! it. A snapshot is carried by whoever created the revision, so its bytes prove nothing alone.

use rustc_hash::{FxHashMap, FxHashSet};

use merge::{decode_group, protocol::Group, Refusal};

use crate::error::StorageError;

/// The groups a snapshot carries, each with its frame.
pub(crate) struct Snapshot<'a> {
    groups: Vec<(Group, &'a [u8])>,
}

impl<'a> Snapshot<'a> {
    /// A snapshot's groups, or the codec's refusal of its bytes. Empty bytes hold no group.
    pub(crate) fn decode(bytes: &'a [u8]) -> Result<Self, StorageError> {
        let refused = |error: merge::WireError| StorageError::Inadmissible(error.refusal());
        if bytes.is_empty() {
            return Ok(Self { groups: Vec::new() });
        }
        let groups = merge::Update::decode(bytes)
            .map_err(refused)?
            .frames()
            .into_iter()
            .map(|frame| Ok((decode_group(frame).map_err(refused)?, frame)))
            .collect::<Result<_, StorageError>>()?;
        Ok(Self { groups })
    }

    /// The one epoch every group names, or none for an empty snapshot; groups of two epochs are
    /// `foreignEpoch`.
    pub(crate) fn epoch(&self) -> Result<Option<i64>, StorageError> {
        let Some((first, _)) = self.groups.first() else {
            return Ok(None);
        };
        if self
            .groups
            .iter()
            .any(|(group, _)| group.epoch != first.epoch)
        {
            return Err(StorageError::Inadmissible(Refusal::ForeignEpoch));
        }
        first.epoch.parse().map(Some).map_err(|_| {
            StorageError::Unsatisfiable("merge restore snapshot epoch is invalid".to_owned())
        })
    }

    /// Whether this snapshot is a consistent cut of `held`, the frames its field holds at the
    /// snapshot's epoch by group id: a group the field never held is `unadmitted`, a held identity
    /// with other bytes `duplicateIdentity`, and a group whose context names one the snapshot
    /// lacks `unknownDependency`.
    pub(crate) fn certify(&self, held: &FxHashMap<String, Vec<u8>>) -> Result<(), StorageError> {
        for (group, frame) in &self.groups {
            match held.get(&group.id) {
                None => return Err(StorageError::Inadmissible(Refusal::Unadmitted)),
                Some(bytes)
                    if bytes.as_slice() != *frame
                        && merge::canonical_bytes(bytes).ok()
                            != merge::canonical_bytes(frame).ok() =>
                {
                    return Err(StorageError::Inadmissible(Refusal::DuplicateIdentity))
                }
                Some(_) => {}
            }
        }
        let carried: FxHashSet<&str> = self
            .groups
            .iter()
            .map(|(group, _)| group.id.as_str())
            .collect();
        // Each group's witness names its base and the actors past it; the base's own context is
        // the snapshot's by the same check of the base, so naming only carried groups is closure.
        let closed = self.groups.iter().all(|(group, _)| {
            group
                .witness
                .base_group()
                .into_iter()
                .chain(
                    group
                        .witness
                        .changes
                        .iter()
                        .map(|change| (change.actor, change.counter)),
                )
                .all(|(actor, counter)| {
                    let named = format!("{}:{counter}", merge::bytes::hex(&actor));
                    carried.contains(named.as_str())
                })
        });
        if closed {
            Ok(())
        } else {
            Err(StorageError::Inadmissible(Refusal::UnknownDependency))
        }
    }
}
