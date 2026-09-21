use super::Scope;
use crate::store::{
    millis, text_value, CountSpec, Ident, Page, Projection, ReadSpec, StorageError,
};

#[derive(Clone, Copy)]
pub struct Doc<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Doc<'a> {
    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn data(&self) -> Data<'a> {
        Data { scope: self.scope }
    }

    #[must_use]
    pub fn version(&self) -> Version<'a> {
        Version { scope: self.scope }
    }

    #[must_use]
    pub fn page(&self) -> DocPage<'a> {
        DocPage { scope: self.scope }
    }

    #[must_use]
    pub fn keys(&self) -> Keys<'a> {
        Keys { scope: self.scope }
    }

    #[must_use]
    pub fn count(&self) -> Count<'a> {
        Count { scope: self.scope }
    }

    #[must_use]
    pub fn local_fields(&self) -> LocalFields<'a> {
        LocalFields { scope: self.scope }
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_read_fields(table, id, None))
    }

    /// Reads one document, materialising only the merge `fields` the caller discloses (`None` keeps
    /// every declared field). Undisclosed fields are still hidden from results by the read guard.
    pub fn read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_read_fields(table, id, fields))
    }
}

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Data<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Data<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_data_read(table, id))
    }
}

#[derive(Clone, Copy)]
pub struct Version<'a> {
    pub(super) scope: Scope<'a>,
}

impl Version<'_> {
    pub fn read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            Ok(txn.remote_doc_read(table, id)?.and_then(|state| {
                state
                    .logical_clock
                    .is_finite()
                    .then_some(millis(state.logical_clock))
            }))
        })
    }
}

#[derive(Clone, Copy)]
pub struct DocPage<'a> {
    pub(super) scope: Scope<'a>,
}

impl DocPage<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.scope.run(|txn| txn.read_page(spec, Projection::Docs))
    }
}

#[derive(Clone, Copy)]
pub struct Keys<'a> {
    pub(super) scope: Scope<'a>,
}

impl Keys<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.scope.run(|txn| txn.read_page(spec, Projection::Keys))
    }
}

#[derive(Clone, Copy)]
pub struct Count<'a> {
    pub(super) scope: Scope<'a>,
}

impl Count<'_> {
    pub fn read(&self, spec: &CountSpec) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
            let table = txn.store().def(&spec.table)?;
            let plan = txn
                .store()
                .plan(txn.sql.documents().read_count_key(spec), || {
                    txn.sql.documents().compile_count(spec, &table)
                })?;
            if !plan.exact {
                return Ok(None);
            }
            let mut params = vec![text_value(txn.identity_key)];
            params.extend(txn.sql.documents().read_count_params(spec, &table)?);
            let n = txn.driver.run_row(&plan.sql, params, |row| row.int(0))?;
            Ok(Some(n.unwrap_or(0)))
        })
    }
}

#[derive(Clone, Copy)]
pub struct LocalFields<'a> {
    pub(super) scope: Scope<'a>,
}

impl LocalFields<'_> {
    pub fn read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        self.scope.run(|txn| txn.local_fields_read(table, id))
    }
}
