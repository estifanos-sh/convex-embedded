//! The retained query results, per identity: `[Results][identity][key][position]` → a part of a
//! result, with `[ResultsByMember][identity][table][server id][part]` → empty for each row a part
//! discloses that its page's membership does not hold, the part its key (a packed field,
//! [`Key::packed`]) and its position. The rows a part keeps after its page let go of them, until
//! its next write replaces or drops it, are listed under it in `[ResultsKept][identity][key]
//! [position][table][server id]` → empty, and indexed under it as well. Each part whose page's
//! watch holds it is listed in `[ResultsLive][identity][key][position]` → empty, which alone says
//! the part is live: its digest's stamp keeps only the time it was known valid at.

use rustc_hash::FxHashSet;

use super::Keys;
use super::key::Key;
use super::record::Values;
use super::table::Table;
use crate::error::StorageError;
use crate::types::{RemoteMember, ResultEntry, ResultSince, StoredPart};

/// A retained result's part (`ResultEntry::part`, its key and any position after a NUL) as a
/// key's last fields: the key packed, then the position as text.
fn part_field(key: Key, part: &str) -> Key {
    let (result, position) = part.split_once('\u{0}').unwrap_or((part, ""));
    key.packed(result).text(position)
}

const DIGEST: usize = 32;

/// docs/spec/queries/pagination.yaml, Complete
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Stamp {
    #[default]
    Unstamped,
    Valid(i64),
    Live(i64),
}

impl Stamp {
    pub(crate) const fn new(valid: Option<i64>, live: bool) -> Self {
        match valid {
            None => Self::Unstamped,
            Some(valid) if live => Self::Live(valid),
            Some(valid) => Self::Valid(valid),
        }
    }

    pub(crate) const fn valid(self) -> Option<i64> {
        match self {
            Self::Unstamped => None,
            Self::Valid(valid) | Self::Live(valid) => Some(valid),
        }
    }

    pub(crate) const fn live(self) -> bool {
        matches!(self, Self::Live(_))
    }

    fn through(self, confirmed: Option<i64>) -> Option<i64> {
        self.valid().map(|valid| {
            confirmed
                .filter(|_| self.live())
                .map_or(valid, |at| at.max(valid))
        })
    }
}

type Digested = ([u8; 32], Stamp);

fn read_digest(bytes: &[u8]) -> Option<([u8; 32], Option<i64>)> {
    let (digest, stamp) = bytes.split_first_chunk::<DIGEST>()?;
    let valid = stamp
        .first_chunk::<8>()
        .map(|valid| i64::from_be_bytes(*valid));
    Some((*digest, valid))
}

/// docs/spec/queries/pagination.yaml, Complete
pub(crate) type Confirmed = ([u8; 16], i64);

pub(crate) const CONFIRMED_META: &str = "results_confirmed";

