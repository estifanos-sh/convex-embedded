//! The retained query results, per identity: `[Results][identity][key][position]` → a part of a
//! result, with `[ResultsByMember][identity][table][server id][part]` → empty for each row a part
//! discloses that its page's membership does not hold, the part its key (a packed field,
//! [`Key::packed`]) and its position. The rows a part keeps after its page let go of them, until
//! its next write replaces or drops it, are listed under it in `[ResultsKept][identity][key]
//! [position][table][server id]` → empty, and indexed under it as well.

use super::key::Key;
use super::record::Values;
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{RemoteMember, ResultEntry, ResultSince, StoredPart};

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

impl Keys<'_> {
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
            prefix,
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

    /// The keys of the retained results whose key starts with `prefix`, each once, in key order.
    pub(crate) fn results_prefixed(
        &mut self,
        identity: &str,
        prefix: &str,
    ) -> Result<Vec<String>, StorageError> {
        let from = self
            .scoped(Table::Results, identity)?
            .fixed(prefix.as_bytes());
        let mut keys: Vec<String> = Vec::new();
        self.range(
            from,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let key = format!("{prefix}{}", fields.text()?);
                if keys.last() != Some(&key) {
                    keys.push(key);
                }
                Ok(true)
            },
        )?;
        Ok(keys)
    }

    /// One part of the result at `key` as the store holds it.
    pub(crate) fn result_part_stored(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Option<StoredPart>, StorageError> {
        let Some(bytes) = self.read(self.result_key(identity, key, position)?)? else {
            return Ok(None);
        };
        ResultEntry::stored(
            key.to_owned(),
            position.to_owned(),
            &mut Values::new(&bytes),
        )
        .map(Some)
    }

    /// Whether the part of the result at `key` at `position` holds its page's members, if the
    /// part stands.
    pub(crate) fn result_part_holds(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Option<bool>, StorageError> {
        let mut holds = None;
        self.read_with(self.result_key(identity, key, position)?, &mut |bytes| {
            holds = Some(ResultEntry::holds(bytes));
        })?;
        holds.transpose()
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
            .read(self.result_digest_key(identity, key, position)?)?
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
            prefix,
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
        // Every write of a part clears its mark, which is rarely set: a tombstone for each would
        // pile up under the result's prefix, and every scan of it would step over them all.
        self.delete_held(entry)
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
            prefix,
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
            prefix,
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

    fn kept_key(&self, identity: &str, key: &str, position: &str) -> Result<Key, StorageError> {
        self.keyed(Table::ResultsKept, identity, &[key, position])
    }

    /// Lists `member` as a row the part at `key` and `position` keeps, or no longer.
    pub(crate) fn result_kept_write(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
        member: &RemoteMember,
        kept: bool,
    ) -> Result<(), StorageError> {
        let entry = self.kept_key(identity, key, position)?;
        let entry = self
            .table_named(entry, &member.table)?
            .packed(&member.server_document_id)
            .into_bytes();
        if kept {
            self.write(entry, Vec::new());
        } else {
            self.delete(entry);
        }
        Ok(())
    }

    /// The rows the part at `key` and `position` keeps after its page let go of them.
    pub(crate) fn result_kept(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let prefix = self.kept_key(identity, key, position)?;
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(RemoteMember {
                    table: keys.table_of(&mut fields)?,
                    server_document_id: fields.packed()?,
                });
                Ok(true)
            },
        )?;
        Ok(out)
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
            prefix,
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
