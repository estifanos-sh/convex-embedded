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
//!   and Paged);
//! - joins: `[Keyrings][9][principal][token]` → the invite's text, whether filing it starts the
//!   user over, and whether the deployment kept it: a join this device filed, held until its
//!   `Invited` is ordered or it ends (docs/spec/sync/keys.yaml, Invited, Unlock);
//! - links: `[Keyrings][10][principal][table][row]` → the inviter root an invite text this device
//!   unlocked pinned for that audience alone (docs/spec/sync/keys.yaml, Trusted);
//! - anchors: `[Keyrings][11][principal][table][row]` → nothing: a keyless audience a removal of a
//!   device of this account owes an `Anchor{}` (docs/spec/sync/keys.yaml, Anchored);
//! - device: `[Keyrings][12][principal]` → the public key of the device the partition's keys were
//!   last held under, so a store a new device opens names its predecessor
//!   (docs/spec/sync/keys.yaml, Slot);
//! - confirmed: `[Keyrings][13][principal]` → the account root whose recovery code this device
//!   showed and the user typed back: none is shown for it again, its slot kept
//!   (docs/spec/sync/keys.yaml, Recovery);
//! - heals: `[Keyrings][14][principal][table][row]` → the root this account's own add used there
//!   and the root a direct pin names, until the pinned root's `Add` is ordered
//!   (docs/spec/sync/keys.yaml, Added);
//! - predecessors: `[Keyrings][15][principal][device]` → the newest commit sequence the queue
//!   held at the open that found the restore's predecessor `device`, one for each device the
//!   keys were held under whose `Remove` is not yet ordered, so a second restore before the
//!   first's `Remove` lands removes both (docs/spec/sync/keys.yaml, Slot);
//! - mints: `[Keyrings][16][principal][token]` → the audience row, the url and the seed of an
//!   invite whose link this device shared, kept from before the share until its `Invite` is
//!   ordered or its refusal answered, so a restart registers that link and no other
//!   (docs/spec/sync/keys.yaml, Invited). Like a join's text, the seed is held unwrapped until then.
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
/// the audience log's length `at` the device held then, none while it held no log, and the newest
/// commit sequence its queued pushes held then, past which a record waits on the `Remove` it owes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringDeleted {
    pub table: String,
    pub row: String,
    pub user: String,
    pub member: String,
    pub at: Option<u64>,
    pub queued: u64,
}

/// A join this device filed of the invite `token`: its text, whether it starts the user over, and
/// whether the deployment kept it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringJoin {
    pub token: String,
    pub text: String,
    pub over: bool,
    pub filed: bool,
}

/// An invite this device minted and shared, until its `Invite` is ordered or refused: its token,
/// the audience row `row` of `table`, the url its link carries and its seed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringMint {
    pub token: String,
    pub table: String,
    pub row: String,
    pub url: String,
    pub seed: [u8; 16],
}

/// The inviter root an invite text pinned for the audience row `row` of `table` alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringLink {
    pub table: String,
    pub row: String,
    pub root: [u8; 32],
}

/// A heal of the audience row `row` of `table`: the root this account's own add used and the root
/// a direct pin names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringHeal {
    pub table: String,
    pub row: String,
    pub old: [u8; 32],
    pub new: [u8; 32],
}

/// A restore's predecessor device and the newest commit sequence its open found queued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringPredecessor {
    pub device: [u8; 32],
    pub queued: u64,
}

/// An audience row, by its table and row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringAudience {
    pub table: String,
    pub row: String,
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

/// docs/spec/sync/keys.yaml, Split
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyringStop {
    pub root: [u8; 32],
    pub tip: Option<[u8; 32]>,
    pub suite: u32,
}

/// docs/spec/sync/keys.yaml, Split, Succeeded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyringSplit {
    pub root: [u8; 32],
    pub apart: Vec<[u8; 32]>,
}

