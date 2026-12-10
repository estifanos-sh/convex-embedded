//! The keyrings of one partition (docs/spec/sync/keys.yaml, Held): the signed-in user's account,
//! the member accounts its audiences name, and each audience it reads or seals to. Each log is
//! verified once from what the store holds and extended by each answer past its tip; each
//! generation key is opened once under the device key and kept only in memory, as is each sender
//! key once a value names it.

mod acts;
mod answers;
#[cfg(feature = "counters")]
mod bench;
mod invites;
mod owed;
mod reads;
mod reappends;
mod records;
mod rekeys;
mod relinks;
mod removals;
mod roots;
mod seals;
mod senders;
mod tips;
mod verify;

use std::collections::{BTreeMap, BTreeSet};

use binding::{Failure, KeysRing};
use remote::link::room;
use seal::layout::{Anchor, Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use seal::{
    Bound, Code, Device, Entropy, HANDLE, Held, Holder, KEY_ID, Key, Log, Place, Recipient,
};
use storage::{
    EmbeddedStore, KeyringDeleted, KeyringEntry, KeyringOwed, KeyringPin, KeyringProposed,
    KeyringRecipient, KeyringSender, KeyringUnsent, KeyringWrap, KeyringsHeld, StorageError,
};
use value::{Digest, Hex, Limits, Object, Reader, RowId, Value, Writer};

use acts::Asked;
pub(crate) use acts::{Listed, Moved, Read, Status, Wanted};
#[cfg(feature = "counters")]
pub use bench::Bench;
pub use invites::Share;

const APPEND: &str = "_embedded/keyrings:append";
const ENTRIES: &str = "_embedded/keyrings:entries";
const WRAP: &str = "_embedded/keyrings:wrap";
const SENDERS: &str = "_embedded/keyrings:senders";
const RECIPIENTS: &str = "_embedded/keyrings:recipients";
const FIND: &str = "_embedded/keyrings:find";
/// The entries, recipients or sender records one read answers; the next read starts where it
/// ended.
const PAGE: i64 = 256;
/// docs/spec/sync/keys.yaml, Paged: the wraps, or the staged `Remove`s, one staging page carries.
/// Each spends two of a call's index ranges (its member's newest entry and its wrap), so a full page
/// spends half of them, the rest left to the call's own.
const STAGED: usize = Limits::INDEX_RANGES / 4;

/// Why a value did not open.
pub(crate) enum Unopened {
    /// The deployment has not answered a read the key waits on.
    Unloaded,
    /// No key this device holds or was answered opens it: what is missing.
    Unheld(&'static str),
    Forged,
}

/// The verifier's holdings: every account log verified, the root of each of its entries' digests,
/// the roots of the logs each device was ever held by, each key's recipients read whole, the length
/// the deployment last answered a read of each account log, and the account logs that refused an
/// entry, which no read extends past it.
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
    /// docs/spec/sync/keys.yaml, Anchored: the account log `root`'s entries past its first `from`,
    /// each a tip an anchor may name, and the devices it holds, whichever path verified the log.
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

/// One log as held: its entries decoded and as they arrived, and its verified state once every
/// account it names is held.
#[derive(Default)]
struct Ring {
    entries: Vec<Entry>,
    stored: Vec<KeyringEntry>,
    log: Option<Log>,
    /// Every account the log names a member, at its root, an `Add` or a `Key`'s recipients.
    named: BTreeSet<Digest>,
    /// Each `Key`'s recipients pushed since the holdings last took them.
    filed: Vec<([u8; KEY_ID], Vec<Recipient>)>,
    /// docs/spec/sync/keys.yaml, Staged: each audience `Key` an answer held whose recipients are
    /// not yet read whole, by its id: its place among `stored` and the rows read so far.
    reading: BTreeMap<[u8; KEY_ID], (usize, Vec<KeyringRecipient>)>,
    /// This device's entries past the tip, out of the log until the deployment orders them
    /// (docs/spec/sync/keys.yaml, Ordered).
    proposed: Option<Proposed>,
    /// This device's entries the deployment ordered, in the log but settled only once they verify.
    ordered: Option<Ordered>,
    /// The length the deployment last answered past this log's, read to before this device signs
    /// on it.
    behind: u64,
    /// The stored entries the store holds or is handed: a verified prefix (docs/spec/sync/keys.yaml,
    /// Held).
    kept: usize,
    /// docs/spec/sync/keys.yaml, Split: an answer held another entry at the kept tip's place, so
    /// the log stays as kept and nothing more is signed on it or sealed under it.
    split: bool,
    /// The signers of the entries an answer held in the place of kept ones, whom a successor drops
    /// (docs/spec/sync/keys.yaml, Succeeded).
    apart: BTreeSet<[u8; 32]>,
}

/// Entries this device appended to a log, by the append carrying them, and the memberships they
/// settle, owed again when the deployment orders another device's entries in their place.
struct Proposed {
    id: u64,
    prev: Digest,
    tip: Digest,
    /// The log's length once they join it.
    length: u64,
    entries: Vec<KeyringEntry>,
    owed: Vec<Owed>,
    /// The generation a removal's `Key` opens and this account's wrap of it.
    rekeyed: Option<(Key, Holder, KeyringWrap)>,
    /// Whether it carries a fresh generation, which nothing seals before it settles.
    rekeys: bool,
    /// The generation it stages, kept past a refusal for the next re-key's
    /// (docs/spec/sync/keys.yaml, Staged).
    staging: Option<Box<Draft>>,
}

/// The members whose wraps one staging page carries.
type Filed = Vec<Digest>;

/// docs/spec/sync/keys.yaml, Staged: a fresh generation this device stages on an audience: its key,
/// its link to the generation `older` it replaces, its own account's wrap, each member's wrap at
/// the recipient it was wrapped to, the members whose wraps a page the deployment answered filed,
/// and each page unanswered. A `Key` refused for an entry ordered ahead of it keeps
/// it, so the next signs on the new tip and stages only what it lacks; another generation, or a
/// member it wrapped no longer named at that recipient, ends it.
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

    /// Whether a re-key of the generation `older` to `current` signs this staging's `Key`.
    fn holds(&self, older: &[u8; KEY_ID], current: &BTreeMap<Digest, [u8; 32]>) -> bool {
        self.older == *older
            && self
                .wraps
                .iter()
                .all(|(member, (recipient, _))| current.get(member) == Some(recipient))
    }

    /// The generation it opens and this account's wrap of it, once its `Key` is ordered.
    fn opened(self) -> Option<(Key, Holder, KeyringWrap)> {
        let own = self.own?;
        Some((self.key, self.holder, own))
    }
}

/// This device's entries the deployment answered the head, through the log's `length`: the
/// memberships they settle are paid, and the generation they open is taken, only once the log
/// verifies them (docs/spec/sync/keys.yaml, Ordered).
struct Ordered {
    length: u64,
    owed: Vec<Owed>,
    rekeyed: Option<(Key, Holder, KeyringWrap)>,
    rekeys: bool,
}

/// A root this device appended, out of every log until the deployment answers it the head
/// (docs/spec/sync/keys.yaml, Ordered): an account's, or an audience's with its first members, the
/// generation it opened and this device's own wrap of it.
struct Rooted {
    name: Option<(String, String)>,
    root: Digest,
    tip: Digest,
    entries: Vec<KeyringEntry>,
    opened: (Key, Holder),
    wrap: KeyringWrap,
    owed: Vec<Owed>,
}

impl Ring {
    /// An entry whose recipients, a `Key`'s, are held whole: the store's, or this device's own.
    fn push(&mut self, stored: KeyringEntry) -> Result<(), seal::SealError> {
        self.pushed(stored, true)
    }

    /// An entry an answer held: an audience `Key`'s recipients are read apart, page by page
    /// (docs/spec/sync/keys.yaml, Staged).
    fn pushed(&mut self, stored: KeyringEntry, whole: bool) -> Result<(), seal::SealError> {
        let mut input = Reader::new(&stored.bytes);
        let entry = Entry::decode(&mut input).map_err(seal::SealError::layout)?;
        input.finish().map_err(seal::SealError::layout)?;
        let audience = matches!(self.name(), Some(Name::Audience { .. }));
        match &entry.body.op {
            Op::Key { id, .. } if !whole && audience => {
                self.reading.insert(*id, (self.stored.len(), Vec::new()));
            }
            Op::Key { id, .. } => {
                self.filed.push((*id, recipients_of(&stored.recipients)));
            }
            Op::Root { member, .. } | Op::Add { member, .. }
                if matches!(member.kind, Kind::Account | Kind::Sealer) =>
            {
                self.named.insert(member.key);
            }
            // docs/spec/sync/keys.yaml, Invited: the joiner's account log is read through the
            // audience as an added account's is, or no member verifies its `Invited`.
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

    fn root(&self) -> Option<Digest> {
        self.entries.first().and_then(|entry| entry.digest().ok())
    }

    fn tip(&self) -> Option<Digest> {
        self.entries.last().and_then(|entry| entry.digest().ok())
    }

    /// Whether this device may sign on the tip: no append of its own unanswered or unverified,
    /// the log read to the length the deployment last answered, and every entry held verified,
    /// `verified` long (docs/spec/sync/keys.yaml, Ordered).
    fn settled(&self, verified: u64) -> bool {
        self.proposed.is_none()
            && self.ordered.is_none()
            && !self.split
            && self.length() >= self.behind
            && verified == self.length()
    }

    /// Whether a fresh generation of this device's is unanswered or unverified.
    fn rekeying(&self) -> bool {
        self.proposed
            .as_ref()
            .is_some_and(|proposed| proposed.rekeys)
            || self.ordered.as_ref().is_some_and(|ordered| ordered.rekeys)
    }

    /// The first entry a read of this log asks for: the kept tip's, so an answer that holds
    /// another entry in its place is seen (docs/spec/sync/keys.yaml, Split).
    fn from(&self) -> u64 {
        self.length().saturating_sub(1)
    }

    fn name(&self) -> Option<&Name> {
        match &self.entries.first()?.body.op {
            Op::Root { name, .. } => Some(name),
            _ => None,
        }
    }

    /// The root an audience log's second entry names it the successor of.
    fn succeeds(&self) -> Option<Digest> {
        match &self.entries.get(1)?.body.op {
            Op::Succeeds { root, .. } => Some(*root),
            _ => None,
        }
    }

    /// Verifies the log from its root once, then extends it by the entries past its tip, keeping
    /// those before one it refuses or waits on (docs/spec/sync/keys.yaml, Anchored).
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

    /// The entries of the verified prefix of `length` not yet handed to the store, handed.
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

    /// Drops the entries past the verified tip, which a refused answer left
    /// (docs/spec/sync/keys.yaml, Split).
    fn refused(&mut self, length: u64) {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        if self.stored.len() <= length {
            return;
        }
        let mut stored = std::mem::take(&mut self.stored);
        stored.truncate(length);
        let mut reading = std::mem::take(&mut self.reading);
        reading.retain(|_, (at, _)| *at < length);
        let unread: BTreeSet<usize> = reading.values().map(|(at, _)| *at).collect();
        let mut rebuilt = Self {
            log: self.log.take(),
            proposed: self.proposed.take(),
            ordered: self.ordered.take(),
            behind: self.behind,
            kept: self.kept.min(length),
            split: self.split,
            ..Self::default()
        };
        for (at, entry) in stored.into_iter().enumerate() {
            if rebuilt.pushed(entry, !unread.contains(&at)).is_err() {
                break;
            }
        }
        rebuilt.filed.clear();
        rebuilt.reading = reading;
        *self = rebuilt;
    }

    /// Drops every entry of a log no answer has rooted yet, its pending append kept.
    fn clear(&mut self) {
        self.entries.clear();
        self.stored.clear();
        self.named.clear();
        self.filed.clear();
        self.reading.clear();
    }

    /// A page of the recipients of the `Key` `id`, the last when `done`: once whole they are filed
    /// beside its entry, as the store keeps them (docs/spec/sync/keys.yaml, Staged).
    fn recipients(&mut self, id: &[u8; KEY_ID], page: Vec<KeyringRecipient>, done: bool) -> bool {
        let Some((_, rows)) = self.reading.get_mut(id) else {
            return false;
        };
        for row in page {
            if rows.last().is_none_or(|last| last.member < row.member) {
                rows.push(row);
            }
        }
        if !done {
            return true;
        }
        let Some((at, rows)) = self.reading.remove(id) else {
            return false;
        };
        for row in &rows {
            if row.kind == kind_byte(Kind::Account) {
                self.named.insert(row.member);
            }
        }
        self.filed.push((*id, recipients_of(&rows)));
        if let Some(stored) = self.stored.get_mut(at) {
            stored.recipients = rows;
        }
        true
    }

    fn length(&self) -> u64 {
        u64::try_from(self.entries.len()).unwrap_or(u64::MAX)
    }
}

/// This device's account: its log and its newest generation, opened under the device key.
struct Account {
    root: Digest,
    opened: Option<(Key, Holder)>,
    /// Each older generation opened through the link of the one after it, by its public half:
    /// what an audience not yet re-keyed past a removal is wrapped to.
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

    /// The root's newest generation moved to `newest`: a wrap of it is coming unless one is held.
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

/// A member account as an audience is wrapped to it: its root and newest public half.
type Grantee = (Digest, [u8; 32]);

/// What the deployment answered of the root naming an audience row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    Asked,
    Unrooted,
    Rooted(Digest),
}

/// An audience as this device reads and seals it.
struct Audience {
    ring: Ring,
    /// The deployment's answer of its root: `None` until answered.
    found: Found,
    wrap: Asked<KeyringWrap>,
    /// Each generation opened, by ordinal.
    opened: BTreeMap<u32, (Key, Holder)>,
    /// Each generation's sender records, by sender id, as they arrived.
    records: BTreeMap<u32, BTreeMap<[u8; KEY_ID], Vec<u8>>>,
    /// Each generation's verified sender keys, by sender id.
    senders: BTreeMap<(u32, [u8; KEY_ID]), Key>,
    /// Each generation's sender records that no log entry can admit and no signature or wrap
    /// verifies, never opened again.
    unverified: BTreeSet<(u32, [u8; KEY_ID])>,
    /// This device's sender key of the newest generation.
    own: Option<(u32, Key)>,
    /// The deployment refused this device's root of the row: it roots it no more until a `find`
    /// answer moves.
    refused: bool,
    /// docs/spec/sync/keys.yaml, Staged: the generation this device staged whose `Key` the
    /// deployment refused, which its next re-key signs again.
    staging: Option<Box<Draft>>,
    /// The handles a value named that a read of the records they prefix, asked after the value
    /// was met, answered without a new one, so the value is Unkeyed; and the handles a value
    /// waits on, whose read is held until a record opens it.
    exhausted: BTreeSet<(u32, [u8; HANDLE])>,
    missing: BTreeMap<u32, BTreeSet<[u8; HANDLE]>>,
    /// The sender id a handle's read pages after while the records it prefixes fill whole pages;
    /// absent, the read pages from the prefix.
    paged: BTreeMap<(u32, [u8; HANDLE]), [u8; KEY_ID]>,
    /// A read of this keyring the deployment refused: what it waited on is not coming.
    failed: bool,
    /// docs/spec/sync/keys.yaml, Succeeded: the successor the deployment named, read and verified
    /// until this device adopts it, and the log this one succeeded, whose values keep opening.
    next: Option<Box<Self>>,
    prior: Option<Box<Self>>,
    /// docs/spec/sync/keys.yaml, Reappended: the length of the succeeded log through which this
    /// device found nothing left to re-append here, and this log's length it found that at. What
    /// it dropped is decided by the members this log names, so a log that moved is walked again
    /// from the newest re-append.
    reappending: (u64, u64),
}

impl Audience {
    /// Ends the wait of the handle `handle` of the generation `at`, opened or refused for good,
    /// and with it the read of its records.
    fn settle(&mut self, at: u32, handle: [u8; HANDLE]) {
        if let Some(waiting) = self.missing.get_mut(&at) {
            waiting.remove(&handle);
            if waiting.is_empty() {
                self.missing.remove(&at);
            }
        }
        self.exhausted.remove(&(at, handle));
        self.paged.remove(&(at, handle));
    }

    fn new() -> Self {
        Self {
            ring: Ring::default(),
            found: Found::Asked,
            wrap: Asked::Unanswered,
            opened: BTreeMap::new(),
            records: BTreeMap::new(),
            senders: BTreeMap::new(),
            unverified: BTreeSet::new(),
            own: None,
            refused: false,
            staging: None,
            exhausted: BTreeSet::new(),
            paged: BTreeMap::new(),
            missing: BTreeMap::new(),
            failed: false,
            next: None,
            prior: None,
            reappending: (0, 0),
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the successions the row passed through to this log's
    /// root and the ordinal among the row's generations of its first, as its verified `Succeeds`
    /// states them, so a device that first meets the row past a succession reads what one that
    /// witnessed it counted.
    fn succession(&self) -> (u32, u32) {
        self.ring.log.as_ref().map_or_default(Log::succession)
    }

    /// This audience, its successor or a log it succeeded, whichever `root` roots.
    fn chained(&mut self, root: &Digest) -> Option<&mut Self> {
        if self.root() == Some(*root) {
            return Some(self);
        }
        if self
            .next
            .as_ref()
            .is_some_and(|next| next.root() == Some(*root))
        {
            return self.next.as_deref_mut();
        }
        self.prior
            .as_deref_mut()
            .and_then(|prior| prior.chained(root))
    }

    /// The log of the row's generation `at`, an envelope's ordinal, and that generation's ordinal
    /// in it (docs/spec/sync/keys.yaml, Succeeded).
    fn era(&mut self, at: u32) -> Option<(&mut Self, u32)> {
        match at.checked_sub(self.succession().1) {
            Some(local) => Some((self, local)),
            None => self.prior.as_deref_mut().and_then(|prior| prior.era(at)),
        }
    }

    /// The `depth`th log of the chain this audience ends: itself, then each it succeeded.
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

    /// Takes the held wrap of the newest generation its verified log names, the one it seals
    /// under, whichever order the wraps were kept in.
    fn newest(&mut self, wraps: &BTreeMap<Digest, Vec<KeyringWrap>>) {
        let newest = self.ring.log.as_ref().and_then(Log::key).map(|(id, _)| *id);
        self.wrap = self
            .ring
            .root()
            .and_then(|root| {
                wraps
                    .get(&root)?
                    .iter()
                    .find(|wrap| Some(wrap.key) == newest)
                    .cloned()
            })
            .map_or(Asked::Unanswered, |wrap| Asked::Answered(Some(wrap)));
    }

    fn root(&self) -> Option<Digest> {
        self.ring.root().or(match self.found {
            Found::Rooted(root) => Some(root),
            Found::Asked | Found::Unrooted => None,
        })
    }
}

/// A member this device adds to an audience, or removes from it, once both are held
/// (docs/spec/sync/keys.yaml, Added), kept in the store until its entry is ordered.
type Owed = KeyringOwed;

/// One owed membership: whether a removal, then its audience, user, membership row and the push
/// that owed it; removals sort first, so a row deleted and another inserted in one push leaves the
/// user a member.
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

/// What an open owes no more: a membership row's settled entry, by whether a removal, the row, the
/// user it names and the push that owed it.
type Settled = (bool, String, String, u64);

fn settled(owed: &Owed) -> Settled {
    (
        owed.removed,
        owed.member.clone(),
        owed.user.clone(),
        owed.push,
    )
}

/// docs/spec/sync/peers.yaml, Room, Scope: an audience this device trusts whose verified log admits
/// its account, or its account's own log, as the logs it verified alone name it: its root, each
/// member account with the devices its verified log names, and the accounts a membership delete
/// this device holds removed, and the account roots the audience log's ordered `Remove`s removed.
pub(crate) struct Seated {
    pub(crate) scope: crate::rooms::Scope,
    pub(crate) root: Digest,
    pub(crate) me: room::Author,
    pub(crate) members: Vec<room::Member>,
    /// The user each member account's verified log roots, by that account's root
    /// (docs/spec/sync/peers.yaml, Observed).
    pub(crate) users: BTreeMap<Digest, String>,
    pub(crate) withheld: Vec<u32>,
    pub(crate) removed: Vec<Digest>,
    /// The newest root's audience log as this device verified it: its chain digest and era at
    /// each length from 0, and each root it succeeded, oldest first, as their logs stand
    /// (docs/spec/sync/peers.yaml, Room, Ranked; docs/spec/sync/keys.yaml, Succeeded).
    pub(crate) log: Vec<(Digest, room::Era)>,
    pub(crate) before: Vec<Vec<(Digest, room::Era)>>,
    /// docs/spec/sync/peers.yaml, Room: whether this device holds `log` read through the length
    /// the deployment last answered, every entry it holds verified.
    pub(crate) read: bool,
    /// docs/spec/sync/keys.yaml, Added: each membership delete this device's own run made that the
    /// log has not ordered: the removed account's root and the log's length at the delete.
    pub(crate) deleted: Vec<(Digest, u32)>,
    /// docs/spec/sync/peers.yaml, Checked: what the device's schema lets the room's frames write.
    pub(crate) tables: room::Tables,
    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) rule: room::Rule,
}

/// docs/spec/sync/peers.yaml, Room, Ranked: the audience `held`'s newest log `log` as a room's
/// order reads it, its chain digest and era at each length from 0, at the successions its
/// `Succeeds` states, and each root it succeeded that this device holds, oldest first, one
/// succession apart (docs/spec/sync/keys.yaml, Succeeded).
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

/// One root's audience log as a room's order reads it: its chain digest and era at each length.
type Chain = Vec<(Digest, room::Era)>;

/// The log `log` of the keyring `ring` as a room's order reads it, its root `successions` past the
/// row's first: its chain digest and era at each length from 0.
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

/// The hosted id of an audience row as this device holds it, the store's or, with none, itself.
pub(crate) type Resolve<'r> = &'r dyn Fn(&str, &str) -> Option<String>;

pub(crate) struct Keys {
    partition: String,
    user: String,
    device: Device,
    holdings: Holdings,
    /// Every account log held, verified or not yet.
    rings: BTreeMap<Digest, Ring>,
    /// The roots of `rings`, by the user each names.
    logs: BTreeMap<String, BTreeSet<Digest>>,
    account: Option<Account>,
    /// The deployment's answer of this user's own account roots.
    found: Option<Vec<Digest>>,
    audiences: BTreeMap<(String, String), Audience>,
    /// The account roots each other user's directory row answered.
    users: BTreeMap<String, Option<Vec<Digest>>>,
    /// docs/spec/sync/keys.yaml, Added: each user a membership row of an audience row named,
    /// delivered deleted, by audience and user: the row, and the audience log's length when it was,
    /// none while no log was held. Until the log removes the user past that length, nothing is
    /// sealed to the audience; kept in the store, so a restart forgets none.
    deleted: BTreeMap<(String, String, String), Deleted>,
    /// The pending deletes whose user's accounts are not yet known, by user, audience table and row.
    unknown: BTreeSet<(String, String, String)>,
    /// docs/spec/sync/keys.yaml, Anchored: the membership rows this device holds live, by audience
    /// and user, the rows of each: a member a re-key removes for an unvouched `Add` is added again
    /// while one is held.
    rows: BTreeMap<(String, String, String), BTreeSet<String>>,
    /// The pending deletes whose user the audience's log added at or past the length it held when
    /// the delete was delivered: each owes the `Remove` the delete's writer may never append.
    unadded: BTreeSet<(String, String, String)>,
    /// The audiences whose log moved, and the users whose accounts may have, since the pending
    /// deletes were last looked at: a turn looks at theirs alone.
    pruning: BTreeSet<(String, String)>,
    named: BTreeSet<String>,
    /// The account root first seen for each other user, verified naming it: the one this device
    /// adds that user under and trusts an invitation of, whatever root the directory answers
    /// later, kept in the store (docs/spec/sync/keys.yaml, Appended, Trusted).
    pins: BTreeMap<String, Digest>,
    /// The accounts this device's own account admitted to an audience it verified
    /// (docs/spec/sync/keys.yaml, Trusted).
    vouched: BTreeSet<Digest>,
    /// Every account a verified audience log admitted: the account logs the store keeps.
    admitted: BTreeSet<Digest>,
    /// Account logs verified past what the store keeps, kept once an audience admits them.
    unanchored: BTreeSet<Digest>,
    owed: BTreeMap<Debt, Owed>,
    /// Each membership row whose entry the deployment ordered while the queued push that owed it
    /// is queued: owed no more at an open (docs/spec/sync/keys.yaml, Ordered).
    settled: BTreeMap<Settled, Owed>,
    /// Each audience by its root, once one is held or answered.
    roots: BTreeMap<Digest, (String, String)>,
    /// The audiences a log's verification waits on an account log for, by that account.
    waiting: BTreeMap<Digest, BTreeSet<(String, String)>>,
    /// docs/spec/sync/keys.yaml, Generation: the audiences each account a verified log names is
    /// named in; the audiences whose newest generation wraps another member account at a
    /// generation older than its newest verified one; and those of them a seal waits on.
    membership: BTreeMap<Digest, BTreeSet<(String, String)>>,
    behind: BTreeSet<(String, String)>,
    wanted: BTreeSet<(String, String)>,
    /// docs/spec/fields/sealed.yaml, Served: the audiences holding a sender record this device
    /// signed, by the record's handle.
    handles: BTreeMap<[u8; HANDLE], BTreeSet<(String, String)>>,
    /// The account logs and audiences an answer moved since they were last verified.
    touched: BTreeSet<Digest>,
    appends: Vec<remote::KeyringAppend>,
    appended: u64,
    /// The log each unanswered append of entries extends, by the append.
    proposals: BTreeMap<u64, Digest>,
    /// The audience each unanswered staging page stages a generation of, by the append.
    pages: BTreeMap<u64, Digest>,
    /// Each unanswered root, by the append carrying it.
    rootings: BTreeMap<u64, Rooted>,
    /// docs/spec/sync/keys.yaml, Recovery: the account root this device owes, whose recovery
    /// code its slot is to answer before the root is appended, and that code once it did.
    recovering: Option<Digest>,
    recovery: Option<Code>,
    /// This device's sender record each unanswered append carries, by the append.
    unsent: BTreeMap<u64, KeyringUnsent>,
    /// This device's sender records an append answered with an error, sent again at the next
    /// answer the deployment gives (docs/spec/sync/keys.yaml, Ordered).
    resending: Vec<KeyringUnsent>,
    /// The deployment refused this device's account root, with that refusal: it roots none until
    /// `find` moves.
    unrooted: Option<Failure>,
    /// The deployment refused a read of this device's own account, with that refusal: none is
    /// rooted until an answer of it ends the refusal.
    blind: Option<Failure>,
    /// This device cannot sign its account's root: its principal is past a signed entry's bound
    /// (docs/spec/sync/keys.yaml, Rooted), or the root it signed does not verify.
    unrootable: Option<Failure>,
    /// The wraps to this device of its account's generations the deployment answered, by account
    /// root, each root's read asked again once its newest generation moves.
    account_wraps: BTreeMap<Digest, Wraps>,
    /// What this device signed or the deployment answered since the store last kept it.
    unkept: KeyringsHeld,
    /// The host's label of this device, which its account's root or link record seals
    /// (docs/spec/sync/keys.yaml, Labeled).
    label: String,
    /// The account tip at which this device last found a link it shows, none since it moved.
    shows: Option<Digest>,
    /// The one act a call of `_embedded/keys` started, which that call waits on.
    act: Option<acts::Act>,
    /// The code the recovery slot holds for an account root, as it last answered.
    slotted: Option<(Digest, Code)>,
    /// Each device's label opened, which its own entry fixes once (docs/spec/sync/keys.yaml,
    /// Labeled).
    labels: BTreeMap<[u8; 32], String>,
    /// Whether this device added the current recovery member of its account, at the tip it found
    /// so (docs/spec/sync/keys.yaml, Recovery).
    minter: Option<(Digest, bool)>,
    /// What `_embedded/keys` reads moved since the watches last heard (docs/spec/sync/keys.yaml,
    /// Unlocked), and how many times it did.
    restatements: u64,
    heard: u64,
    /// How many keeps wrote a log entry, a wrap or a sender record, so a session tells its links
    /// its tips again only when one moved (docs/spec/sync/peers.yaml, Keyrings).
    pub(crate) moves: u64,
    /// Counted work at open (docs/spec/sync/keys.yaml, Held).
    pub(crate) counted: Counted,
    /// The membership tables whose rows add sealers, not readers (docs/spec/sync/keys.yaml, Sealer).
    pub(crate) sealers: BTreeSet<String>,
    /// docs/spec/sync/keys.yaml, Trusted: the inviter root each invite text this device unlocked
    /// pinned, by the one audience it counts in.
    links: BTreeMap<(String, String), Digest>,
    /// docs/spec/sync/keys.yaml, Invited: each join this device filed, by its invite's token, and
    /// the token each unanswered filing carries, by the append.
    entering: BTreeMap<String, invites::Join>,
    filing: BTreeMap<u64, String>,
    /// The links minted invites owe the host's share.
    shares: Vec<(String, String)>,
    /// docs/spec/sync/keys.yaml, Invited: each invite whose link a call before the last open
    /// shared, by its audience row, with the url its link carries: registered in the turns until
    /// its `Invite` is ordered, and continued by the next `keys.invite` call on that audience.
    resumed: BTreeMap<(String, String), (String, invites::Minted)>,
    /// docs/spec/sync/keys.yaml, Anchored: the keyless audiences a removal of a device of this
    /// account owes an `Anchor{}`, kept in the store.
    anchors: BTreeSet<(String, String)>,
    /// docs/spec/sync/keys.yaml, Invited: the joins that started this user over and whose
    /// `Invited` the log ordered while their call waited, each by its token with its audience row.
    joined: BTreeMap<String, String>,
    /// docs/spec/sync/keys.yaml, Slot: each device the store's keys were held under before this
    /// one whose `Remove` is not yet ordered, a restore's predecessors, with the newest commit
    /// sequence the queue held at the open that found it, 0 until that open's queue is read: their
    /// `Remove`s go before any other append and every record queued past that sequence.
    predecessors: BTreeMap<[u8; 32], u64>,
    /// docs/spec/sync/keys.yaml, Leave: the other devices of this account a proof a room of this
    /// device holds convicts, whose `Remove`s this device owes while its account's log names them.
    convicted: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/keys.yaml, Ordered: the newest commit sequence a record may hold and still
    /// be pushed while a sender record of this device's is unanswered, so its append is ordered
    /// before any push that seals under it: the sequence before the first commit after it was
    /// filed, and 0 for the records a reopen found queued beside one. `unbound` while a record
    /// filed since no commit yet bounded.
    sealing: Option<u64>,
    unbound: bool,
    /// docs/spec/sync/keys.yaml, Added: each audience a direct pin heals, the root this account's
    /// own add used there and the root the pin names.
    healing: BTreeMap<(String, String), (Digest, Digest)>,
    /// docs/spec/sync/keys.yaml, Recovery: the account root whose shown recovery code the user
    /// typed back, a mark in the store: none is shown for it again, and its slot is kept.
    confirmed: Option<Digest>,
}

/// The work an open and each value cost, which `bench-store scale seal` reads.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Counted {
    pub(crate) verified: u64,
    pub(crate) unwrapped: u64,
    pub(crate) opened: u64,
    pub(crate) sealed: u64,
    pub(crate) wrapped: u64,
    pub(crate) succeeded: u64,
    /// Pending deletes, and account logs scanned for their users, a turn looked at.
    pub(crate) pruned: u64,
    /// The generations this device took as its account's newest, each once however many ways
    /// it could learn of it.
    pub(crate) adopted: u64,
    /// The generations a sender record's lookup of its ordinal visited, the audiences a sealed
    /// file's lookup of its own sender visited, and the audiences a member account's fresh
    /// generation was looked at in (docs/spec/sync/keys.yaml, Generation).
    pub(crate) walked: u64,
    pub(crate) scanned: u64,
    pub(crate) restaled: u64,
    /// The owed memberships each turn looked at (docs/spec/sync/keys.yaml, Added).
    pub(crate) owing: u64,
    /// The entries this device re-appended on a successor, and those it dropped, by why
    /// (docs/spec/sync/keys.yaml, Reappended).
    pub(crate) reappended: u64,
    pub(crate) dropped: [u64; reappends::Dropped::COUNT],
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
    let mut input = Reader::new(bytes);
    let wrap = Wrap::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(wrap)
}

fn sender_of(bytes: &[u8]) -> Option<Sender> {
    let mut input = Reader::new(bytes);
    let sender = Sender::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(sender)
}

fn read(path: &str, args: Object) -> remote::KeyringRead {
    remote::KeyringRead {
        path: path.to_owned(),
        args,
    }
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
    /// docs/spec/sync/keys.yaml, Observed: each keyring held, the account logs by their user and
    /// the audiences by their row.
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
        for (user, roots) in &self.logs {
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
                    split: ring.split,
                    newest: self
                        .account
                        .as_ref()
                        .is_some_and(|account| account.root == *root && account.opened.is_some()),
                });
            }
        }
        for ((table, row), audience) in &self.audiences {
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
                split: audience.ring.split,
                newest: log
                    .and_then(Log::newest)
                    .is_some_and(|newest| audience.opened.contains_key(&newest)),
            });
        }
        rings
    }

    /// No keys yet: what `load` fills from the store.
    fn new(partition: String, user: String, device: Device) -> Self {
        Self {
            partition,
            user,
            device,
            holdings: Holdings::default(),
            rings: BTreeMap::new(),
            logs: BTreeMap::new(),
            account: None,
            found: None,
            audiences: BTreeMap::new(),
            users: BTreeMap::new(),
            deleted: BTreeMap::new(),
            unknown: BTreeSet::new(),
            rows: BTreeMap::new(),
            unadded: BTreeSet::new(),
            pruning: BTreeSet::new(),
            named: BTreeSet::new(),
            pins: BTreeMap::new(),
            vouched: BTreeSet::new(),
            admitted: BTreeSet::new(),
            unanchored: BTreeSet::new(),
            owed: BTreeMap::new(),
            settled: BTreeMap::new(),
            roots: BTreeMap::new(),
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
            rootings: BTreeMap::new(),
            recovering: None,
            recovery: None,
            unsent: BTreeMap::new(),
            resending: Vec::new(),
            unrooted: None,
            blind: None,
            unrootable: None,
            account_wraps: BTreeMap::new(),
            unkept: KeyringsHeld::default(),
            label: String::new(),
            shows: None,
            act: None,
            slotted: None,
            labels: BTreeMap::new(),
            minter: None,
            restatements: 0,
            heard: 0,
            moves: 0,
            counted: Counted::default(),
            sealers: BTreeSet::new(),
            links: BTreeMap::new(),
            entering: BTreeMap::new(),
            filing: BTreeMap::new(),
            shares: Vec::new(),
            resumed: BTreeMap::new(),
            anchors: BTreeSet::new(),
            joined: BTreeMap::new(),
            predecessors: BTreeMap::new(),
            convicted: BTreeSet::new(),
            sealing: None,
            unbound: false,
            healing: BTreeMap::new(),
            confirmed: None,
        }
    }

    /// The host's label of this device, as its `start` named it.
    pub(crate) fn label(&mut self, label: &str) {
        label.clone_into(&mut self.label);
    }

    /// The keys `held` holds for `partition`, every log verified once and every generation this
    /// device was wrapped opened under its key.
    pub(crate) fn load(
        partition: String,
        user: String,
        seed: &seal::Seed,
        held: KeyringsHeld,
    ) -> Result<Self, seal::SealError> {
        let mut keys = Self::new(partition, user, Device::new(seed.bytes())?);
        let mut wraps: BTreeMap<[u8; 32], Vec<KeyringWrap>> = BTreeMap::new();
        for wrap in held.wraps {
            wraps.entry(wrap.root).or_default().push(wrap);
        }
        for pin in held.pins {
            keys.pins.insert(pin.user, pin.root);
        }
        keys.confirmed = held.confirmed;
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
                Some(Name::Audience { table, row }) => {
                    let named = (table.clone(), row.clone());
                    audiences.push((named, root, ring));
                }
                None => {}
            }
        }
        keys.touched = keys.rings.keys().copied().collect();
        keys.verify_accounts();
        keys.adopt(&mut wraps.values().flatten());
        let mut chains: BTreeMap<(String, String), Vec<(Digest, Ring)>> = BTreeMap::new();
        for (name, root, ring) in audiences {
            keys.roots.insert(root, name.clone());
            chains.entry(name).or_default().push((root, ring));
        }
        let named: Vec<(String, String)> = chains.keys().cloned().collect();
        for (name, logs) in chains {
            keys.chain(&name, logs, &wraps);
        }
        keys.pin_held();
        keys.anchor();
        let mut unsent: BTreeMap<(Digest, [u8; 16], String), Option<Vec<u8>>> = held
            .unsent
            .iter()
            .map(|unsent| ((unsent.root, unsent.key, unsent.sender.clone()), None))
            .collect();
        for sender in held.senders {
            if let Some(bytes) = unsent.get_mut(&(sender.root, sender.key, sender.sender.clone())) {
                *bytes = Some(sender.bytes.clone());
            }
            let Some(audience) = keys.audience(&sender.root) else {
                continue;
            };
            let mut walked = 0;
            let at = audience
                .ring
                .log
                .as_ref()
                .and_then(|log| walk(log, &sender.key, &mut walked));
            if let (Some(at), Some(id)) = (at, fixed::<KEY_ID>(&sender.sender)) {
                keys.signed_record(&sender.root, &id, &sender.bytes);
                if let Some(audience) = keys.audience(&sender.root) {
                    audience
                        .records
                        .entry(at)
                        .or_default()
                        .insert(id, sender.bytes);
                }
            }
            keys.counted.walked += walked;
        }
        for name in named {
            keys.open_audience(&name);
        }
        keys.reowe_held(held.owed, held.proposed);
        if !held.unsent.is_empty() {
            keys.sealing = Some(0);
        }
        keys.resend(
            held.unsent
                .into_iter()
                .map(|record| {
                    let bytes = unsent
                        .remove(&(record.root, record.key, record.sender.clone()))
                        .flatten();
                    (record, bytes)
                })
                .collect(),
        );
        keys.retake(held.joins, held.minted);
        keys.prune();
        Ok(keys)
    }
}