fn read_confirmed(bytes: &[u8]) -> Option<Confirmed> {
    let (epoch, through) = bytes.split_first_chunk::<16>()?;
    Some((*epoch, i64::from_be_bytes(*through.first_chunk::<8>()?)))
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

    /// The pages whose members the result at `key` withholds, as their subscriptions.
    pub(crate) fn result_withheld(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Vec<String>, StorageError> {
        let mut pages = Vec::new();
        for (_, bytes) in self.result_parts(identity, key)? {
            pages.extend(ResultEntry::withheld_page(&bytes)?);
        }
        Ok(pages)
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

    pub(crate) fn results_confirmed(
        &mut self,
        identity: &str,
    ) -> Result<Option<Confirmed>, StorageError> {
        Ok(self
            .meta_read(identity, CONFIRMED_META)?
            .and_then(|bytes| read_confirmed(&bytes)))
    }

    /// docs/spec/queries/pagination.yaml, Complete: the key, other than `except`, of the retained
    /// result starting with `prefix` whose least valid part is valid latest; a result with a part
    /// no read time stamps is none.
    pub(crate) fn results_latest(
        &mut self,
        identity: &str,
        prefix: &str,
        except: &str,
    ) -> Result<Option<String>, StorageError> {
        let confirmed = self
            .results_confirmed(identity)?
            .map(|(_, through)| through);
        let from = self
            .scoped(Table::ResultDigests, identity)?
            .fixed(prefix.as_bytes());
        let mut live = FxHashSet::default();
        self.range(
            self.scoped(Table::ResultsLive, identity)?
                .fixed(prefix.as_bytes()),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                live.insert((fields.text()?, fields.text()?));
                Ok(true)
            },
        )?;
        let except = except.strip_prefix(prefix);
        let mut latest: Option<(String, i64)> = None;
        let mut current: Option<(String, Option<i64>)> = None;
        let mut close = |done: Option<(String, Option<i64>)>| {
            if let Some((key, Some(valid))) = done.filter(|(key, _)| Some(key.as_str()) != except)
                && latest.as_ref().is_none_or(|(_, held)| valid > *held)
            {
                latest = Some((key, valid));
            }
        };
        self.range(
            from,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let key = fields.text()?;
                let position = fields.text()?;
                let valid = read_digest(bytes).and_then(|(_, valid)| {
                    Stamp::new(valid, live.contains(&(key.clone(), position))).through(confirmed)
                });
                match current.as_mut() {
                    Some((held, at)) if *held == key => {
                        *at = at.zip(valid).map(|(at, valid)| at.min(valid));
                    }
                    _ => close(current.replace((key, valid))),
                }
                Ok(true)
            },
        )?;
        close(current);
        Ok(latest.map(|(key, _)| format!("{prefix}{key}")))
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(crate) fn results_confirm(
        &mut self,
        identity: &str,
        (epoch, through): Confirmed,
        live: &[(String, String)],
        left: &[((String, String), i64)],
    ) -> Result<(), StorageError> {
        let held = self.results_confirmed(identity)?;
        let mut leaving = Vec::new();
        if let Some(before) = held
            .filter(|(held, _)| *held != epoch)
            .map(|(_, before)| before)
        {
            let named = live
                .iter()
                .map(|(key, position)| (key.as_str(), position.as_str()))
                .collect::<FxHashSet<_>>();
            let prefix = self.scoped(Table::ResultsLive, identity)?;
            self.range(
                prefix,
                None,
                lsm::Order::Asc,
                usize::MAX,
                &mut |mut fields, _| {
                    let (key, position) = (fields.text()?, fields.text()?);
                    if !named.contains(&(key.as_str(), position.as_str())) {
                        leaving.push(((key, position), before));
                    }
                    Ok(true)
                },
            )?;
        }
        for ((key, position), valid) in leaving.iter().chain(left) {
            if let Some((digest, stamp)) = self.result_part_digest(identity, key, position)?
                && stamp.live()
            {
                let left = Stamp::new(stamp.valid().map(|at| at.max(*valid)), false);
                if left.valid() == stamp.valid() {
                    self.result_live_write(identity, (key, position), false)?;
                } else {
                    self.result_digest_write(identity, (key, position), &digest, (stamp, left))?;
                }
            }
        }
        for (key, position) in live {
            if let Some((_, stamp)) = self.result_part_digest(identity, key, position)?
                && !stamp.live()
                && stamp.valid().is_some()
            {
                self.result_live_write(identity, (key, position), true)?;
            }
        }
        let mut record = Vec::with_capacity(24);
        record.extend_from_slice(&epoch);
        record.extend_from_slice(&through.to_be_bytes());
        self.meta_write(identity, CONFIRMED_META, &record)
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

    /// The SHA-256 of the record one part of the result at `key` is stored as, kept beside it,
    /// and its [`Stamp`].
    pub(crate) fn result_part_digest(
        &mut self,
        identity: &str,
        key: &str,
        position: &str,
    ) -> Result<Option<Digested>, StorageError> {
        let Some((digest, valid)) = self
            .read(self.result_digest_key(identity, key, position)?)?
            .and_then(|bytes| read_digest(&bytes))
        else {
            return Ok(None);
        };
        let live = valid.is_some()
            && self
                .read(self.keyed(Table::ResultsLive, identity, &[key, position])?)?
                .is_some();
        Ok(Some((digest, Stamp::new(valid, live))))
    }

    /// Lists the part of the result at `key` at `position` as live, or takes it off the list.
    fn result_live_write(
        &mut self,
        identity: &str,
        (key, position): (&str, &str),
        live: bool,
    ) -> Result<(), StorageError> {
        let live_key = self
            .keyed(Table::ResultsLive, identity, &[key, position])?
            .into_bytes();
        if live {
            self.write(live_key, Vec::new());
        } else {
            self.delete(live_key);
        }
        Ok(())
    }

    /// Keeps `digest` beside the part of the result at `key` at `position`, stamped `stamp` where
    /// it was stamped `before`, and lists it as live as the stamp moves.
    pub(crate) fn result_digest_write(
        &mut self,
        identity: &str,
        (key, position): (&str, &str),
        digest: &[u8; 32],
        (before, stamp): (Stamp, Stamp),
    ) -> Result<(), StorageError> {
        if before.live() != stamp.live() {
            self.result_live_write(identity, (key, position), stamp.live())?;
        }
        let key = self
            .result_digest_key(identity, key, position)?
            .into_bytes();
        let mut record = Vec::with_capacity(DIGEST + 8);
        record.extend_from_slice(digest);
        if let Some(valid) = stamp.valid() {
            record.extend_from_slice(&valid.to_be_bytes());
        }
        self.write(key, record);
        Ok(())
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
                hash.bytes(position.as_bytes())
                    .fixed(digest.get(..DIGEST).unwrap_or(digest));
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
    /// beside it, stamped `stamp` where it was stamped `before`.
    pub(crate) fn result_write(
        &mut self,
        identity: &str,
        entry: &ResultEntry,
        (record, digest): (Vec<u8>, &[u8; 32]),
        stamps: (Stamp, Stamp),
    ) -> Result<(), StorageError> {
        let key = self
            .result_key(identity, &entry.key, &entry.position)?
            .into_bytes();
        self.write(key, record);
        self.result_digest_write(identity, (&entry.key, &entry.position), digest, stamps)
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
        let live = self
            .keyed(Table::ResultsLive, identity, &[key, position])?
            .into_bytes();
        self.delete_held(live)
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
