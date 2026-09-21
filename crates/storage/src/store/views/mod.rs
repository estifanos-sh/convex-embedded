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

impl EmbeddedStore {
    pub fn merge(&self) -> merge::Merge<'_> {
        merge::Merge {
            scope: Scope::Store(self),
        }
    }

    pub fn remote(&self) -> remote::Remote<'_> {
        remote::Remote {
            scope: Scope::Store(self),
        }
    }

    pub fn origin(&self) -> origin::Origin<'_> {
        origin::Origin {
            scope: Scope::Store(self),
        }
    }

    pub fn schedule(&self) -> schedule::Schedule<'_> {
        schedule::Schedule {
            scope: Scope::Store(self),
        }
    }

    pub fn upload(&self) -> upload::Upload<'_> {
        upload::Upload {
            scope: Scope::Store(self),
        }
    }

    pub fn doc(&self) -> doc::Doc<'_> {
        doc::Doc {
            scope: Scope::Store(self),
        }
    }

    pub fn id(&self) -> id::Id<'_> {
        id::Id {
            scope: Scope::Store(self),
        }
    }

    pub fn file(&self) -> file::File<'_> {
        file::File {
            scope: Scope::Store(self),
        }
    }

    pub fn blob(&self) -> blob::Blob<'_> {
        blob::Blob {
            scope: Scope::Store(self),
        }
    }

    pub fn mutation(&self) -> mutation::Mutation<'_> {
        mutation::Mutation {
            scope: Scope::Store(self),
        }
    }

    pub fn result(&self) -> result::Results<'_> {
        result::Results {
            scope: Scope::Store(self),
        }
    }

    pub fn rev(&self) -> rev::Rev<'_> {
        rev::Rev {
            scope: Scope::Store(self),
        }
    }

    pub fn ledger(&self) -> ledger::Ledger<'_> {
        ledger::Ledger {
            scope: Scope::Store(self),
        }
    }

    pub fn migration(&self) -> migration::Migration<'_> {
        migration::Migration {
            scope: Scope::Store(self),
        }
    }

    pub fn identity(&self) -> identity::Identity<'_> {
        identity::Identity {
            scope: Scope::Store(self),
        }
    }

    pub fn clock(&self) -> clock::Clock<'_> {
        clock::Clock {
            scope: Scope::Store(self),
        }
    }

    pub fn fence(&self) -> fence::Fence<'_> {
        fence::Fence {
            scope: Scope::Store(self),
        }
    }

    pub fn wal(&self) -> wal::Wal<'_> {
        wal::Wal {
            scope: Scope::Store(self),
        }
    }

    pub fn replica(&self) -> replica::Replica<'_> {
        replica::Replica {
            scope: Scope::Store(self),
        }
    }

    pub fn probe(&self) -> probe::Probe<'_> {
        probe::Probe {
            scope: Scope::Store(self),
        }
    }
}

impl Txn<'_> {
    #[must_use]
    pub fn merge(&self) -> merge::Merge<'_> {
        merge::Merge {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn remote(&self) -> remote::Remote<'_> {
        remote::Remote {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn origin(&self) -> origin::Origin<'_> {
        origin::Origin {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn schedule(&self) -> schedule::Schedule<'_> {
        schedule::Schedule {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn upload(&self) -> upload::Upload<'_> {
        upload::Upload {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn doc(&self) -> doc::Doc<'_> {
        doc::Doc {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn id(&self) -> id::Id<'_> {
        id::Id {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn file(&self) -> file::File<'_> {
        file::File {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn blob(&self) -> blob::Blob<'_> {
        blob::Blob {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn mutation(&self) -> mutation::Mutation<'_> {
        mutation::Mutation {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn result(&self) -> result::Results<'_> {
        result::Results {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn rev(&self) -> rev::Rev<'_> {
        rev::Rev {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn ledger(&self) -> ledger::Ledger<'_> {
        ledger::Ledger {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn migration(&self) -> migration::Migration<'_> {
        migration::Migration {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn identity(&self) -> identity::Identity<'_> {
        identity::Identity {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn clock(&self) -> clock::Clock<'_> {
        clock::Clock {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn fence(&self) -> fence::Fence<'_> {
        fence::Fence {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn wal(&self) -> wal::Wal<'_> {
        wal::Wal {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn replica(&self) -> replica::Replica<'_> {
        replica::Replica {
            scope: Scope::Txn(self),
        }
    }

    #[must_use]
    pub fn probe(&self) -> probe::Probe<'_> {
        probe::Probe {
            scope: Scope::Txn(self),
        }
    }
}
