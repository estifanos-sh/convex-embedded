//! A merge field and its paged text projection as the crate's own tests drive them: thin views
//! over the device types, compiled only under the `testkit` feature.

use merge::hash::HashMap;
use std::sync::Arc;

use merge::checkpoint::CausalScope;
use merge::engine::MaterializedTextScalar;
use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionContainer, PositionKind,
    PositionTokenValue, TokenRefusal,
};
use merge::{AuthoredOperation, Engine};
use serde_json::Value as JsonValue;

pub use super::text_pages::PageStore;
use super::text_pages::{encode, runs, Located, MOST};
use crate::error::StorageError;
use crate::types::MergeFieldKind;

pub type PageDigest = [u8; 32];

/// The most chunk entries one interior page holds.
pub const INTERIOR_ENTRIES: usize = MOST;

/// The largest page a materialized read answers.
pub const MAX_PAGE_BYTES: usize = super::read::MAX_PAGE_BYTES;

/// A device merge field.
#[derive(Default)]
pub struct MergeField(super::MergeField);

impl MergeField {
    #[must_use]
    pub fn fork(&self) -> Self {
        Self(self.0.fork())
    }

    /// This field scoped to its canonical lineage key.
    #[must_use]
    pub fn scoped(self, lineage: [u8; 32]) -> Self {
        Self(self.0.scoped(lineage))
    }

    #[must_use]
    pub fn groups(&self) -> usize {
        self.0.group_count()
    }

    pub fn holds(&self, frame: &[u8]) -> Result<bool, StorageError> {
        self.0.holds(frame)
    }

    pub fn admit(&mut self, kind: MergeFieldKind, bytes: &[u8]) -> Result<(), StorageError> {
        self.0.admit(kind, bytes)
    }

    /// Judges one frame as an author's own commit judges it: the group's admission on this field.
    pub fn validate(&self, kind: MergeFieldKind, frame: &[u8]) -> Result<(), StorageError> {
        self.0.validate_group(kind, frame)
    }

    pub fn install_image(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.install_image(kind, bytes)
    }

    /// Learn a learned section as `merge::image::Learned` spells it.
    pub fn learn_encoded(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.learn_encoded(kind, bytes)
    }

    /// Everything learned beside the image this field stands on, as a hydration learns it again.
    #[must_use]
    pub fn learned(&self) -> Option<Vec<u8>> {
        self.0.learned()
    }

    /// Admit a pulled state image as a pull does: it installs into an empty field, and rebases one
    /// that holds groups.
    pub fn admit_image(&mut self, kind: MergeFieldKind, image: &[u8]) -> Result<(), StorageError> {
        self.0.admit_image(kind, image)
    }

    /// Admit a field's own stored bytes, as [`Self::checkpoint_bytes`] spells them.
    pub fn admit_checkpoint(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.admit_checkpoint(kind, bytes)
    }

    pub fn admit_hydrated(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.admit_hydrated(kind, bytes)
    }

    pub fn author_source(&self) -> Arc<merge::AuthorHistory> {
        self.0.author_source()
    }

    pub fn author(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        self.0.author(kind, actor, operations)
    }

    pub fn author_reserved(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        counter: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        self.0.author_reserved(kind, actor, counter, operations)
    }

    #[must_use]
    pub fn frontier(&self) -> Vec<u8> {
        self.0.frontier()
    }

    pub fn checkpoint_bytes(&self) -> Result<Vec<u8>, StorageError> {
        self.0.checkpoint_bytes()
    }

    pub fn materialize(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        self.0.materialize(kind)
    }

    pub fn with_materialized_engine<T>(
        &self,
        kind: MergeFieldKind,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.0.with_materialized_engine(kind, read)
    }

    pub fn value_json(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        self.0.value_json(kind)
    }
}

/// The root of a text's paged projection.
pub struct TextRoot(super::TextRoot);

impl TextRoot {
    /// Pages for a text of `chunks` (label, visible count) in order, whose scalars from a rank
    /// `scalars` answers, written to `pages`.
    pub fn build(
        chunks: &[(u128, usize)],
        scalars: impl Fn(usize, usize) -> Vec<MaterializedTextScalar>,
        pages: &mut HashMap<PageDigest, Vec<u8>>,
    ) -> Result<Self, StorageError> {
        super::TextRoot::build(chunks, scalars, pages, &mut Located::default()).map(Self)
    }

    #[must_use]
    pub fn length(&self) -> usize {
        self.0.length()
    }

    #[must_use]
    pub fn interiors(&self) -> usize {
        self.0.interior_count()
    }

    pub fn scalars<'a>(
        &'a self,
        store: &'a dyn PageStore,
        start: usize,
    ) -> impl Iterator<Item = Result<MaterializedTextScalar, StorageError>> + 'a {
        self.0.scalars(store, start)
    }
}

/// How many runs a leaf of `scalars` holds.
pub fn page_runs(scalars: &[MaterializedTextScalar]) -> Result<usize, StorageError> {
    runs(scalars).map(|runs| runs.len())
}

/// `scalars` in the leaf page encoding.
pub fn page_bytes(scalars: &[MaterializedTextScalar]) -> Result<Vec<u8>, StorageError> {
    Ok(encode(&runs(scalars)?))
}

impl crate::MergeToken {
    /// The identity of `kind` this token names at `scope`, or the refusal it draws.
    pub fn identity_at(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, TokenRefusal> {
        self.identity(scope, kind)
    }

    /// The group this token names at `scope`, or the refusal it draws.
    pub fn group_at(&self, scope: CausalScope) -> Result<GroupTokenValue, TokenRefusal> {
        self.group(scope)
    }

    /// The position this token names in `container` at `scope`, or the refusal it draws.
    pub fn position_at(
        &self,
        scope: CausalScope,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<PositionTokenValue, TokenRefusal> {
        self.position(scope, container, kind)
    }
}
