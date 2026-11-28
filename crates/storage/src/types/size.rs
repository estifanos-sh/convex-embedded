use value::{Limits, Object};

/// A stored document's size and nesting as Convex bounds them (convex-backend
/// `crates/common/src/document.rs` `MAX_USER_SIZE` and `MAX_DOCUMENT_NESTING`), the bounds
/// `packages/embedded/src/lib/size.ts` and `client/value.ts` measure in TypeScript.
pub struct DocumentSize;

impl DocumentSize {
    /// What `_creationTime` adds to a document (`"_creationTime"`, its terminator and a float).
    pub const CREATION_BYTES: usize = 14 + 9;

    /// The size of a stored document holding `fields`, with `_creationTime` and an `_id` of a
    /// hosted id `id` characters long.
    #[must_use]
    pub fn fields(fields: &Object, id: usize) -> usize {
        Self::sized(fields.size(), id)
    }

    /// [`Self::fields`] of a document whose fields measure `fields` bytes.
    #[must_use]
    pub const fn sized(fields: usize, id: usize) -> usize {
        fields + Self::CREATION_BYTES + Self::id(id)
    }

    /// What an `_id` of a hosted id `length` characters long adds to a document (`"_id"`, its
    /// terminator, and the string's marker, text and terminator).
    #[must_use]
    pub const fn id(length: usize) -> usize {
        4 + 2 + length
    }

    /// Convex's refusal of a document nested `nesting` levels deep, or `None` when within.
    #[must_use]
    pub fn nested(nesting: usize) -> Option<String> {
        (nesting > Limits::DOCUMENT_NESTING).then(|| Self::overnested(nesting))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn overnested(nesting: usize) -> String {
        format!(
            "Document is too nested (nested {nesting} levels deep > maximum nesting {})",
            Limits::DOCUMENT_NESTING
        )
    }
}
