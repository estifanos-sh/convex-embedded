//! docs/spec/storage/ids.md

use std::ops::Deref;

use crate::StorageError;

#[derive(Clone, Copy)]
pub(crate) struct LocalDocumentId<'a>(&'a str);

impl Deref for LocalDocumentId<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> LocalDocumentId<'a> {
    pub(crate) fn decode(table: &str, document_id: &'a str) -> Option<Self> {
        value::Minted::decode(document_id)
            .is_some_and(|id| id.table == table)
            .then_some(Self(document_id))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Ident<'a>(&'a str);

impl Deref for Ident<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Ident<'a> {
    pub(crate) fn decode(name: &'a str) -> Result<Self, StorageError> {
        let bytes = name.as_bytes();
        let valid = bytes.first().is_some_and(|first| !first.is_ascii_digit())
            && bytes.len() <= 64
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        valid
            .then_some(Self(name))
            .ok_or_else(|| StorageError::InvalidIdent(name.to_owned()))
    }
}
