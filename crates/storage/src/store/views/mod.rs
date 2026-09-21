use super::{EmbeddedStore, StorageError, Txn};

pub mod blob;
pub mod clock;
pub mod doc;
pub mod fence;
pub mod file;
pub mod id;
pub mod identity;
pub mod ledger;
pub mod merge;
pub mod migration;
pub mod mutation;
pub mod origin;
pub mod probe;
pub mod remote;
pub mod replica;
pub mod result;
pub mod rev;
pub mod schedule;
pub mod upload;
pub mod wal;

/// Where a view runs: on the store, taking the operation lock per call, or inside a transaction
/// that already holds it.
#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    Store(&'a EmbeddedStore),
    Txn(&'a Txn<'a>),
}

impl<'a> Scope<'a> {
    pub(super) fn run<T>(self, run: impl FnOnce(&Txn<'a>) -> T) -> T {
        match self {
            Self::Store(store) => run(&store.lock()),
            Self::Txn(txn) => run(txn),
        }
    }
}

/// One collaborative field, addressed by table, row, and field path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldAt<'a> {
    pub table: &'a str,
    pub row_id: &'a str,
    pub field: &'a str,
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

/// Every view, reachable from the store (locking per call) and from a transaction (already
/// locked) alike.
macro_rules! views {
    ($receiver:ty, $scope:expr, $($name:ident: $module:ident::$view:ident),* $(,)?) => {
        impl $receiver {
            $(
                #[must_use]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { scope: $scope(self) }
                }
            )*
        }
    };
}

macro_rules! receivers {
    ($($name:ident: $module:ident::$view:ident),* $(,)?) => {
        views!(EmbeddedStore, Scope::Store, $($name: $module::$view),*);
        views!(Txn<'_>, Scope::Txn, $($name: $module::$view),*);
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
    blob: blob::Blob,
    mutation: mutation::Mutation,
    result: result::Results,
    rev: rev::Rev,
    ledger: ledger::Ledger,
    migration: migration::Migration,
    identity: identity::Identity,
    clock: clock::Clock,
    fence: fence::Fence,
    wal: wal::Wal,
    replica: replica::Replica,
    probe: probe::Probe,
}

/// Views over one scope, each a borrowing handle with no state of its own.
macro_rules! scoped {
    ($($(#[$attr:meta])* $view:ident),* $(,)?) => {
        $(
            $(#[$attr])*
            #[derive(Clone, Copy)]
            pub struct $view<'a> {
                pub(super) scope: Scope<'a>,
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
                    $view { scope: self.scope }
                }
            )*
        }
    };
}

pub(super) use {scoped, subviews};
