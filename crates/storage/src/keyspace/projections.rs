//! What the store adopted from the server, per identity:
//!
//! - projections: `[Projections][identity][table][row]` → the row's head, with
//!   `[ProjectionsByServer][identity][table][server id][row]` finding it by server id;
//! - results: `[Results][identity][key]` → a retained query result, with
//!   `[ResultsByMember][identity][table][server id][key]` → empty for each row it discloses.

use sha2::{Digest as _, Sha256};

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{RemoteMember, ResultEntry, ResultSince, RowHead};

fn head_encode(head: &RowHead) -> Vec<u8> {
    Record::default()
        .text(&head.current_rev_id)
        .text(&head.server_document_id)
        .bytes(&head.projection_hash)
        .opt_text(head.current_root_id.as_deref())
        .opt_text(head.current_node_id.as_deref())
        .opt_text(head.server_base.as_deref())
        .int(head.updated_time)
        .real(head.logical_clock)
        .into_bytes()
}

fn digest(bytes: &[u8]) -> Result<crate::types::Digest, StorageError> {
    bytes.try_into().map_err(|_| StorageError::Decode {
        expected: "projection digest",
        index: 0,
        got: "another width".to_owned(),
    })
}

fn head_decode(
    table: &str,
    local_document_id: &str,
    bytes: &[u8],
) -> Result<RowHead, StorageError> {
    let mut values = Values::new(bytes);
    Ok(RowHead {
        table: table.to_owned(),
        local_document_id: local_document_id.to_owned(),
        current_rev_id: values.text()?,
        server_document_id: values.text()?,
        projection_hash: digest(values.bytes()?)?,
        current_root_id: values.opt_text()?,
        current_node_id: values.opt_text()?,
        server_base: values.opt_text()?,
        updated_time: values.int()?,
        logical_clock: values.real()?,
    })
}

