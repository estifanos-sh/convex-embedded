//! What the store adopted from the server, per identity:
//!
//! - projections: `[Projections][identity][table][row]` → the row's head but its hosted id, which
//!   the row's id mapping holds (`mappings`), as it finds the row by hosted id;
//! - results: `[Results][identity][key]` → a retained query result, with
//!   `[ResultsByMember][identity][table][server id][part]` → empty for each row a part of it
//!   discloses, the part its key (a packed field, [`Key::packed`]) and its position.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{RemoteMember, ResultEntry, ResultSince, RowHead};

/// A retained result's part (`ResultEntry::part`, its key and any position after a NUL) as a
/// key's last fields: the key packed, then the position as text.
fn part_field(key: Key, part: &str) -> Key {
    let (result, position) = part.split_once('\u{0}').unwrap_or((part, ""));
    key.packed(result).text(position)
}

/// The part [`part_field`] wrote.
fn read_part(fields: &mut super::key::Fields<'_>) -> Result<String, StorageError> {
    let result = fields.packed()?;
    let position = fields.text()?;
    Ok(if position.is_empty() {
        result
    } else {
        format!("{result}\u{0}{position}")
    })
}

fn head_encode(head: &RowHead) -> Vec<u8> {
    Record::default()
        .text(&head.current_rev_id)
        .bytes(&head.projection_hash)
        .opt_packed(head.server_base.as_deref())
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
    server_document_id: String,
    bytes: &[u8],
) -> Result<RowHead, StorageError> {
    let mut values = Values::new(bytes);
    Ok(RowHead {
        table: table.to_owned(),
        local_document_id: local_document_id.to_owned(),
        current_rev_id: values.text()?,
        server_document_id,
        projection_hash: digest(values.bytes()?)?,
        server_base: values.opt_packed()?,
        updated_time: values.int()?,
        logical_clock: values.real()?,
    })
}

/// A head's logical clock, its last column.
fn head_clock(bytes: &[u8]) -> Result<f64, StorageError> {
    let mut values = Values::new(bytes);
    values.text_ref()?;
    values.bytes()?;
    values.opt_packed()?;
    values.int()?;
    values.real()
}

