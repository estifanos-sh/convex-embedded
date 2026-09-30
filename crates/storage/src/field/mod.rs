mod author;
mod cache;
mod change;
#[cfg(feature = "testkit")]
pub(crate) mod corpus;
mod cursor;
mod hydrate;
pub(crate) mod items;
mod limits;
mod materialized;
mod member;
mod project;
mod read;
mod row;
mod snapshot;
mod state;
#[cfg(feature = "testkit")]
pub mod testkit;
mod text_pages;
pub(crate) use text_pages::{changes, Located, PageStore, TextRoot};

pub(crate) use author::{group_token, identity_token};
pub use author::{
    MergeAuthorExecution, MergeAuthorPlan, MergeFieldAuthorRequest, MergeToken,
    MergeVisibilityGroup,
};
pub(crate) use author::{MergeFieldDraft, MergeScalarSelector};
pub(crate) use snapshot::Snapshot;
pub(crate) use state::MergeField;
pub use state::SEED_ACTOR_ID;
pub(crate) use state::{actor_id_bytes, SEED_ACTOR};

pub(crate) use cache::{HydratedFieldCache, HydratedFieldKey};
pub use change::MergeTokenizedChangePage;
pub(crate) use change::{
    MergeChangeAddress, MergeChangeData, MergeChangeItem, MergeChangeKind, MergeChangeMapEntry,
    MergeChangeOrigin, MergeChangePage, MergeChangeReference, MergeChangeScalar,
    MergeChangeScalarRun, MergeChangeSequenceEntry, MergeChangeTextRun, MergeChangeTreeEntry,
    MergeChangeValueEntry, MergeChangeVersion, CHANGE_PAGE_ITEM_LIMIT, CHANGE_RETAINED_BYTE_LIMIT,
    CHANGE_RETAINED_VERSION_LIMIT, CHANGE_VERSION_BYTE_LIMIT,
};
pub(crate) use cursor::ScopedCursor;

pub(crate) use hydrate::{
    apply_repository_intent, hydrate_field, merge_doc_value, update_actor, update_actors,
    update_change_origin, update_frames, update_positions,
};

pub(crate) use limits::Bounds;
pub(crate) use member::MemberSchema;
#[cfg(feature = "testkit")]
pub(crate) use project::project;
pub(crate) use project::{drop_json_iteratively, encode_json_iteratively, json_equal_iteratively};
pub(crate) use read::MergeMaterializedReader;
pub use read::{MergeMaterializedReadRequest, MergeMaterializedReadResult};
pub(crate) use read::{MergeObjectEntry, MergeValue};
pub(crate) use row::{archive_rev_id, extract_cols, projection_to_state, rev_doc_read};