impl Keys<'_> {
    fn projection_server_key(
        &self,
        identity: &str,
        table: &str,
        server_document_id: &str,
        local_document_id: &str,
    ) -> Vec<u8> {
        self.key(
            Table::ProjectionsByServer,
            &[identity, table, server_document_id, local_document_id],
        )
        .into_bytes()
    }

    pub(crate) fn projection_read(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let key = self.key(Table::Projections, &[identity, table, local_document_id]);
        self.read(key.as_bytes())?
            .map(|bytes| head_decode(table, local_document_id, &bytes))
            .transpose()
    }

    /// Hands the logical clock of each of `local_ids`' projections that exists to `visit`.
    pub(crate) fn projection_clocks(
        &mut self,
        identity: &str,
        table: &str,
        local_ids: &[&str],
        visit: &mut dyn FnMut(&str, f64),
    ) -> Result<(), StorageError> {
        let mut order: Vec<usize> = (0..local_ids.len()).collect();
        order.sort_by(|&left, &right| local_ids[left].cmp(local_ids[right]));
        let keys: Vec<Vec<u8>> = order
            .iter()
            .map(|&at| {
                self.key(Table::Projections, &[identity, table, local_ids[at]])
                    .into_bytes()
            })
            .collect();
        let borrowed: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
        let mut failed = None;
        self.read_many(&borrowed, &mut |at, bytes| {
            let local_id = local_ids[order[at]];
            match head_decode(table, local_id, bytes) {
                Ok(head) => visit(local_id, head.logical_clock),
                Err(error) => failed = Some(error),
            }
        })?;
        failed.map_or(Ok(()), Err)
    }

    pub(crate) fn projection_write(
        &mut self,
        identity: &str,
        head: &RowHead,
    ) -> Result<(), StorageError> {
        self.projection_delete(identity, &head.table, &head.local_document_id)?;
        let index = self.projection_server_key(
            identity,
            &head.table,
            &head.server_document_id,
            &head.local_document_id,
        );
        self.write(index, Vec::new());
        let key = self
            .key(
                Table::Projections,
                &[identity, &head.table, &head.local_document_id],
            )
            .into_bytes();
        self.write(key, head_encode(head));
        Ok(())
    }

    /// Deletes a row's projection; answers whether it held one.
    pub(crate) fn projection_delete(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<bool, StorageError> {
        let key = self
            .key(Table::Projections, &[identity, table, local_document_id])
            .into_bytes();
        // Only the server id is read, from the head's second column, borrowed where the engine
        // keeps it.
        let mut server = None;
        let held = self.read_with(&key, &mut |bytes| {
            let mut values = Values::new(bytes);
            server = values
                .text_ref()
                .and_then(|_| values.text_ref().map(str::to_owned))
                .ok();
        })?;
        if !held {
            return Ok(false);
        }
        let server = server.ok_or_else(|| StorageError::Decode {
            expected: "projection head",
            index: 0,
            got: "a malformed record".to_owned(),
        })?;
        let index = self.projection_server_key(identity, table, &server, local_document_id);
        self.delete(index);
        self.delete(key);
        Ok(true)
    }

    /// Every projection whose server id is `server_document_id`, by local id.
    pub(crate) fn projections_by_server(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Vec<RowHead>, StorageError> {
        let prefix = self
            .table(Table::ProjectionsByServer)
            .text(identity)
            .text(table)
            .text(server_document_id);
        let mut local_ids = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                local_ids.push(fields.text()?);
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(local_ids.len());
        for local_id in &local_ids {
            if let Some(head) = self.projection_read(identity, table, local_id)? {
                out.push(head);
            }
        }
        Ok(out)
    }

    fn result_key(&self, identity: &str, key: &str) -> Key {
        self.key(Table::Results, &[identity, key])
    }

    pub(crate) fn result_read(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<ResultEntry>, StorageError> {
        let Some(bytes) = self.read(self.result_key(identity, key).as_bytes())? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        ResultEntry::decode(key.to_owned(), &mut values).map(Some)
    }

    /// The retained result at `key` as its digest, the SHA-256 of its stored record, and the
    /// entry decoded only when that digest is not `known`.
    pub(crate) fn result_since(
        &mut self,
        identity: &str,
        key: &str,
        known: Option<&[u8]>,
    ) -> Result<Option<ResultSince>, StorageError> {
        let Some(bytes) = self.read(self.result_key(identity, key).as_bytes())? else {
            return Ok(None);
        };
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if known == Some(digest.as_slice()) {
            return Ok(Some(ResultSince {
                digest,
                entry: None,
            }));
        }
        let mut values = Values::new(&bytes);
        let entry = ResultEntry::decode(key.to_owned(), &mut values)?;
        Ok(Some(ResultSince {
            digest,
            entry: Some(entry),
        }))
    }

    pub(crate) fn result_write(&mut self, identity: &str, entry: &ResultEntry) {
        let record = entry.record(Record::default());
        let key = self.result_key(identity, &entry.key).into_bytes();
        self.write(key, record.into_bytes());
    }

    pub(crate) fn result_delete(&mut self, identity: &str, key: &str) {
        let key = self.result_key(identity, key).into_bytes();
        self.delete(key);
    }

    pub(crate) fn result_member_write(
        &mut self,
        identity: &str,
        member: &RemoteMember,
        key: &str,
        held: bool,
    ) {
        let entry = self
            .key(
                Table::ResultsByMember,
                &[identity, &member.table, &member.server_document_id, key],
            )
            .into_bytes();
        if held {
            self.write(entry, Vec::new());
        } else {
            self.delete(entry);
        }
    }

    /// Whether a retained result other than `except` discloses `member`.
    pub(crate) fn result_member_disclosed(
        &mut self,
        identity: &str,
        member: &RemoteMember,
        except: Option<&str>,
    ) -> Result<bool, StorageError> {
        let prefix = self.key(
            Table::ResultsByMember,
            &[identity, &member.table, &member.server_document_id],
        );
        let mut disclosed = false;
        self.range(&prefix, None, lsm::Order::Asc, 2, &mut |mut fields, _| {
            disclosed = except != Some(fields.text()?.as_str());
            Ok(!disclosed)
        })?;
        Ok(disclosed)
    }
}
