mod author;
mod cache;
pub(crate) mod canonical;
pub mod commands;
#[cfg(feature = "testkit")]
pub(crate) mod corpus;
mod cursor;
#[cfg(feature = "testkit")]
mod fields;
mod hydrate;
mod limits;
mod materialized;
mod member;
mod project;
mod read;
mod row;
#[cfg(feature = "testkit")]
mod spelling;
mod state;
#[cfg(feature = "testkit")]
pub mod testkit;
mod text_pages;
pub(crate) use text_pages::{changes, Located, PageStore, TextRoot};

#[cfg(feature = "testkit")]
pub(crate) use author::group_token;
pub(crate) use author::identity_token;
pub(crate) use author::MergeFieldDraft;
pub use author::{MergeAuthorPlan, MergeFieldAuthorRequest, MergeToken};
#[cfg(feature = "testkit")]
pub(crate) use spelling::receipt;
#[cfg(feature = "testkit")]
pub use spelling::{plan, MergeAuthorExecution};
pub(crate) use state::MergeField;
pub use state::SEED_ACTOR_ID;
pub(crate) use state::{actor_id_bytes, SEED_ACTOR};

pub(crate) use cache::{HydratedFieldCache, HydratedFieldKey};
pub(crate) use cursor::ScopedCursor;

pub(crate) use hydrate::{apply_repository_intent, hydrate_field, merge_doc_value};

pub(crate) use limits::Bounds;
pub(crate) use member::MemberSchema;
#[cfg(feature = "testkit")]
pub use project::InertReason;
pub(crate) use read::MergeMaterializedReader;
#[cfg(feature = "testkit")]
pub use read::MergeReadInertEntry;
pub use read::{
    MergeObjectEntry, MergeRead, MergeReadAnswer, MergeReadMapEntry, MergeReadMethod,
    MergeReadPage, MergeReadPagination, MergeReadScalarId, MergeReadSequenceEntry,
    MergeReadTextScalar, MergeReadTreeEntry, MergeValue,
};

pub(crate) use row::{
    archive_rev_id, projection_to_state, refused_rev_id, rev_doc_read, rev_snapshot,
};
