use super::Scope;
use crate::store::{row_to_dirty_head, sql, text_value, DirtyHeadDebug, StorageError};
#[cfg(any(test, feature = "testkit"))]
use crate::store::{StoreContract, Txn};

#[derive(Clone, Copy)]
pub struct Probe<'a> {
    pub(super) scope: Scope<'a>,
}

impl Probe<'_> {
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn execute(&self, sql: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(sql, Vec::new())?;
            txn.driver.clear_statements();
            Ok(())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn pragma(&self, sql: &str) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
            txn.driver
                .run_row(sql, Vec::new(), |row| match row.get_value(0) {
                    turso_core::Value::Numeric(turso_core::Numeric::Integer(value)) => Ok(*value),
                    _ => Ok(0),
                })
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn setup_hash(&self) -> Result<String, StorageError> {
        self.scope.run(|txn| {
            txn.bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore("active contract is missing".to_owned())
                })?;
            txn.setup_hash_read(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn statements(&self) -> Vec<String> {
        self.scope.run(|txn| txn.driver.statement_sql_debug())
    }

    pub fn dirty_heads(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        self.scope.run(|txn| {
            let mut heads = Vec::new();
            txn.driver.run_rows(
                sql::revisions::read_dirty_heads(),
                vec![text_value(txn.identity_key)],
                |row| {
                    let head = row_to_dirty_head(row)?;
                    heads.push(DirtyHeadDebug {
                        row: head.row,
                        op: head.change.op,
                        first_commit_seq: head.first_commit_seq,
                        updated_commit_seq: head.updated_commit_seq,
                        created_time: head.created_time,
                        updated_time: head.updated_time,
                        server_document_id: head.server_document_id,
                        base_projection_hash: head.base_projection_hash,
                        base_root_id: head.base_root_id,
                        base_node_id: head.base_node_id,
                        logical_clock: head.logical_clock,
                    });
                    Ok(())
                },
            )?;
            Ok(heads)
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
impl<'a> Probe<'a> {
    #[must_use]
    pub fn contract(&self) -> Contract<'a> {
        Contract { scope: self.scope }
    }

    #[must_use]
    pub fn layout_hash(&self) -> LayoutHash<'a> {
        LayoutHash { scope: self.scope }
    }

    #[must_use]
    pub fn creation_floor(&self) -> CreationFloor<'a> {
        CreationFloor { scope: self.scope }
    }

    #[must_use]
    pub fn commit_seq(&self) -> CommitSeq<'a> {
        CommitSeq { scope: self.scope }
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Contract<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Contract<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self) -> Result<StoreContract, StorageError> {
        self.scope.run(|txn| {
            txn.bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore("active contract is missing".to_owned())
                })
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn delete(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY.to_owned())],
            )
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct LayoutHash<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl LayoutHash<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn write(&self, hash: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let mut contract = txn
                .bootstrap_contract_read(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("active contract is missing".to_owned())
                })?;
            hash.clone_into(&mut contract.bootstrap_layout_hash);
            let encoded = serde_json::to_vec(&contract)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            txn.atomic(|| txn.write_bootstrap(sql::bootstrap::ACTIVE_CONTRACT_KEY, &encoded))
        })
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct CreationFloor<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl CreationFloor<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self) -> Result<Option<f64>, StorageError> {
        self.scope.run(Txn::creation_time_floor_read)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn delete(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(txn.store().creation_time_floor_key())],
            )
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn scan(&self) -> Result<f64, StorageError> {
        self.scope.run(Txn::max_creation_time)
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct CommitSeq<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl CommitSeq<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self) -> Result<Option<i64>, StorageError> {
        self.scope.run(Txn::commit_seq_high_read)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn delete(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(txn.store().commit_seq_high_key())],
            )
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn scan(&self) -> Result<i64, StorageError> {
        self.scope.run(Txn::max_commit_seq)
    }
}
