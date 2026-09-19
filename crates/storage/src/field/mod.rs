mod author;
mod cache;
mod change;
mod cursor;
mod hydrate;
mod project;
mod read;
mod refusal;
mod row;
mod state;

pub(crate) use author::{decode_group_token, group_token, operation_token};
pub use author::{
    MergeAuthorExecution, MergeAuthorPlan, MergeAuthorValue, MergeCreatedContainer, MergeEncodedGroup,
    MergeFieldAuthorRequest, MergeFieldDraft, MergePositionWrite, MergeScalarSelector,
    MergeSequenceInsertion, MergeTextInsertion, MergeToken, MergeTreeInsertion, MergeVisibilityGroup,
};
pub use merge::protocol::{
    ContainerKind as MergeContainerKind, MarkBoundaryAffinity as MergeMarkBoundaryAffinity,
    TextMarkAffinity as MergeTextMarkAffinity,
};
pub use merge::token::{
    PositionAffinity as MergePositionAffinity, PositionKind as MergePositionKind,
};
pub(crate) use state::{actor_id_bytes, SEED_ACTOR};
pub use state::{MergeField, SEED_ACTOR_ID};

pub(crate) use cache::{HydratedFieldCache, HydratedFieldKey};
pub use change::{
    MergeChangeAddress, MergeChangeData, MergeChangeItem, MergeChangeKind, MergeChangeMapEntry,
    MergeChangeOrigin, MergeChangePage, MergeChangeScalar, MergeChangeSequenceEntry, MergeChangeTextRun,
    MergeChangeTreeEntry, MergeChangeValueEntry, MergeTokenizedChangePage,
};
pub(crate) use change::{
    MergeChangeVersion, CHANGE_PAGE_ITEM_LIMIT, CHANGE_RETAINED_BYTE_LIMIT,
    CHANGE_RETAINED_VERSION_LIMIT, CHANGE_VERSION_BYTE_LIMIT,
};
pub(crate) use cursor::ScopedCursor;

pub(crate) use hydrate::{
    apply_repository_intent, merge_doc_value, hydrate_field, update_actor, update_change_origin,
    update_frames,
};

pub(crate) use project::{drop_json_iteratively, encode_json_iteratively, json_equal_iteratively};
pub(crate) use read::MergeMaterializedReader;
pub use read::{
    MergeMaterializedReadRequest, MergeMaterializedReadResult, MergeReadObjectEntry, MergeReadValue,
};
pub use refusal::{
    MergeGroupRejectionCode, MergeRecoveryCause, MergeRefusal, MergeRefusalPage, MergeRejection,
};
pub(crate) use refusal::{REFUSAL_CAUSE_MESSAGE_MAX_SCALARS, REFUSAL_PAGE_MAX_ITEMS};
pub(crate) use row::{archive_rev_id, extract_cols, projection_to_state, rev_doc_read};
