//! docs/spec/fields/disclosure.yaml

use crate::error::StorageError;
use crate::store::Txn;
use crate::types::RemoteMember;

impl Txn<'_> {
    pub(crate) fn fields_disclosed(&self, subscription: &str) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let members = self
            .driver
            .keys(&mut |keys| keys.memberships(&identity, subscription))?;
        self.fields_named(&members, &crate::store::remote::Ids::default())
    }

    /// docs/spec/sync/remote.yaml, Transited; docs/spec/storage/ids.md, Cost
    pub(in crate::store) fn fields_named(
        &self,
        members: &[RemoteMember],
        ids: &crate::store::remote::Ids,
    ) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        for member in members {
            let runtime = match self.store().runtime(&member.table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            if runtime.def.merge_fields.is_empty() {
                continue;
            }
            let row = match ids.get(&member.table, &member.server_document_id) {
                Some(filing) => filing.local().map(str::to_owned),
                None => self
                    .id_hosted(&member.table, &member.server_document_id)?
                    .map(|mapping| mapping.local_id),
            };
            let Some(row) = row else {
                continue;
            };
            for def in &runtime.def.merge_fields {
                names.push(crate::store::reference(&member.table, &row, &def.field));
            }
        }
        Ok(names)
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

    pub(crate) fn fields_disclosers(
        &self,
        table: &str,
        row: &str,
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let hosted = self.fields_hosted(table, row)?;
        self.driver
            .keys(&mut |keys| keys.membership_row_subscriptions(&identity, table, &hosted))
    }
}
