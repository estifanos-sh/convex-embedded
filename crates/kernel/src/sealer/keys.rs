//! docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Holdings, Opened

mod acts;
mod answers;
mod invites;
mod owed;
mod paged;
mod reads;
mod reappends;
mod records;
mod rekeys;
mod relinks;
mod removals;
mod roots;
mod rows;
mod seals;
mod senders;
mod tips;
mod unordered;
mod verify;

use std::collections::{BTreeMap, BTreeSet};

use binding::{Failure, KeysRing};
use remote::link::room;
pub(crate) use seal::layout::Public;
use seal::layout::{Anchor, Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use seal::{
    Bound, Code, Device, Entropy, HANDLE, Held, Holder, KEY_ID, Key, Log, Recipient, Under,
};
use storage::{
    KeyringDeleted, KeyringEntry, KeyringOwed, KeyringPin, KeyringProposed, KeyringRecipient,
    KeyringSender, KeyringSplit, KeyringStop, KeyringUnsent, KeyringWrap, KeyringsHeld,
    StorageError,
};
use value::{Digest, Hex, Object, RowId, Value, Writer};

use crate::sealer::Seatings;
use crate::stamped::{Stamped, Stamps};
pub(crate) use acts::{Listed, Moved, Read, Status, Unverified, Wanted};
pub(crate) use answers::Appended;
pub use invites::Share;
pub(crate) use owed::kept_calls;
pub(crate) use roots::{Barred, unfiled_row};

/// docs/spec/sync/sealer.yaml, Asked
const PAGE: i64 = 256;

/// docs/spec/fields/sealed.yaml, Unkeyed
pub(crate) enum Unopened {
    /// docs/spec/fields/sealed.yaml, Unkeyed
    Unloaded,
    /// docs/spec/fields/sealed.yaml, Unkeyed
    Unheld(&'static str),
    Forged,
    /// docs/spec/sync/keys.yaml, Sender
    Lacked(Under),
    /// docs/spec/fields/sealed.yaml, Suited
    Unsuited(u32),
}

/// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Withheld
pub(crate) type Lacked = (String, String, Under);

/// docs/spec/sync/sealer.yaml, Holdings
#[derive(Default)]
struct Holdings {
    accounts: BTreeMap<Digest, Log>,
    tips: BTreeMap<Digest, Digest>,
    devices: BTreeMap<[u8; 32], BTreeSet<Digest>>,
    recipients: BTreeMap<[u8; KEY_ID], Vec<Recipient>>,
    answered: BTreeMap<Digest, u64>,
    stopped: BTreeSet<Digest>,
}

impl Holdings {
    /// docs/spec/sync/seal.yaml, Published
    fn public(&self, account: &Digest, name: &[u8; 32]) -> Result<Public, seal::SealError> {
        self.accounts
            .get(account)
            .and_then(|log| log.public(name))
            .cloned()
            .ok_or(seal::SealError::Malformed(
                "a recipient no held log publishes",
            ))
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/sealer.yaml, Holdings
    fn index(&mut self, root: &Digest, from: u64) {
        let Some(log) = self.accounts.get(root) else {
            return;
        };
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        for tip in log.digests().get(from..).into_iter().flatten() {
            self.tips.insert(*tip, *root);
        }
        for device in log.devices() {
            self.devices.entry(*device).or_default().insert(*root);
        }
    }
}

impl Held for Holdings {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.recipients.get(key).map(Vec::as_slice)
    }

    fn holders(&self, device: &[u8; 32]) -> Vec<Digest> {
        self.devices
            .get(device)
            .map_or_default(|roots| roots.iter().copied().collect())
    }

    fn anchored(&self, tip: &Digest) -> Option<&Log> {
        self.accounts.get(self.tips.get(tip)?)
    }

    fn read(&self, root: &Digest) -> bool {
        self.stopped.contains(root)
            || self.answered.get(root).is_some_and(|answered| {
                self.accounts
                    .get(root)
                    .is_some_and(|log| log.length() >= *answered)
            })
    }
}

/// docs/spec/sync/sealer.yaml, Holdings
#[derive(Default)]
struct Ring {
    entries: Vec<Entry>,
    stored: Vec<KeyringEntry>,
    log: Option<Log>,
    /// docs/spec/sync/sealer.yaml, Holdings
    named: BTreeSet<Digest>,
    /// docs/spec/sync/sealer.yaml, Holdings
    filed: Vec<([u8; KEY_ID], Vec<Recipient>)>,
    /// docs/spec/sync/keys.yaml, Staged
    reading: BTreeMap<[u8; KEY_ID], paged::Unfiled>,
    /// docs/spec/sync/keys.yaml, Ordered
    proposed: Option<Proposed>,
    /// docs/spec/sync/sealer.yaml, Holdings
    ordered: Option<Ordered>,
    /// docs/spec/sync/sealer.yaml, Holdings
    behind: u64,
    /// docs/spec/sync/keys.yaml, Held
    kept: usize,
    /// docs/spec/sync/keys.yaml, Split
    condition: Condition,
    /// docs/spec/sync/keys.yaml, Succeeded
    answered: Option<(u64, Digest)>,
}

/// docs/spec/sync/keys.yaml, Condition
enum Condition {
    /// docs/spec/sync/sealer.yaml, Asked
    Active(paged::Paged),
    /// docs/spec/sync/keys.yaml, Succeeded
    Split { apart: BTreeSet<[u8; 32]> },
    /// docs/spec/fields/sealed.yaml, Suited
    Unsuited(u32),
}

impl Default for Condition {
    fn default() -> Self {
        Self::Active(paged::Paged::default())
    }
}

/// docs/spec/sync/keys.yaml, Ordered
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    Out(u64),
    /// docs/spec/sync/remote.yaml, Ended
    Lapsed(u64),
}

/// docs/spec/sync/sealer.yaml, Holdings
struct Proposed {
    /// docs/spec/sync/keys.yaml, Ordered
    sent: Sent,
    /// docs/spec/sync/keys.yaml, Ordered, Paged
    calls: Vec<Object>,
    prev: Digest,
    tip: Digest,
    /// docs/spec/sync/sealer.yaml, Holdings
    length: u64,
    entries: Vec<KeyringEntry>,
    owed: Vec<Owed>,
    generation: Generation,
}

impl Proposed {
    /// docs/spec/sync/keys.yaml, Ordered
    fn out(
        appended: u64,
        calls: Vec<Object>,
        (prev, tip): (Digest, Digest),
        length: u64,
        entries: Vec<KeyringEntry>,
    ) -> Self {
        Self {
            sent: Sent::Out(appended),
            calls,
            prev,
            tip,
            length,
            entries,
            owed: Vec::new(),
            generation: Generation::Kept,
        }
    }
}

/// docs/spec/sync/keys.yaml, Ordered
#[derive(Clone, Copy)]
enum Ringed<'a> {
    Account(Digest),
    Audience(&'a (String, String)),
}

/// docs/spec/sync/keys.yaml, Generation, Ordered, Staged
enum Generation {
    Kept,
    Joined((Key, Holder, KeyringWrap)),
    Fresh(Option<(Key, Holder, KeyringWrap)>),
    Staged(Box<Draft>),
}

impl Generation {
    /// docs/spec/sync/keys.yaml, Ordered
    const fn rekeys(&self) -> bool {
        matches!(self, Self::Fresh(_) | Self::Staged(_))
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn opened(self) -> Self {
        match self {
            Self::Staged(staging) => Self::Fresh(staging.opened()),
            kept => kept,
        }
    }

    /// docs/spec/sync/keys.yaml, Generation
    fn rekeyed(self) -> Option<(Key, Holder, KeyringWrap)> {
        match self.opened() {
            Self::Joined(opened) => Some(opened),
            Self::Fresh(opened) => opened,
            Self::Kept | Self::Staged(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn staging(&self) -> Option<&Draft> {
        match self {
            Self::Staged(staging) => Some(staging),
            Self::Kept | Self::Joined(_) | Self::Fresh(_) => None,
        }
    }
}

/// docs/spec/sync/keys.yaml, Paged
type Filed = Vec<Digest>;

/// docs/spec/sync/keys.yaml, Staged
struct Draft {
    key: Key,
    holder: Holder,
    link: Link,
    older: [u8; KEY_ID],
    own: Option<KeyringWrap>,
    wraps: BTreeMap<Digest, ([u8; 32], Value)>,
    filed: BTreeSet<Digest>,
    pages: BTreeMap<u64, Filed>,
}

impl Draft {
    const fn new(key: Key, holder: Holder, link: Link, older: [u8; KEY_ID]) -> Self {
        Self {
            key,
            holder,
            link,
            older,
            own: None,
            wraps: BTreeMap::new(),
            filed: BTreeSet::new(),
            pages: BTreeMap::new(),
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn holds(&self, older: &[u8; KEY_ID], current: &BTreeMap<Digest, [u8; 32]>) -> bool {
        self.older == *older
            && self
                .wraps
                .iter()
                .all(|(member, (recipient, _))| current.get(member) == Some(recipient))
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn opened(self) -> Option<(Key, Holder, KeyringWrap)> {
        let own = self.own?;
        Some((self.key, self.holder, own))
    }
}

/// docs/spec/sync/keys.yaml, Ordered
struct Ordered {
    length: u64,
    owed: Vec<Owed>,
    generation: Generation,
}

/// docs/spec/sync/keys.yaml, Rooted
enum Rooter {
    /// docs/spec/sync/keys.yaml, Unlock, Appended
    Account {
        replaces: Option<Digest>,
    },
    Audience((String, String)),
}

impl Rooter {
    const fn audience(&self) -> Option<&(String, String)> {
        match self {
            Self::Account { .. } => None,
            Self::Audience(name) => Some(name),
        }
    }
}

/// docs/spec/sync/keys.yaml, Ordered
struct Rooted {
    name: Rooter,
    root: Digest,
    tip: Digest,
    entries: Vec<KeyringEntry>,
    /// docs/spec/sync/keys.yaml, Generation
    opened: Option<(Key, Holder, KeyringWrap)>,
    owed: Vec<Owed>,
    /// docs/spec/sync/keys.yaml, Ordered, Succeeded
    calls: Vec<Object>,
}

impl Rooted {
    /// docs/spec/sync/keys.yaml, Borne
    fn heads(&self) -> Option<usize> {
        match self.calls.first()?.get("entries")? {
            Value::Array(entries) if !entries.is_empty() => Some(entries.len()),
            _ => None,
        }
    }
}

/// docs/spec/sync/keys.yaml, Unfiled, Declined
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resend {
    Answer,
    Append,
    /// docs/spec/sync/keys.yaml, Borne
    Root,
}

/// docs/spec/sync/keys.yaml, Ordered
enum Signed {
    Sent {
        id: u64,
        rooted: Rooted,
    },
    /// docs/spec/sync/remote.yaml, Ended
    Asked(Rooted),
}

impl Signed {
    const fn rooted(&self) -> &Rooted {
        match self {
            Self::Sent { rooted, .. } | Self::Asked(rooted) => rooted,
        }
    }
}

impl Ring {
    /// docs/spec/sync/keys.yaml, Staged
    fn push(&mut self, stored: KeyringEntry) -> Result<(), seal::SealError> {
        self.pushed(stored, true)
    }

    /// docs/spec/sync/keys.yaml, Staged, Condition
    fn pushed(&mut self, stored: KeyringEntry, whole: bool) -> Result<(), seal::SealError> {
        match &self.condition {
            Condition::Active(_) => {}
            Condition::Split { .. } => return Err(seal::SealError::split()),
            Condition::Unsuited(suite) => return Err(seal::SealError::unsuited(*suite)),
        }
        let entry = seal::read(&stored.bytes, Entry::decode)?;
        let audience = matches!(self.name(), Some(Name::Row { .. }));
        match &entry.body.op {
            Op::Key { id, .. } if !whole && audience => {
                let (joined, walked) = self.joined();
                let reading = paged::Unfiled::new(self.stored.len(), joined.iter(), walked);
                self.reading.insert(*id, reading);
            }
            Op::Key { id, .. } => {
                self.filed.push((*id, recipients_of(&stored.recipients)));
            }
            Op::Root { member, .. } | Op::Add { member, .. }
                if matches!(member.kind, Kind::Account | Kind::Sealer) =>
            {
                self.named.insert(member.key);
            }
            // docs/spec/sync/keys.yaml, Invited
            Op::Invited { member, .. } => {
                self.named.insert(*member);
            }
            _ => {}
        }
        for recipient in &stored.recipients {
            if recipient.kind == kind_byte(Kind::Account) {
                self.named.insert(recipient.member);
            }
        }
        self.entries.push(entry);
        self.stored.push(stored);
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn joined(&self) -> (BTreeSet<Digest>, usize) {
        let since = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry.body.op, Op::Key { .. }))
            .map_or_default(|key| key + 1);
        let mut joined = BTreeSet::new();
        let walked = self.entries.get(since..).unwrap_or_default();
        for entry in walked {
            match &entry.body.op {
                Op::Root { member, .. } | Op::Add { member, .. }
                    if matches!(member.kind, Kind::Account | Kind::Sealer) =>
                {
                    joined.insert(member.key);
                }
                Op::Invited { member, .. } => {
                    joined.insert(*member);
                }
                Op::Remove { member } => {
                    joined.remove(&member.key);
                }
                _ => {}
            }
        }
        (joined, walked.len())
    }

    fn root(&self) -> Option<Digest> {
        self.entries.first().and_then(|entry| entry.digest().ok())
    }

    fn tip(&self) -> Option<Digest> {
        self.entries.last().and_then(|entry| entry.digest().ok())
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn tip_at(&self, length: u64) -> Option<Digest> {
        let last = usize::try_from(length).ok()?.checked_sub(1)?;
        self.entries.get(last)?.digest().ok()
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn settled(&self, verified: u64) -> bool {
        self.proposed.is_none()
            && self.ordered.is_none()
            && self.active()
            && self.length() >= self.behind
            && verified == self.length()
    }

    /// docs/spec/sync/keys.yaml, Ordered, Hosted
    fn settles(&self, verified: u64, ended: bool) -> bool {
        self.ordered.as_ref().is_some_and(|ordered| {
            verified >= ordered.length || ended || self.length() < ordered.length
        })
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn rekeying(&self) -> bool {
        self.proposed
            .as_ref()
            .is_some_and(|proposed| proposed.generation.rekeys())
            || self
                .ordered
                .as_ref()
                .is_some_and(|ordered| ordered.generation.rekeys())
    }

    /// docs/spec/sync/keys.yaml, Split
    fn from(&self) -> u64 {
        self.length().saturating_sub(1)
    }

    fn name(&self) -> Option<&Name> {
        match &self.entries.first()?.body.op {
            Op::Root { name, .. } => Some(name),
            _ => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn succeeds(&self) -> Option<Digest> {
        match &self.entries.get(1)?.body.op {
            Op::Succeeds { root, .. } => Some(*root),
            _ => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn verify(&mut self, held: &dyn Held) -> Result<(), seal::SealError> {
        if self.log.is_none() {
            let first = self
                .entries
                .first()
                .ok_or(seal::SealError::Malformed("an empty log"))?;
            self.log = Some(Log::open(first)?);
        }
        match &mut self.log {
            Some(log) => log.extend(&self.entries, held),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/keys.yaml, Split
    const fn active(&self) -> bool {
        matches!(self.condition, Condition::Active(_))
    }

    /// docs/spec/sync/keys.yaml, Split
    const fn split(&self) -> bool {
        matches!(self.condition, Condition::Split { .. })
    }

    /// docs/spec/fields/sealed.yaml, Suited
    const fn unsuited(&self) -> Option<u32> {
        match self.condition {
            Condition::Unsuited(suite) => Some(suite),
            Condition::Active(_) | Condition::Split { .. } => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn apart(&self) -> impl Iterator<Item = &[u8; 32]> {
        match &self.condition {
            Condition::Split { apart } => Some(apart),
            Condition::Active(_) | Condition::Unsuited(_) => None,
        }
        .into_iter()
        .flatten()
    }

    /// docs/spec/sync/keys.yaml, Split
    fn part(&mut self, root: Digest, unkept: &mut KeyringsHeld) {
        if self.active() {
            self.condition = Condition::Split {
                apart: BTreeSet::new(),
            };
            unkept.splits.push(KeyringSplit {
                root,
                apart: Vec::new(),
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn convict(&mut self, root: Digest, signer: [u8; 32], unkept: &mut KeyringsHeld) {
        if let Condition::Split { apart } = &mut self.condition
            && apart.insert(signer)
        {
            unkept.splits.push(KeyringSplit {
                root,
                apart: vec![signer],
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Split
    fn parted(&mut self, signer: Option<[u8; 32]>, unkept: &mut KeyringsHeld) {
        if let Some(root) = self.root() {
            self.part(root, unkept);
            if let Some(signer) = signer {
                self.convict(root, signer, unkept);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Judged
    fn agree(&mut self, root: Digest, unkept: &mut KeyringsHeld) {
        if self.split() {
            self.condition = Condition::default();
            unkept.splits.retain(|split| split.root != root);
            unkept.unsplit.push(root);
        }
    }

    /// docs/spec/sync/keys.yaml, Split
    fn stop(&mut self, root: Digest, suite: u32, unkept: &mut KeyringsHeld) -> bool {
        if !self.active() {
            return false;
        }
        self.condition = Condition::Unsuited(suite);
        unkept.stops.push(KeyringStop { root, suite });
        true
    }

    /// docs/spec/fields/sealed.yaml, Suited
    fn unread(&mut self, root: Digest, error: &seal::SealError, unkept: &mut KeyringsHeld) -> bool {
        let seal::SealError::Unsuited(suite) = error else {
            return false;
        };
        self.stop(root, *suite, unkept)
    }

    /// docs/spec/sync/keys.yaml, Split
    fn stopped(&mut self, suite: u32, unkept: &mut KeyringsHeld) {
        if let Some(root) = self.root() {
            self.stop(root, suite, unkept);
        }
    }

    /// docs/spec/sync/keys.yaml, Held
    fn keep(&mut self, root: Digest, length: u64, unkept: &mut KeyringsHeld) {
        let length = usize::try_from(length)
            .unwrap_or(usize::MAX)
            .min(self.stored.len());
        if let Some(fresh) = self.stored.get(self.kept..length)
            && !fresh.is_empty()
        {
            unkept.logs.push((root, fresh.to_vec()));
        }
        self.kept = self.kept.max(length);
    }

    /// docs/spec/sync/keys.yaml, Split
    fn refused(&mut self, length: u64) {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        if self.stored.len() <= length {
            return;
        }
        let mut stored = std::mem::take(&mut self.stored);
        stored.truncate(length);
        let mut reading = std::mem::take(&mut self.reading);
        reading.retain(|_, reading| reading.at < length);
        let unread: BTreeSet<usize> = reading.values().map(|reading| reading.at).collect();
        let mut rebuilt = Self {
            log: self.log.take(),
            proposed: self.proposed.take(),
            ordered: self.ordered.take(),
            behind: self.behind,
            kept: self.kept.min(length),
            ..Self::default()
        };
        for (at, entry) in stored.into_iter().enumerate() {
            if rebuilt.pushed(entry, !unread.contains(&at)).is_err() {
                break;
            }
        }
        rebuilt.condition = std::mem::take(&mut self.condition);
        rebuilt.filed.clear();
        rebuilt.reading = reading;
        *self = rebuilt;
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn clear(&mut self) {
        self.entries.clear();
        self.stored.clear();
        self.named.clear();
        self.filed.clear();
        self.reading.clear();
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/sealer.yaml, Asked
    fn answered(&mut self, read: u64) -> u64 {
        match &mut self.condition {
            Condition::Active(paged) => paged.answered(read),
            Condition::Split { .. } | Condition::Unsuited(_) => read,
        }
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn ahead(&self) -> impl Iterator<Item = u64> + '_ {
        match &self.condition {
            Condition::Active(paged) => Some(paged.asked(self.length())),
            Condition::Split { .. } | Condition::Unsuited(_) => None,
        }
        .into_iter()
        .flatten()
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn hold(&mut self, from: u64, page: &Value) -> bool {
        let kept = self.length();
        match &mut self.condition {
            Condition::Active(paged) if from + 1 > kept => {
                paged.hold(from, page.clone());
                false
            }
            Condition::Active(_) => from + 1 == kept,
            Condition::Split { .. } | Condition::Unsuited(_) => false,
        }
    }

    /// docs/spec/sync/keys.yaml, Sender
    const fn unordered(&mut self) -> Option<&mut unordered::Unordered> {
        match &mut self.condition {
            Condition::Active(paged) => Some(&mut paged.unordered),
            Condition::Split { .. } | Condition::Unsuited(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked
    const fn past(&self) -> Option<u64> {
        match &self.condition {
            Condition::Active(paged) => paged.unordered.asked(),
            Condition::Split { .. } | Condition::Unsuited(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Sender
    fn landed(&mut self) {
        if let (Condition::Active(paged), Some(log)) = (&mut self.condition, &self.log) {
            paged.unordered.verified(log.newest(), log.length());
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    fn named(&mut self, standing: bool, read: Option<u64>) -> Option<u64> {
        match &mut self.condition {
            Condition::Active(paged) => {
                if standing {
                    paged.stood(read);
                }
                paged.named()
            }
            Condition::Split { .. } | Condition::Unsuited(_) => None,
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    const fn stood(&self) -> bool {
        matches!(&self.condition, Condition::Active(paged) if paged.named().is_some())
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn held(&mut self) -> Option<Value> {
        let kept = self.length();
        match &mut self.condition {
            Condition::Active(paged) => paged.take(kept),
            Condition::Split { .. } | Condition::Unsuited(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn verified(&mut self, (before, after): (u64, u64)) -> u64 {
        let (Ok(before), Ok(after)) = (usize::try_from(before), usize::try_from(after)) else {
            return 0;
        };
        let verified = self.entries.get(before..after).unwrap_or_default();
        for entry in verified {
            if let Op::Key { id, .. } = &entry.body.op {
                self.reading.remove(id);
            }
        }
        verified.len() as u64
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn recipients(
        &mut self,
        (id, cursor): (&[u8; KEY_ID], paged::Cursor),
        page: Vec<KeyringRecipient>,
        done: bool,
        unkept: &mut KeyringsHeld,
    ) -> Option<bool> {
        let reading = self.reading.get_mut(id)?;
        let rows = match reading.answered(cursor, page, done) {
            paged::Filed::Short => return Some(false),
            paged::Filed::Apart => {
                if let Some(root) = self.root() {
                    self.part(root, unkept);
                }
                return Some(true);
            }
            paged::Filed::Whole(rows) => rows,
        };
        let at = self.reading.remove(id)?.at;
        for row in &rows {
            if row.kind == kind_byte(Kind::Account) {
                self.named.insert(row.member);
            }
        }
        self.filed.push((*id, recipients_of(&rows)));
        if let Some(stored) = self.stored.get_mut(at) {
            stored.recipients = rows;
        }
        Some(true)
    }

    fn length(&self) -> u64 {
        u64::try_from(self.entries.len()).unwrap_or(u64::MAX)
    }
}

/// docs/spec/sync/keys.yaml, Held, Borne
#[derive(Default)]
struct Replayed {
    roots: BTreeMap<Digest, Reheld>,
    records: BTreeMap<Digest, Vec<KeyringSender>>,
}

/// docs/spec/sync/keys.yaml, Borne
struct Reheld {
    name: (String, String),
    keyed: bool,
    key: Option<[u8; KEY_ID]>,
    root: Digest,
    tip: Digest,
    entries: Vec<KeyringEntry>,
    owed: Vec<KeyringOwed>,
    calls: Vec<Object>,
}

/// docs/spec/sync/sealer.yaml, Opened
struct Account {
    root: Digest,
    opened: (Key, Holder),
    /// docs/spec/sync/sealer.yaml, Opened
    older: BTreeMap<[u8; 32], (Key, Holder)>,
}

/// docs/spec/sync/keys.yaml, Held
enum Wraps {
    Asked(Vec<KeyringWrap>),
    Answered(Vec<KeyringWrap>),
}

impl Wraps {
    fn held(&self) -> &[KeyringWrap] {
        match self {
            Self::Asked(held) | Self::Answered(held) => held,
        }
    }

    const fn answered(&self) -> bool {
        matches!(self, Self::Answered(_))
    }

    fn answer(&mut self) {
        if let Self::Asked(held) = self {
            *self = Self::Answered(std::mem::take(held));
        }
    }

    /// docs/spec/sync/sealer.yaml, Opened
    fn ask(&mut self, newest: Option<&[u8; KEY_ID]>) {
        if let Self::Answered(held) = self
            && !held.iter().any(|wrap| Some(&wrap.key) == newest)
        {
            *self = Self::Asked(std::mem::take(held));
        }
    }

    fn push(&mut self, wrap: KeyringWrap) {
        match self {
            Self::Asked(held) | Self::Answered(held) => held.push(wrap),
        }
    }
}

/// docs/spec/sync/keys.yaml, Held
enum Wrapped {
    Unanswered,
    /// docs/spec/sync/keys.yaml, Held
    Stored(Vec<KeyringWrap>),
    Answered(Option<KeyringWrap>),
}

impl Wrapped {
    const fn held(&self) -> Option<&KeyringWrap> {
        match self {
            Self::Answered(Some(held)) => Some(held),
            Self::Unanswered | Self::Stored(_) | Self::Answered(None) => None,
        }
    }

    const fn answered(&self) -> bool {
        matches!(self, Self::Answered(_))
    }

    /// docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Asked
    fn ask(&mut self, before: &[u8; KEY_ID]) {
        if self.held().is_some_and(|held| held.key == *before) {
            *self = Self::Unanswered;
        }
    }

    /// docs/spec/sync/keys.yaml, Held
    fn keyed(&self, key: &[u8; KEY_ID]) -> Option<&KeyringWrap> {
        match self {
            Self::Stored(stored) => stored.iter().find(|wrap| wrap.key == *key),
            Self::Answered(Some(held)) if held.key == *key => Some(held),
            Self::Unanswered | Self::Answered(_) => None,
        }
    }
}

/// docs/spec/sync/keys.yaml, Recipient
type Grantee = (Digest, [u8; 32]);

/// docs/spec/sync/sealer.yaml, Needed
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Kept,
    Seated,
    Asked(Asker),
    Read(Asker),
}

/// docs/spec/sync/sealer.yaml, Needed; docs/spec/sync/keys.yaml, Hosted
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asker {
    Act,
    Value,
}

/// docs/spec/sync/sealer.yaml, Needed
struct Tended {
    need: Need,
    audience: Audience,
}

impl Tended {
    const fn new(audience: Audience) -> Self {
        Self {
            need: Need::Kept,
            audience,
        }
    }

    fn kept() -> Self {
        Self::new(Audience::new())
    }

    /// docs/spec/sync/sealer.yaml, Needed
    fn needed(&self) -> bool {
        self.need != Need::Kept
    }

    /// docs/spec/sync/sealer.yaml, Needed, Asked
    fn asked(&self) -> bool {
        matches!(self.need, Need::Asked(_) | Need::Read(_))
    }

    /// docs/spec/sync/sealer.yaml, Needed, Asked
    const fn read(&self) -> bool {
        matches!(self.need, Need::Read(_))
    }

    /// docs/spec/sync/keys.yaml, Hosted
    const fn valued(&self) -> bool {
        matches!(
            self.need,
            Need::Asked(Asker::Value) | Need::Read(Asker::Value)
        )
    }

    /// docs/spec/sync/sealer.yaml, Needed
    fn answer(&mut self) -> bool {
        let Need::Asked(asker) = self.need else {
            return false;
        };
        self.need = Need::Read(asker);
        true
    }

    /// docs/spec/sync/sealer.yaml, Needed
    fn restart(&mut self) {
        if let Need::Read(asker) = self.need {
            self.need = Need::Asked(asker);
        }
    }
}

impl std::ops::Deref for Tended {
    type Target = Audience;

    fn deref(&self) -> &Audience {
        &self.audience
    }
}

impl std::ops::DerefMut for Tended {
    fn deref_mut(&mut self) -> &mut Audience {
        &mut self.audience
    }
}

/// docs/spec/sync/keys.yaml, Rooted
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    Asked,
    Unrooted,
    /// docs/spec/sync/keys.yaml, Ordered
    Refused,
    Rooted(Digest),
}

/// docs/spec/sync/keys.yaml, Succeeded
enum Successor {
    Unsigned,
    /// docs/spec/sync/keys.yaml, Succeeded
    Refused {
        against: Option<(u64, Digest)>,
    },
    Held(Box<Audience>),
}

impl Successor {
    fn held(&self) -> Option<&Audience> {
        match self {
            Self::Held(next) => Some(next),
            Self::Unsigned | Self::Refused { .. } => None,
        }
    }

    fn held_mut(&mut self) -> Option<&mut Audience> {
        match self {
            Self::Held(next) => Some(next),
            Self::Unsigned | Self::Refused { .. } => None,
        }
    }

    fn take(&mut self) -> Option<Box<Audience>> {
        match std::mem::replace(self, Self::Unsigned) {
            Self::Held(next) => Some(next),
            other => {
                *self = other;
                None
            }
        }
    }
}

/// docs/spec/sync/keys.yaml, Sender, Held; docs/spec/sync/sealer.yaml, Opened
struct Record {
    bytes: Vec<u8>,
    state: Recorded,
}

/// docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Opened
enum Recorded {
    /// docs/spec/sync/keys.yaml, Held
    Arrived,
    Held,
    /// docs/spec/sync/sealer.yaml, Opened
    Opened(Key),
    Unverified,
}

impl Record {
    /// docs/spec/sync/keys.yaml, Held
    const fn held(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            state: Recorded::Held,
        }
    }

    /// docs/spec/sync/keys.yaml, Held
    const fn arrived(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            state: Recorded::Arrived,
        }
    }

    /// docs/spec/sync/keys.yaml, Held
    fn keep(&mut self) -> bool {
        let arrived = matches!(self.state, Recorded::Arrived);
        if arrived {
            self.state = Recorded::Held;
        }
        arrived
    }

    /// docs/spec/sync/sealer.yaml, Opened
    const fn opened(&self) -> Option<&Key> {
        match &self.state {
            Recorded::Opened(key) => Some(key),
            Recorded::Arrived | Recorded::Held | Recorded::Unverified => None,
        }
    }

    /// docs/spec/sync/sealer.yaml, Opened
    const fn tried(&self) -> bool {
        matches!(self.state, Recorded::Opened(_) | Recorded::Unverified)
    }
}

/// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked, Opened
#[derive(Clone, Copy)]
enum Hunt {
    /// docs/spec/sync/sealer.yaml, Asked
    Paged { after: Option<[u8; KEY_ID]> },
    /// docs/spec/sync/sealer.yaml, Opened
    Exhausted { after: Option<[u8; KEY_ID]> },
}

impl Hunt {
    /// docs/spec/sync/sealer.yaml, Asked
    const fn after(&self) -> Option<&[u8; KEY_ID]> {
        match self {
            Self::Paged { after } | Self::Exhausted { after } => after.as_ref(),
        }
    }

    /// docs/spec/sync/keys.yaml, Held
    const fn reopened(self) -> Self {
        match self {
            Self::Paged { after } | Self::Exhausted { after } => Self::Paged { after },
        }
    }

    /// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked
    fn answered(self, whole: Option<[u8; KEY_ID]>) -> (Self, bool) {
        match (self, whole) {
            (Self::Paged { after }, Some(last)) => {
                (Self::Paged { after: Some(last) }, after != Some(last))
            }
            (Self::Exhausted { after }, Some(last)) => {
                (Self::Exhausted { after: Some(last) }, after != Some(last))
            }
            (Self::Paged { after }, None) => (Self::Exhausted { after }, true),
            (Self::Exhausted { .. }, None) => (self, false),
        }
    }
}

/// docs/spec/sync/sealer.yaml, Opened
struct Audience {
    ring: Ring,
    /// docs/spec/sync/keys.yaml, Rooted
    found: Found,
    wrap: Wrapped,
    /// docs/spec/sync/sealer.yaml, Opened
    opened: BTreeMap<u32, (Key, Holder)>,
    /// docs/spec/sync/keys.yaml, Sender, Held; docs/spec/sync/sealer.yaml, Opened
    records: BTreeMap<u32, BTreeMap<[u8; KEY_ID], Record>>,
    /// docs/spec/sync/sealer.yaml, Opened
    own: Option<(u32, Key)>,
    /// docs/spec/sync/keys.yaml, Staged
    staging: Option<Box<Draft>>,
    /// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked, Opened
    hunts: BTreeMap<(u32, [u8; HANDLE]), Hunt>,
    /// docs/spec/sync/sealer.yaml, Asked
    failed: bool,
    /// docs/spec/sync/keys.yaml, Anchored
    unanchored: Option<Digest>,
    /// docs/spec/sync/keys.yaml, Succeeded
    next: Successor,
    prior: Option<Box<Self>>,
    /// docs/spec/sync/keys.yaml, Succeeded, Trusted
    left: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Reappended
    reappending: (u64, u64),
    /// docs/spec/sync/sealer.yaml, Asked
    asked: Option<u64>,
}

impl Audience {
    /// docs/spec/sync/sealer.yaml, Opened
    fn settle(&mut self, at: u32, handle: [u8; HANDLE]) {
        self.hunts.remove(&(at, handle));
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn flying(&self) -> impl Iterator<Item = &Owed> {
        let proposed = self
            .ring
            .proposed
            .iter()
            .flat_map(|proposed| &proposed.owed);
        proposed.chain(self.ring.ordered.iter().flat_map(|ordered| &ordered.owed))
    }

    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Sender
    fn fail(&mut self) {
        self.failed = true;
        if let Some(unordered) = self.ring.unordered() {
            unordered.refused();
        }
    }

    fn new() -> Self {
        Self {
            ring: Ring::default(),
            found: Found::Asked,
            wrap: Wrapped::Unanswered,
            opened: BTreeMap::new(),
            records: BTreeMap::new(),
            own: None,
            staging: None,
            hunts: BTreeMap::new(),
            failed: false,
            unanchored: None,
            next: Successor::Unsigned,
            prior: None,
            left: BTreeSet::new(),
            reappending: (0, 0),
            asked: None,
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn succession(&self) -> (u32, u32) {
        self.ring.log.as_ref().map_or_default(Log::succession)
    }

    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/peers.yaml, Room
    fn admits(&self, account: &Digest) -> bool {
        (self.ring.log.as_ref()).is_some_and(|log| log.member(account))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    fn heard(&self, account: &Digest) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), move |held| {
            let removed = |log: &Log| log.removed(account).is_some();
            let taken = held.left.contains(account) || held.ring.log.as_ref().is_some_and(removed);
            held.prior.as_deref().filter(|_| !taken)
        })
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn links(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |each| each.prior.as_deref())
            .flat_map(|each| std::iter::once(each).chain(each.next.held()))
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn chained(&mut self, root: &Digest) -> Option<&mut Self> {
        if self.root() == Some(*root) {
            return Some(self);
        }
        if self
            .next
            .held()
            .is_some_and(|next| next.root() == Some(*root))
        {
            return self.next.held_mut();
        }
        self.prior
            .as_deref_mut()
            .and_then(|prior| prior.chained(root))
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn era(&mut self, at: u32) -> Option<(&mut Self, u32)> {
        match at.checked_sub(self.succession().1) {
            Some(local) => Some((self, local)),
            None => self.prior.as_deref_mut().and_then(|prior| prior.era(at)),
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn nth(&mut self, depth: usize) -> Option<&mut Self> {
        match depth.checked_sub(1) {
            None => Some(self),
            Some(depth) => self.prior.as_deref_mut()?.nth(depth),
        }
    }

    fn era_of(&self, at: u32) -> Option<(&Self, u32)> {
        match at.checked_sub(self.succession().1) {
            Some(local) => Some((self, local)),
            None => self.prior.as_deref().and_then(|prior| prior.era_of(at)),
        }
    }

    /// docs/spec/sync/sealer.yaml, Opened; docs/spec/sync/keys.yaml, Held
    fn newest(&mut self, wraps: &BTreeMap<Digest, Vec<KeyringWrap>>, waits: bool) {
        self.wrap = self
            .root()
            .and_then(|root| wraps.get(&root))
            .map_or(Wrapped::Unanswered, |stored| {
                Wrapped::Stored(stored.clone())
            });
        self.narrow(waits);
    }

    /// docs/spec/sync/keys.yaml, Held
    fn narrow(&mut self, waits: bool) {
        let Wrapped::Stored(stored) = &self.wrap else {
            return;
        };
        if waits {
            return;
        }
        let newest = self.ring.log.as_ref().and_then(Log::key).map(|(id, _)| *id);
        self.wrap = stored
            .iter()
            .find(|wrap| Some(wrap.key) == newest)
            .cloned()
            .map_or(Wrapped::Unanswered, |wrap| Wrapped::Answered(Some(wrap)));
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn wrapless(&self, account: &Digest) -> bool {
        self.ring.log.as_ref().is_some_and(|log| {
            log.member(account)
                && log
                    .key()
                    .is_some_and(|(id, _)| self.wrap.keyed(id).is_none())
        })
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn unwrapped(&self) -> bool {
        self.ring.log.as_ref().is_none_or(|log| {
            log.key()
                .is_some_and(|(id, _)| self.wrap.keyed(id).is_none())
        })
    }

    fn root(&self) -> Option<Digest> {
        self.ring.root().or(match self.found {
            Found::Rooted(root) => Some(root),
            Found::Asked | Found::Unrooted | Found::Refused => None,
        })
    }
}

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
type Owed = KeyringOwed;

/// docs/spec/sync/sealer.yaml, Owes
type Debt = (bool, String, String, String, String, String, u64);

fn owing(owed: &Owed) -> Debt {
    (
        !owed.removed,
        owed.table.clone(),
        owed.row.clone(),
        owed.user.clone(),
        owed.members.clone(),
        owed.member.clone(),
        owed.push,
    )
}

/// docs/spec/sync/sealer.yaml, Owes
type Settled = (bool, String, String, u64);

fn settled(owed: &Owed) -> Settled {
    (
        owed.removed,
        owed.member.clone(),
        owed.user.clone(),
        owed.push,
    )
}

/// docs/spec/sync/peers.yaml, Room, Scope
pub(crate) struct Seated {
    pub(crate) scope: crate::rooms::Scope,
    pub(crate) root: Digest,
    pub(crate) me: room::Author,
    pub(crate) members: Vec<room::Member>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) users: BTreeMap<Digest, String>,
    pub(crate) withheld: Vec<u32>,
    pub(crate) removed: Vec<Digest>,
    /// docs/spec/sync/peers.yaml, Room, Eras; docs/spec/sync/keys.yaml, Succeeded
    pub(crate) log: Vec<(Digest, room::Era)>,
    pub(crate) before: Vec<Vec<(Digest, room::Era)>>,
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) read: bool,
    /// docs/spec/sync/keys.yaml, Deleted
    pub(crate) deleted: Vec<(Digest, u32)>,
    /// docs/spec/sync/peers.yaml, Checked
    pub(crate) tables: room::Tables,
    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) rule: room::Rule,
}

/// docs/spec/sync/peers.yaml, Room, Eras; docs/spec/sync/keys.yaml, Succeeded
fn eras(held: &Audience, log: &Log) -> (Chain, Vec<Chain>) {
    let mut priors = Vec::new();
    let mut prior = held.prior.as_deref();
    while let Some(before) = prior {
        priors.push(before);
        prior = before.prior.as_deref();
    }
    let newest = log.succession().0;
    let first = newest.saturating_sub(u32::try_from(priors.len()).unwrap_or(u32::MAX));
    let mut chains = Vec::with_capacity(priors.len());
    for (successions, before) in (first..).zip(priors.iter().rev()) {
        chains.push(before.ring.log.as_ref().map_or_else(
            || {
                vec![(
                    [0; 32],
                    room::Era {
                        successions,
                        removals: 0,
                    },
                )]
            },
            |log| chain(&before.ring, log, successions),
        ));
    }
    (chain(&held.ring, log, newest), chains)
}

/// docs/spec/sync/peers.yaml, Room, Eras
type Chain = Vec<(Digest, room::Era)>;

/// docs/spec/sync/peers.yaml, Room, Eras
fn chain(ring: &Ring, log: &Log, successions: u32) -> Chain {
    let era = |removals: u32| room::Era {
        successions,
        removals,
    };
    let mut chain = Vec::with_capacity(log.digests().len() + 1);
    chain.push(([0; 32], era(0)));
    let mut removals = 0_u32;
    for (entry, digest) in ring.entries.iter().zip(log.digests()) {
        if matches!(entry.body.op, Op::Remove { .. }) {
            removals = removals.saturating_add(1);
        }
        chain.push((*digest, era(removals)));
    }
    chain
}

/// docs/spec/sync/keys.yaml, Rooted
pub(crate) type Resolve<'r> = &'r dyn Fn(&str, &str) -> Option<String>;

pub(crate) struct Keys {
    /// docs/spec/fields/sealed.yaml, Audience
    pub(crate) keyed_tables: BTreeMap<String, (String, Value)>,
    partition: String,
    user: String,
    device: Device,
    /// docs/spec/sync/seal.yaml, Requested
    publication: acts::Asked<()>,
    holdings: Tracked<Holdings>,
    /// docs/spec/sync/sealer.yaml, Holdings
    rings: Stamped<Digest, Ring>,
    /// docs/spec/sync/sealer.yaml, Holdings
    logs: Tracked<BTreeMap<String, BTreeSet<Digest>>>,
    account: Tracked<Option<Account>>,
    /// docs/spec/sync/keys.yaml, Trusted
    found: Tracked<Option<Vec<Digest>>>,
    audiences: Stamped<(String, String), Tended>,
    /// docs/spec/sync/keys.yaml, Trusted
    users: Stamped<String, Option<Vec<Digest>>>,
    /// docs/spec/sync/keys.yaml, Deleted
    deleted: BTreeMap<(String, String, String), Deleted>,
    /// docs/spec/sync/keys.yaml, Unverified
    unknown: BTreeSet<(String, String, String)>,
    /// docs/spec/sync/keys.yaml, Anchored
    rows: BTreeMap<(String, String, String), BTreeSet<String>>,
    /// docs/spec/sync/keys.yaml, Added
    unadded: BTreeSet<(String, String, String)>,
    /// docs/spec/sync/keys.yaml, Owed
    pruning: BTreeSet<(String, String)>,
    named: BTreeSet<String>,
    /// docs/spec/sync/keys.yaml, Appended, Trusted
    pins: BTreeMap<String, Digest>,
    /// docs/spec/sync/keys.yaml, Trusted
    vouched: BTreeMap<(Digest, [u8; 32]), BTreeSet<Digest>>,
    /// docs/spec/sync/keys.yaml, Held
    admitted: BTreeSet<Digest>,
    /// docs/spec/sync/keys.yaml, Held
    unanchored: BTreeSet<Digest>,
    owed: owed::Ledger,
    /// docs/spec/sync/keys.yaml, Ordered
    settled: BTreeMap<Settled, Owed>,
    /// docs/spec/sync/sealer.yaml, Holdings
    roots: rows::Rows,
    /// docs/spec/sync/sealer.yaml, Holdings
    waiting: BTreeMap<Digest, BTreeSet<(String, String)>>,
    /// docs/spec/sync/keys.yaml, Generation
    membership: BTreeMap<Digest, BTreeSet<(String, String)>>,
    behind: BTreeSet<(String, String)>,
    wanted: BTreeSet<(String, String)>,
    /// docs/spec/fields/sealed.yaml, Served
    handles: BTreeMap<[u8; HANDLE], BTreeSet<(String, String)>>,
    /// docs/spec/sync/sealer.yaml, Holdings
    touched: BTreeSet<Digest>,
    appends: Vec<remote::KeyringAppend>,
    appended: u64,
    /// docs/spec/sync/keys.yaml, Ordered
    proposals: BTreeMap<u64, Digest>,
    /// docs/spec/sync/keys.yaml, Staged
    pages: BTreeMap<u64, Digest>,
    /// docs/spec/sync/keys.yaml, Ordered
    signing: Tracked<BTreeMap<Digest, Signed>>,
    /// docs/spec/sync/keys.yaml, Rooted
    naming: BTreeMap<(String, String), Digest>,
    /// docs/spec/sync/keys.yaml, Ordered
    signed: BTreeMap<u64, Digest>,
    /// docs/spec/sync/keys.yaml, Recovery
    recovering: Option<Digest>,
    recovery: Option<Code>,
    /// docs/spec/sync/keys.yaml, Unfiled
    unsent: BTreeMap<u64, (KeyringUnsent, Vec<u8>)>,
    /// docs/spec/sync/keys.yaml, Unfiled
    resending: Vec<(KeyringUnsent, Vec<u8>, Resend)>,
    /// docs/spec/sync/keys.yaml, Declined
    unsealing: BTreeSet<[u8; KEY_ID]>,
    /// docs/spec/sync/keys.yaml, Ordered, Unlocked
    unrooted: Tracked<Option<Failure>>,
    /// docs/spec/sync/keys.yaml, Ordered, Unlocked
    blind: Tracked<Option<Failure>>,
    /// docs/spec/sync/keys.yaml, Rooted
    unrootable: Tracked<Option<Failure>>,
    /// docs/spec/sync/sealer.yaml, Opened
    account_wraps: Tracked<BTreeMap<Digest, Wraps>>,
    /// docs/spec/sync/sealer.yaml, Turn
    unkept: KeyringsHeld,
    /// docs/spec/sync/keys.yaml, Labeled
    label: String,
    /// docs/spec/sync/sealer.yaml, Needed
    pub(crate) session: u64,
    /// docs/spec/sync/keys.yaml, Linked
    shows: Option<Digest>,
    /// docs/spec/sync/keys.yaml, Linked
    shown: std::cell::RefCell<Option<relinks::Shown>>,
    /// docs/spec/sync/sealer.yaml, Restated
    act: Tracked<Option<acts::Act>>,
    /// docs/spec/sync/keys.yaml, Recovery
    slotted: Option<(Digest, Code)>,
    /// docs/spec/sync/keys.yaml, Labeled
    labels: BTreeMap<[u8; 32], String>,
    /// docs/spec/sync/keys.yaml, Recovery
    minter: Option<(Digest, bool)>,
    /// docs/spec/sync/keys.yaml, Unlocked; docs/spec/sync/sealer.yaml, Restated
    restatements: u64,
    heard: u64,
    /// docs/spec/sync/sealer.yaml, Asked
    handed: Option<reads::Handed>,
    /// docs/spec/sync/keys.yaml, Ordered
    settles: (u64, u64),
    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/sealer.yaml, Turn
    pub(super) keeps: Stamps<Digest>,
    /// docs/spec/sync/sealer.yaml, Needed; docs/spec/sync/peers.yaml, Room
    seats: Stamps<(String, String)>,
    /// docs/spec/sync/keys.yaml, Trusted
    leans: BTreeMap<Digest, BTreeSet<(String, String)>>,
    /// docs/spec/sync/keys.yaml, Trusted
    admissions: BTreeMap<Digest, BTreeSet<Digest>>,
    /// docs/spec/sync/keys.yaml, Hosted; docs/spec/storage/ids.md, Settled
    aliases: BTreeMap<(String, String), BTreeSet<(String, String)>>,
    /// docs/spec/sync/sealer.yaml, Turn; docs/spec/storage/end.md, Failed
    untold: bool,
    /// docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Counted
    pub(crate) counted: Counted,
    /// docs/spec/sync/keys.yaml, Sealer
    pub(crate) sealers: BTreeSet<String>,
    /// docs/spec/sync/keys.yaml, Trusted
    links: BTreeMap<((String, String), Digest), invites::LinkPin>,
    /// docs/spec/sync/keys.yaml, Trusted
    added_in: BTreeMap<Digest, BTreeSet<(String, String)>>,
    /// docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    vouches: std::cell::Cell<u64>,
    /// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) opens: std::cell::Cell<u64>,
    /// docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    scanned: std::cell::Cell<u64>,
    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    trusting: std::cell::Cell<u64>,
    /// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    carrying: std::cell::Cell<u64>,
    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    #[cfg(feature = "counters")]
    resolving: std::cell::Cell<u64>,
    /// docs/spec/sync/keys.yaml, Trusted
    joins: Option<invites::Joins>,
    /// docs/spec/sync/keys.yaml, Invited
    entering: Tracked<BTreeMap<String, invites::Join>>,
    /// docs/spec/sync/keys.yaml, Unlock
    attempt: Tracked<invites::Attempt>,
    filing: BTreeMap<u64, String>,
    /// docs/spec/sync/keys.yaml, Invited
    shares: Vec<(String, String)>,
    /// docs/spec/sync/keys.yaml, Invited
    resumed: BTreeMap<(String, String), (String, invites::Minted)>,
    /// docs/spec/sync/keys.yaml, Anchored
    anchors: BTreeMap<(String, String), u64>,
    /// docs/spec/sync/keys.yaml, Invited
    joined: BTreeMap<String, String>,
    /// docs/spec/sync/keys.yaml, Slot
    predecessors: BTreeMap<[u8; 32], u64>,
    /// docs/spec/sync/keys.yaml, Leave
    convicted: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/keys.yaml, Borne
    borne: BTreeMap<Digest, (String, String)>,
    /// docs/spec/sync/keys.yaml, Held, Borne
    replayed: Replayed,
    /// docs/spec/sync/keys.yaml, Healed
    healing: BTreeMap<(String, String), (Digest, Digest)>,
    /// docs/spec/sync/keys.yaml, Recovery
    confirmed: Option<Digest>,
    /// docs/spec/sync/keys.yaml, Hosted
    unrooted_rows: BTreeSet<(String, String)>,
    /// docs/spec/sync/keys.yaml, Resealed
    sought: BTreeSet<(String, String)>,
}

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Debug)]
pub(crate) struct Tracked<T> {
    value: T,
    owed: bool,
    /// docs/spec/sync/keys.yaml, Linked
    moved: u64,
}

impl<T> Tracked<T> {
    const fn new(value: T) -> Self {
        Self {
            value,
            owed: true,
            moved: 0,
        }
    }

    /// docs/spec/sync/keys.yaml, Linked
    const fn moved(&self) -> u64 {
        self.moved
    }

    const fn owed(&mut self) -> bool {
        std::mem::replace(&mut self.owed, false)
    }
}

impl<T> std::ops::Deref for Tracked<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<'a, T> IntoIterator for &'a Tracked<T>
where
    &'a T: IntoIterator,
{
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        (&self.value).into_iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Tracked<T>
where
    &'a mut T: IntoIterator,
{
    type Item = <&'a mut T as IntoIterator>::Item;
    type IntoIter = <&'a mut T as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        let value: &'a mut T = &mut *self;
        value.into_iter()
    }
}

impl<T> std::ops::DerefMut for Tracked<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.owed = true;
        self.moved = self.moved.wrapping_add(1);
        &mut self.value
    }
}

/// docs/spec/sync/sealer.yaml, Counted
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Counted {
    pub(crate) verified: u64,
    pub(crate) unwrapped: u64,
    pub(crate) opened: u64,
    pub(crate) sealed: u64,
    pub(crate) wrapped: u64,
    pub(crate) succeeded: u64,
    /// docs/spec/sync/sealer.yaml, Counted
    pub(crate) pruned: u64,
    /// docs/spec/sync/sealer.yaml, Counted
    pub(crate) adopted: u64,
    /// docs/spec/sync/keys.yaml, Generation; docs/spec/sync/sealer.yaml, Counted
    pub(crate) walked: u64,
    pub(crate) scanned: u64,
    pub(crate) restaled: u64,
    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    pub(crate) leaned: u64,
    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Counted
    pub(crate) owing: u64,
    /// docs/spec/sync/keys.yaml, Hosted; docs/spec/sync/sealer.yaml, Counted
    pub(crate) unminting: u64,
    /// docs/spec/sync/sealer.yaml, Owes, Counted
    pub(crate) imaged: u64,
    /// docs/spec/sync/keys.yaml, Reappended; docs/spec/sync/sealer.yaml, Counted
    pub(crate) reappended: u64,
    pub(crate) dropped: [u64; reappends::Dropped::COUNT],
    /// docs/spec/sync/keys.yaml, Rooted; docs/spec/sync/sealer.yaml, Counted
    pub(crate) rooting: u64,
    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/sealer.yaml, Counted
    pub(crate) anchored: u64,
}

const fn kind_byte(kind: Kind) -> u8 {
    match kind {
        Kind::Device => 0,
        Kind::Link => 1,
        Kind::Recovery => 2,
        Kind::Account => 3,
        Kind::Sealer => 4,
    }
}

const fn kind_of(byte: u8) -> Option<Kind> {
    Some(match byte {
        0 => Kind::Device,
        1 => Kind::Link,
        2 => Kind::Recovery,
        3 => Kind::Account,
        4 => Kind::Sealer,
        _ => return None,
    })
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Device => "device",
        Kind::Link => "link",
        Kind::Recovery => "recovery",
        Kind::Account => "account",
        Kind::Sealer => "sealer",
    }
}

fn kind_named(name: &str) -> Option<Kind> {
    Some(match name {
        "device" => Kind::Device,
        "link" => Kind::Link,
        "recovery" => Kind::Recovery,
        "account" => Kind::Account,
        "sealer" => Kind::Sealer,
        _ => return None,
    })
}

fn fixed<const N: usize>(text: &str) -> Option<[u8; N]> {
    Hex::decode(text)?.try_into().ok()
}

fn bytes_of(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Bytes(bytes) => Some(bytes),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Float64(number) if number.fract() == 0.0 && *number >= 0.0 =>
        {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "an integral, non-negative entry count Convex answered as a number"
            )]
            Some(*number as u64)
        }
        Value::Int64(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

fn encoded<T>(item: &T, encode: fn(&T, &mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    encode(item, &mut out);
    out.finish()
}

fn wrap_of(bytes: &[u8]) -> Option<Wrap> {
    seal::read(bytes, Wrap::decode).ok()
}

/// docs/spec/sync/seal.yaml, Requested
fn public_of(bytes: &[u8]) -> Option<Public> {
    seal::read(bytes, Public::decode).ok()
}

fn sender_of(bytes: &[u8]) -> Option<Sender> {
    seal::read(bytes, Sender::decode).ok()
}

fn args(fields: &[(&str, Value)]) -> Object {
    let mut object = Object::with_capacity(fields.len());
    for (name, value) in fields {
        object.insert(*name, value.clone());
    }
    object
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "an entry ordinal far below 2^53, which Convex carries as a number"
)]
const fn float(number: u64) -> Value {
    Value::Float64(number as f64)
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Observed
    pub(crate) fn rings(&self) -> Vec<KeysRing> {
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        let kinds =
            |log: Option<&Log>, kind: Kind| {
                count(log.map_or_default(|log| {
                    log.members().filter(|member| member.kind == kind).count()
                }))
            };
        let generations = |log: Option<&Log>| {
            log.and_then(Log::newest)
                .map_or_default(|newest| newest.saturating_add(1))
        };
        let mut rings = Vec::new();
        for (user, roots) in &*self.logs {
            for root in roots {
                let Some(ring) = self.rings.get(root) else {
                    continue;
                };
                let log = ring.log.as_ref();
                rings.push(KeysRing {
                    principal: user.clone(),
                    table: None,
                    length: count(ring.entries.len()),
                    tip: log.map(|log| log.tip().to_vec()),
                    generations: generations(log),
                    members: count(log.map_or_default(Log::count)),
                    sealers: kinds(log, Kind::Sealer),
                    senders: 0,
                    split: ring.split(),
                    newest: self
                        .account
                        .as_ref()
                        .is_some_and(|account| account.root == *root),
                });
            }
        }
        for ((table, row), audience) in &*self.audiences {
            let log = audience.ring.log.as_ref();
            rings.push(KeysRing {
                principal: row.clone(),
                table: Some(table.clone()),
                length: count(audience.ring.entries.len()),
                tip: log.map(|log| log.tip().to_vec()),
                generations: generations(log),
                members: kinds(log, Kind::Account),
                sealers: kinds(log, Kind::Sealer),
                senders: count(audience.records.values().map(BTreeMap::len).sum()),
                split: audience.ring.split(),
                newest: log
                    .and_then(Log::newest)
                    .is_some_and(|newest| audience.opened.contains_key(&newest)),
            });
        }
        rings
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn reads_owed(&mut self) -> bool {
        [
            self.holdings.owed(),
            self.logs.owed(),
            self.account.owed(),
            self.found.owed(),
            self.signing.owed(),
            self.unrooted.owed(),
            self.blind.owed(),
            self.unrootable.owed(),
            self.account_wraps.owed(),
            self.act.owed(),
            self.entering.owed(),
        ]
        .contains(&true)
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn new(partition: String, user: String, device: Device) -> Self {
        Self {
            keyed_tables: BTreeMap::new(),
            partition,
            user,
            device,
            publication: acts::Asked::Unanswered,
            holdings: Tracked::new(Holdings::default()),
            rings: Stamped::default(),
            logs: Tracked::new(BTreeMap::new()),
            account: Tracked::new(None),
            found: Tracked::new(None),
            audiences: Stamped::default(),
            users: Stamped::default(),
            deleted: BTreeMap::new(),
            unknown: BTreeSet::new(),
            rows: BTreeMap::new(),
            unadded: BTreeSet::new(),
            pruning: BTreeSet::new(),
            named: BTreeSet::new(),
            pins: BTreeMap::new(),
            vouched: BTreeMap::new(),
            admitted: BTreeSet::new(),
            unanchored: BTreeSet::new(),
            owed: owed::Ledger::default(),
            settled: BTreeMap::new(),
            roots: rows::Rows::default(),
            waiting: BTreeMap::new(),
            membership: BTreeMap::new(),
            behind: BTreeSet::new(),
            wanted: BTreeSet::new(),
            handles: BTreeMap::new(),
            touched: BTreeSet::new(),
            appends: Vec::new(),
            appended: 0,
            proposals: BTreeMap::new(),
            pages: BTreeMap::new(),
            signing: Tracked::new(BTreeMap::new()),
            naming: BTreeMap::new(),
            signed: BTreeMap::new(),
            recovering: None,
            recovery: None,
            unsent: BTreeMap::new(),
            resending: Vec::new(),
            unsealing: BTreeSet::new(),
            unrooted: Tracked::new(None),
            blind: Tracked::new(None),
            unrootable: Tracked::new(None),
            account_wraps: Tracked::new(BTreeMap::new()),
            unkept: KeyringsHeld::default(),
            label: String::new(),
            session: 0,
            shows: None,
            shown: std::cell::RefCell::new(None),
            act: Tracked::new(None),
            slotted: None,
            labels: BTreeMap::new(),
            minter: None,
            restatements: 0,
            heard: 0,
            handed: None,
            settles: (0, 0),
            keeps: Stamps::default(),
            seats: Stamps::default(),
            leans: BTreeMap::new(),
            admissions: BTreeMap::new(),
            aliases: BTreeMap::new(),
            untold: false,
            counted: Counted::default(),
            sealers: BTreeSet::new(),
            links: BTreeMap::new(),
            added_in: BTreeMap::new(),
            #[cfg(feature = "counters")]
            vouches: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            opens: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            scanned: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            trusting: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            carrying: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            resolving: std::cell::Cell::new(0),
            joins: None,
            entering: Tracked::new(BTreeMap::new()),
            attempt: Tracked::new(invites::Attempt::None),
            unrooted_rows: BTreeSet::new(),
            sought: BTreeSet::new(),
            filing: BTreeMap::new(),
            shares: Vec::new(),
            resumed: BTreeMap::new(),
            anchors: BTreeMap::new(),
            joined: BTreeMap::new(),
            predecessors: BTreeMap::new(),
            convicted: BTreeSet::new(),
            borne: BTreeMap::new(),
            replayed: Replayed::default(),
            healing: BTreeMap::new(),
            confirmed: None,
        }
    }

    /// docs/spec/sync/keys.yaml, Rooted
    fn rooting(&self, name: &(String, String)) -> bool {
        self.naming.contains_key(name)
    }

    /// docs/spec/sync/keys.yaml, Ordered, Rooted
    fn hold_signed(&mut self, signed: Signed) {
        let rooted = signed.rooted();
        if let Some(name) = rooted.name.audience() {
            self.naming.insert(name.clone(), rooted.root);
        }
        if let Some(name) = rooted.name.audience().cloned() {
            self.seat_signed(&name);
        }
        self.signing.insert(rooted.root, signed);
    }

    /// docs/spec/sync/keys.yaml, Ordered, Rooted
    fn unsign(&mut self, root: &Digest) -> Option<Rooted> {
        let rooted = match self.signing.remove(root)? {
            Signed::Sent { rooted, .. } | Signed::Asked(rooted) => rooted,
        };
        if let Some(name) = rooted.name.audience()
            && self.naming.get(name) == Some(root)
        {
            self.naming.remove(name);
        }
        if let Some(name) = rooted.name.audience() {
            self.seat_signed(name);
        }
        Some(rooted)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn rootings(&self) -> impl Iterator<Item = &Rooted> {
        self.signing.values().map(Signed::rooted)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn sign(&mut self, id: u64, rooted: Rooted) {
        self.hold_root(&rooted);
        self.signed.insert(id, rooted.root);
        self.hold_signed(Signed::Sent { id, rooted });
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn answered_root(&mut self, id: u64) -> Option<Rooted> {
        let root = self.signed.remove(&id)?;
        if !matches!(self.signing.get(&root), Some(Signed::Sent { id: sent, .. }) if *sent == id) {
            return None;
        }
        self.unsign(&root)
    }

    /// docs/spec/sync/keys.yaml, Ordered, Succeeded
    fn calls_since(&mut self, first: u64) -> Vec<Object> {
        let at = self.appends.partition_point(|append| append.id < first);
        let calls: Vec<Object> = self.appends[at..]
            .iter()
            .map(|append| append.args.clone())
            .collect();
        self.counted.rooting += u64::try_from(calls.len()).unwrap_or(u64::MAX);
        calls
    }

    /// docs/spec/sync/keys.yaml, Labeled
    pub(crate) fn label(&mut self, label: &str) {
        label.clone_into(&mut self.label);
    }

    /// docs/spec/sync/keys.yaml, Split
    fn restop(
        &mut self,
        held: Vec<KeyringStop>,
        audiences: &mut [((String, String), Digest, Ring)],
    ) {
        let mut stops = BTreeMap::new();
        for KeyringStop { root, suite } in held {
            if seal::Suite::decode(suite).is_ok() {
                self.unkept.unstopped.push(root);
            } else {
                stops.insert(root, suite);
            }
        }
        for (_, root, ring) in audiences {
            if let Some(suite) = stops.remove(root) {
                ring.condition = Condition::Unsuited(suite);
            }
        }
        for (root, suite) in stops {
            self.rings.hold(&root, Ring::default).condition = Condition::Unsuited(suite);
        }
    }

    /// docs/spec/sync/keys.yaml, Split
    fn repart(&mut self, held: Vec<KeyringSplit>) {
        for KeyringSplit { root, apart } in held {
            let ring = self.proposing(&root);
            match ring.filter(|ring| ring.active() && !ring.entries.is_empty()) {
                Some(ring) => {
                    ring.condition = Condition::Split {
                        apart: apart.into_iter().collect(),
                    };
                }
                None => self.unkept.unsplit.push(root),
            }
        }
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn load(
        partition: String,
        user: String,
        seed: &seal::Seed,
        held: KeyringsHeld,
        (resolve, seated): (Resolve<'_>, &Seatings),
    ) -> Result<Self, seal::SealError> {
        let mut keys = Self::new(partition, user, Device::new(seed.bytes())?);
        let unsent = held.unanswered();
        let mut wraps: BTreeMap<[u8; 32], Vec<KeyringWrap>> = BTreeMap::new();
        for wrap in held.wraps {
            wraps.entry(wrap.root).or_default().push(wrap);
        }
        for pin in held.pins {
            keys.pins.insert(pin.user, pin.root);
        }
        keys.confirmed = held.confirmed;
        *keys.attempt = invites::Attempt::held(held.attempt);
        keys.beside(held.links, held.anchors, held.device, held.predecessors);
        keys.heals(held.heals);
        keys.undeleted(held.deleted);
        let mut audiences = Vec::new();
        for (root, entries) in held.logs {
            let mut ring = Ring::default();
            for entry in entries {
                if ring.push(entry).is_err() {
                    break;
                }
            }
            ring.kept = ring.stored.len();
            match ring.name() {
                Some(Name::Account { user }) => {
                    keys.logs.entry(user.clone()).or_default().insert(root);
                    keys.rings.insert(root, ring);
                }
                Some(Name::Row { table, row, .. }) => {
                    let named = (table.clone(), row.clone());
                    audiences.push((named, root, ring));
                }
                None => {}
            }
        }
        keys.restop(held.stops, &mut audiences);
        keys.touched = keys.rings.keys().copied().collect();
        keys.verify_accounts();
        keys.adopt(&mut wraps.values().flatten());
        let mut chains: BTreeMap<(String, String), Vec<(Digest, Ring)>> = BTreeMap::new();
        for (name, root, ring) in audiences {
            keys.roots.insert(root, name.clone());
            chains.entry(name).or_default().push((root, ring));
        }
        let named: Vec<_> = chains
            .into_iter()
            .map(|(name, logs)| (keys.chain(&name, logs, &wraps), name))
            .collect();
        keys.pin_held();
        keys.anchor();
        let proposed = keys.reroot_held(held.proposed.into_values().collect(), (resolve, seated));
        keys.unsealing = (held.refused.iter())
            .filter_map(|refused| fixed::<KEY_ID>(&refused.sender))
            .collect();
        for sender in held.senders {
            keys.sender_held(sender);
        }
        for (waits, name) in named {
            keys.open_audience(&name, waits);
        }
        keys.repart(held.splits);
        keys.reowe_held(held.owed, proposed);
        let _ = keys.resend(unsent);
        keys.retake(held.joins, held.minted);
        keys.prune();
        Ok(keys)
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
type Branch = (u64, Digest, [u8; 32]);

/// docs/spec/sync/keys.yaml, Judged
fn placed(entries: &[Value]) -> Vec<(u64, &[u8])> {
    let mut read: Vec<(u64, &[u8])> = entries
        .iter()
        .filter_map(|entry| {
            let bytes = entry.get("bytes").and_then(bytes_of)?;
            Some((number(entry.get("at"))?, bytes))
        })
        .collect();
    read.sort_unstable();
    read.dedup();
    read
}

/// docs/spec/sync/keys.yaml, Judged
fn agrees(ring: &Ring, read: &[(u64, &[u8])]) -> bool {
    read.iter().any(|&(at, bytes)| {
        let held = usize::try_from(at).ok().and_then(|at| ring.stored.get(at));
        at + 1 == ring.length() && held.is_some_and(|held| held.bytes == bytes)
    })
}

/// docs/spec/sync/keys.yaml, Judged
fn apart(ring: &Ring, read: &[(u64, &[u8])]) -> bool {
    let twice = read
        .windows(2)
        .any(|pair| matches!(pair, [(one, _), (other, _)] if one == other));
    twice
        || read.iter().any(|&(at, bytes)| {
            let held = usize::try_from(at).ok().and_then(|at| ring.stored.get(at));
            at < ring.length() && held.is_some_and(|held| held.bytes != bytes)
        })
}

/// docs/spec/sync/keys.yaml, Split
fn unrun(read: &[(u64, &[u8])]) -> bool {
    read.windows(2)
        .any(|pair| matches!(pair, [(one, _), (other, _)] if *other > one + 1))
}

/// docs/spec/sync/keys.yaml, Succeeded
fn diverged(
    ring: &mut Ring,
    (root, unkept): (Digest, &mut KeyringsHeld),
    branch: &mut Option<Branch>,
    at: u64,
    bytes: &[u8],
) {
    let first = branch.is_none();
    let prev = match branch.take() {
        Some((place, tip, signer)) if place + 1 == at => Some((tip, Some(signer))),
        Some(_) => None,
        None => match at.checked_sub(1) {
            None => Some(([0; 32], None)),
            Some(before) => usize::try_from(before)
                .ok()
                .and_then(|before| ring.entries.get(before))
                .and_then(|entry| entry.digest().ok())
                .map(|digest| (digest, None)),
        },
    };
    let Some((prev, before)) = prev else {
        return;
    };
    let Ok(entry) = seal::read(bytes, Entry::decode) else {
        return;
    };
    let Ok(digest) = entry.digest() else {
        return;
    };
    if entry.body.prev != prev || entry.check().is_err() {
        return;
    }
    let signer = entry.body.signer;
    let equivocated = first
        && usize::try_from(at)
            .ok()
            .and_then(|at| ring.entries.get(at))
            .is_some_and(|kept| kept.body.signer == signer && kept.body.prev == prev);
    if equivocated || before.is_some_and(|before| before != signer) {
        ring.convict(root, signer, unkept);
    }
    *branch = Some((at, digest, signer));
}

fn roots_of(value: &Value) -> Vec<Digest> {
    match value {
        Value::Array(roots) => roots
            .iter()
            .filter_map(|root| fixed::<32>(root.as_str()?))
            .collect(),
        _ => Vec::new(),
    }
}

/// docs/spec/sync/keys.yaml, Recovery
fn rescuer(code: &Code, root: &Digest) -> Result<(Recipient, Public), seal::SealError> {
    let rescuer = code.member(root, Kind::Recovery)?;
    Ok((
        Recipient {
            member: Member {
                kind: Kind::Recovery,
                key: rescuer.key(),
            },
            recipient: *rescuer.holder().public(),
        },
        rescuer.holder().published().clone(),
    ))
}

/// docs/spec/sync/keys.yaml, Staged, Paged
fn staging(
    root: Option<&Digest>,
    stage: &(String, String),
    wraps: Vec<Value>,
    run: Vec<Vec<u8>>,
    entries: Vec<Vec<u8>>,
) -> Object {
    let mut staged = Object::with_capacity(3);
    staged.insert("key", text(&stage.0));
    staged.insert("device", text(&stage.1));
    staged.insert(
        "entries",
        Value::Array(run.into_iter().map(Value::Bytes).collect()),
    );
    let mut call = Object::with_capacity(5);
    if let Some(root) = root {
        call.insert("root", text(&Hex::encode(root)));
    }
    call.insert(
        "entries",
        Value::Array(entries.into_iter().map(Value::Bytes).collect()),
    );
    call.insert("wraps", Value::Array(wraps));
    call.insert("senders", Value::Array(Vec::new()));
    call.insert("stage", Value::Object(staged));
    call
}

/// docs/spec/sync/keys.yaml, Staged
fn marked(row: Value) -> Value {
    let Value::Object(mut row) = row else {
        return row;
    };
    row.insert("filed", Value::Boolean(true));
    Value::Object(row)
}

fn recipients_of(rows: &[KeyringRecipient]) -> Vec<Recipient> {
    rows.iter()
        .filter_map(|each| {
            Some(Recipient {
                member: Member {
                    kind: kind_of(each.kind)?,
                    key: each.member,
                },
                recipient: each.recipient,
            })
        })
        .collect()
}

/// docs/spec/sync/keys.yaml, Staged, Held
fn keyed(bytes: &[Vec<u8>], keyed: Option<(usize, &[KeyringRecipient])>) -> Vec<KeyringEntry> {
    bytes
        .iter()
        .enumerate()
        .map(|(place, entry)| KeyringEntry {
            bytes: entry.clone(),
            recipients: match keyed {
                Some((at, recipients)) if at == place => recipients.to_vec(),
                _ => Vec::new(),
            },
        })
        .collect()
}

/// docs/spec/sync/keys.yaml, Deleted
struct Deleted {
    member: String,
    at: Option<u64>,
    accounts: Option<Vec<Digest>>,
    /// docs/spec/sync/keys.yaml, Deleted
    queued: u64,
}

/// docs/spec/sync/keys.yaml, Rooted
fn audience_name(name: &(String, String)) -> Name {
    Name::Row {
        table: name.0.clone(),
        row: name.1.clone(),
        keyed: true,
    }
}

/// docs/spec/sync/keys.yaml, Deleted
fn pending(name: &(String, String), log: &Log, accounts: &[Digest], at: u64) -> bool {
    let named = audience_name(name);
    accounts.iter().any(|root| {
        log.rooted(&named, root).is_ok() && log.removed(root).is_none_or(|removed| removed < at)
    })
}

/// docs/spec/sync/keys.yaml, Deleted
fn removed_since(log: &Log, accounts: &[Digest], at: u64) -> bool {
    accounts
        .iter()
        .any(|root| log.removed(root).is_some_and(|removed| removed >= at))
}

/// docs/spec/sync/keys.yaml, Deleted
fn deleted(store: &storage::Step<'_>, table: &str, id: &str) -> Result<bool, StorageError> {
    let Some(row) = RowId::decode(id) else {
        return Ok(false);
    };
    let filing = store.ids().resolve(table, row)?;
    Ok(crate::handlers::ids::at(store, table, filing.id(), |doc| {
        store.documents().image(doc)
    })?
    .is_none()
        && store.writes().base(table, filing.id())?.is_some())
}

/// docs/spec/sync/keys.yaml, Deleted
fn gone(store: &storage::Step<'_>, table: &str, id: &str) -> Result<bool, StorageError> {
    let Some(row) = RowId::decode(id) else {
        return Ok(true);
    };
    let filing = store.ids().resolve(table, row)?;
    Ok(crate::handlers::ids::at(store, table, filing.id(), |doc| {
        store.documents().image(doc)
    })?
    .is_none()
        && store.writes().base(table, filing.id())?.is_none())
}

/// docs/spec/sync/keys.yaml, Anchored
fn unvouched(log: &Log, holdings: &Holdings, member: &Digest) -> bool {
    let (Some(device), Some((by, _))) = (log.adder(member), log.admitted(member)) else {
        return false;
    };
    holdings
        .accounts
        .get(by)
        .is_some_and(|account| !account.device(device))
}

/// docs/spec/fields/sealed.yaml, Envelope
fn ordinal(log: &Log, id: &[u8; KEY_ID]) -> Option<u32> {
    log.ordinal(id)
}

fn walk(log: &Log, id: &[u8; KEY_ID], walked: &mut u64) -> Option<u32> {
    *walked += 1;
    ordinal(log, id)
}

/// docs/spec/sync/keys.yaml, Appended; docs/spec/fields/sealed.yaml, Unkeyed
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(refusal: &remote::KeyringRefusal) -> Failure {
    Failure {
        code: Some(refusal.code.clone()),
        refusal: refusal.refusal.clone(),
        ..Failure::plain(refusal.message.clone())
    }
}

/// docs/spec/errors/codes.yaml, Invariant
#[cold]
#[optimize(size)]
#[inline(never)]
fn unordered() -> Failure {
    Failure::coded(
        "EMBEDDED_INVARIANT",
        "the deployment answered this account's root with another head",
    )
}

/// docs/spec/sync/keys.yaml, Rooted
#[cold]
#[optimize(size)]
#[inline(never)]
fn unrootable(error: &seal::SealError) -> Failure {
    if matches!(error, seal::SealError::Limit(_)) {
        let mut failure = Failure::coded(
            "EMBEDDED_INADMISSIBLE",
            "this user's principal is longer than a signed keyring entry holds",
        );
        failure.refusal = Some("limitExceeded".to_owned());
        return failure;
    }
    // docs/spec/fields/sealed.yaml, Suited
    if let seal::SealError::Unsuited(suite) = error {
        let mut failure = Failure::coded(
            "EMBEDDED_SEALED",
            format!(
                "this device's keyring stopped at suite {suite}, which this version does not read"
            ),
        );
        failure.refusal = Some("unsuited".to_owned());
        return failure;
    }
    Failure::coded(
        "EMBEDDED_INVARIANT",
        format!("this device's account root did not sign: {error}"),
    )
}
