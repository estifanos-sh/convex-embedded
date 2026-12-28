//! docs/spec/storage/layout.md, `KeyringKeys`

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

const ENTRIES: u8 = 0;
const WRAPS: u8 = 1;
const SENDERS: u8 = 2;
const OWED: u8 = 3;
const UNSENT: u8 = 4;
const PINS: u8 = 5;
const DELETED: u8 = 6;
const MEMBERS: u8 = 7;
const PROPOSED: u8 = 8;
const JOINS: u8 = 9;
const LINKS: u8 = 10;
const ANCHORS: u8 = 11;
const DEVICE: u8 = 12;
const CONFIRMED: u8 = 13;
const HEALS: u8 = 14;
const PREDECESSOR: u8 = 15;
const MINTS: u8 = 16;
/// docs/spec/sync/keys.yaml, Split
const STOPS: u8 = 17;
/// docs/spec/sync/keys.yaml, Split
const SPLITS: u8 = 18;
/// docs/spec/sync/keys.yaml, Unlock
const ATTEMPT: u8 = 19;

/// docs/spec/fields/sealed.yaml, Envelope
const HANDLE_DIGITS: usize = 16;

/// docs/spec/fields/sealed.yaml, Envelope
fn handle_of(sender: &str) -> Result<&[u8], StorageError> {
    sender.as_bytes().get(..HANDLE_DIGITS).ok_or_else(malformed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringRecipient {
    pub kind: u8,
    pub member: [u8; 32],
    pub recipient: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringEntry {
    pub bytes: Vec<u8>,
    pub recipients: Vec<KeyringRecipient>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringWrap {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub member: [u8; 32],
    pub recipient: [u8; 32],
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringSender {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub sender: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyringOwed {
    pub table: String,
    pub row: String,
    pub user: String,
    pub verified: bool,
    pub removed: bool,
    pub members: String,
    pub member: String,
    pub push: u64,
    pub at: u64,
    pub settled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringUnsent {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub sender: String,
}

/// docs/spec/sync/keys.yaml, Unfiled, Declined
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderState {
    Unanswered,
    Refused,
}

impl SenderState {
    const fn byte(self) -> u8 {
        match self {
            Self::Unanswered => 0,
            Self::Refused => 1,
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        match bytes {
            [0] => Ok(Self::Unanswered),
            [1] => Ok(Self::Refused),
            _ => Err(malformed()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringPin {
    pub user: String,
    pub root: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringDeleted {
    pub table: String,
    pub row: String,
    pub user: String,
    pub member: String,
    pub at: Option<u64>,
    pub queued: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringJoin {
    pub token: String,
    pub text: String,
    pub filed: bool,
}

/// docs/spec/sync/keys.yaml, Unlock
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyringAttempt {
    Cleared,
    Over { token: String, old: [u8; 32] },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringMint {
    pub token: String,
    pub table: String,
    pub row: String,
    pub url: String,
    pub seed: [u8; 16],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringLink {
    pub invite: [u8; 32],
    pub table: String,
    pub row: String,
    pub root: [u8; 32],
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringHeal {
    pub table: String,
    pub row: String,
    pub old: [u8; 32],
    pub new: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringPredecessor {
    pub device: [u8; 32],
    pub queued: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringAudience {
    pub table: String,
    pub row: String,
}

/// docs/spec/sync/keys.yaml, Anchored
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringAnchor {
    pub table: String,
    pub row: String,
    pub past: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringMember {
    pub members: String,
    pub member: String,
    pub audience: String,
    pub user: String,
}

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringProposed {
    pub root: [u8; 32],
    pub append: Vec<u8>,
    pub entries: Vec<KeyringEntry>,
    pub owed: Vec<KeyringOwed>,
    pub staged: Vec<Vec<u8>>,
}

/// docs/spec/sync/keys.yaml, Split
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyringStop {
    pub root: [u8; 32],
    pub suite: u32,
}

/// docs/spec/sync/keys.yaml, Split, Succeeded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringSplit {
    pub root: [u8; 32],
    pub apart: Vec<[u8; 32]>,
}

#[derive(Default, Debug)]
pub struct KeyringsHeld {
    pub logs: Vec<([u8; 32], Vec<KeyringEntry>)>,
    pub wraps: Vec<KeyringWrap>,
    pub senders: Vec<KeyringSender>,
    pub owed: Vec<KeyringOwed>,
    pub cleared: Vec<KeyringOwed>,
    pub unsent: Vec<KeyringUnsent>,
    /// docs/spec/sync/keys.yaml, Unfiled, Declined
    pub refused: Vec<KeyringUnsent>,
    pub sent: Vec<KeyringUnsent>,
    pub pins: Vec<KeyringPin>,
    pub deleted: Vec<KeyringDeleted>,
    pub undeleted: Vec<KeyringDeleted>,
    pub members: Vec<KeyringMember>,
    pub unmembered: Vec<KeyringMember>,
    pub proposed: BTreeMap<[u8; 32], KeyringProposed>,
    pub answered: BTreeSet<[u8; 32]>,
    pub joins: Vec<KeyringJoin>,
    pub unjoined: Vec<String>,
    pub minted: Vec<KeyringMint>,
    pub unminted: Vec<String>,
    pub links: Vec<KeyringLink>,
    pub unlinked: Vec<[u8; 32]>,
    pub anchors: Vec<KeyringAnchor>,
    pub anchored: Vec<KeyringAudience>,
    pub device: Option<[u8; 32]>,
    pub confirmed: Option<[u8; 32]>,
    pub attempt: Option<KeyringAttempt>,
    pub heals: Vec<KeyringHeal>,
    pub healed: Vec<KeyringAudience>,
    pub predecessors: Vec<KeyringPredecessor>,
    pub unpredecessors: Vec<[u8; 32]>,
    pub stops: Vec<KeyringStop>,
    pub unstopped: Vec<[u8; 32]>,
    pub splits: Vec<KeyringSplit>,
    pub unsplit: Vec<[u8; 32]>,
}

impl KeyringsHeld {
    /// docs/spec/sync/keys.yaml, Unfiled
    #[must_use]
    pub fn unanswered(&self) -> Vec<(KeyringUnsent, Vec<u8>)> {
        let unsent: std::collections::BTreeSet<_> = self
            .unsent
            .iter()
            .map(|each| (each.root, each.key, each.sender.as_str()))
            .collect();
        self.senders
            .iter()
            .filter(|each| unsent.contains(&(each.root, each.key, each.sender.as_str())))
            .map(|each| {
                let record = KeyringUnsent {
                    root: each.root,
                    key: each.key,
                    sender: each.sender.clone(),
                };
                (record, each.bytes.clone())
            })
            .collect()
    }

    /// docs/spec/sync/sealer.yaml, Turn
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let Self {
            logs,
            wraps,
            senders,
            owed,
            cleared,
            unsent,
            refused,
            sent,
            pins,
            deleted,
            undeleted,
            members,
            unmembered,
            proposed,
            answered,
            joins,
            unjoined,
            minted,
            unminted,
            links,
            unlinked,
            anchors,
            anchored,
            device,
            confirmed,
            attempt,
            heals,
            healed,
            predecessors,
            unpredecessors,
            stops,
            unstopped,
            splits,
            unsplit,
        } = self;
        logs.is_empty()
            && wraps.is_empty()
            && senders.is_empty()
            && owed.is_empty()
            && cleared.is_empty()
            && unsent.is_empty()
            && refused.is_empty()
            && sent.is_empty()
            && pins.is_empty()
            && deleted.is_empty()
            && undeleted.is_empty()
            && members.is_empty()
            && unmembered.is_empty()
            && proposed.is_empty()
            && answered.is_empty()
            && joins.is_empty()
            && unjoined.is_empty()
            && minted.is_empty()
            && unminted.is_empty()
            && links.is_empty()
            && unlinked.is_empty()
            && anchors.is_empty()
            && anchored.is_empty()
            && device.is_none()
            && confirmed.is_none()
            && attempt.is_none()
            && heals.is_empty()
            && healed.is_empty()
            && predecessors.is_empty()
            && unpredecessors.is_empty()
            && stops.is_empty()
            && unstopped.is_empty()
            && splits.is_empty()
            && unsplit.is_empty()
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::corrupt(
        "a keyring entry",
        "a keyring entry is not its layout".to_owned(),
    )
}

/// docs/spec/sync/keys.yaml, Condition
#[cold]
#[optimize(size)]
#[inline(never)]
fn opposed() -> StorageError {
    StorageError::Unsatisfiable(
        "a keyring is stopped or split, never both: its store holds the other under this root"
            .to_owned(),
    )
}

fn root_of(bytes: &[u8]) -> Result<[u8; 32], StorageError> {
    <[u8; 32]>::try_from(bytes).map_err(|_| malformed())
}

fn entry_of(values: &mut Values<'_>) -> Result<KeyringEntry, StorageError> {
    let bytes = values.bytes()?.to_vec();
    let count = values.count()?;
    let mut recipients = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = u8::try_from(values.int()?).map_err(|_| malformed())?;
        let member = root_of(values.bytes()?)?;
        let recipient = root_of(values.bytes()?)?;
        recipients.push(KeyringRecipient {
            kind,
            member,
            recipient,
        });
    }
    Ok(KeyringEntry { bytes, recipients })
}

type Visit<'v> = dyn FnMut(Fields<'_>, &[u8]) -> Result<(), StorageError> + 'v;

impl Keys<'_> {
    fn keyrings(&self, tag: u8, principal: &str) -> Key {
        self.table(Table::Keyrings).tag(tag).text(principal)
    }

    pub(crate) fn keyrings_entries(
        &mut self,
        principal: &str,
        root: &[u8; 32],
        from: u64,
        entries: &[KeyringEntry],
    ) {
        for (at, entry) in (from..).zip(entries) {
            let key = self
                .keyrings(ENTRIES, principal)
                .fixed(root)
                .ordinal(at)
                .into_bytes();
            let mut record = Record::with_capacity(entry.bytes.len() + 72 * entry.recipients.len())
                .bytes(&entry.bytes)
                .count(entry.recipients.len());
            for recipient in &entry.recipients {
                record = record
                    .int(i64::from(recipient.kind))
                    .bytes(&recipient.member)
                    .bytes(&recipient.recipient);
            }
            self.write(key, record.into_bytes());
        }
    }

    pub(crate) fn keyrings_wrap(&mut self, principal: &str, wrap: &KeyringWrap) {
        let key = self
            .keyrings(WRAPS, principal)
            .fixed(&wrap.root)
            .fixed(&wrap.key)
            .fixed(&wrap.member)
            .into_bytes();
        let record = Record::with_capacity(wrap.bytes.len() + 40)
            .bytes(&wrap.recipient)
            .bytes(&wrap.bytes);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_sender(&mut self, principal: &str, sender: &KeyringSender) {
        let key = self
            .keyrings(SENDERS, principal)
            .fixed(&sender.root)
            .fixed(&sender.key)
            .text(&sender.sender)
            .into_bytes();
        let record = Record::with_capacity(sender.bytes.len() + 4).bytes(&sender.bytes);
        self.write(key, record.into_bytes());
    }

    fn keyrings_owed_key(&self, principal: &str, owed: &KeyringOwed) -> Key {
        self.keyrings(OWED, principal)
            .ordinal(u64::from(owed.removed))
            .text(&owed.table)
            .text(&owed.row)
            .text(&owed.user)
            .text(&owed.members)
            .text(&owed.member)
            .ordinal(owed.push)
    }

    /// docs/spec/sync/sealer.yaml, Owes
    pub(crate) fn keyrings_owed(&self, principal: &str) -> Result<Vec<KeyringOwed>, StorageError> {
        let mut owed = Vec::new();
        self.keyrings_visit(OWED, principal, &mut |mut fields, bytes| {
            let removed = fields.ordinal()? != 0;
            let table = fields.text()?;
            let row = fields.text()?;
            let user = fields.text()?;
            let members = fields.text()?;
            let member = fields.text()?;
            let push = fields.ordinal()?;
            let mut values = Values::new(bytes);
            owed.push(KeyringOwed {
                table,
                row,
                user,
                verified: values.int()? != 0,
                removed,
                members,
                member,
                push,
                at: u64::try_from(values.int()?).map_err(|_| malformed())?,
                settled: values.int()? != 0,
            });
            Ok(())
        })?;
        Ok(owed)
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(crate) fn keyrings_seals(
        &self,
        principal: &str,
        handles: &BTreeSet<String>,
    ) -> Result<Vec<crate::types::SealEntry>, StorageError> {
        let mut unsent = Vec::new();
        for handle in handles {
            let prefix = self.keyrings(UNSENT, principal).fixed(handle_of(handle)?);
            self.range(
                prefix,
                None,
                lsm::Order::Asc,
                usize::MAX,
                &mut |fields, bytes| unanswered_into(&mut unsent, fields, bytes).map(|()| true),
            )?;
        }
        let mut entries = Vec::new();
        let mut proposed = BTreeSet::new();
        for (root, key, sender) in unsent {
            if proposed.insert(root)
                && let Some(bytes) =
                    self.read(self.keyrings(PROPOSED, principal).fixed(&root).into_bytes())?
            {
                let kept = proposed_of(root, &bytes)?;
                entries.extend(
                    kept.staged
                        .into_iter()
                        .chain([kept.append])
                        .map(|bytes| crate::types::SealEntry { root, bytes }),
                );
            }
            if let Some(bytes) = self.keyrings_record(principal, (root, key, sender))? {
                entries.push(crate::types::SealEntry { root, bytes });
            }
        }
        Ok(entries)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/keys.yaml, Borne
    pub(crate) fn keyrings_unlanded(
        &self,
        principal: &str,
    ) -> Result<BTreeMap<[u8; 32], Vec<Vec<u8>>>, StorageError> {
        let mut held = KeyringsHeld::default();
        self.keyrings_unanswered(principal, &mut held)?;
        let mut roots: BTreeMap<[u8; 32], Vec<Vec<u8>>> = held
            .proposed
            .into_iter()
            .map(|(root, kept)| (root, kept.staged.into_iter().chain([kept.append]).collect()))
            .collect();
        let mut unsent = Vec::new();
        self.keyrings_visit(UNSENT, principal, &mut |mut fields, bytes| {
            fields.fixed(HANDLE_DIGITS)?;
            unanswered_into(&mut unsent, fields, bytes)
        })?;
        for (root, key, sender) in unsent {
            if let Some(bytes) = self.keyrings_record(principal, (root, key, sender))? {
                roots.entry(root).or_default().push(bytes);
            }
        }
        Ok(roots)
    }

    /// docs/spec/storage/outbox.md, Seals
    fn keyrings_record(
        &self,
        principal: &str,
        (root, key, sender): ([u8; 32], [u8; 16], String),
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let at = self
            .keyrings(SENDERS, principal)
            .fixed(&root)
            .fixed(&key)
            .text(&sender)
            .into_bytes();
        let Some(bytes) = self.read(at)? else {
            return Ok(None);
        };
        let record = Values::new(&bytes).bytes()?.to_vec();
        let mut object = value::Object::new();
        object.insert("key", value::Value::Bytes(key.to_vec()));
        object.insert("record", value::Value::Bytes(record));
        object.insert("sender", value::Value::String(sender));
        Ok(Some(value::Value::Object(object).encode()))
    }

    /// docs/spec/storage/outbox.md, Seals
    pub(crate) fn keyrings_unseal(
        &mut self,
        principal: &str,
        entries: &[crate::types::SealEntry],
    ) -> Result<(), StorageError> {
        let mut calls: BTreeMap<[u8; 32], Vec<(&[u8], value::Object)>> = BTreeMap::new();
        for crate::types::SealEntry { root, bytes } in entries {
            let Ok(value::Value::Object(object)) = value::Value::decode(bytes) else {
                return Err(malformed());
            };
            let Some(value::Value::Bytes(record)) = object.get("record") else {
                calls.entry(*root).or_default().push((bytes, object));
                continue;
            };
            let (Some(value::Value::Bytes(key)), Some(value::Value::String(sender))) =
                (object.get("key"), object.get("sender"))
            else {
                return Err(malformed());
            };
            let kept = KeyringSender {
                root: *root,
                key: <[u8; 16]>::try_from(key.as_slice()).map_err(|_| malformed())?,
                sender: sender.clone(),
                bytes: record.clone(),
            };
            let at = self
                .keyrings(SENDERS, principal)
                .fixed(root)
                .fixed(&kept.key)
                .text(&kept.sender)
                .into_bytes();
            if self.read(at)?.is_none() {
                self.keyrings_sender(principal, &kept);
                let unsent = KeyringUnsent {
                    root: *root,
                    key: kept.key,
                    sender: kept.sender,
                };
                self.keyrings_unsent(principal, &unsent, Some(SenderState::Unanswered))?;
            }
        }
        for (root, mut calls) in calls {
            let at = self.keyrings(PROPOSED, principal).fixed(&root).into_bytes();
            if self.read(at)?.is_some() {
                continue;
            }
            let mut entries = Vec::new();
            for (_, call) in &calls {
                let Some(value::Value::Array(each)) = call.get("entries") else {
                    continue;
                };
                for entry in each {
                    let value::Value::Bytes(bytes) = entry else {
                        return Err(malformed());
                    };
                    entries.push(KeyringEntry {
                        bytes: bytes.clone(),
                        recipients: Vec::new(),
                    });
                }
            }
            let Some((append, _)) = calls.pop() else {
                continue;
            };
            self.keyrings_proposed(
                principal,
                &KeyringProposed {
                    root,
                    append: append.to_vec(),
                    entries,
                    owed: Vec::new(),
                    staged: calls.iter().map(|(bytes, _)| bytes.to_vec()).collect(),
                },
            );
        }
        Ok(())
    }

    pub(crate) fn keyrings_owe(&mut self, principal: &str, owed: &KeyringOwed) {
        let key = self.keyrings_owed_key(principal, owed).into_bytes();
        let record = Record::with_capacity(12)
            .int(i64::from(owed.verified))
            .int(i64::try_from(owed.at).unwrap_or(i64::MAX))
            .int(i64::from(owed.settled));
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_clear(&mut self, principal: &str, owed: &KeyringOwed) {
        let key = self.keyrings_owed_key(principal, owed).into_bytes();
        self.delete(key);
    }

    /// docs/spec/sync/keys.yaml, Unfiled
    fn keyrings_unsent_key(
        &self,
        principal: &str,
        unsent: &KeyringUnsent,
    ) -> Result<Key, StorageError> {
        Ok(self
            .keyrings(UNSENT, principal)
            .fixed(handle_of(&unsent.sender)?)
            .fixed(&unsent.root)
            .fixed(&unsent.key)
            .text(&unsent.sender))
    }

    pub(crate) fn keyrings_unsent(
        &mut self,
        principal: &str,
        unsent: &KeyringUnsent,
        standing: Option<SenderState>,
    ) -> Result<(), StorageError> {
        let key = self.keyrings_unsent_key(principal, unsent)?.into_bytes();
        match standing {
            Some(standing) => self.write(key, vec![standing.byte()]),
            None => self.delete(key),
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub(crate) fn keyrings_unsent_any(&self, principal: &str) -> Result<bool, StorageError> {
        let mut any = false;
        self.range(
            self.keyrings(UNSENT, principal),
            None,
            lsm::Order::Asc,
            1,
            &mut |_, _| {
                any = true;
                Ok(false)
            },
        )?;
        Ok(any)
    }

    pub(crate) fn keyrings_pin(&mut self, principal: &str, pin: &KeyringPin) {
        let key = self.keyrings(PINS, principal).text(&pin.user).into_bytes();
        let record = Record::with_capacity(36).bytes(&pin.root);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_deleted(
        &mut self,
        principal: &str,
        deleted: &KeyringDeleted,
        held: bool,
    ) {
        let key = self
            .keyrings(DELETED, principal)
            .text(&deleted.table)
            .text(&deleted.row)
            .text(&deleted.user)
            .into_bytes();
        if held {
            let at = deleted.at.map(|at| i64::try_from(at).unwrap_or(i64::MAX));
            let record = Record::with_capacity(deleted.member.len() + 24)
                .text(&deleted.member)
                .opt_int(at)
                .int(i64::try_from(deleted.queued).unwrap_or(i64::MAX));
            self.write(key, record.into_bytes());
        } else {
            self.delete(key);
        }
    }

    pub(crate) fn keyrings_member(&mut self, principal: &str, member: &KeyringMember, held: bool) {
        let key = self
            .keyrings(MEMBERS, principal)
            .text(&member.members)
            .text(&member.member)
            .into_bytes();
        if held {
            let record = Record::with_capacity(member.audience.len() + member.user.len() + 8)
                .text(&member.audience)
                .text(&member.user);
            self.write(key, record.into_bytes());
        } else {
            self.delete(key);
        }
    }

    pub(crate) fn keyrings_proposed(&mut self, principal: &str, proposed: &KeyringProposed) {
        let key = self
            .keyrings(PROPOSED, principal)
            .fixed(&proposed.root)
            .into_bytes();
        let mut record = Record::with_capacity(proposed.append.len() + 8)
            .bytes(&proposed.append)
            .count(proposed.entries.len());
        for entry in &proposed.entries {
            record = record.bytes(&entry.bytes).count(entry.recipients.len());
            for recipient in &entry.recipients {
                record = record
                    .int(i64::from(recipient.kind))
                    .bytes(&recipient.member)
                    .bytes(&recipient.recipient);
            }
        }
        record = record.count(proposed.owed.len());
        for owed in &proposed.owed {
            record = record
                .text(&owed.table)
                .text(&owed.row)
                .text(&owed.user)
                .text(&owed.members)
                .text(&owed.member)
                .int(i64::from(owed.verified))
                .int(i64::from(owed.removed))
                .int(i64::try_from(owed.push).unwrap_or(i64::MAX))
                .int(i64::try_from(owed.at).unwrap_or(i64::MAX))
                .int(i64::from(owed.settled));
        }
        record = record.count(proposed.staged.len());
        for page in &proposed.staged {
            record = record.bytes(page);
        }
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_join(&mut self, principal: &str, join: &KeyringJoin) {
        let key = self
            .keyrings(JOINS, principal)
            .text(&join.token)
            .into_bytes();
        let record = Record::with_capacity(join.text.len() + 8)
            .text(&join.text)
            .int(i64::from(join.filed));
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_unjoin(&mut self, principal: &str, token: &str) {
        let key = self.keyrings(JOINS, principal).text(token).into_bytes();
        self.delete(key);
    }

    pub(crate) fn keyrings_mint(&mut self, principal: &str, mint: &KeyringMint) {
        let key = self
            .keyrings(MINTS, principal)
            .text(&mint.token)
            .into_bytes();
        let record = Record::with_capacity(mint.table.len() + mint.row.len() + mint.url.len() + 32)
            .text(&mint.table)
            .text(&mint.row)
            .text(&mint.url)
            .bytes(&mint.seed);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_unmint(&mut self, principal: &str, token: &str) {
        let key = self.keyrings(MINTS, principal).text(token).into_bytes();
        self.delete(key);
    }

    pub(crate) fn keyrings_link(&mut self, principal: &str, link: &KeyringLink) {
        let key = self
            .keyrings(LINKS, principal)
            .bytes(&link.invite)
            .into_bytes();
        let record =
            Record::with_capacity(link.table.len() + link.row.len() + link.token.len() + 48)
                .text(&link.table)
                .text(&link.row)
                .bytes(&link.root)
                .text(&link.token);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_unlink(&mut self, principal: &str, invite: &[u8; 32]) {
        let key = self.keyrings(LINKS, principal).bytes(invite).into_bytes();
        self.delete(key);
    }

    pub(crate) fn keyrings_anchor(&mut self, principal: &str, anchor: &KeyringAnchor) {
        let key = self
            .keyrings(ANCHORS, principal)
            .text(&anchor.table)
            .text(&anchor.row)
            .into_bytes();
        let record = Record::with_capacity(12).int(i64::try_from(anchor.past).unwrap_or(i64::MAX));
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_unanchor(&mut self, principal: &str, anchored: &KeyringAudience) {
        let key = self
            .keyrings(ANCHORS, principal)
            .text(&anchored.table)
            .text(&anchored.row)
            .into_bytes();
        self.delete(key);
    }

    pub(crate) fn keyrings_device(&mut self, principal: &str, device: &[u8; 32]) {
        let key = self.keyrings(DEVICE, principal).into_bytes();
        let record = Record::with_capacity(36).bytes(device);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_confirmed(&mut self, principal: &str, root: &[u8; 32]) {
        let key = self.keyrings(CONFIRMED, principal).into_bytes();
        let record = Record::with_capacity(36).bytes(root);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_attempt(&mut self, principal: &str, attempt: &KeyringAttempt) {
        let key = self.keyrings(ATTEMPT, principal).into_bytes();
        match attempt {
            KeyringAttempt::Cleared => self.delete(key),
            KeyringAttempt::Over { token, old } => {
                let record = Record::with_capacity(token.len() + 40)
                    .text(token)
                    .bytes(old);
                self.write(key, record.into_bytes());
            }
        }
    }

    pub(crate) fn keyrings_heal(&mut self, principal: &str, heal: &KeyringHeal) {
        let key = self
            .keyrings(HEALS, principal)
            .text(&heal.table)
            .text(&heal.row)
            .into_bytes();
        let record = Record::with_capacity(72).bytes(&heal.old).bytes(&heal.new);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_healed(&mut self, principal: &str, healed: &KeyringAudience) {
        let key = self
            .keyrings(HEALS, principal)
            .text(&healed.table)
            .text(&healed.row)
            .into_bytes();
        self.delete(key);
    }

    pub(crate) fn keyrings_predecessor(
        &mut self,
        principal: &str,
        predecessor: &KeyringPredecessor,
    ) {
        let key = self
            .keyrings(PREDECESSOR, principal)
            .fixed(&predecessor.device)
            .into_bytes();
        let record =
            Record::with_capacity(12).int(i64::try_from(predecessor.queued).unwrap_or(i64::MAX));
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_unpredecessor(&mut self, principal: &str, device: &[u8; 32]) {
        let key = self
            .keyrings(PREDECESSOR, principal)
            .fixed(device)
            .into_bytes();
        self.delete(key);
    }

    /// docs/spec/sync/keys.yaml, Condition
    pub(crate) fn keyrings_conditions(
        &mut self,
        principal: &str,
        kept: &KeyringsHeld,
    ) -> Result<(), StorageError> {
        for root in &kept.unstopped {
            let key = self.keyrings(STOPS, principal).fixed(root);
            self.delete(key);
        }
        for root in &kept.unsplit {
            let prefix = self.keyrings(SPLITS, principal).fixed(root);
            let end = prefix.end();
            self.delete_range(prefix, end);
        }
        for stop in &kept.stops {
            if self.held(self.keyrings(SPLITS, principal).fixed(&stop.root))? {
                return Err(opposed());
            }
            let key = self.keyrings(STOPS, principal).fixed(&stop.root);
            let record = Record::with_capacity(12).int(i64::from(stop.suite));
            self.write(key, record.into_bytes());
        }
        for split in &kept.splits {
            if self.held(self.keyrings(STOPS, principal).fixed(&split.root))? {
                return Err(opposed());
            }
            let key = self.keyrings(SPLITS, principal).fixed(&split.root);
            self.write(key, Vec::new());
            for signer in &split.apart {
                let key = self
                    .keyrings(SPLITS, principal)
                    .fixed(&split.root)
                    .fixed(signer);
                self.write(key, Vec::new());
            }
        }
        Ok(())
    }

    pub(crate) fn keyrings_answered(&mut self, principal: &str, root: &[u8; 32]) {
        let key = self.keyrings(PROPOSED, principal).fixed(root).into_bytes();
        self.delete(key);
    }

    fn keyrings_visit(
        &self,
        tag: u8,
        principal: &str,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        self.keyrings_under(self.keyrings(tag, principal), visit)
    }

    fn keyrings_under(&self, prefix: Key, visit: &mut Visit<'_>) -> Result<(), StorageError> {
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, bytes| {
                #[cfg(feature = "counters")]
                crate::RINGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                visit(fields, bytes).map(|()| true)
            },
        )
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub(crate) fn keyrings_unsent_roots(
        &self,
        principal: &str,
        handle: &str,
    ) -> Result<Vec<([u8; 32], SenderState)>, StorageError> {
        let prefix = self.keyrings(UNSENT, principal).fixed(handle_of(handle)?);
        let mut roots = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                roots.push((root_of(fields.fixed(32)?)?, SenderState::decode(bytes)?));
                Ok(true)
            },
        )?;
        Ok(roots)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn keyrings_rooted(
        &self,
        principal: &str,
        root: &[u8; 32],
    ) -> Result<KeyringsHeld, StorageError> {
        let mut held = KeyringsHeld::default();
        self.keyrings_under(
            self.keyrings(ENTRIES, principal).fixed(root),
            &mut |_, bytes| entry_into(&mut held, *root, bytes),
        )?;
        self.keyrings_under(
            self.keyrings(SENDERS, principal).fixed(root),
            &mut |fields, bytes| sender_into(&mut held, *root, fields, bytes),
        )?;
        Ok(held)
    }

    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/principles.yaml, Cost
    pub(crate) fn keyrings_wrapped(
        &self,
        principal: &str,
        (root, key): (&[u8; 32], &[u8; 16]),
    ) -> Result<Option<KeyringWrap>, StorageError> {
        let mut last = None;
        self.range(
            self.keyrings(WRAPS, principal).fixed(root).fixed(key),
            None,
            lsm::Order::Desc,
            1,
            &mut |fields, bytes| {
                last = Some(wrap_of((*root, *key), fields, bytes)?);
                Ok(true)
            },
        )?;
        Ok(last)
    }

    pub(crate) fn keyrings_held(&self, principal: &str) -> Result<KeyringsHeld, StorageError> {
        let mut held = KeyringsHeld::default();
        self.keyrings_visit(ENTRIES, principal, &mut |mut fields, bytes| {
            entry_into(&mut held, root_of(fields.fixed(32)?)?, bytes)
        })?;
        self.keyrings_visit(WRAPS, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
            held.wraps.push(wrap_of((root, key), fields, bytes)?);
            Ok(())
        })?;
        self.keyrings_visit(SENDERS, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            sender_into(&mut held, root, fields, bytes)
        })?;
        held.owed = self.keyrings_owed(principal)?;
        self.keyrings_visit(UNSENT, principal, &mut |mut fields, bytes| {
            fields.fixed(HANDLE_DIGITS)?;
            let root = root_of(fields.fixed(32)?)?;
            let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
            let record = KeyringUnsent {
                root,
                key,
                sender: fields.text()?,
            };
            // docs/spec/sync/keys.yaml, Unfiled; docs/spec/storage/end.md, Corrupt
            let named = (record.root, record.key, record.sender.as_str());
            held.senders
                .binary_search_by(|held| (held.root, held.key, held.sender.as_str()).cmp(&named))
                .map_err(|_| malformed())?;
            match SenderState::decode(bytes)? {
                SenderState::Unanswered => held.unsent.push(record),
                SenderState::Refused => held.refused.push(record),
            }
            Ok(())
        })?;
        self.keyrings_visit(PINS, principal, &mut |mut fields, bytes| {
            held.pins.push(KeyringPin {
                user: fields.text()?,
                root: root_of(Values::new(bytes).bytes()?)?,
            });
            Ok(())
        })?;
        self.keyrings_unanswered(principal, &mut held)?;
        self.keyrings_members(principal, &mut held)?;
        self.keyrings_joins(principal, &mut held)?;
        Ok(held)
    }

    fn keyrings_joins(&self, principal: &str, held: &mut KeyringsHeld) -> Result<(), StorageError> {
        self.keyrings_visit(JOINS, principal, &mut |mut fields, bytes| {
            let token = fields.text()?;
            let mut values = Values::new(bytes);
            held.joins.push(KeyringJoin {
                token,
                text: values.text()?,
                filed: values.int()? != 0,
            });
            Ok(())
        })?;
        self.keyrings_visit(MINTS, principal, &mut |mut fields, bytes| {
            let token = fields.text()?;
            let mut values = Values::new(bytes);
            held.minted.push(KeyringMint {
                token,
                table: values.text()?,
                row: values.text()?,
                url: values.text()?,
                seed: <[u8; 16]>::try_from(values.bytes()?).map_err(|_| malformed())?,
            });
            Ok(())
        })?;
        self.keyrings_visit(LINKS, principal, &mut |mut fields, bytes| {
            let invite = root_of(&fields.bytes()?)?;
            let mut values = Values::new(bytes);
            held.links.push(KeyringLink {
                invite,
                table: values.text()?,
                row: values.text()?,
                root: root_of(values.bytes()?)?,
                token: values.text()?,
            });
            Ok(())
        })?;
        self.keyrings_visit(ANCHORS, principal, &mut |mut fields, bytes| {
            held.anchors.push(KeyringAnchor {
                table: fields.text()?,
                row: fields.text()?,
                past: u64::try_from(Values::new(bytes).int()?).map_err(|_| malformed())?,
            });
            Ok(())
        })?;
        self.keyrings_visit(DEVICE, principal, &mut |_, bytes| {
            held.device = Some(root_of(Values::new(bytes).bytes()?)?);
            Ok(())
        })?;
        self.keyrings_visit(CONFIRMED, principal, &mut |_, bytes| {
            held.confirmed = Some(root_of(Values::new(bytes).bytes()?)?);
            Ok(())
        })?;
        self.keyrings_visit(ATTEMPT, principal, &mut |_, bytes| {
            let mut values = Values::new(bytes);
            held.attempt = Some(KeyringAttempt::Over {
                token: values.text()?,
                old: root_of(values.bytes()?)?,
            });
            Ok(())
        })?;
        self.keyrings_visit(HEALS, principal, &mut |mut fields, bytes| {
            let (table, row) = (fields.text()?, fields.text()?);
            let mut values = Values::new(bytes);
            held.heals.push(KeyringHeal {
                table,
                row,
                old: root_of(values.bytes()?)?,
                new: root_of(values.bytes()?)?,
            });
            Ok(())
        })?;
        self.keyrings_visit(PREDECESSOR, principal, &mut |mut fields, bytes| {
            held.predecessors.push(KeyringPredecessor {
                device: root_of(fields.fixed(32)?)?,
                queued: u64::try_from(Values::new(bytes).int()?).map_err(|_| malformed())?,
            });
            Ok(())
        })?;
        self.keyrings_visit(STOPS, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            let mut values = Values::new(bytes);
            held.stops.push(KeyringStop {
                root,
                suite: u32::try_from(values.int()?).map_err(|_| malformed())?,
            });
            Ok(())
        })?;
        self.keyrings_visit(SPLITS, principal, &mut |mut fields, _| {
            let root = root_of(fields.fixed(32)?)?;
            if fields.rest().is_empty() {
                held.splits.push(KeyringSplit {
                    root,
                    apart: Vec::new(),
                });
                return Ok(());
            }
            let signer = root_of(fields.fixed(32)?)?;
            let split = held.splits.last_mut().filter(|split| split.root == root);
            split.ok_or_else(malformed)?.apart.push(signer);
            Ok(())
        })
    }

    pub(crate) fn keyrings_unanswered(
        &self,
        principal: &str,
        held: &mut KeyringsHeld,
    ) -> Result<(), StorageError> {
        self.keyrings_visit(PROPOSED, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            held.proposed.insert(root, proposed_of(root, bytes)?);
            Ok(())
        })
    }

    fn keyrings_members(
        &self,
        principal: &str,
        held: &mut KeyringsHeld,
    ) -> Result<(), StorageError> {
        self.keyrings_visit(DELETED, principal, &mut |mut fields, bytes| {
            let (table, row, user) = (fields.text()?, fields.text()?, fields.text()?);
            let mut values = Values::new(bytes);
            let member = values.text()?;
            let at = values
                .opt_int()?
                .map(|at| u64::try_from(at).map_err(|_| malformed()))
                .transpose()?;
            let queued = u64::try_from(values.int()?).map_err(|_| malformed())?;
            held.deleted.push(KeyringDeleted {
                table,
                row,
                user,
                member,
                at,
                queued,
            });
            Ok(())
        })?;
        self.keyrings_visit(MEMBERS, principal, &mut |mut fields, bytes| {
            let (members, member) = (fields.text()?, fields.text()?);
            let mut values = Values::new(bytes);
            held.members.push(KeyringMember {
                members,
                member,
                audience: values.text()?,
                user: values.text()?,
            });
            Ok(())
        })?;
        Ok(())
    }

    pub(crate) fn keyrings_length(
        &self,
        principal: &str,
        root: &[u8; 32],
    ) -> Result<u64, StorageError> {
        let prefix = self.keyrings(ENTRIES, principal).fixed(root);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let mut length = 0;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Desc,
            1,
            &mut |key, _| {
                length = Fields::new(key, lower.len())
                    .ordinal()
                    .map_or_default(|at| at + 1);
                ControlFlow::Break(())
            },
        )?;
        Ok(length)
    }
}

fn entry_into(held: &mut KeyringsHeld, root: [u8; 32], bytes: &[u8]) -> Result<(), StorageError> {
    let entry = entry_of(&mut Values::new(bytes))?;
    match held.logs.last_mut() {
        Some((last, entries)) if *last == root => entries.push(entry),
        _ => held.logs.push((root, vec![entry])),
    }
    Ok(())
}

fn wrap_of(
    (root, key): ([u8; 32], [u8; 16]),
    mut fields: Fields<'_>,
    bytes: &[u8],
) -> Result<KeyringWrap, StorageError> {
    let member = root_of(fields.fixed(32)?)?;
    let mut values = Values::new(bytes);
    let recipient = root_of(values.bytes()?)?;
    Ok(KeyringWrap {
        root,
        key,
        member,
        recipient,
        bytes: values.bytes()?.to_vec(),
    })
}

fn unanswered_into(
    unsent: &mut Vec<([u8; 32], [u8; 16], String)>,
    mut fields: Fields<'_>,
    state: &[u8],
) -> Result<(), StorageError> {
    if SenderState::decode(state)? == SenderState::Unanswered {
        let root = root_of(fields.fixed(32)?)?;
        let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
        unsent.push((root, key, fields.text()?));
    }
    Ok(())
}

fn proposed_of(root: [u8; 32], bytes: &[u8]) -> Result<KeyringProposed, StorageError> {
    let mut values = Values::new(bytes);
    let append = values.bytes()?.to_vec();
    let count = values.count()?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        entries.push(entry_of(&mut values)?);
    }
    let count = values.count()?;
    let mut owed = Vec::with_capacity(count);
    let number = |at: i64| u64::try_from(at).map_err(|_| malformed());
    for _ in 0..count {
        owed.push(KeyringOwed {
            table: values.text()?,
            row: values.text()?,
            user: values.text()?,
            members: values.text()?,
            member: values.text()?,
            verified: values.int()? != 0,
            removed: values.int()? != 0,
            push: number(values.int()?)?,
            at: number(values.int()?)?,
            settled: values.int()? != 0,
        });
    }
    let count = values.count()?;
    let mut staged = Vec::with_capacity(count);
    for _ in 0..count {
        staged.push(values.bytes()?.to_vec());
    }
    Ok(KeyringProposed {
        root,
        append,
        entries,
        owed,
        staged,
    })
}

fn sender_into(
    held: &mut KeyringsHeld,
    root: [u8; 32],
    mut fields: Fields<'_>,
    bytes: &[u8],
) -> Result<(), StorageError> {
    let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
    let sender = fields.text()?;
    held.senders.push(KeyringSender {
        root,
        key,
        sender,
        bytes: Values::new(bytes).bytes()?.to_vec(),
    });
    Ok(())
}
