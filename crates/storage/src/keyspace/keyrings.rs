//! The keyrings a device holds, each as the deployment answered it and the device verified it
//! (docs/spec/sync/keys.yaml, Held), under the partition key of the principal they were read for:
//!
//! - entries: `[Keyrings][0][principal][root][at]` → the entry's bytes, then each recipient a
//!   `Key` entry's wraps went to: its kind, member and X25519 recipient;
//! - wraps: `[Keyrings][1][principal][root][key][member]` → the recipient and the wrap's bytes;
//! - senders: `[Keyrings][2][principal][root][key][sender]` → the sender record's bytes;
//! - owed: `[Keyrings][3][principal][removed][table][row][user][members][member][push]` → whether
//!   the membership is `verified`, the audience log's length when it was owed, and whether it is
//!   settled: a membership this device's own commit inserted into or deleted from the membership
//!   table `members` as its row `member`, in the queued push of commit sequence `push`, owed until
//!   its `Add` or `Remove` is ordered, then kept settled while that push is queued
//!   (docs/spec/sync/keys.yaml, Added, Ordered);
//! - unsent: `[Keyrings][4][principal][root][key][sender]` → nothing: this device's own sender
//!   record the deployment has not answered, sent again at each open;
//! - pins: `[Keyrings][5][principal][user]` → the account root this device first took for
//!   another user, never moved (docs/spec/sync/keys.yaml, Appended, Trusted).
//! - deleted: `[Keyrings][6][principal][table][row][user]` → the membership row delivered deleted
//!   and the audience log's length when it was, none while no log was held: nothing is sealed to
//!   that audience until its log removes the user past that length (docs/spec/sync/keys.yaml,
//!   Added);
//! - members: `[Keyrings][7][principal][members][member]` → the audience row and user the membership
//!   row `member` of the membership table `members` named as this device last held it, so a delete
//!   delivered after a restart still names its user;
//! - proposed: `[Keyrings][8][principal][root]` → this device's append to the audience log `root`
//!   the deployment has not answered, as it sent it, each of its entries' recipients, the owes it
//!   settles, and each page staging its generation ahead of it: sent again, pages first, at the
//!   next open, so a restart signs nothing else on that tip (docs/spec/sync/keys.yaml, Succeeded
//!   and Paged).
//!
//! No key a wrap or a sender record holds is kept opened: the device unwraps them under its own
//! key at each open, so a store copied without its slot opens nothing.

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

/// One member a generation was wrapped to, as a `Key` entry's members commitment covers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringRecipient {
    pub kind: u8,
    pub member: [u8; 32],
    pub recipient: [u8; 32],
}

/// One entry of a keyring's log, with the recipients the deployment filed beside a `Key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringEntry {
    pub bytes: Vec<u8>,
    pub recipients: Vec<KeyringRecipient>,
}

/// A generation's wrap to one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringWrap {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub member: [u8; 32],
    pub recipient: [u8; 32],
    pub bytes: Vec<u8>,
}

/// A generation's sender record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringSender {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub sender: String,
    pub bytes: Vec<u8>,
}

/// A membership this device owes its audience's keyring: an `Add` of `user`, or its `Remove`, from
/// the row `member` of the membership table `members`, by the commit sequence `push` of the queued
/// push that owed it (0 for none); `at` is the audience log's length the device held when it owed
/// it, and a settled one is ordered already.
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

/// One of this device's sender records, by where the store holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringUnsent {
    pub root: [u8; 32],
    pub key: [u8; 16],
    pub sender: String,
}

/// The account root this device pinned for `user`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringPin {
    pub user: String,
    pub root: [u8; 32],
}

/// A user whose membership row `member` of the audience row `row` of `table` was delivered deleted,
/// and the audience log's length `at` the device held then, none while it held no log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringDeleted {
    pub table: String,
    pub row: String,
    pub user: String,
    pub member: String,
    pub at: Option<u64>,
}

/// The audience row and user the membership row `member` of the membership table `members` named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringMember {
    pub members: String,
    pub member: String,
    pub audience: String,
    pub user: String,
}

/// This device's unanswered append to the audience log `root`: its arguments as it sent them,
/// value-encoded, its entries with the recipients a `Key` among them names, the owes it settles
/// once ordered, and the arguments of each page staging its `Key`'s generation ahead of it, in the
/// order they are sent (docs/spec/sync/keys.yaml, Paged).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringProposed {
    pub root: [u8; 32],
    pub append: Vec<u8>,
    pub entries: Vec<KeyringEntry>,
    pub owed: Vec<KeyringOwed>,
    pub staged: Vec<Vec<u8>>,
}

/// Everything a principal's partition holds of its keyrings: each log in entry order, by root.
/// Kept, `cleared`, `sent`, `undeleted`, `unmembered` and `answered` name the owes, unsent marks,
/// pending deletes, membership rows and unanswered appends that end.
#[derive(Default, Debug)]
pub struct KeyringsHeld {
    pub logs: Vec<([u8; 32], Vec<KeyringEntry>)>,
    pub wraps: Vec<KeyringWrap>,
    pub senders: Vec<KeyringSender>,
    pub owed: Vec<KeyringOwed>,
    pub cleared: Vec<KeyringOwed>,
    pub unsent: Vec<KeyringUnsent>,
    pub sent: Vec<KeyringUnsent>,
    pub pins: Vec<KeyringPin>,
    pub deleted: Vec<KeyringDeleted>,
    pub undeleted: Vec<KeyringDeleted>,
    pub members: Vec<KeyringMember>,
    pub unmembered: Vec<KeyringMember>,
    pub proposed: Vec<KeyringProposed>,
    pub answered: Vec<[u8; 32]>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::IncompatibleStore("a keyring entry is not its layout".to_owned())
}

