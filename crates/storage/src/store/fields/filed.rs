/// docs/spec/storage/layout.md, Documents
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum Stored {
    Maybe,
    Never,
}
