//! A merge field and its paged text projection as the crate's own tests drive them: thin views
//! over the device types, compiled only under the `testkit` feature.

use std::sync::Arc;

use merge::checkpoint::CausalScope;
use merge::engine::MaterializedTextScalar;
use merge::token::{
    IdentityKind, IdentityTokenValue, PositionContainer, PositionKind, PositionTokenValue,
    TokenRefusal,
};
use merge::{AuthoredOperation, Engine};
use serde_json::Value as JsonValue;

use super::text_pages::runs;
use crate::error::StorageError;
use crate::types::MergeFieldKind;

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

    /// Every frame the field holds past its image, as one frame checkpoint.
    #[must_use]
    pub fn frames_checkpoint(&self) -> Vec<u8> {
        self.0.frames_checkpoint()
    }

    /// The state image the field stands on, when it stands on one.
    #[must_use]
    pub fn image(&self) -> Option<Vec<u8>> {
        self.0.image().map(<[u8]>::to_vec)
    }

    /// A fresh field reopened from what a store keeps of this one, read as a hydration reads it:
    /// the image it stands on, what it learned beside it, and each frame since.
    pub fn reopened(&self, kind: MergeFieldKind) -> Result<Self, StorageError> {
        let mut field = Self(super::MergeField::default().scoped(self.0.lineage()));
        if let Some(image) = self.0.image() {
            field.0.admit_hydrated(kind, image)?;
        }
        if let Some(learned) = self.0.learned() {
            field.0.learn_encoded(kind, &learned)?;
        }
        // Each frame is its own delivery, in the order it was held, as hydration reads effects:
        // one update naming a frame later in it would be a dependency cycle.
        let frames = self.0.frames_checkpoint();
        let checkpoint = merge::checkpoint::Checkpoint::decode(&frames)
            .map_err(|error| StorageError::Unsatisfiable(format!("CRDT {error}")))?;
        for frame in checkpoint.frames() {
            field.0.admit_hydrated(kind, frame)?;
        }
        Ok(field)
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

/// How many runs a leaf of `scalars` holds.
pub fn page_runs(scalars: &[MaterializedTextScalar]) -> Result<usize, StorageError> {
    runs(scalars).map(|runs| runs.len())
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