fn root_of(bytes: &[u8]) -> Result<[u8; 32], StorageError> {
    <[u8; 32]>::try_from(bytes).map_err(|_| malformed())
}

/// One entry's bytes and the recipients a `Key` entry's wraps went to, as a record holds them.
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

/// What each held entry under one tag is handed: its key's fields past the partition, its bytes.
type Visit<'v> = dyn FnMut(Fields<'_>, &[u8]) -> Result<(), StorageError> + 'v;

impl Keys<'_> {
    fn keyrings(&self, tag: u8, principal: &str) -> Key {
        self.table(Table::Keyrings).tag(tag).text(principal)
    }

    /// Keeps `entries` of the log `root` from its entry `from`, each one the store holds already
    /// left as it is.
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

    fn keyrings_unsent_key(&self, principal: &str, unsent: &KeyringUnsent) -> Key {
        self.keyrings(UNSENT, principal)
            .fixed(&unsent.root)
            .fixed(&unsent.key)
            .text(&unsent.sender)
    }

    pub(crate) fn keyrings_unsent(&mut self, principal: &str, unsent: &KeyringUnsent, held: bool) {
        let key = self.keyrings_unsent_key(principal, unsent).into_bytes();
        if held {
            self.write(key, Vec::new());
        } else {
            self.delete(key);
        }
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
            let record = Record::with_capacity(deleted.member.len() + 16)
                .text(&deleted.member)
                .opt_int(at);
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

    pub(crate) fn keyrings_answered(&mut self, principal: &str, root: &[u8; 32]) {
        let key = self.keyrings(PROPOSED, principal).fixed(root).into_bytes();
        self.delete(key);
    }

    /// Each entry under `tag` in `principal`'s partition, its key's fields past the partition.
    fn keyrings_visit(
        &self,
        tag: u8,
        principal: &str,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self.keyrings(tag, principal);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let skip = lower.len();
        let mut failed = None;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| match visit(Fields::new(key, skip), bytes) {
                Ok(()) => ControlFlow::Continue(()),
                Err(error) => {
                    failed = Some(error);
                    ControlFlow::Break(())
                }
            },
        )?;
        failed.map_or(Ok(()), Err)
    }

    /// Every log, wrap and sender record `principal`'s partition holds.
    pub(crate) fn keyrings_held(&self, principal: &str) -> Result<KeyringsHeld, StorageError> {
        let mut held = KeyringsHeld::default();
        self.keyrings_visit(ENTRIES, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            let entry = entry_of(&mut Values::new(bytes))?;
            match held.logs.last_mut() {
                Some((last, entries)) if *last == root => entries.push(entry),
                _ => held.logs.push((root, vec![entry])),
            }
            Ok(())
        })?;
        self.keyrings_visit(WRAPS, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
            let member = root_of(fields.fixed(32)?)?;
            let mut values = Values::new(bytes);
            let recipient = root_of(values.bytes()?)?;
            held.wraps.push(KeyringWrap {
                root,
                key,
                member,
                recipient,
                bytes: values.bytes()?.to_vec(),
            });
            Ok(())
        })?;
        self.keyrings_visit(SENDERS, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
            let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
            let sender = fields.text()?;
            held.senders.push(KeyringSender {
                root,
                key,
                sender,
                bytes: Values::new(bytes).bytes()?.to_vec(),
            });
            Ok(())
        })?;
        self.keyrings_visit(OWED, principal, &mut |mut fields, bytes| {
            let removed = fields.ordinal()? != 0;
            let table = fields.text()?;
            let row = fields.text()?;
            let user = fields.text()?;
            let members = fields.text()?;
            let member = fields.text()?;
            let push = fields.ordinal()?;
            let mut values = Values::new(bytes);
            held.owed.push(KeyringOwed {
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
        self.keyrings_visit(UNSENT, principal, &mut |mut fields, _| {
            let root = root_of(fields.fixed(32)?)?;
            let key = <[u8; 16]>::try_from(fields.fixed(16)?).map_err(|_| malformed())?;
            held.unsent.push(KeyringUnsent {
                root,
                key,
                sender: fields.text()?,
            });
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
        Ok(held)
    }

    /// The appends to an audience's log `principal`'s partition holds unanswered, into `held`.
    fn keyrings_unanswered(
        &self,
        principal: &str,
        held: &mut KeyringsHeld,
    ) -> Result<(), StorageError> {
        self.keyrings_visit(PROPOSED, principal, &mut |mut fields, bytes| {
            let root = root_of(fields.fixed(32)?)?;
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
            held.proposed.push(KeyringProposed {
                root,
                append,
                entries,
                owed,
                staged,
            });
            Ok(())
        })
    }

    /// The pending deletes and membership rows `principal`'s partition holds, into `held`.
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
            held.deleted.push(KeyringDeleted {
                table,
                row,
                user,
                member,
                at,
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

    /// How many entries of the log `root` the partition holds.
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
