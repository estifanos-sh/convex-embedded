mod author;
mod cache;
mod change;
mod cursor;
mod field;
mod project;
mod read;
mod refusal;
mod row;
mod state;

pub(crate) use author::{decode_group_token, group_token, operation_token};
pub use author::{
    CrdtAuthorExecution, CrdtAuthorPlan, CrdtAuthorValue, CrdtCreatedContainer, CrdtEncodedGroup,
    CrdtFieldAuthorRequest, CrdtFieldDraft, CrdtPositionWrite, CrdtScalarSelector,
    CrdtSequenceInsertion, CrdtTextInsertion, CrdtToken, CrdtTreeInsertion, CrdtVisibilityGroup,
};
pub use merge::protocol::{
    ContainerKind as CrdtContainerKind, MarkBoundaryAffinity as CrdtMarkBoundaryAffinity,
    TextMarkAffinity as CrdtTextMarkAffinity,
};
pub use merge::token::{
    PositionAffinity as CrdtPositionAffinity, PositionKind as CrdtPositionKind,
};
pub(crate) use state::{actor_id_bytes, SEED_ACTOR};
pub use state::{CrdtField, SEED_ACTOR_ID};

pub(crate) use cache::{HydratedFieldCache, HydratedFieldKey};
pub use change::{
    CrdtChangeAddress, CrdtChangeData, CrdtChangeItem, CrdtChangeKind, CrdtChangeMapEntry,
    CrdtChangeOrigin, CrdtChangePage, CrdtChangeScalar, CrdtChangeSequenceEntry, CrdtChangeTextRun,
    CrdtChangeTreeEntry, CrdtChangeValueEntry, CrdtTokenizedChangePage,
};
pub(crate) use change::{
    CrdtChangeVersion, CHANGE_PAGE_ITEM_LIMIT, CHANGE_RETAINED_BYTE_LIMIT,
    CHANGE_RETAINED_VERSION_LIMIT, CHANGE_VERSION_BYTE_LIMIT,
};
pub(crate) use cursor::ScopedCursor;

pub(crate) use field::{
    apply_repository_intent, crdt_doc_value, hydrate_field, update_actor, update_change_origin,
    update_frames,
};

pub(crate) use project::{drop_json_iteratively, encode_json_iteratively, json_equal_iteratively};
pub(crate) use read::CrdtMaterializedReader;
pub use read::{
    CrdtMaterializedReadRequest, CrdtMaterializedReadResult, CrdtReadObjectEntry, CrdtReadValue,
};
pub use refusal::{
    CrdtGroupRejectionCode, CrdtRecoveryCause, CrdtRefusal, CrdtRefusalPage, CrdtRejection,
};
pub(crate) use refusal::{REFUSAL_CAUSE_MESSAGE_MAX_SCALARS, REFUSAL_PAGE_MAX_ITEMS};
pub(crate) use row::{archive_rev_id, extract_cols, projection_to_state, rev_doc_read};
