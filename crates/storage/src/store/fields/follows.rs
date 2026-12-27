//! docs/spec/fields/disclosure.yaml

use crate::error::StorageError;
use crate::store::Txn;
use std::ops::ControlFlow;

use value::QueryKey;

use crate::keyspace::codec::Field as _;
use crate::keyspace::pages::{Pages, PagesByDoc};
use crate::store::pages::{packed, spelled};

impl Txn<'_> {
    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn fields_disclosed(&self, query: QueryKey) -> Result<Vec<String>, StorageError> {
        let rows = self.paged(&mut |keys, partition| {
            let Some(page) = keys.get::<Pages>(&(partition, query))? else {
                return Ok(Vec::new());
            };
            page.body
                .docs()
                .iter()
                .map(|member| spelled(keys, member.doc))
                .collect()
        })?;
        let mut names = Vec::new();
        for (table, row) in rows {
            let runtime = match self.store().runtime(&table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            for def in &runtime.def.merge_fields {
                names.push(crate::store::reference(&table, &row, &def.field));
            }
        }
        Ok(names)
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn fields_disclosers(
        &self,
        table: &str,
        row: &str,
    ) -> Result<Vec<QueryKey>, StorageError> {
        self.paged(&mut |keys, partition| {
            let doc = packed(keys, table, row)?;
            let mut queries = Vec::new();
            keys.each::<PagesByDoc, QueryKey>(
                &|key| doc.put(partition.put(key)),
                &mut |query, _| {
                    queries.push(query);
                    Ok(ControlFlow::Continue(()))
                },
            )?;
            Ok(queries)
        })
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn fields_texts(
        &self,
        texts: &[(&str, &str, &str)],
    ) -> Result<Vec<Option<String>>, StorageError> {
        texts
            .iter()
            .map(|(table, hosted, field)| {
                Ok(self
                    .id_hosted(table, hosted)?
                    .map(|mapping| crate::store::reference(table, &mapping.local_id, field)))
            })
            .collect()
    }

    pub(crate) fn fields_hosted(&self, table: &str, row: &str) -> Result<String, StorageError> {
        Ok(self
            .id_read(table, row)?
            .and_then(|mapping| mapping.mapping.into_convex_id())
            .unwrap_or_else(|| row.to_owned()))
    }
}