/// Everything a principal's partition holds of its keyrings: each log in entry order, by root.
/// Kept, `cleared`, `sent`, `undeleted`, `unmembered`, `answered`, `unjoined`, `unminted`,
/// `anchored`, `unstopped` and `unsplit` name the owes, unsent marks, pending deletes, membership
/// rows, unanswered appends, joins, mints, anchors, stops and splits that end; a kept split names
/// the signers held against it since the last.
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
    pub joins: Vec<KeyringJoin>,
    pub unjoined: Vec<String>,
    pub minted: Vec<KeyringMint>,
    pub unminted: Vec<String>,
    pub links: Vec<KeyringLink>,
    pub anchors: Vec<KeyringAudience>,
    pub anchored: Vec<KeyringAudience>,
    pub device: Option<[u8; 32]>,
    pub confirmed: Option<[u8; 32]>,
    pub heals: Vec<KeyringHeal>,
    pub healed: Vec<KeyringAudience>,
    pub predecessors: Vec<KeyringPredecessor>,
    pub unpredecessors: Vec<[u8; 32]>,
    pub stops: Vec<KeyringStop>,
    pub unstopped: Vec<[u8; 32]>,
    pub splits: Vec<KeyringSplit>,
    pub unsplit: Vec<[u8; 32]>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> StorageError {
    StorageError::IncompatibleStore("a keyring entry is not its layout".to_owned())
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
        let record = Record::with_capacity(join.text.len() + 12)
            .text(&join.text)
            .int(i64::from(join.over))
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
            .text(&link.table)
            .text(&link.row)
            .into_bytes();
        let record = Record::with_capacity(36).bytes(&link.root);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn keyrings_anchor(
        &mut self,
        principal: &str,
        anchor: &KeyringAudience,
        held: bool,
    ) {
        let key = self
            .keyrings(ANCHORS, principal)
            .text(&anchor.table)
            .text(&anchor.row)
            .into_bytes();
        if held {
            self.write(key, Vec::new());
        } else {
            self.delete(key);
        }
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

    /// docs/spec/sync/keys.yaml, Condition: the stops and splits `kept` ends gone, a split with
    /// every signer held against it, then those it begins kept, so one ended and begun again in
    /// a turn stands. A root holds a stop or a split, never both: the second is refused.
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
            let record = Record::with_capacity(48)
                .int(i64::from(stop.suite))
                .opt_bytes(stop.tip.as_ref().map(<[u8; 32]>::as_slice));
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

    /// docs/spec/sync/keys.yaml, Ordered: whether `principal`'s partition holds a sender record of
    /// this device's that the deployment has not answered: one seek.
    pub(crate) fn keyrings_unsent_held(&self, principal: &str) -> Result<bool, StorageError> {
        let prefix = self.keyrings(UNSENT, principal);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let mut held = false;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            1,
            &mut |_, _| {
                held = true;
                ControlFlow::Break(())
            },
        )?;
        Ok(held)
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
        self.keyrings_joins(principal, &mut held)?;
        Ok(held)
    }

    /// The joins, mints, link pins, owed anchors and the device key `principal`'s partition holds,
    /// into `held`.
    fn keyrings_joins(&self, principal: &str, held: &mut KeyringsHeld) -> Result<(), StorageError> {
        self.keyrings_visit(JOINS, principal, &mut |mut fields, bytes| {
            let token = fields.text()?;
            let mut values = Values::new(bytes);
            held.joins.push(KeyringJoin {
                token,
                text: values.text()?,
                over: values.int()? != 0,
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
            let (table, row) = (fields.text()?, fields.text()?);
            held.links.push(KeyringLink {
                table,
                row,
                root: root_of(Values::new(bytes).bytes()?)?,
            });
            Ok(())
        })?;
        self.keyrings_visit(ANCHORS, principal, &mut |mut fields, _| {
            held.anchors.push(KeyringAudience {
                table: fields.text()?,
                row: fields.text()?,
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
                tip: values.opt_bytes()?.map(root_of).transpose()?,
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
