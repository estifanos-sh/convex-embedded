use value::{Limits, Object};

pub struct DocumentSize;

impl DocumentSize {
    pub const CREATION_BYTES: usize = 14 + 9;

    #[must_use]
    pub fn fields(fields: &Object, id: usize) -> usize {
        Self::sized(fields.size(), id)
    }

    #[must_use]
    pub const fn sized(fields: usize, id: usize) -> usize {
        fields + Self::CREATION_BYTES + Self::id(id)
    }

    #[must_use]
    pub const fn id(length: usize) -> usize {
        4 + 2 + length
    }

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
