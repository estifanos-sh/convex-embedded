use super::{EmbeddedStore, StorageError};

pub(crate) mod blob;
pub(crate) mod clock;
pub(crate) mod doc;
pub(crate) mod download;
pub(crate) mod fence;
pub(crate) mod file;
pub(crate) mod id;
pub(crate) mod identity;
pub(crate) mod ledger;
pub(crate) mod maintenance;
pub(crate) mod merge;
pub(crate) mod migration;
pub(crate) mod mutation;
pub(crate) mod origin;
pub(crate) mod probe;
pub(crate) mod remote;
pub(crate) mod replica;
pub(crate) mod result;
pub(crate) mod schedule;
pub(crate) mod upload;
pub(crate) mod wal;

/// One collaborative field, addressed by table, row, and field path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldAt<'a> {
    pub(crate) table: &'a str,
    pub(crate) row_id: &'a str,
    pub(crate) field: &'a str,
}

impl<'a> FieldAt<'a> {
    #[must_use]
    pub const fn new(table: &'a str, row_id: &'a str, field: &'a str) -> Self {
        Self {
            table,
            row_id,
            field,
        }
    }

    /// A merge repository key: every component present.
    pub(crate) fn decode(at: &Self) -> Result<Self, StorageError> {
        if at.table.is_empty() || at.row_id.is_empty() || at.field.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "merge repository key cannot contain an empty component".to_owned(),
            ));
        }
        Ok(*at)
    }
}

/// Every view, reachable from the store; each call takes the operation lock.
macro_rules! receivers {
    ($($name:ident: $module:ident::$view:ident),* $(,)?) => {
        impl EmbeddedStore {
            $(
                #[must_use]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self }
                }
            )*
        }
    };
}

receivers! {
    merge: merge::Merge,
    remote: remote::Remote,
    origin: origin::Origin,
    schedule: schedule::Schedule,
    upload: upload::Upload,
    doc: doc::Doc,
    id: id::Id,
    file: file::File,
    download: download::Download,
    blob: blob::Blob,
    mutation: mutation::Mutation,
    result: result::Results,
    ledger: ledger::Ledger,
    migration: migration::Migration,
    identity: identity::Identity,
    clock: clock::Clock,
    fence: fence::Fence,
    wal: wal::Wal,
    maintenance: maintenance::Maintenance,
    replica: replica::Replica,
    probe: probe::Probe,
}

/// Views over one store, each a borrowing handle with no state of its own.
macro_rules! scoped {
    ($($(#[$attr:meta])* $view:ident),* $(,)?) => {
        $(
            $(#[$attr])*
            pub struct $view<'a> {
                pub(super) store: &'a $crate::store::EmbeddedStore,
            }
        )*
    };
}

/// The views one view composes, reached by name: `store.merge().manifest()`.
macro_rules! subviews {
    ($parent:ident { $($(#[$attr:meta])* $name:ident: $view:ident),* $(,)? }) => {
        impl<'a> $parent<'a> {
            $(
                $(#[$attr])*
                #[must_use]
                pub fn $name(&self) -> $view<'a> {
                    $view { store: self.store }
                }
            )*
        }
    };
}

pub(super) use {scoped, subviews};