impl Keys<'_> {
    pub(crate) fn projection_read(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let key = self.rowed(Table::Projections, identity, table, local_document_id)?;
        let Some(bytes) = self.read(key.as_bytes())? else {
            return Ok(None);
        };
        let server_document_id = self
            .id_mapping_read(identity, table, local_document_id)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned))
            .ok_or_else(|| StorageError::Decode {
                expected: "the hosted id a projected row maps to",
                index: 0,
                got: "no mapping".to_owned(),
            })?;
        head_decode(table, local_document_id, server_document_id, &bytes).map(Some)
    }

    /// Hands the logical clock of each of `local_ids`' projections that exists to `visit`.
    pub(crate) fn projection_clocks(
        &mut self,
        identity: &str,
        table: &str,
        local_ids: &[&str],
        visit: &mut dyn FnMut(&str, f64),
    ) -> Result<(), StorageError> {
        let unsorted = local_ids
            .iter()
            .map(|local_id| {
                self.rowed(Table::Projections, identity, table, local_id)
                    .map(Key::into_bytes)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut order: Vec<usize> = (0..local_ids.len()).collect();
        order.sort_by(|&left, &right| unsorted[left].cmp(&unsorted[right]));
        let keys: Vec<&Vec<u8>> = order.iter().map(|&at| &unsorted[at]).collect();
        let borrowed: Vec<&[u8]> = keys.iter().map(|key| key.as_slice()).collect();
        let mut failed = None;
        self.read_many(&borrowed, &mut |at, bytes| {
            let local_id = local_ids[order[at]];
            match head_clock(bytes) {
                Ok(clock) => visit(local_id, clock),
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
        let key = self
            .rowed(
                Table::Projections,
                identity,
                &head.table,
                &head.local_document_id,
            )?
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
            .rowed(Table::Projections, identity, table, local_document_id)?
            .into_bytes();
        let held = self.read_with(&key, &mut |_| {})?;
        if held {
            self.delete(key);
        }
        Ok(held)
    }

    /// The projection of the row the live mapping of hosted id `server_document_id` names.
    pub(crate) fn projection_by_server(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let Some(mapping) = self.id_mapping_by_convex(identity, table, server_document_id)? else {
            return Ok(None);
        };
        self.projection_read(identity, table, &mapping.local_id)
    }

    fn result_key(&self, identity: &str, key: &str, position: &str) -> Result<Key, StorageError> {
        self.keyed(Table::Results, identity, &[key, position])
    }

    /// Every part of the result at `key`, in position order, each with the bytes it is stored as.
    fn result_parts(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let prefix = self.keyed(Table::Results, identity, &[key])?;
        let mut parts = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                parts.push((fields.text()?, bytes.to_vec()));
                Ok(true)
            },
        )?;
        Ok(parts)
    }

    fn result_decode(
        key: &str,
        parts: Vec<(String, Vec<u8>)>,
    ) -> Result<Option<ResultEntry>, StorageError> {
        let parts = parts
            .into_iter()
            .map(|(position, bytes)| {
                ResultEntry::decode(key.to_owned(), position, &mut Values::new(&bytes))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ResultEntry::join(key.to_owned(), parts))
    }

    /// The result at `key`, its parts joined.
    pub(crate) fn result_read(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<ResultEntry>, StorageError> {
        let parts = self.result_parts(identity, key)?;
        Self::result_decode(key, parts)
    }

    /// One part of the result at `key`: the one the page at `position` holds.
    pub(crate) fn result_part_read(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Option<ResultEntry>, StorageError> {
        let Some(bytes) = self.read(self.result_key(identity, key, position)?.as_bytes())? else {
            return Ok(None);
        };
        ResultEntry::decode(
            key.to_owned(),
            position.to_owned(),
            &mut Values::new(&bytes),
        )
        .map(Some)
    }

    fn result_digest_key(
        &self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Key, StorageError> {
        self.keyed(Table::ResultDigests, identity, &[key, position])
    }

    /// The SHA-256 of the record one part of the result at `key` is stored as, kept beside it.
    pub(crate) fn result_part_digest(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Option<[u8; 32]>, StorageError> {
        Ok(self
            .read(self.result_digest_key(identity, key, position)?.as_bytes())?
            .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok()))
    }

    /// The retained result at `key` as its digest, combined from each part's position and the
    /// digest stored beside it, and the joined entry decoded only when that digest is not
    /// `known`: an unchanged result reads its parts' digests and nothing else. Parts that do not
    /// join answer nothing; a reader only ever holds the digest of parts that did.
    pub(crate) fn result_since(
        &mut self,
        identity: &str,
        key: &str,
        known: Option<&[u8]>,
    ) -> Result<Option<ResultSince>, StorageError> {
        let prefix = self.keyed(Table::ResultDigests, identity, &[key])?;
        let mut hash = value::Hasher::new(value::Domain::RESULT_PARTS);
        let mut held = false;
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, digest| {
                let position = fields.text()?;
                hash.bytes(position.as_bytes()).fixed(digest);
                held = true;
                Ok(true)
            },
        )?;
        if !held {
            return Ok(None);
        }
        let digest = hash.finish();
        if known == Some(digest.as_slice()) {
            return Ok(Some(ResultSince {
                digest,
                entry: None,
            }));
        }
        let parts = self.result_parts(identity, key)?;
        Ok(Self::result_decode(key, parts)?.map(|entry| ResultSince {
            digest,
            entry: Some(entry),
        }))
    }

    /// Writes one part of a result, the one `entry.position` names, as `record`, and its digest
    /// beside it.
    pub(crate) fn result_write(
        &mut self,
        identity: &str,
        entry: &ResultEntry,
        record: Vec<u8>,
        digest: &[u8; 32],
    ) -> Result<(), StorageError> {
        let key = self
            .result_key(identity, &entry.key, &entry.position)?
            .into_bytes();
        self.write(key, record);
        let key = self
            .result_digest_key(identity, &entry.key, &entry.position)?
            .into_bytes();
        self.write(key, digest.to_vec());
        Ok(())
    }

    /// Deletes one part of the result at `key`, and its digest.
    pub(crate) fn result_part_delete(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<(), StorageError> {
        let part = self.result_key(identity, key, position)?.into_bytes();
        self.delete(part);
        let digest = self
            .result_digest_key(identity, key, position)?
            .into_bytes();
        self.delete(digest);
        Ok(())
    }

    /// Marks the part of the result at `key` at `position` as one whose page left: it stays, and
    /// keeps what it discloses, until the next write of the result replaces or drops it.
    pub(crate) fn result_left_write(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<(), StorageError> {
        let entry = self
            .keyed(Table::ResultsLeft, identity, &[key, position])?
            .into_bytes();
        self.write(entry, Vec::new());
        Ok(())
    }

    pub(crate) fn result_left_delete(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<(), StorageError> {
        let entry = self
            .keyed(Table::ResultsLeft, identity, &[key, position])?
            .into_bytes();
        self.delete(entry);
        Ok(())
    }

    /// The positions of the parts of the result at `key` whose page left.
    pub(crate) fn results_left(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.keyed(Table::ResultsLeft, identity, &[key])?;
        let mut positions = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                positions.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(positions)
    }

    /// The positions of every part of the result at `key`.
    pub(crate) fn result_positions(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.keyed(Table::Results, identity, &[key])?;
        let mut positions = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                positions.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(positions)
    }

    pub(crate) fn result_member_write(
        &mut self,
        identity: &str,
        member: &RemoteMember,
        key: &str,
        held: bool,
    ) -> Result<(), StorageError> {
        let entry = self
            .tabled(Table::ResultsByMember, identity, &member.table)?
            .packed(&member.server_document_id);
        let entry = part_field(entry, key).into_bytes();
        if held {
            self.write(entry, Vec::new());
        } else {
            self.delete(entry);
        }
        Ok(())
    }

    /// Whether a retained result part other than those `except` names discloses `member`.
    pub(crate) fn result_member_disclosed(
        &mut self,
        identity: &str,
        member: &RemoteMember,
        except: &[String],
    ) -> Result<bool, StorageError> {
        let prefix = self
            .tabled(Table::ResultsByMember, identity, &member.table)?
            .packed(&member.server_document_id);
        let mut disclosed = false;
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            except.len() + 1,
            &mut |mut fields, _| {
                let part = read_part(&mut fields)?;
                disclosed = !except.contains(&part);
                Ok(!disclosed)
            },
        )?;
        Ok(disclosed)
    }
}
