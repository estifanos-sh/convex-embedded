use merge::change::{
    ChangeActors, ChangeItem, ChangeOrigin, OrdinaryKindTag, RecoveryTag, RefusalRemoveTag,
    RestoreTag, VisibilityKindTag,
};
use merge::protocol::ContainerKind;
use serde::Serialize;

use crate::crdt::{CrdtField, CrdtReadValue, CrdtToken};
use crate::error::StorageError;
use crate::types::CrdtFieldKind;

pub(crate) const CHANGE_VERSION_ITEM_LIMIT: usize = 256;
pub(crate) const CHANGE_VERSION_BYTE_LIMIT: usize = 262_144;
pub(crate) const CHANGE_PAGE_ITEM_LIMIT: usize = 64;
pub(crate) const CHANGE_RETAINED_VERSION_LIMIT: usize = 1_024;
pub(crate) const CHANGE_RETAINED_BYTE_LIMIT: usize = 8_388_608;

#[derive(Clone, Debug)]
pub struct CrdtChangePage {
    pub page: Vec<ChangeItem>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeItem {
    #[serde(rename = "type")]
    pub kind: CrdtChangeKind,
    pub version: String,
    pub is_last: bool,
    pub origin: CrdtChangeOrigin,
    pub container: CrdtChangeAddress,
    pub owners: Vec<CrdtChangeAddress>,
    #[serde(flatten)]
    pub data: CrdtChangeData,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub enum CrdtChangeKind {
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
pub enum CrdtChangeOrigin {
    #[serde(rename = "authoring")]
    Authoring {
        group_kind: OrdinaryKindTag,
        group_id: CrdtToken,
    },
    #[serde(rename = "import")]
    Import {
        group_kind: OrdinaryKindTag,
        group_id: CrdtToken,
    },
    #[serde(rename = "authoring")]
    AuthoringVisibility {
        group_kind: VisibilityKindTag,
        group_id: CrdtToken,
        target_group_id: CrdtToken,
        visible: bool,
    },
    #[serde(rename = "import")]
    ImportVisibility {
        group_kind: VisibilityKindTag,
        group_id: CrdtToken,
        target_group_id: CrdtToken,
        visible: bool,
    },
    #[serde(rename = "recovery")]
    Recovery {
        tag: RecoveryTag,
        group_id: CrdtToken,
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
pub struct CrdtChangeAddress {
    pub kind: ContainerKind,
    #[serde(rename = "ref")]
    pub reference: Option<CrdtToken>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum CrdtChangeData {
    Empty {},
    Register {
        value: Option<CrdtChangeValueEntry>,
    },
    Count {
        value: String,
    },
    Set {
        value: CrdtReadValue,
        present: bool,
    },
    Map {
        key: String,
        value: Option<CrdtChangeMapEntry>,
    },
    Sequence {
        left: Option<CrdtToken>,
        right: Option<CrdtToken>,
        removed: Vec<CrdtToken>,
        values: Vec<CrdtChangeSequenceEntry>,
    },
    Text {
        left: Option<CrdtChangeScalar>,
        right: Option<CrdtChangeScalar>,
        removed: Vec<CrdtChangeScalar>,
        values: Vec<CrdtChangeTextRun>,
    },
    TextMark {
        key: String,
        scalar_ids: Vec<CrdtChangeScalar>,
        value: Option<CrdtChangeValueEntry>,
    },
    Tree {
        node_id: CrdtToken,
        previous: Option<CrdtChangeTreeEntry>,
        value: Option<CrdtChangeTreeEntry>,
    },
    Container {
        state: merge::change::ContainerStateTag,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeValueEntry {
    pub operation_id: CrdtToken,
    pub value: CrdtReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeMapEntry {
    pub key: String,
    pub operation_id: CrdtToken,
    pub value: CrdtReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeSequenceEntry {
    pub id: CrdtToken,
    pub position_id: CrdtToken,
    pub value: CrdtReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeScalar {
    pub bytes: Vec<u8>,
    pub key: String,
    pub operation_id: CrdtToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeTextRun {
    pub text: String,
    pub scalar_ids: Vec<CrdtChangeScalar>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtChangeTreeEntry {
    pub id: CrdtToken,
    pub parent_node_id: Option<CrdtToken>,
    pub position_id: CrdtToken,
    pub value: CrdtReadValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtTokenizedChangePage {
    pub page: Vec<CrdtChangeItem>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[derive(Clone, Debug)]
pub(crate) struct CrdtChangeVersion {
    pub(crate) epoch: i64,
    pub(crate) version: i64,
    pub(crate) items: Vec<ChangeItem>,
    pub(crate) items_json: Vec<u8>,
    pub(crate) encoded_item_bytes: usize,
}

impl CrdtChangeVersion {
    pub(crate) fn deferred(epoch: i64, version: i64) -> Result<Self, StorageError> {
        if epoch < 0 || version <= 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT change version has an invalid epoch or version".to_owned(),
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
        before: &CrdtField,
        after: &CrdtField,
        kind: CrdtFieldKind,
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
        let items = before.with_materialized_engine(kind, |before_engine| {
            after.with_materialized_engine(kind, |after_engine| {
                before_engine
                    .derive_change_commit(after_engine, origin, version_u64)
                    .map_err(StorageError::Unsatisfiable)
            })
        })?;
        let encoded_item_bytes =
            merge::change::measure_change_version(&items, &ChangeActors::new())
                .map_err(StorageError::Unsatisfiable)?;
        if items.len() > CHANGE_VERSION_ITEM_LIMIT || encoded_item_bytes > CHANGE_VERSION_BYTE_LIMIT
        {
            return Err(StorageError::Unsatisfiable(
                "derived CRDT change version exceeds its canonical bounds".to_owned(),
            ));
        }
        let items_json = serde_json::to_vec(&items).map_err(|error| {
            StorageError::Unsatisfiable(format!("CRDT change items do not serialize: {error}"))
        })?;
        Ok(Self {
            epoch,
            version,
            items,
            items_json,
            encoded_item_bytes,
        })
    }

    pub(crate) fn tombstone(
        before: &CrdtField,
        kind: CrdtFieldKind,
        epoch: i64,
        version: i64,
        origin: ChangeOrigin,
    ) -> Result<Self, StorageError> {
        Self::derive(before, &CrdtField::default(), kind, epoch, version, origin)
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
        let before = CrdtField::default();
        let mut after = before.fork();
        after
            .author(
                CrdtFieldKind::Doc,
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
            CrdtChangeVersion::derive(&before, &after, CrdtFieldKind::Doc, 0, 2, ordinary(0))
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
        let before = CrdtField::default();
        let after = CrdtField::default();
        let version = CrdtChangeVersion::derive(
            &before,
            &after,
            CrdtFieldKind::Doc,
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