/// The chain of entries an answer held in a kept log's place, as far as each extends the one
/// before it signed: the last one's place, digest and signer.
type Branch = (u64, Digest, [u8; 32]);

/// docs/spec/sync/keys.yaml, Succeeded: an entry an answer held at `at` on the chain it diverged
/// on, held against its signer only when it shows that device took the other side: it extends an
/// entry another device signed there, or its device signed the kept entry at its place on the
/// same `prev`. An append the deployment ordered another device's entry in place of, an honest
/// loser's, holds one device's entries on the kept tip, which count against no one.
fn diverged(ring: &mut Ring, branch: &mut Option<Branch>, at: u64, bytes: &[u8]) {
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
    let Ok(entry) = Entry::decode(&mut Reader::new(bytes)) else {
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
        ring.apart.insert(signer);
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

/// The recovery member `code` derives in the account rooted at `root`, as its key is wrapped to it
/// (docs/spec/sync/keys.yaml, Recovery).
fn rescuer(code: &Code, root: &Digest) -> Result<Recipient, seal::SealError> {
    let rescuer = code.member(root, Kind::Recovery)?;
    Ok(Recipient {
        member: Member {
            kind: Kind::Recovery,
            key: rescuer.key(),
        },
        recipient: *rescuer.holder().public(),
    })
}

/// An append's arguments: `entries` on `root` beside the wraps and the staged `Remove`s, `run`, of a
/// staging page of the generation `stage` names, as the device it also names stages it.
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

/// docs/spec/sync/keys.yaml, Staged: a wrap row whose recipient its `Key` files.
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

/// A record's entries as the store keeps them, the `Key` at `at` naming `recipients`.
fn keyed(bytes: &[Vec<u8>], at: usize, recipients: &[KeyringRecipient]) -> Vec<KeyringEntry> {
    bytes
        .iter()
        .enumerate()
        .map(|(place, entry)| KeyringEntry {
            bytes: entry.clone(),
            recipients: if place == at {
                recipients.to_vec()
            } else {
                Vec::new()
            },
        })
        .collect()
}

/// docs/spec/sync/keys.yaml, Added: a user's membership row delivered deleted, `member`, and the
/// audience log's length `at` when it was, none while no log was held; `accounts` are the user's
/// account roots, none until they are known.
struct Deleted {
    member: String,
    at: Option<u64>,
    accounts: Option<Vec<Digest>>,
    /// The newest commit sequence the queued pushes held when it was delivered: a record queued
    /// past it waits on the `Remove` this device owes (docs/spec/sync/keys.yaml, Added).
    queued: u64,
}

fn audience_name(name: &(String, String)) -> Name {
    Name::Audience {
        table: name.0.clone(),
        row: name.1.clone(),
    }
}

/// Whether one of `accounts` is a member of the audience `name`'s `log` that it has not removed at
/// or after the place `at`.
fn pending(name: &(String, String), log: &Log, accounts: &[Digest], at: u64) -> bool {
    let named = audience_name(name);
    accounts.iter().any(|root| {
        log.rooted(&named, root).is_ok() && log.removed(root).is_none_or(|removed| removed < at)
    })
}

/// Whether the log removed one of `accounts` at or after the place `at`.
fn removed_since(log: &Log, accounts: &[Digest], at: u64) -> bool {
    accounts
        .iter()
        .any(|root| log.removed(root).is_some_and(|removed| removed >= at))
}

/// Whether a push of this device deleted the row `id` of `table` that the deployment holds: the
/// deployment's copy is held, the device's is not.
fn deleted(store: &EmbeddedStore, table: &str, id: &str) -> bool {
    RowId::decode(id)
        .and_then(|row| store.id().resolve(table, row).ok())
        .is_some_and(|filing| {
            store
                .doc()
                .image(table, filing.id())
                .is_ok_and(|image| image.is_none())
                && store
                    .remote()
                    .doc()
                    .base(table, filing.id())
                    .is_ok_and(|base| base.is_some())
        })
}

/// Whether the deployment holds no membership row `id` of `table` the store filed: no image and no
/// base, or no filing left of it.
fn gone(store: &EmbeddedStore, table: &str, id: &str) -> bool {
    let Some(filing) = RowId::decode(id).and_then(|row| store.id().resolve(table, row).ok()) else {
        return true;
    };
    store
        .doc()
        .image(table, filing.id())
        .is_ok_and(|image| image.is_none())
        && store
            .remote()
            .doc()
            .base(table, filing.id())
            .is_ok_and(|base| base.is_none())
}

/// docs/spec/sync/keys.yaml, Anchored: whether a device its account's log as held no longer holds
/// admitted `member` past the audience's first `Key`, which a re-key then removes: no anchor tells
/// an `Add` it signed before its removal from one backdated after.
fn unvouched(log: &Log, holdings: &Holdings, member: &Digest) -> bool {
    let (Some(device), Some((by, _))) = (log.adder(member), log.admitted(member)) else {
        return false;
    };
    holdings
        .accounts
        .get(by)
        .is_some_and(|account| !account.device(device))
}

/// The ordinal of the generation `id` among the log's `Key` entries.
fn ordinal(log: &Log, id: &[u8; KEY_ID]) -> Option<u32> {
    log.ordinal(id)
}

fn walk(log: &Log, id: &[u8; KEY_ID], walked: &mut u64) -> Option<u32> {
    *walked += 1;
    ordinal(log, id)
}

/// The failure a keyring read or append the deployment refused answers, as its data typed it.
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

/// The deployment answered this device's account root with a head other than the root's own,
/// which an honest deployment never does (docs/spec/errors/codes.yaml, Invariant).
#[cold]
#[optimize(size)]
#[inline(never)]
fn unordered() -> Failure {
    Failure::coded(
        "EMBEDDED_INVARIANT",
        "the deployment answered this account's root with another head",
    )
}

/// A root this device could not sign: its principal past a signed entry's bound
/// (docs/spec/sync/keys.yaml, Rooted), or a root that does not verify.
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
    Failure::coded(
        "EMBEDDED_INVARIANT",
        format!("this device's account root did not sign: {error}"),
    )
}
