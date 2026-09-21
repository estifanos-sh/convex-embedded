use merge::change::{
    ChangeActors, ChangeItem, ChangeOrigin, OrdinaryKindTag, RecoveryTag, RefusalRemoveTag,
    RestoreTag, VisibilityKindTag,
};
use merge::protocol::ContainerKind;
use serde::Serialize;

use crate::error::StorageError;
use crate::field::{MergeField, MergeReadValue, MergeToken};
use crate::types::MergeFieldKind;

pub(crate) const CHANGE_VERSION_ITEM_LIMIT: usize = 256;
pub(crate) const CHANGE_VERSION_BYTE_LIMIT: usize = 262_144;
pub(crate) const CHANGE_PAGE_ITEM_LIMIT: usize = 64;
pub(crate) const CHANGE_RETAINED_VERSION_LIMIT: usize = 1_024;
pub(crate) const CHANGE_RETAINED_BYTE_LIMIT: usize = 8_388_608;

#[derive(Clone, Debug)]
pub struct MergeChangePage {
    pub page: Vec<ChangeItem>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeItem {
    #[serde(rename = "type")]
    pub kind: MergeChangeKind,
    pub version: String,
    pub is_last: bool,
    pub origin: MergeChangeOrigin,
    pub container: MergeChangeAddress,
    pub owners: Vec<MergeChangeAddress>,
    #[serde(flatten)]
    pub data: MergeChangeData,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub enum MergeChangeKind {
    #[serde(rename = "reset")]
    Reset,
    #[serde(rename = "register")]
    Register,
    #[serde(rename = "count")]
    Count,
    #[serde(rename = "set")]
    Set,
    #[serde(rename = "map")]
    Map,
    #[serde(rename = "sequence")]
    Sequence,
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "textMark")]
    TextMark,
    #[serde(rename = "tree")]
    Tree,
    #[serde(rename = "container")]
    Container,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MergeChangeOrigin {
    #[serde(rename = "authoring")]
    Authoring {
        group_kind: OrdinaryKindTag,
        group_id: MergeToken,
    },
    #[serde(rename = "import")]
    Import {
        group_kind: OrdinaryKindTag,
        group_id: MergeToken,
    },
    #[serde(rename = "authoring")]
    AuthoringVisibility {
        group_kind: VisibilityKindTag,
        group_id: MergeToken,
        target_group_id: MergeToken,
        visible: bool,
    },
    #[serde(rename = "import")]
    ImportVisibility {
        group_kind: VisibilityKindTag,
        group_id: MergeToken,
        target_group_id: MergeToken,
        visible: bool,
    },
    #[serde(rename = "recovery")]
    Recovery {
        tag: RecoveryTag,
        group_id: MergeToken,
        action: RefusalRemoveTag,
    },
    #[serde(rename = "restore")]
    Restore {
        tag: RestoreTag,
        previous_epoch: String,
        epoch: String,
    },
    #[serde(rename = "baseline")]
    Baseline { tag: merge::change::BaselineTag },
}

#[derive(Clone, Debug, Serialize)]
pub struct MergeChangeAddress {
    pub kind: ContainerKind,
    #[serde(rename = "ref")]
    pub reference: Option<MergeChangeReference>,
}

/// A dynamic container as a reader addresses it: the same `{ id, kind }` a read hands out.
#[derive(Clone, Debug, Serialize)]
pub struct MergeChangeReference {
    pub id: MergeToken,
    pub kind: ContainerKind,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum MergeChangeData {
    Empty {},
    Register {
        value: Option<MergeChangeValueEntry>,
    },
    Count {
        value: String,
    },
    Set {
        value: MergeReadValue,
        present: bool,
    },
    Map {
        key: String,
        value: Option<MergeChangeMapEntry>,
    },
    Sequence {
        left: Option<MergeToken>,
        right: Option<MergeToken>,
        removed: Vec<MergeToken>,
        values: Vec<MergeChangeSequenceEntry>,
    },
    Text {
        left: Option<MergeChangeScalar>,
        right: Option<MergeChangeScalar>,
        removed: Vec<MergeChangeScalar>,
        values: Vec<MergeChangeTextRun>,
    },
    TextMark {
        key: String,
        scalar_ids: Vec<MergeChangeScalar>,
        value: Option<MergeChangeValueEntry>,
    },
    Tree {
        node_id: MergeToken,
        previous: Option<MergeChangeTreeEntry>,
        value: Option<MergeChangeTreeEntry>,
    },
    Container {
        state: merge::change::ContainerStateTag,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeValueEntry {
    pub operation_id: MergeToken,
    pub value: MergeReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeMapEntry {
    pub key: String,
    pub operation_id: MergeToken,
    pub value: MergeReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeSequenceEntry {
    pub id: MergeToken,
    pub position_id: MergeToken,
    pub value: MergeReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeScalar {
    pub bytes: Vec<u8>,
    pub key: String,
    pub operation_id: MergeToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeTextRun {
    pub text: String,
    pub scalar_ids: Vec<MergeChangeScalar>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeChangeTreeEntry {
    pub id: MergeToken,
    pub parent_node_id: Option<MergeToken>,
    pub position_id: MergeToken,
    pub value: MergeReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeTokenizedChangePage {
    pub page: Vec<MergeChangeItem>,
    pub is_done: bool,
    pub continue_cursor: String,
}

/// The field before a delivery, as a change is derived against it: what the delivery can read
/// of it, kept when the delivery is known ahead — or the whole engine, when it is not.
pub(crate) enum ChangeBefore {
    Kept(merge::engine::ChangeBaseline),
    Whole(Box<merge::Engine>),
}

pub(crate) fn update_groups(update: &[u8]) -> Result<Vec<merge::protocol::Group>, StorageError> {
    crate::field::update_frames(update)?
        .into_iter()
        .map(|frame| {
            merge::decode_group(frame).map_err(|error| {
                StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(crate) struct MergeChangeVersion {
    pub(crate) epoch: i64,
    pub(crate) version: i64,
    pub(crate) items: Vec<ChangeItem>,
    pub(crate) items_json: Vec<u8>,
    pub(crate) encoded_item_bytes: usize,
}

impl MergeChangeVersion {
    pub(crate) fn deferred(epoch: i64, version: i64) -> Result<Self, StorageError> {
        if epoch < 0 || version <= 0 {
            return Err(StorageError::Unsatisfiable(
                "merge change version has an invalid epoch or version".to_owned(),
            ));
        }
        Ok(Self {
            epoch,
            version,
            items: Vec::new(),
            items_json: Vec::new(),
            encoded_item_bytes: 0,
        })
    }

    pub(crate) fn derive(
        before: &MergeField,
        after: &MergeField,
        kind: MergeFieldKind,
        epoch: i64,
        version: i64,
        origin: ChangeOrigin,
    ) -> Result<Self, StorageError> {
        if epoch < 0 || version <= 0 {
            return Err(StorageError::Unsatisfiable(
                "merge change version has an invalid epoch or version".to_owned(),
            ));
        }
        let version_u64 = u64::try_from(version).map_err(|_| {
            StorageError::Unsatisfiable("merge change version exceeds u64".to_owned())
        })?;
        let items = before.with_materialized_engine(kind, |before_engine| {
            after.with_materialized_engine(kind, |after_engine| {
                after_engine
                    .changes()
                    .since(
                        merge::engine::ChangeBefore::Engine(before_engine),
                        origin,
                        version_u64,
                        None,
                    )
                    .map_err(StorageError::Unsatisfiable)
            })
        })?;
        Self::from_items(epoch, version, items)
    }

    fn from_items(
        epoch: i64,
        version: i64,
        items: Vec<merge::change::ChangeItem>,
    ) -> Result<Self, StorageError> {
        let encoded_item_bytes =
            merge::change::measure_change_version(&items, &ChangeActors::new())
                .map_err(StorageError::Unsatisfiable)?;
        if items.len() > CHANGE_VERSION_ITEM_LIMIT || encoded_item_bytes > CHANGE_VERSION_BYTE_LIMIT
        {
            return Err(StorageError::Unsatisfiable(
                "derived merge change version exceeds its canonical bounds".to_owned(),
            ));
        }
        let items_json = serde_json::to_vec(&items).map_err(|error| {
            StorageError::Unsatisfiable(format!("merge change items do not serialize: {error}"))
        })?;
        Ok(Self {
            epoch,
            version,
            items,
            items_json,
            encoded_item_bytes,
        })
    }

    /// The change one delivered update made to `after`, against what was kept of the field before
    /// it. Values are compared only in the containers the update touched; every container's
    /// activity is still compared. An update that changes another group's visibility touches
    /// anything, so it compares everything.
    pub(crate) fn derive_delivery(
        before: &ChangeBefore,
        after: &MergeField,
        update: &[u8],
        kind: MergeFieldKind,
        epoch: i64,
        version: i64,
        origin: ChangeOrigin,
    ) -> Result<Self, StorageError> {
        if epoch < 0 || version <= 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT change version has an invalid epoch or version".to_owned(),
            ));
        }
        let version_u64 = u64::try_from(version).map_err(|_| {
            StorageError::Unsatisfiable("CRDT change version exceeds u64".to_owned())
        })?;
        let groups = update_groups(update)?;
        let touched = (!groups.iter().any(|group| {
            group.operations.iter().any(|operation| {
                matches!(
                    operation,
                    merge::protocol::Operation::GroupVisibilityAssign { .. }
                )
            })
        }))
        .then(|| {
            groups
                .iter()
                .flat_map(merge::engine::touched_containers)
                .collect::<std::collections::BTreeSet<String>>()
        });
        let items = after.with_materialized_engine(kind, |after_engine| {
            let before = match before {
                ChangeBefore::Kept(kept) => merge::engine::ChangeBefore::Kept(kept),
                ChangeBefore::Whole(whole) => merge::engine::ChangeBefore::Engine(whole),
            };
            after_engine
                .changes()
                .since(before, origin, version_u64, touched.as_ref())
                .map_err(StorageError::Unsatisfiable)
        })?;
        Self::from_items(epoch, version, items)
    }

    pub(crate) fn tombstone(
        before: &MergeField,
        kind: MergeFieldKind,
        epoch: i64,
        version: i64,
        origin: ChangeOrigin,
    ) -> Result<Self, StorageError> {
        Self::derive(before, &MergeField::default(), kind, epoch, version, origin)
    }

    pub(crate) fn is_reset(&self) -> bool {
        self.items.len() == 1 && matches!(self.items[0], ChangeItem::Reset(_))
    }
}

#[cfg(test)]
mod tests {
    use merge::change::{
        ChangeOrigin, OrdinaryKindTag, OrdinaryOrigin, OriginSource, RestoreOrigin, RestoreTag,
    };
    use merge::protocol::CanonicalValue;
    use merge::AuthoredOperation;

    use super::*;

    const ACTOR: [u8; 16] = [0xa1, 0x1c, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0a];

    fn ordinary(counter: u64) -> ChangeOrigin {
        ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Authoring,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: format!("{}:{counter}", merge::bytes::hex(&ACTOR)),
        })
    }

    #[test]
    fn version_records_items_and_canonical_byte_count() {
        let before = MergeField::default();
        let mut after = before.fork();
        after
            .author(
                MergeFieldKind::Doc,
                ACTOR,
                0,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "title".to_owned(),
                    value: CanonicalValue::String {
                        value: "hello".to_owned(),
                    },
                }],
            )
            .expect("author");
        let version =
            MergeChangeVersion::derive(&before, &after, MergeFieldKind::Doc, 0, 2, ordinary(0))
                .expect("change version");
        assert_eq!(version.epoch, 0);
        assert_eq!(version.version, 2);
        assert_eq!(version.items.len(), 1);
        assert_eq!(version.items[0].type_name(), "map");
        assert_eq!(
            version.encoded_item_bytes,
            merge::change::measure_change_version(&version.items, &ChangeActors::new())
                .expect("measurement")
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&version.items_json).expect("items JSON")
                [0]["version"],
            "2"
        );
    }

    #[test]
    fn restore_derivation_is_one_reset() {
        let before = MergeField::default();
        let after = MergeField::default();
        let version = MergeChangeVersion::derive(
            &before,
            &after,
            MergeFieldKind::Doc,
            2,
            8,
            ChangeOrigin::Restore(RestoreOrigin {
                tag: RestoreTag::Restore,
                previous_epoch: "1".to_owned(),
                epoch: "2".to_owned(),
            }),
        )
        .expect("restore change");
        assert!(version.is_reset());
    }
}
