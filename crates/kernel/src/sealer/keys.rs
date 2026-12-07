//! The keyrings of one partition (docs/spec/sync/keys.yaml, Held): the signed-in user's account,
//! the member accounts its audiences name, and each audience it reads or seals to. Each log is
//! verified once from what the store holds and extended by each answer past its tip; each
//! generation key is opened once under the device key and kept only in memory, as is each sender
//! key once a value names it.

mod acts;
mod invites;
mod removals;
mod tips;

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

pub(crate) use acts::{Listed, Moved, Read, Status, Wanted};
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
    Loading,
    /// No key this device holds or was answered opens it: what is missing.
    Pending(&'static str),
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
    staging: Option<Box<Staging>>,
}

/// The members whose wraps one staging page carries.
type Filed = Vec<Digest>;

/// docs/spec/sync/keys.yaml, Staged: a fresh generation this device stages on an audience: its key,
/// its link to the generation `older` it replaces, its own account's wrap, each member's wrap at
/// the recipient it was wrapped to, the members whose wraps a page the deployment answered filed,
/// and each page unanswered. A `Key` refused for an entry ordered ahead of it keeps
/// it, so the next signs on the new tip and stages only what it lacks; another generation, or a
/// member it wrapped no longer named at that recipient, ends it.
struct Staging {
    key: Key,
    holder: Holder,
    link: Link,
    older: [u8; KEY_ID],
    own: Option<KeyringWrap>,
    wraps: BTreeMap<Digest, ([u8; 32], Value)>,
    filed: BTreeSet<Digest>,
    pages: BTreeMap<u64, Filed>,
}

impl Staging {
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
struct Rooting {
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
    fn verify(&mut self, held: &Holdings) -> Result<(), seal::SealError> {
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

/// A member account as an audience is wrapped to it: its root and newest public half.
type Joining = (Digest, [u8; 32]);

/// What the deployment answered of the root naming an audience row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    Asking,
    Unrooted,
    Rooted(Digest),
}

/// An audience as this device reads and seals it.
struct Audience {
    ring: Ring,
    /// The deployment's answer of its root: `None` until answered.
    found: Found,
    /// This account's wrap of its newest generation, and whether the deployment answered one.
    wrap: Option<KeyringWrap>,
    wrapped: bool,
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
    staging: Option<Box<Staging>>,
    /// The handles a value named that a read of the records they prefix, asked after the value
    /// was met, answered without a new one, so the value is Pending; and the handles a value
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
            found: Found::Asking,
            wrap: None,
            wrapped: false,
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
        self.wrap = self.ring.root().and_then(|root| {
            wraps
                .get(&root)?
                .iter()
                .find(|wrap| Some(wrap.key) == newest)
                .cloned()
        });
        self.wrapped = self.wrap.is_some();
    }

    fn root(&self) -> Option<Digest> {
        self.ring.root().or(match self.found {
            Found::Rooted(root) => Some(root),
            Found::Asking | Found::Unrooted => None,
        })
    }
}

/// A member this device adds to an audience, or removes from it, once both are held
/// (docs/spec/sync/keys.yaml, Added), kept in the store until its entry is ordered.
type Owed = KeyringOwed;

/// One owed membership: whether a removal, then its audience, user, membership row and the push
/// that owed it; removals sort first, so a row deleted and another inserted in one push leaves the
/// user a member.
type Owing = (bool, String, String, String, String, String, u64);

fn owing(owed: &Owed) -> Owing {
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

/// docs/spec/sync/peers.yaml, Room: an audience this device trusts whose verified log admits its
/// account, as the logs it verified alone name it: its root, this device's room author, each
/// member account with the devices its verified log names, and the accounts a membership delete
/// this device holds removed, and the account roots the audience log's ordered `Remove`s removed.
pub(crate) struct Seated {
    pub(crate) audience: (String, String),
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
            |log| chain(before, log, successions),
        ));
    }
    (chain(held, log, newest), chains)
}

/// One root's audience log as a room's order reads it: its chain digest and era at each length.
type Chain = Vec<(Digest, room::Era)>;

/// The audience `held`'s log `log` as a room's order reads it, its root `successions` past the
/// row's first: its chain digest and era at each length from 0.
fn chain(held: &Audience, log: &Log, successions: u32) -> Chain {
    let era = |removals: u32| room::Era {
        successions,
        removals,
    };
    let mut chain = Vec::with_capacity(log.digests().len() + 1);
    chain.push(([0; 32], era(0)));
    let mut removals = 0_u32;
    for (entry, digest) in held.ring.entries.iter().zip(log.digests()) {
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
    owed: BTreeMap<Owing, Owed>,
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
    rootings: BTreeMap<u64, Rooting>,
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
    /// The wraps to this device of its account's newest generation the deployment answered, by
    /// account root, and whether it answered one for the account held.
    account_wraps: BTreeMap<Digest, Vec<KeyringWrap>>,
    account_wrapped: bool,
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
    entering: BTreeMap<String, invites::Entering>,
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
            account_wrapped: false,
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
        keys.adopt(&wraps);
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

    /// docs/spec/sync/keys.yaml, Succeeded: the store's logs of the row `name` from the one
    /// succeeding none it holds, each successor read beside the log before it and adopted as it
    /// was.
    fn chain(
        &mut self,
        name: &(String, String),
        logs: Vec<(Digest, Ring)>,
        wraps: &BTreeMap<Digest, Vec<KeyringWrap>>,
    ) {
        let mut logs: BTreeMap<Option<Digest>, (Digest, Ring)> = logs
            .into_iter()
            .map(|(root, ring)| (ring.succeeds(), (root, ring)))
            .collect();
        let held: BTreeSet<Digest> = logs.values().map(|(root, _)| *root).collect();
        let first = logs
            .keys()
            .find(|succeeds| succeeds.is_none_or(|succeeds| !held.contains(&succeeds)))
            .copied();
        let mut next = first.and_then(|first| logs.remove(&first));
        let mut current = true;
        while let Some((root, ring)) = next.take() {
            let mut audience = Audience::new();
            audience.ring = ring;
            audience.found = Found::Rooted(root);
            if current {
                self.audiences.insert(name.clone(), audience);
            } else if let Some(held) = self.audiences.get_mut(name) {
                held.next = Some(Box::new(audience));
            }
            self.verify_audience(name);
            let adopted = self
                .audiences
                .get(name)
                .is_some_and(|held| held.root() == Some(root));
            if !adopted {
                break;
            }
            current = false;
            next = logs.remove(&Some(root));
        }
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.newest(wraps);
            let mut prior = audience.prior.as_deref_mut();
            while let Some(each) = prior {
                each.newest(wraps);
                prior = each.prior.as_deref_mut();
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Appended: pins each other user the store holds no pin for to the
    /// held, verified account log naming it that this device's account admitted to an audience,
    /// else the first naming it, in the order the store holds them, however many name that user.
    fn pin_held(&mut self) {
        for vouched in [true, false] {
            for (root, ring) in &self.rings {
                if let Some(Name::Account { user }) = ring.name()
                    && *user != self.user
                    && !self.pins.contains_key(user)
                    && self.holdings.accounts.contains_key(root)
                    && (!vouched || self.vouched.contains(root))
                {
                    self.pins.insert(user.clone(), *root);
                    self.unkept.pins.push(KeyringPin {
                        user: user.clone(),
                        root: *root,
                    });
                }
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Held: whether the store keeps the account log `root`: this
    /// device's own, one the directory answered for a user it adds, or one a verified audience
    /// admits, never one only an entry still to verify names.
    fn anchored(&self, root: &Digest) -> bool {
        self.account
            .as_ref()
            .is_some_and(|account| account.root == *root)
            || self
                .found
                .as_ref()
                .is_some_and(|found| found.contains(root))
            || self.admitted.contains(root)
            || self.pins.values().any(|pin| pin == root)
            || self
                .users
                .values()
                .flatten()
                .flatten()
                .any(|each| each == root)
    }

    /// Keeps each account log verified past what the store holds once it is anchored.
    fn anchor(&mut self) {
        for root in std::mem::take(&mut self.unanchored) {
            if !self.anchored(&root) {
                self.unanchored.insert(root);
                continue;
            }
            let length = self
                .holdings
                .accounts
                .get(&root)
                .map_or_default(Log::length);
            if let Some(ring) = self.rings.get_mut(&root) {
                ring.keep(root, length, &mut self.unkept);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered: each sender record of this device the deployment had
    /// not answered when it closed, sent again from the bytes the store held of it, whether or
    /// not its audience's log verifies at this open: the record is this device's own, signed.
    fn resend(&mut self, unsent: Vec<(KeyringUnsent, Option<Vec<u8>>)>) {
        for (unsent, bytes) in unsent {
            match bytes {
                Some(bytes) => self.send(&unsent, bytes),
                None => self.unkept.sent.push(unsent),
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room: each room of this device `device`, read from the logs it
    /// verified alone and never from a directory row. A room author is the place, from 1, of the
    /// audience-log entry that admitted the account and of the account-log entry that made the
    /// device its own.
    pub(crate) fn seated(&self, device: &[u8; 32]) -> Vec<Seated> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Vec::new();
        };
        let mut rooms = Vec::new();
        for (name, held) in &self.audiences {
            let (Some(log), Some(root)) = (held.ring.log.as_ref(), held.ring.root()) else {
                continue;
            };
            if !self.trusted(name, log, &own, &|_, row| Some(row.to_owned())) {
                continue;
            }
            let mut me = None;
            let mut places = BTreeMap::new();
            let mut members = Vec::new();
            let mut users = BTreeMap::new();
            for member in log.members().filter(|member| member.kind == Kind::Account) {
                let (Some((_, at)), Some(account)) = (
                    log.admitted(&member.key),
                    self.holdings.accounts.get(&member.key),
                ) else {
                    continue;
                };
                let Some(admitted) = log.digests().get(usize::try_from(at).unwrap_or(usize::MAX))
                else {
                    continue;
                };
                let place = u32::try_from(at.saturating_add(1)).unwrap_or(u32::MAX);
                places.insert(member.key, place);
                if let Some(Name::Account { user }) =
                    self.rings.get(&member.key).and_then(Ring::name)
                {
                    users.insert(member.key, user.clone());
                }
                let mut devices = Vec::new();
                for device_member in account.members() {
                    if device_member.kind != Kind::Device {
                        continue;
                    }
                    let Some(seated) = account.seated(&device_member.key) else {
                        continue;
                    };
                    let author = room::Author {
                        account: place,
                        device: u32::try_from(seated.saturating_add(1)).unwrap_or(u32::MAX),
                    };
                    if device_member.key == *device {
                        me = Some(author);
                    }
                    devices.push(room::Device {
                        key: device_member.key,
                        author,
                    });
                }
                members.push(room::Member {
                    root: member.key,
                    admitted: *admitted,
                    devices,
                });
            }
            let Some(me) = me else {
                continue;
            };
            let withheld = self
                .deleted
                .iter()
                .filter(|((table, row, _), _)| *table == name.0 && *row == name.1)
                .flat_map(|(_, deleted)| deleted.accounts.iter().flatten())
                .filter_map(|account| places.get(account).copied())
                .collect();
            let (chain, before) = eras(held, log);
            let read = log.length() >= held.ring.length().max(held.ring.behind);
            let deleted = self.own_deletes(name, &places);
            rooms.push(Seated {
                audience: name.clone(),
                root,
                me,
                members,
                users,
                withheld,
                removed: log.removers().map(|(member, _, _)| *member).collect(),
                log: chain,
                before,
                read,
                deleted,
            });
        }
        rooms
    }

    /// docs/spec/sync/keys.yaml, Added: the membership deletes of the audience `name` this
    /// device's own runs made that its log has not ordered, each a seated account's root, `places`,
    /// once, with the log's length at the delete.
    fn own_deletes(
        &self,
        name: &(String, String),
        places: &BTreeMap<Digest, u32>,
    ) -> Vec<(Digest, u32)> {
        let deleted: BTreeMap<Digest, u32> = self
            .owed
            .values()
            .filter(|owed| {
                owed.removed && !owed.settled && owed.table == name.0 && owed.row == name.1
            })
            .flat_map(|owed| {
                let at = u32::try_from(owed.at).unwrap_or(u32::MAX);
                self.users
                    .get(&owed.user)
                    .cloned()
                    .flatten()
                    .into_iter()
                    .flatten()
                    .chain(self.pins.get(&owed.user).copied())
                    .chain(self.logs.get(&owed.user).into_iter().flatten().copied())
                    .filter(|root| places.contains_key(root))
                    .map(move |root| (root, at))
            })
            .collect();
        deleted.into_iter().collect()
    }

    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// Verifies every account log past what was verified of it, once, into the holdings.
    fn verify_accounts(&mut self) {
        let empty = Holdings::default();
        for root in std::mem::take(&mut self.touched) {
            let Some(ring) = self.rings.get(&root).filter(|ring| !ring.split) else {
                continue;
            };
            if let Some(Name::Account { user }) = ring.name() {
                self.named.insert(user.clone());
            }
            let root = &root;
            let indexed = self.holdings.accounts.get(root).map_or_default(Log::length);
            let verified = match self.holdings.accounts.get_mut(root) {
                Some(log) if log.length() < ring.length() => {
                    let before = log.length();
                    log.extend(&ring.entries, &empty)
                        .map(|()| ring.length() - before)
                }
                Some(_) => continue,
                None => Log::verify(&ring.entries, &empty).map(|log| {
                    self.holdings.accounts.insert(*root, log);
                    ring.length()
                }),
            };
            let refused = verified.is_err();
            if let Ok(verified) = verified {
                self.counted.verified += verified;
            }
            if refused {
                self.holdings.stopped.insert(*root);
            }
            self.holdings.index(root, indexed);
            let length = self.holdings.accounts.get(root).map_or_default(Log::length);
            if let Some(ring) = self.rings.get_mut(root) {
                if refused {
                    ring.refused(length);
                }
                if ring.kept < usize::try_from(length).unwrap_or(usize::MAX) {
                    self.unanchored.insert(*root);
                }
            }
        }
    }

    /// Pins, for each user the directory answered and no root is pinned for, the first answered
    /// root whose verified log names that user; a later answer never moves a pin.
    fn pin(&mut self) {
        for (user, roots) in &self.users {
            if self.pins.contains_key(user) {
                continue;
            }
            let named = Name::Account { user: user.clone() };
            let first = roots.iter().flatten().find(|root| {
                self.holdings
                    .accounts
                    .get(*root)
                    .is_some_and(|log| log.names(&named))
            });
            if let Some(root) = first {
                self.pins.insert(user.clone(), *root);
                self.named.insert(user.clone());
                self.unkept.pins.push(KeyringPin {
                    user: user.clone(),
                    root: *root,
                });
            }
        }
    }

    /// The audience `root` roots.
    fn audience(&mut self, root: &Digest) -> Option<&mut Audience> {
        let name = self.roots.get(root)?;
        self.audiences.get_mut(name)?.chained(root)
    }

    /// Takes this user's own account: the first held, verified log naming it of which this device
    /// is a current member, its newest generation opened under the device key. A device it no
    /// longer names takes none (docs/spec/sync/keys.yaml, Generation).
    fn adopt(&mut self, wraps: &BTreeMap<[u8; 32], Vec<KeyringWrap>>) {
        let device = self.device.key();
        let own = self.rings.iter().find(|(root, ring)| {
            matches!(ring.name(), Some(Name::Account { user }) if *user == self.user)
                && self.holdings.accounts.get(*root).is_some_and(|log| {
                    log.members()
                        .any(|member| member.kind == Kind::Device && member.key == device)
                })
        });
        let Some(root) = own.map(|(root, _)| *root) else {
            return;
        };
        // docs/spec/sync/keys.yaml, Approved: a device an `Approved` added takes its wrap only when
        // the proof is the one its own secret for this root makes.
        let proved = self
            .holdings
            .accounts
            .get(&root)
            .and_then(|log| log.approval(&device))
            .is_none_or(|proof| {
                seal::Request::new(&self.device, &root)
                    .is_ok_and(|request| request.proves(&root, proof))
            });
        let opened = wraps
            .get(&root)
            .into_iter()
            .flatten()
            .filter(|wrap| proved && wrap.member == device)
            .find_map(|wrap| {
                let log = self.holdings.accounts.get(&root)?;
                let (id, _) = log.key()?;
                (wrap.key == *id).then_some(())?;
                log.unwrap(self.device.holder(), &wrap_of(&wrap.bytes)?)
                    .ok()
            });
        if opened.is_some() {
            self.counted.unwrapped += 1;
            self.counted.adopted += 1;
        }
        match self.account.as_mut().filter(|account| account.root == root) {
            Some(account) => {
                if let Some(opened) = opened
                    && let Some(before) = account.opened.replace(opened)
                {
                    account.older.insert(*before.1.public(), before);
                }
            }
            None => {
                self.account = Some(Account {
                    root,
                    opened,
                    older: BTreeMap::new(),
                });
            }
        }
    }

    /// Whether this account's log names a newer generation than the one this device opened.
    fn stale(&self) -> bool {
        let Some(Account {
            root,
            opened: Some((key, _)),
            ..
        }) = &self.account
        else {
            return false;
        };
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::key)
            .is_some_and(|(id, _)| id != key.id())
    }

    /// Opens the generation of this account whose public half is `recipient`, from the newest
    /// opened back through each `Key`'s link, each older one kept (docs/spec/sync/keys.yaml,
    /// Generation).
    fn reach(&mut self, recipient: &[u8; 32]) {
        let Self {
            account, holdings, ..
        } = self;
        let Some(account) = account.as_mut() else {
            return;
        };
        let Some(log) = holdings.accounts.get(&account.root) else {
            return;
        };
        let Some((newest, holder)) = &account.opened else {
            return;
        };
        if holder.public() == recipient || account.older.contains_key(recipient) {
            return;
        }
        let Some(mut next) = ordinal(log, newest.id()) else {
            return;
        };
        let mut newer = *holder.public();
        while next > 0 {
            let Some(link) = log.link(next) else {
                return;
            };
            let Some((id, public)) = log.generation(next - 1) else {
                return;
            };
            let key = match account.older.get(&newer) {
                Some((key, _)) => seal::unlink(&account.root, key, link, id),
                None => seal::unlink(&account.root, newest, link, id),
            };
            let Ok(key) = key else {
                return;
            };
            let Ok(holder) = key.holder() else {
                return;
            };
            if holder.public() != public {
                return;
            }
            let public = *public;
            account.older.insert(public, (key, holder));
            if public == *recipient {
                return;
            }
            newer = public;
            next -= 1;
        }
    }

    /// Verifies the audience `name` once every account it names is held, its recipients filed.
    /// Verifies the audience's log and the successor it reads, adopting that successor once it
    /// verifies (docs/spec/sync/keys.yaml, Succeeded).
    fn verify_audience(&mut self, name: &(String, String)) {
        self.pruning.insert(name.clone());
        self.verify_ring(name, false);
        self.verify_ring(name, true);
        self.succeed(name);
        self.index(name);
    }

    /// docs/spec/sync/keys.yaml, Generation: the audience `name` noted in each account it names,
    /// and whether its newest generation wraps another member account behind its newest one.
    fn index(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        for account in &audience.ring.named {
            self.membership
                .entry(*account)
                .or_default()
                .insert(name.clone());
        }
        let behind = audience
            .ring
            .named
            .iter()
            .any(|account| self.lags(name, account));
        if behind {
            self.behind.insert(name.clone());
        } else {
            self.behind.remove(name);
        }
    }

    /// Whether the audience `name`'s newest generation wraps the member account `account`, not
    /// this device's own, at a generation older than the newest its verified log names.
    fn lags(&self, name: &(String, String), account: &Digest) -> bool {
        if self
            .account
            .as_ref()
            .is_some_and(|own| own.root == *account)
        {
            return false;
        }
        let Some(audience) = self.audiences.get(name) else {
            return false;
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return false;
        };
        let Some((id, _)) = log.key() else {
            return false;
        };
        log.rooted(named, account).is_ok()
            && self
                .holdings
                .accounts
                .get(account)
                .and_then(Log::key)
                .is_some_and(|(_, public)| log.recipient(id, account) != Some(public))
    }

    /// docs/spec/sync/keys.yaml, Generation: the audiences the account `account`, whose newest
    /// generation moved, is named in, looked at for a generation behind it.
    fn rotated(&mut self, account: &Digest) {
        let Some(names) = self.membership.get(account) else {
            return;
        };
        let behind: Vec<(String, String)> = names
            .iter()
            .filter(|name| self.lags(name, account))
            .cloned()
            .collect();
        self.counted.restaled += u64::try_from(names.len()).unwrap_or(u64::MAX);
        self.behind.extend(behind);
    }

    /// docs/spec/sync/keys.yaml, Generation: each audience a seal waits on whose newest generation
    /// wraps another member behind that member's newest, re-keyed to every member's newest, so a
    /// device a member removed opens no value sealed after.
    fn rekey_behind(&mut self, entropy: &mut Entropy) -> bool {
        if self.stale() {
            return false;
        }
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let behind = &self.behind;
        self.wanted.retain(|name| behind.contains(name));
        let ready: Vec<(String, String)> = self
            .wanted
            .iter()
            .filter(|name| {
                self.audiences.get(*name).is_some_and(|audience| {
                    let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name())
                    else {
                        return false;
                    };
                    audience.ring.settled(log.length())
                        && log.rooted(named, &own).is_ok()
                        && audience
                            .opened
                            .last_key_value()
                            .is_some_and(|(at, _)| log.newest() == Some(*at))
                })
            })
            .cloned()
            .collect();
        let mut moved = false;
        for name in ready {
            moved |= self.rekey(entropy, &name, &[], Vec::new()).unwrap_or(false);
        }
        moved
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one log's verification and the admissions its verified entries carry"
    )]
    fn verify_ring(&mut self, name: &(String, String), successor: bool) {
        let Some(audience) = self.audiences.get_mut(name).and_then(|audience| {
            if successor {
                audience.next.as_deref_mut()
            } else {
                Some(audience)
            }
        }) else {
            return;
        };
        if audience.ring.entries.is_empty() || audience.ring.split {
            return;
        }
        for (id, recipients) in audience.ring.filed.drain(..) {
            self.holdings.recipients.insert(id, recipients);
        }
        let mut waits = false;
        for account in &audience.ring.named {
            if !self.holdings.accounts.contains_key(account) {
                self.waiting
                    .entry(*account)
                    .or_default()
                    .insert(name.clone());
                waits = true;
            }
        }
        if waits {
            return;
        }
        let before = audience.ring.log.as_ref().map_or_default(Log::length);
        let keyed = audience.ring.log.as_ref().and_then(Log::newest).is_some();
        let verified = audience.ring.verify(&self.holdings);
        self.counted.verified += audience
            .ring
            .log
            .as_ref()
            .map_or_default(Log::length)
            .saturating_sub(before);
        match verified {
            // docs/spec/sync/keys.yaml, Staged: a `Key` whose recipients are not yet read whole
            // waits for the read's last page, which touches the log again.
            Ok(()) | Err(seal::SealError::Unread(_)) => {}
            Err(seal::SealError::Split) => audience.ring.split = true,
            // docs/spec/sync/keys.yaml, Anchored: an anchor past the account log held waits for
            // that log, the entries before it verified.
            Err(seal::SealError::Behind(account)) => {
                self.waiting
                    .entry(account)
                    .or_default()
                    .insert(name.clone());
            }
            Err(_) => {
                let length = audience.ring.log.as_ref().map_or_default(Log::length);
                let tip = audience.ring.log.as_ref().map(|log| *log.tip());
                let refused = usize::try_from(length)
                    .ok()
                    .and_then(|at| audience.ring.entries.get(at))
                    .filter(|entry| Some(entry.body.prev) == tip)
                    .map(|entry| (entry.authored(), entry.body.signer));
                // docs/spec/sync/keys.yaml, Split: an entry on the verified tip the log refuses
                // is a split, held against its signer when its device signed it, so the log ends
                // in a successor and never waits on an entry every verifier refuses.
                match refused {
                    Some((authored, signer)) => {
                        if authored {
                            audience.ring.apart.insert(signer);
                        }
                        audience.ring.split = true;
                    }
                    None => audience.ring.refused(length),
                }
            }
        }
        if let (Some(root), Some(log)) = (audience.ring.root(), &audience.ring.log) {
            let length = log.length();
            // Admissions before a log's first `Key` are known only once it verifies.
            let from = if keyed { before } else { 0 };
            let own = self.account.as_ref().map(|account| account.root);
            let verified = usize::try_from(from).unwrap_or(usize::MAX)
                ..usize::try_from(length).unwrap_or(usize::MAX);
            for entry in audience.ring.entries.get(verified).into_iter().flatten() {
                // docs/spec/sync/keys.yaml, Invited: an ordered `Invited` reads as its account's add.
                let member = match &entry.body.op {
                    Op::Root { member, .. } | Op::Add { member, .. }
                        if member.kind == Kind::Account =>
                    {
                        member.key
                    }
                    Op::Invited { member, .. } => *member,
                    _ => continue,
                };
                if let Some((by, _)) = log.admitted(&member) {
                    self.admitted.insert(member);
                    if Some(*by) == own {
                        self.vouched.insert(member);
                    }
                    // docs/spec/sync/keys.yaml, Trusted: an invitation of this account by a user it
                    // pins no root for asks the directory for that user, whose first answer pins it.
                    if Some(member) == own
                        && Some(*by) != own
                        && let Some(Name::Account { user }) =
                            self.rings.get(by).and_then(Ring::name)
                        && *user != self.user
                        && !self.pins.contains_key(user)
                    {
                        self.users.entry(user.clone()).or_insert(None);
                    }
                }
            }
            if !successor {
                audience.ring.keep(root, length, &mut self.unkept);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded: adopts the audience's verified successor when its
    /// `Succeeds` names the log this device verified at its length and tip, one succession past it
    /// and its generations past that log's, its creator is a member there whom this device trusts,
    /// and each account its entries before its first `Key` add is a member there; the log it
    /// succeeds is kept, its values opening as before.
    fn succeed(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        let (Some(log), Some(next)) = (audience.ring.log.as_ref(), audience.next.as_deref()) else {
            return;
        };
        let Some(successor) = next.ring.log.as_ref().filter(|log| log.newest().is_some()) else {
            return;
        };
        let Some(succeeds) = successor.succeeds() else {
            return;
        };
        if succeeds.root != *log.root()
            || u64::from(succeeds.length) != log.length()
            || succeeds.tip != *log.tip()
        {
            return;
        }
        let member = |key: &Digest| {
            log.members()
                .any(|member| member.kind == Kind::Account && member.key == *key)
        };
        let Some(Op::Root {
            member: creator, ..
        }) = next.ring.entries.first().map(|entry| &entry.body.op)
        else {
            return;
        };
        let own = self.account.as_ref().map(|account| account.root);
        let resolve: Resolve<'_> = &|_, row| Some(row.to_owned());
        if !member(&creator.key)
            || (own != Some(creator.key) && !self.trusted(name, log, &creator.key, resolve))
        {
            return;
        }
        let added = next
            .ring
            .entries
            .iter()
            .take_while(|entry| !matches!(entry.body.op, Op::Key { .. }))
            .all(|entry| match &entry.body.op {
                Op::Add { member: added, .. } => member(&added.key),
                _ => true,
            });
        let generations = log
            .newest()
            .map_or_default(|newest| newest.saturating_add(1));
        let (successions, base) = log.succession();
        let stated = successions
            .checked_add(1)
            .zip(base.checked_add(generations));
        if !added || stated != Some(successor.succession()) {
            return;
        }
        let Some(audience) = self.audiences.get_mut(name) else {
            return;
        };
        let Some(next) = audience.next.take() else {
            return;
        };
        let prior = std::mem::replace(audience, *next);
        audience.prior = Some(Box::new(prior));
        self.counted.succeeded += 1;
        if let (Some(root), Some(length)) = (
            audience.ring.root(),
            audience.ring.log.as_ref().map(Log::length),
        ) {
            audience.ring.keep(root, length, &mut self.unkept);
        }
    }

    /// Opens the audience's newest generation under the generation of the account key it is
    /// wrapped to, once.
    fn open_audience(&mut self, name: &(String, String)) {
        let mut depth = 0;
        while self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
            .is_some()
        {
            self.open_era(name, depth);
            depth += 1;
        }
    }

    /// Opens the newest generation of the `depth`th log of the audience's chain, the current one
    /// first, then each it succeeded (docs/spec/sync/keys.yaml, Succeeded).
    fn open_era(&mut self, name: &(String, String), depth: usize) {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return;
        };
        let Some(recipient) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
            .and_then(|audience| {
                let wrap = audience.wrap.as_ref()?;
                audience
                    .ring
                    .log
                    .as_ref()?
                    .recipient(&wrap.key, &own)
                    .copied()
            })
        else {
            return;
        };
        self.reach(&recipient);
        let Some(account) = self.account.as_ref() else {
            return;
        };
        let holder = match &account.opened {
            Some((_, holder)) if *holder.public() == recipient => holder,
            Some(_) => match account.older.get(&recipient) {
                Some((_, holder)) => holder,
                None => return,
            },
            None => return,
        };
        let Some(audience) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
        else {
            return;
        };
        let Some(log) = &audience.ring.log else {
            return;
        };
        let Some(wrap) = &audience.wrap else {
            return;
        };
        let (Some((id, _)), Some(newest)) = (log.key(), log.newest()) else {
            return;
        };
        if wrap.key != *id || audience.opened.contains_key(&newest) {
            return;
        }
        let Some(wrapped) = wrap_of(&wrap.bytes) else {
            return;
        };
        if let Ok(opened) = log.unwrap(holder, &wrapped) {
            self.counted.unwrapped += 1;
            audience.opened.insert(newest, opened);
        }
    }

    /// The generation `at` of the audience, opened from the newest through each `Key`'s link.
    fn generation(audience: &mut Audience, at: u32) -> Option<&(Key, Holder)> {
        let mut next = *audience.opened.range(at..).next()?.0;
        let root = audience.ring.root()?;
        while next > at {
            let log = audience.ring.log.as_ref()?;
            let link = log.link(next)?;
            let (older, _) = log.generation(next - 1)?;
            let (newer, _) = audience.opened.get(&next)?;
            let key = seal::unlink(&root, newer, link, older).ok()?;
            let holder = key.holder().ok()?;
            audience.opened.insert(next - 1, (key, holder));
            next -= 1;
        }
        audience.opened.get(&at)
    }

    /// docs/spec/fields/sealed.yaml, Call: `plaintext` sealed to the audience row `audience` as
    /// `place`'s field, under this device's sender key of its newest generation.
    pub(crate) fn seal(
        &mut self,
        entropy: &mut Entropy,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let (bound, newest, sender) = self.sealing(entropy, audience, place, resolve, asking)?;
        let mut out = Vec::new();
        bound
            .seal(
                entropy,
                &Place::Value(None),
                newest,
                &sender,
                plaintext,
                &mut out,
            )
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        self.counted.sealed += 1;
        Ok(out)
    }

    /// What sealing to the audience row `audience` as `place`'s field binds and seals under: its
    /// Bound, its newest generation and this device's sender key of it; what it waits on loads
    /// while `asking` and the deployment has not answered it (docs/spec/fields/sealed.yaml,
    /// Pending).
    pub(crate) fn sealing(
        &mut self,
        entropy: &mut Entropy,
        audience: (&str, &str),
        place: (&str, &str),
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<(Bound, u32, Key), Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let account = self.account.as_ref().map(|account| account.root);
        self.audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        if self.behind.contains(&name) {
            self.wanted.insert(name.clone());
        }
        if let Some(account) = account
            && self
                .audiences
                .get(&name)
                .and_then(|held| held.ring.log.as_ref())
                .and_then(|log| log.sealer(&account))
                .is_some()
        {
            return self.sealing_as_sealer(entropy, &name, account, place, asking);
        }
        self.sealable(&name, account, resolve, asking)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err(Unopened::Pending("verified keyring"));
        };
        let unwrapped = if held.wrapped || !asking {
            Unopened::Pending("wrap of the newest generation")
        } else {
            Unopened::Loading
        };
        let Some(newest) = held.opened.keys().next_back().copied() else {
            return Err(unwrapped);
        };
        let current = held.ring.log.as_ref().is_some_and(|log| {
            log.newest() == Some(newest)
                && log.key().is_some_and(|(id, _)| {
                    held.opened
                        .get(&newest)
                        .is_some_and(|(key, _)| key.id() == id)
                })
        });
        if !current {
            return Err(unwrapped);
        }
        let sender = self
            .own_sender(entropy, &name, newest)
            .map_err(Unopened::Pending)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err(Unopened::Pending("verified keyring"));
        };
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Pending("verified keyring"))?;
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Pending("generation within an ordinal"))?;
        Ok((bound, at, sender))
    }

    /// docs/spec/sync/keys.yaml, Sealer: what a sealer seals a record under: the audience's newest
    /// generation's public half alone, a sender key drawn for this record and signed, so the device
    /// holds no key of any record it sealed before; only while a member account its own account
    /// log pins added it, and no removal waits on a re-key.
    fn sealing_as_sealer(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        account: Digest,
        place: (&str, &str),
        asking: bool,
    ) -> Result<(Bound, u32, Key), Unopened> {
        let wait = |what| {
            if asking {
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        let named = Name::Audience {
            table: name.0.clone(),
            row: name.1.clone(),
        };
        let held = self
            .audiences
            .get(name)
            .ok_or(Unopened::Pending("verified keyring"))?;
        let log = held
            .ring
            .log
            .as_ref()
            .ok_or(Unopened::Pending("verified keyring"))?;
        if held.failed || held.ring.split || !log.names(&named) {
            return Err(Unopened::Pending("verified keyring"));
        }
        if !held.ring.reading.is_empty() || log.removing() {
            return Err(wait("generation past its pending removal"));
        }
        let pinned = log.sealer(&account).is_some_and(|by| {
            self.holdings
                .accounts
                .get(&account)
                .is_some_and(|own| own.pinned(by))
        });
        if !pinned {
            return Err(Unopened::Pending(
                "keyring a member this device pinned added it to",
            ));
        }
        let (Some(newest), Some((id, public))) = (log.newest(), log.key()) else {
            return Err(wait("verified keyring"));
        };
        let (id, public) = (*id, *public);
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Pending("verified keyring"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Pending("generation within an ordinal"))?;
        let key = Key::fresh(entropy).map_err(|_| Unopened::Pending("sender key"))?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(&self.device, entropy, &root, (&id, &public), &writer, &key)
            .map_err(|_| Unopened::Pending("sender record"))?;
        self.counted.wrapped += 1;
        self.file_sender(name, newest, (root, id), &key, &record);
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        Ok((bound, at, key))
    }

    /// Files this device's sender record `record` of `key` under the generation `at`, `generation`
    /// its keyring's root and id: held, kept and appended (docs/spec/sync/keys.yaml, Ordered).
    fn file_sender(
        &mut self,
        name: &(String, String),
        at: u32,
        generation: (Digest, [u8; KEY_ID]),
        key: &Key,
        record: &Sender,
    ) {
        let (root, generation_id) = generation;
        let bytes = encoded(record, Sender::encode);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience
                .records
                .entry(at)
                .or_default()
                .insert(*key.id(), bytes.clone());
        }
        if let Some(handle) = key.id().first_chunk::<HANDLE>() {
            self.handles
                .entry(*handle)
                .or_default()
                .insert(name.clone());
        }
        let unsent = KeyringUnsent {
            root,
            key: generation_id,
            sender: Hex::encode(key.id()),
        };
        self.unkept.senders.push(KeyringSender {
            root,
            key: generation_id,
            sender: unsent.sender.clone(),
            bytes: bytes.clone(),
        });
        self.send(&unsent, bytes);
        self.unkept.unsent.push(unsent);
        self.unbound = true;
    }

    /// docs/spec/sync/keys.yaml, Ordered: a commit queued its push at the sequence `push`: a
    /// sender record filed since is sealed under from it on, so that push waits on its append.
    pub(crate) fn bind(&mut self, push: u64) {
        if std::mem::take(&mut self.unbound) {
            let floor = push.saturating_sub(1);
            self.sealing = Some(self.sealing.map_or(floor, |held| held.min(floor)));
        }
    }

    /// The audience whose sender key of the generation `at` this device drew under `handle`: its
    /// own sender record held there.
    pub(crate) fn own(&mut self, at: u32, handle: [u8; HANDLE]) -> Option<(String, String)> {
        let device = self.device.key();
        let mut lower = [0; KEY_ID];
        lower[..HANDLE].copy_from_slice(&handle);
        let mut scanned = 0;
        let found = self
            .handles
            .get(&handle)
            .into_iter()
            .flatten()
            .filter_map(|name| Some((name, self.audiences.get(name)?)))
            .find(|(_, audience)| {
                scanned += 1;
                let Some((audience, at)) = audience.era_of(at) else {
                    return false;
                };
                audience
                    .records
                    .get(&at)
                    .into_iter()
                    .flat_map(|records| records.range(lower..))
                    .take_while(|(id, _)| id[..HANDLE] == handle)
                    .any(|(_, bytes)| {
                        sender_of(bytes).is_some_and(|record| record.signer == device)
                    })
            })
            .map(|(name, _)| name.clone());
        self.counted.scanned += scanned;
        found
    }

    /// Notes the audience of `root` under the handle of the sender record `id` when this device
    /// signed it.
    fn signed_record(&mut self, root: &Digest, id: &[u8; KEY_ID], bytes: &[u8]) {
        let device = self.device.key();
        if sender_of(bytes).is_none_or(|record| record.signer != device) {
            return;
        }
        let (Some(name), Some(handle)) = (self.roots.get(root), id.first_chunk::<HANDLE>()) else {
            return;
        };
        self.handles
            .entry(*handle)
            .or_default()
            .insert(name.clone());
    }

    /// docs/spec/sync/keys.yaml, Rooted and Trusted: refuses sealing to the audience `name` unless
    /// its verified root names the row and admits this account, a member this device trusts
    /// admitted it, and no removal or fresh generation of its own is owed, unanswered or
    /// unverified, nor its account's newer generation not yet re-keyed to.
    fn sealable(
        &self,
        name: &(String, String),
        account: Option<Digest>,
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<(), Unopened> {
        let wait = |what| {
            if asking {
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        let held = self
            .audiences
            .get(name)
            .ok_or_else(|| wait("verified keyring"))?;
        let named = Name::Audience {
            table: name.0.clone(),
            row: name.1.clone(),
        };
        let Some(account) = account else {
            return Err(match self.unkeyed() {
                Some(true) => Unopened::Pending("account key of this device"),
                _ => wait("account key of this device"),
            });
        };
        if held.failed {
            return Err(Unopened::Pending("verified keyring"));
        }
        let owes = || {
            self.owed.values().any(|owed| {
                !owed.removed
                    && owed.table == name.0
                    && resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1)
            })
        };
        let Some(log) = held.ring.log.as_ref() else {
            let rooting = self
                .rootings
                .values()
                .any(|rooting| rooting.name.as_ref() == Some(name));
            return Err(if held.found == Found::Unrooted && !rooting && !owes() {
                Unopened::Pending("verified keyring")
            } else {
                wait("verified keyring")
            });
        };
        // docs/spec/sync/keys.yaml, Succeeded: a split log waits for the successor its own append
        // or the deployment's answer brings.
        if held.ring.split {
            return Err(if held.next.is_some() || !held.refused {
                wait("keyring the deployment's log agrees with")
            } else {
                Unopened::Pending("keyring the deployment's log agrees with")
            });
        }
        if log.rooted(&named, &account).is_err() {
            return Err(if held.ring.settled(log.length()) && !owes() {
                Unopened::Pending("verified keyring")
            } else {
                wait("verified keyring")
            });
        }
        if !self.trusted(name, log, &account, resolve) {
            let asked = log
                .admitted(&account)
                .and_then(|(by, _)| self.rings.get(by))
                .and_then(Ring::name)
                .is_some_and(|inviter| {
                    matches!(inviter, Name::Account { user } if self.users.get(user) == Some(&None))
                });
            return Err(if asked {
                wait("keyring a member this device trusts admitted it to")
            } else {
                Unopened::Pending("keyring a member this device trusts admitted it to")
            });
        }
        // docs/spec/fields/sealed.yaml, Pending: a `Key` held whose recipients are not yet read
        // whole seals nothing under the generation before it.
        if !held.ring.reading.is_empty() {
            return Err(wait(
                "keyring whose newest generation's recipients are read",
            ));
        }
        // docs/spec/sync/keys.yaml, Generation: a `Remove` the log holds past its newest `Key`
        // waits for the generation a member's device then keys past it. A removal this device
        // owes or holds unordered is no wait: it seals under the newest ordered generation until
        // the deployment orders it (Added).
        if log.removing()
            || held
                .ring
                .ordered
                .as_ref()
                .is_some_and(|ordered| ordered.rekeys)
        {
            return Err(wait("generation past its pending removal"));
        }
        let own = self.rings.get(&account);
        let rotated = self
            .holdings
            .accounts
            .get(&account)
            .and_then(Log::key)
            .is_some_and(|(_, public)| {
                log.key().and_then(|(id, _)| log.recipient(id, &account)) != Some(public)
            });
        if rotated || own.is_some_and(Ring::rekeying) {
            return Err(wait("generation past its account's removed device"));
        }
        if self.behind.contains(name) {
            return Err(wait("generation past a member's removed device"));
        }
        Ok(())
    }

    /// The pending deletes the store held, each user's directory row asked for again.
    fn undeleted(&mut self, held: Vec<KeyringDeleted>) {
        for deleted in held {
            self.users.entry(deleted.user.clone()).or_insert(None);
            self.pruning
                .insert((deleted.table.clone(), deleted.row.clone()));
            self.deleted.insert(
                (deleted.table, deleted.row, deleted.user),
                Deleted {
                    member: deleted.member,
                    at: deleted.at,
                    accounts: None,
                    queued: deleted.queued,
                },
            );
        }
    }

    /// docs/spec/sync/keys.yaml, Added: the user of `table`'s audience row `row` whose membership
    /// row `member` was delivered deleted, its directory row asked for so its accounts are known,
    /// kept pending whether or not the log has read its `Add` yet.
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        row: &str,
        user: &str,
        member: &str,
        queued: u64,
    ) {
        self.unrow(table, row, user, member);
        self.pruning.insert((table.to_owned(), row.to_owned()));
        let at = self
            .audiences
            .get(&(table.to_owned(), row.to_owned()))
            .and_then(|held| held.ring.log.as_ref())
            .map(Log::length);
        self.pend(
            (table.to_owned(), row.to_owned(), user.to_owned()),
            member,
            at,
            queued,
        );
    }

    /// Keeps the delete of `key`'s user's membership row `member` pending from the log length `at`,
    /// none while no log was held; a user the directory answered no account for owes no wait.
    fn pend(&mut self, key: (String, String, String), member: &str, at: Option<u64>, queued: u64) {
        let (table, row, user) = key;
        self.users.entry(user.clone()).or_insert(None);
        let accounts = self.accounts(&user);
        if accounts.as_ref().is_some_and(Vec::is_empty) {
            self.undelete((table, row, user));
            return;
        }
        if accounts.is_none() {
            self.unknown
                .insert((user.clone(), table.clone(), row.clone()));
        }
        self.deleted.insert(
            (table.clone(), row.clone(), user.clone()),
            Deleted {
                member: member.to_owned(),
                at,
                accounts,
                queued,
            },
        );
        self.unkept.deleted.push(KeyringDeleted {
            table,
            row,
            user,
            member: member.to_owned(),
            at,
            queued,
        });
    }

    /// docs/spec/sync/keys.yaml, Added: a membership row `member` of `user` in `table`'s audience
    /// row `row` was delivered live: a delete of another row of that user there is no longer
    /// pending, for the user is a member again.
    pub(crate) fn delivered(&mut self, table: &str, row: &str, user: &str, member: &str) {
        let key = (table.to_owned(), row.to_owned(), user.to_owned());
        self.rows
            .entry(key.clone())
            .or_default()
            .insert(member.to_owned());
        if self
            .deleted
            .get(&key)
            .is_some_and(|deleted| deleted.member != member)
        {
            self.undelete(key);
        }
    }

    fn unrow(&mut self, table: &str, row: &str, user: &str, member: &str) {
        let key = (table.to_owned(), row.to_owned(), user.to_owned());
        if let Some(rows) = self.rows.get_mut(&key) {
            rows.remove(member);
            if rows.is_empty() {
                self.rows.remove(&key);
            }
        }
    }

    fn undelete(&mut self, key: (String, String, String)) {
        self.unadded.remove(&key);
        if let Some(Deleted {
            member, at, queued, ..
        }) = self.deleted.remove(&key)
        {
            let (table, row, user) = key;
            self.unknown
                .remove(&(user.clone(), table.clone(), row.clone()));
            self.unkept.undeleted.push(KeyringDeleted {
                table,
                row,
                user,
                member,
                at,
                queued,
            });
        }
    }

    /// The account roots of `user`: those its directory row answered, its pin among them, else
    /// each account log held naming it; unknown while neither is held and the directory has not
    /// answered, none once it answered none.
    fn accounts(&mut self, user: &str) -> Option<Vec<Digest>> {
        let answered = self.users.get(user).cloned().flatten();
        let mut roots = answered.clone().unwrap_or_default();
        roots.extend(self.pins.get(user).filter(|pin| !roots.contains(pin)));
        if roots.is_empty() {
            self.counted.pruned += 1;
            roots.extend(self.logs.get(user).into_iter().flatten());
        }
        (answered.is_some() || !roots.is_empty()).then_some(roots)
    }

    /// docs/spec/sync/keys.yaml, Added: the pending deletes whose audience log moved, or whose
    /// user's accounts were unknown and may be known now, looked at again: one whose log removed
    /// the user since and names none of its accounts a member, or whose user the directory
    /// answered no account for, dropped; one whose log added the user since owes its `Remove`; one
    /// whose user's accounts were not known takes them once they are, and one noted before its log
    /// was held takes the log's length then.
    fn prune(&mut self) {
        let mut keys = BTreeSet::new();
        for (table, row) in std::mem::take(&mut self.pruning) {
            let from = (table.clone(), row.clone(), String::new());
            keys.extend(
                self.deleted
                    .range(from..)
                    .map(|(key, _)| key)
                    .take_while(|(each, at, _)| *each == table && *at == row)
                    .cloned(),
            );
        }
        for user in std::mem::take(&mut self.named) {
            let from = (user.clone(), String::new(), String::new());
            keys.extend(
                self.unknown
                    .range(from..)
                    .take_while(|(each, _, _)| *each == user)
                    .map(|(user, table, row)| (table.clone(), row.clone(), user.clone())),
            );
        }
        for key in keys {
            self.counted.pruned += 1;
            self.resolve(key);
        }
    }

    fn resolve(&mut self, key: (String, String, String)) {
        let Some(known) = self
            .deleted
            .get(&key)
            .map(|deleted| deleted.accounts.clone())
        else {
            return;
        };
        let Some(accounts) = known.or_else(|| self.accounts(&key.2)) else {
            self.unknown
                .insert((key.2.clone(), key.0.clone(), key.1.clone()));
            return;
        };
        self.unknown
            .remove(&(key.2.clone(), key.0.clone(), key.1.clone()));
        let name = (key.0.clone(), key.1.clone());
        let log = self
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref());
        let at = match (log, self.deleted.get(&key).and_then(|deleted| deleted.at)) {
            _ if accounts.is_empty() => return self.undelete(key),
            (Some(log), at) => {
                let at = at.unwrap_or_else(|| log.length());
                if !pending(&name, log, &accounts, at) && removed_since(log, &accounts, at) {
                    return self.undelete(key);
                }
                // docs/spec/sync/keys.yaml, Added: a delete the deployment delivered is committed,
                // so every device holding it owes the user's `Remove` while the log names it a
                // member, and the first to append serves every holder.
                if pending(&name, log, &accounts, at) {
                    self.unadded.insert(key.clone());
                }
                Some(at)
            }
            (None, _) => None,
        };
        let Some(deleted) = self.deleted.get_mut(&key) else {
            return;
        };
        deleted.accounts = Some(accounts);
        if deleted.at.is_none() && at.is_some() {
            deleted.at = at;
            self.unkept.deleted.push(KeyringDeleted {
                table: key.0,
                row: key.1,
                user: key.2,
                member: deleted.member.clone(),
                at,
                queued: deleted.queued,
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted: whether the member that admitted this account to `log`
    /// is this account, or, for an audience this device's own commit did not join its account to,
    /// one it trusts: one its own log `Pin`s, one its own account admitted, or the root this device
    /// pins for the user it names.
    fn trusted(
        &self,
        name: &(String, String),
        log: &Log,
        account: &Digest,
        resolve: Resolve<'_>,
    ) -> bool {
        let Some((by, _)) = log.admitted(account) else {
            return false;
        };
        if by == account || self.link_pins(name, by) {
            return true;
        }
        let joined = self.owed.values().any(|owed| {
            !owed.removed
                && owed.user == self.user
                && owed.table == name.0
                && resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1)
        });
        // docs/spec/sync/keys.yaml, Trusted: the directory's answer names where to read a user's
        // log and pins nothing, so a root first seen there trusts no audience.
        let named = audience_name(name);
        !joined
            && (self.direct(by)
                || self
                    .via(by)
                    .any(|basis| basis.iter().all(|each| log.rooted(&named, each).is_ok())))
    }

    /// docs/spec/sync/keys.yaml, Trusted: whether this device pins `root` direct: its own account,
    /// a root its own log `Pin`s, or one its own account admitted to an audience it verified.
    fn direct(&self, root: &Digest) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        *root == own
            || self.vouched.contains(root)
            || self
                .holdings
                .accounts
                .get(&own)
                .is_some_and(|log| log.pinned(root))
    }

    /// docs/spec/sync/keys.yaml, Trusted: the bases of the via pins this device holds of `root`:
    /// each from an `Add` or `Invited` of it, in an audience this account is a member of, signed
    /// by a device of a root it pins direct, its basis that `Add`'s `via` with the signer's
    /// account and without this one. A log a successor succeeded still gives its pins, so a via
    /// pin carries over to the successor audience.
    fn via<'v>(&'v self, root: &'v Digest) -> impl Iterator<Item = Vec<Digest>> + 'v {
        let own = self.account.as_ref().map(|account| account.root);
        let chains = self.audiences.values().flat_map(|audience| {
            std::iter::successors(Some(audience), |held| held.prior.as_deref())
        });
        chains.filter_map(move |audience| {
            let own = own?;
            let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
            if log.rooted(named, &own).is_err() || log.rooted(named, root).is_err() {
                return None;
            }
            let (by, _) = log.admitted(root)?;
            if by == root || !self.direct(by) {
                return None;
            }
            let basis = log.basis(root)?;
            Some(basis.iter().copied().filter(|each| *each != own).collect())
        })
    }

    /// docs/spec/sync/keys.yaml, Added: the `via` an `Add` of `root` to the audience `log` names,
    /// none for a direct pin, else the smallest basis of a via pin of it that fits there, every
    /// account of it a current member; `None` while no pin fits, a pending add.
    fn fitting(&self, log: &Log, named: &Name, root: &Digest) -> Option<Vec<Digest>> {
        if self.direct(root) {
            return Some(Vec::new());
        }
        self.via(root)
            .filter(|basis| basis.iter().all(|each| log.rooted(named, each).is_ok()))
            .min_by_key(Vec::len)
    }

    /// This device's sender key of the generation `at`: its own record held, else a fresh key
    /// whose record it signs, keeps and appends.
    fn own_sender(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        at: u32,
    ) -> Result<Key, &'static str> {
        let device = self.device.key();
        let Some(audience) = self.audiences.get_mut(name) else {
            return Err("verified keyring");
        };
        if let Some((own, key)) = &audience.own
            && *own == at
        {
            return Ok(key.clone());
        }
        let root = audience.ring.root().ok_or("verified keyring")?;
        let records: Vec<([u8; KEY_ID], Vec<u8>)> = audience
            .records
            .get(&at)
            .into_iter()
            .flatten()
            .map(|(id, bytes)| (*id, bytes.clone()))
            .collect();
        let (generation_key, generation_id, generation_public) = {
            let (key, holder) = Self::generation(audience, at).ok_or("newest generation")?;
            (key.clone(), *key.id(), *holder.public())
        };
        let generation_holder = generation_key.holder().map_err(|_| "generation")?;
        let log = audience.ring.log.as_ref().ok_or("verified keyring")?;
        for (id, bytes) in records {
            let Some(record) = sender_of(&bytes) else {
                continue;
            };
            if record.signer != device {
                continue;
            }
            if let Ok(key) = log.sender(
                &self.holdings,
                (&generation_key, &generation_holder),
                &id,
                &record,
            ) {
                audience.own = Some((at, key.clone()));
                return Ok(key);
            }
        }
        let key = Key::fresh(entropy).map_err(|_| "sender key")?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(
            &self.device,
            entropy,
            &root,
            (&generation_id, &generation_public),
            &writer,
            &key,
        )
        .map_err(|_| "sender record")?;
        self.counted.wrapped += 1;
        audience.own = Some((at, key.clone()));
        self.file_sender(name, at, (root, generation_id), &key, &record);
        Ok(key)
    }

    /// docs/spec/fields/sealed.yaml, Delivered: `envelope`, sealed to the audience row
    /// `audience` as `place`'s field, opened.
    pub(crate) fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let (at, handle) = seal::sealed_under(envelope).ok_or(Unopened::Forged)?;
        let mut out = Vec::new();
        self.sender(audience, at, handle, asking, &mut |root, key| {
            out.clear();
            Bound::new(root, place.0, place.1)
                .and_then(|bound| bound.open(&Place::Value(None), key, envelope, &mut out))
                .is_ok()
        })?;
        self.counted.opened += 1;
        Ok(out)
    }

    /// The admitted sender key of the audience row `audience`'s generation `at` that `handle`
    /// names and under which `opens` succeeds, given the row's root: its record verified once and
    /// kept; a key not yet answered loads while `asking`, the deployment then asked for it.
    #[expect(
        clippy::too_many_lines,
        reason = "one lookup, the held keys then each record under the handle, to the wait it ends in"
    )]
    pub(crate) fn sender(
        &mut self,
        audience: (&str, &str),
        at: u32,
        handle: [u8; HANDLE],
        asking: bool,
        opens: &mut dyn FnMut(&Digest, &Key) -> bool,
    ) -> Result<(), Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let wait = |what| {
            if asking {
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        if let Some(missing) = self.unkeyed() {
            return Err(if missing {
                Unopened::Pending("account key of this device")
            } else {
                wait("account key of this device")
            });
        }
        let row = self.audiences.entry(name).or_insert_with(Audience::new);
        let Some((held, at)) = row.era(at) else {
            return Err(Unopened::Forged);
        };
        if held.failed && held.opened.is_empty() {
            return Err(Unopened::Pending("keyring"));
        }
        if held.ring.log.is_none() {
            return Err(if held.found == Found::Unrooted {
                Unopened::Pending("keyring")
            } else {
                wait("keyring")
            });
        }
        if held.opened.is_empty() {
            return Err(if held.wrapped {
                Unopened::Pending("wrap")
            } else {
                wait("wrap")
            });
        }
        let root = held.ring.root().ok_or(Unopened::Forged)?;
        let (mut lower, mut upper) = ([0; KEY_ID], [u8::MAX; KEY_ID]);
        lower[..HANDLE].copy_from_slice(&handle);
        upper[..HANDLE].copy_from_slice(&handle);
        if held
            .senders
            .range((at, lower)..=(at, upper))
            .any(|(_, key)| opens(&root, key))
        {
            return Ok(());
        }
        let Some(generation_key) = Self::generation(held, at).map(|(key, _)| key.clone()) else {
            return Err(Unopened::Pending("generation"));
        };
        let generation_holder = generation_key.holder().map_err(|_| Unopened::Forged)?;
        let log = held.ring.log.as_ref().ok_or(Unopened::Forged)?;
        let mut opened = false;
        let mut uncovered = None;
        // docs/spec/sync/keys.yaml, Sender: every record whose id the handle prefixes, in id
        // order, since two writers' keys can share the handle and any member may file one under
        // a chosen id; a verified key is kept by its whole id, so a value under another key of
        // the handle still reaches its own record.
        for (id, bytes) in held
            .records
            .get(&at)
            .into_iter()
            .flat_map(|records| records.range(lower..=upper))
        {
            if held.senders.contains_key(&(at, *id)) || held.unverified.contains(&(at, *id)) {
                continue;
            }
            let Some(record) = sender_of(bytes) else {
                continue;
            };
            let key = match log.sender(
                &self.holdings,
                (&generation_key, &generation_holder),
                id,
                &record,
            ) {
                Ok(key) => key,
                Err(seal::SealError::Behind(log)) => {
                    uncovered = Some(log);
                    continue;
                }
                Err(_) => {
                    held.unverified.insert((at, *id));
                    continue;
                }
            };
            self.counted.unwrapped += 1;
            opened = opens(&root, &key);
            held.senders.insert((at, *id), key);
            if opened {
                break;
            }
        }
        if opened {
            held.settle(at, handle);
            return Ok(());
        }
        held.missing.entry(at).or_default().insert(handle);
        let exhausted = held.exhausted.contains(&(at, handle));
        if let Some(log) = uncovered {
            return Err(self.uncovered(audience, log, &root, asking));
        }
        // docs/spec/sync/keys.yaml, Sender: a handle no held record opens waits, its read held,
        // until a record arrives by the deployment or a link, since a record held under it says
        // nothing of another writer's not yet held; once the read answered without a new one it
        // is Pending, not loading.
        Err(if exhausted {
            Unopened::Pending("sender record")
        } else {
            wait("sender record")
        })
    }

    /// docs/spec/sync/keys.yaml, Sender: a value whose record's signer the held logs do not yet
    /// cover waits on `log`, whose later entry could still admit it, its handle's read held: online
    /// it loads until that account log is read as far as the deployment answered, whose answer
    /// looks at the audience again.
    fn uncovered(
        &mut self,
        audience: (&str, &str),
        log: Digest,
        root: &Digest,
        asking: bool,
    ) -> Unopened {
        if asking && log != *root && !self.holdings.read(&log) {
            self.waiting
                .entry(log)
                .or_default()
                .insert((audience.0.to_owned(), audience.1.to_owned()));
            return Unopened::Loading;
        }
        Unopened::Pending("signer's log")
    }

    /// Whether this device holds no opened key of its account: `None` when it holds one, else
    /// whether none is coming (docs/spec/sync/keys.yaml, Held): no root of the account admits this
    /// device, its root was refused, or the deployment answered no wrap of its newest generation.
    fn unkeyed(&self) -> Option<bool> {
        match &self.account {
            Some(Account {
                opened: Some(_), ..
            }) => None,
            Some(_) => Some(self.account_wrapped),
            None => Some(match &self.found {
                None => false,
                Some(roots) if roots.is_empty() => self.halted().is_some(),
                Some(roots) => roots
                    .iter()
                    .all(|root| self.holdings.accounts.contains_key(root)),
            }),
        }
    }

    /// docs/spec/sync/keys.yaml, Added: `owed.user` joins, or leaves, the audience row `owed.row`
    /// of `owed.table`, by the id this device holds it under, once the deployment filed the row and
    /// this device holds both; a removal from a membership row whose `Add` that push or an earlier
    /// one still owes settles that `Add` unappended.
    pub(crate) fn owe(&mut self, owed: Owed) {
        if owed.user != self.user {
            self.users.entry(owed.user.clone()).or_insert(None);
        }
        if owed.removed {
            let mut from = owing(&owed);
            from.0 = true;
            from.6 = 0;
            let cancelled: Vec<Owing> = self
                .owed
                .range(from..)
                .map(|(key, _)| key)
                .take_while(|key| {
                    key.0
                        && key.1 == owed.table
                        && key.2 == owed.row
                        && key.3 == owed.user
                        && key.4 == owed.members
                        && key.5 == owed.member
                        && key.6 <= owed.push
                })
                .cloned()
                .collect();
            let settled = !cancelled.is_empty();
            for key in cancelled {
                if let Some(cancelled) = self.lift(&key) {
                    self.pay(cancelled);
                }
            }
            if settled
                && self.names(&(owed.table.clone(), owed.row.clone()), &owed.user) == Some(false)
            {
                self.pay(owed);
                return;
            }
        }
        let key = owing(&owed);
        if !self.owed.contains_key(&key) {
            self.unkept.owed.push(owed.clone());
            self.lodge(owed);
        }
    }

    /// Whether the audience `name`'s verified log names an account of `user` a member: unknown
    /// while the log or an account it names is not held.
    fn names(&self, name: &(String, String), user: &str) -> Option<bool> {
        let audience = self.audiences.get(name)?;
        let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
        let user = Name::Account {
            user: user.to_owned(),
        };
        let mut member = false;
        for root in &audience.ring.named {
            if log.rooted(named, root).is_err() {
                continue;
            }
            member |= self.holdings.accounts.get(root)?.names(&user);
        }
        Some(member)
    }

    /// The length of the audience log `table`'s row `row` names, as this device holds it verified.
    pub(crate) fn length(&self, table: &str, row: Option<String>) -> u64 {
        row.and_then(|row| self.audiences.get(&(table.to_owned(), row)))
            .and_then(|audience| audience.ring.log.as_ref())
            .map_or_default(Log::length)
    }

    /// Whether a membership row the queued push `push` owes this device already settled, so an
    /// open owes it no more.
    pub(crate) fn settles(&self, removed: bool, member: &str, user: &str, push: u64) -> bool {
        self.settled
            .contains_key(&(removed, member.to_owned(), user.to_owned(), push))
    }

    /// Clears every settled membership row no queued push names any more.
    pub(crate) fn sweep(&mut self, named: &BTreeSet<Settled>) {
        let settled = std::mem::take(&mut self.settled);
        for (key, owed) in settled {
            if named.contains(&key) {
                self.settled.insert(key, owed);
            } else {
                self.unkept.cleared.push(owed);
            }
        }
    }

    /// Takes owes back that an append in flight carried and the deployment did not order.
    fn reowe(&mut self, owed: Vec<Owed>) {
        for each in owed {
            self.lodge(each);
        }
    }

    fn lodge(&mut self, owed: Owed) {
        self.owed.insert(owing(&owed), owed);
    }

    fn lift(&mut self, key: &Owing) -> Option<Owed> {
        self.owed.remove(key)
    }

    /// A membership whose entry the deployment ordered, or which owes nothing more, settled: kept
    /// while a queued push names its row (docs/spec/sync/keys.yaml, Ordered).
    fn pay(&mut self, mut owed: Owed) {
        self.lift(&owing(&owed));
        owed.settled = true;
        self.settled.insert(settled(&owed), owed.clone());
        self.unkept.owed.push(owed);
    }

    /// docs/spec/sync/keys.yaml, Added: this device's `Remove` of `removed`'s user ordered at a
    /// log of `length`, each `Add` of that user the removal's push or a later one still owes the
    /// audience is owed from past it, whatever length the log had when each was owed, so a row
    /// deleted and another of the user inserted, or one moved away and back, adds the user again
    /// rather than settling as removed after it; one an earlier push owes stays removed, as in
    /// queue order.
    fn readd(&mut self, removed: &Owed, length: u64) {
        let from: Owing = (
            true,
            removed.table.clone(),
            removed.row.clone(),
            removed.user.clone(),
            String::new(),
            String::new(),
            0,
        );
        for (_, owed) in self.owed.range_mut(from..).take_while(|(key, _)| {
            key.0 && key.1 == removed.table && key.2 == removed.row && key.3 == removed.user
        }) {
            if owed.push >= removed.push && owed.at < length {
                owed.at = length;
                self.unkept.owed.push(owed.clone());
            }
        }
    }

    fn append(
        &mut self,
        root: Option<&Digest>,
        entries: Vec<Vec<u8>>,
        wraps: Vec<Value>,
        senders: Vec<Value>,
    ) -> u64 {
        self.appended += 1;
        let mut call = Object::with_capacity(4);
        if let Some(root) = root {
            call.insert("root", text(&Hex::encode(root)));
        }
        call.insert(
            "entries",
            Value::Array(entries.into_iter().map(Value::Bytes).collect()),
        );
        call.insert("wraps", Value::Array(wraps));
        call.insert("senders", Value::Array(senders));
        self.sent(call)
    }

    /// docs/spec/sync/keys.yaml, Paged: an append of `entries` keying the audience generation `id`,
    /// the first `removes` of them `Remove`s, with its `wraps`, in pages of `STAGED`. On a log the
    /// deployment holds, every page of wraps but the last is staged ahead, and the `Remove`s too,
    /// as a run, when they and the last page's wraps are more than one page holds, each page a call
    /// of its own, all sent at once, which the deployment runs in order; the last `tail` wraps, of
    /// members the entries add, ride the entries' own call, and a root carries them whole. Answers
    /// the number of the call carrying the entries and those of the pages before it, each with the
    /// members whose wraps it files.
    fn paged(
        &mut self,
        root: Option<&Digest>,
        id: &[u8; KEY_ID],
        mut entries: Vec<Vec<u8>>,
        removes: usize,
        (wraps, tail): (Vec<(Digest, Value)>, usize),
    ) -> (u64, Vec<(u64, Filed)>) {
        let staged = if root.is_some() {
            wraps.len().saturating_sub(tail).saturating_sub(1) / STAGED
        } else {
            0
        };
        let last = wraps.len().saturating_sub(staged * STAGED);
        let removes: Vec<Vec<u8>> = if root.is_some() && removes + last > STAGED {
            entries.drain(..removes.min(entries.len())).collect()
        } else {
            Vec::new()
        };
        let stage = (Hex::encode(id), Hex::encode(&self.device.key()));
        let mut pages = Vec::with_capacity(staged + removes.len().div_ceil(STAGED));
        for run in removes.chunks(STAGED) {
            let page = staging(root, &stage, Vec::new(), run.to_vec(), Vec::new());
            pages.push((self.sent(page), Vec::new()));
        }
        let mut wraps = wraps.into_iter();
        for _ in 0..staged {
            let (wrapped, wraps): (Vec<Digest>, Vec<Value>) = wraps.by_ref().take(STAGED).unzip();
            let page = staging(root, &stage, wraps, Vec::new(), Vec::new());
            pages.push((self.sent(page), wrapped));
        }
        let wraps = wraps.map(|(_, row)| row).collect();
        let call = staging(root, &stage, wraps, Vec::new(), entries);
        (self.sent(call), pages)
    }

    fn sent(&mut self, args: Object) -> u64 {
        self.sent_to(APPEND, args)
    }

    fn sent_to(&mut self, path: &'static str, args: Object) -> u64 {
        self.appended += 1;
        self.appends.push(remote::KeyringAppend {
            id: self.appended,
            path,
            args,
        });
        self.appended
    }

    /// docs/spec/sync/keys.yaml, Succeeded: this device's proposal on the audience log of `name`,
    /// kept as it was sent, so a restart before its answer sends the same bytes on that tip again
    /// and signs nothing else there.
    fn hold(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        let (Some(root), Some(proposed)) = (audience.ring.root(), &audience.ring.proposed) else {
            return;
        };
        let Some(append) = self.appends.iter().find(|append| append.id == proposed.id) else {
            return;
        };
        let staged = self
            .appends
            .iter()
            .filter(|each| {
                proposed
                    .staging
                    .as_ref()
                    .is_some_and(|staging| staging.pages.contains_key(&each.id))
            })
            .map(|each| Value::Object(each.args.clone()).encode())
            .collect();
        self.unkept.answered.retain(|each| *each != root);
        self.unkept.proposed.push(KeyringProposed {
            root,
            append: Value::Object(append.args.clone()).encode(),
            entries: proposed.entries.clone(),
            owed: proposed.owed.clone(),
            staged,
        });
    }

    /// The proposal on the audience log `root` ended: answered, or no longer on its tip.
    fn answered_proposal(&mut self, root: Digest) {
        self.unkept.proposed.retain(|each| each.root != root);
        self.unkept.answered.push(root);
    }

    /// The owes and unanswered appends the store keeps, held again at an open: an append's owes
    /// move back out of `owed` while it is sent again.
    fn reowe_held(&mut self, owes: Vec<KeyringOwed>, proposed: Vec<KeyringProposed>) {
        for owed in owes {
            if owed.settled {
                self.settled.insert(settled(&owed), owed);
            } else {
                if owed.user != self.user {
                    self.users.entry(owed.user.clone()).or_insert(None);
                }
                self.lodge(owed);
            }
        }
        self.unkept.owed.clear();
        for each in proposed {
            self.restore(each);
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded: an unanswered proposal the store kept sent again as it
    /// was, while its audience's log is still at the tip it was signed on, the owes it settles
    /// taken back from those the store keeps and the generation it opens from this account's wrap
    /// of it; one whose tip has moved ends.
    #[expect(
        clippy::too_many_lines,
        reason = "one kept proposal, its staged pages and its final call, sent again in their order"
    )]
    fn restore(&mut self, kept: KeyringProposed) {
        let KeyringProposed {
            root,
            append,
            entries,
            owed,
            staged,
        } = kept;
        let Ok(Value::Object(args)) = Value::decode(&append) else {
            return self.answered_proposal(root);
        };
        let Some(staged) = staged
            .iter()
            .map(|page| match Value::decode(page) {
                Ok(Value::Object(page)) => Some(page),
                _ => None,
            })
            .collect::<Option<Vec<Object>>>()
        else {
            return self.answered_proposal(root);
        };
        let decoded: Vec<Entry> = entries
            .iter()
            .map_while(|entry| {
                let mut input = Reader::new(&entry.bytes);
                Entry::decode(&mut input).ok()
            })
            .collect();
        let (Some(first), Some(last), true) = (
            decoded.first(),
            decoded.last(),
            decoded.len() == entries.len(),
        ) else {
            return self.answered_proposal(root);
        };
        let (prev, tip) = (first.body.prev, last.digest());
        let rekeys = decoded.iter().find_map(|entry| match &entry.body.op {
            Op::Key { id, .. } => Some(*id),
            _ => None,
        });
        let own = self
            .account
            .as_ref()
            .and_then(|account| Some((account.root, &account.opened.as_ref()?.1)));
        // docs/spec/sync/keys.yaml, Paged: this account's own wrap is in whichever page holds it.
        let rekeyed = rekeys.zip(own).and_then(|(id, (account, holder))| {
            let row = staged
                .iter()
                .chain([&args])
                .filter_map(|call| match call.get("wraps") {
                    Some(Value::Array(wraps)) => Some(wraps),
                    _ => None,
                })
                .flatten()
                .find(|row| {
                    row.get("member")
                        .and_then(Value::as_str)
                        .and_then(fixed::<32>)
                        == Some(account)
                })?;
            let recipient: [u8; 32] = row.get("recipient").and_then(bytes_of)?.try_into().ok()?;
            let bytes = row.get("bytes").and_then(bytes_of)?;
            let key = seal::unwrap(holder, &root, &id, &wrap_of(bytes)?).ok()?;
            let opened = key.holder().ok()?;
            Some((
                key,
                opened,
                KeyringWrap {
                    root,
                    key: id,
                    member: account,
                    recipient,
                    bytes: bytes.to_vec(),
                },
            ))
        });
        let Some(audience) = self.audience(&root) else {
            return self.answered_proposal(root);
        };
        let verified = audience.ring.log.as_ref().map_or_default(Log::length);
        let (Ok(tip), true) = (
            tip,
            audience.ring.settled(verified) && audience.ring.tip() == Some(prev),
        ) else {
            return self.answered_proposal(root);
        };
        let length = audience.ring.length() + u64::try_from(entries.len()).unwrap_or(u64::MAX);
        let owed: Vec<Owed> = owed
            .iter()
            .filter_map(|each| self.lift(&owing(each)))
            .collect();
        // docs/spec/sync/keys.yaml, Paged: each page is sent again ahead of the call it stages, a
        // page the deployment filed answered as filed.
        for page in staged {
            self.sent(page);
        }
        let id = self.sent(args);
        self.proposals.insert(id, root);
        if let Some(audience) = self.audience(&root) {
            audience.ring.proposed = Some(Proposed {
                id,
                prev,
                tip,
                length,
                entries,
                owed,
                rekeyed,
                rekeys: rekeys.is_some(),
                staging: None,
            });
        }
    }

    /// Appends this device's sender record `unsent`, `bytes`, again until the deployment answers.
    fn send(&mut self, unsent: &KeyringUnsent, bytes: Vec<u8>) {
        let mut entry = Object::with_capacity(3);
        entry.insert("key", text(&Hex::encode(&unsent.key)));
        entry.insert("sender", text(&unsent.sender));
        entry.insert("bytes", Value::Bytes(bytes));
        let appended = self.append(
            Some(&unsent.root),
            Vec::new(),
            Vec::new(),
            vec![Value::Object(entry)],
        );
        self.unsent.insert(appended, unsent.clone());
    }

    fn wrap_row(
        id: &[u8; KEY_ID],
        kind: Kind,
        member: &[u8; 32],
        recipient: &[u8; 32],
        wrap: &Wrap,
    ) -> Value {
        let mut row = Object::with_capacity(5);
        row.insert("key", text(&Hex::encode(id)));
        row.insert("kind", text(kind_name(kind)));
        row.insert("member", text(&Hex::encode(member)));
        row.insert("recipient", Value::Bytes(recipient.to_vec()));
        row.insert("bytes", Value::Bytes(encoded(wrap, Wrap::encode)));
        Value::Object(row)
    }

    /// Signs `ops` onto `entries` from `prev`, an audience's at `anchor`, answering each entry's
    /// bytes.
    fn signed(
        &self,
        entries: &mut Vec<Entry>,
        anchor: Option<&Anchor>,
        ops: Vec<Op>,
    ) -> Result<Vec<Vec<u8>>, seal::SealError> {
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            let prev = match entries.last() {
                Some(last) => last.digest()?,
                None => [0; 32],
            };
            let entry = Entry::signed(&self.device, prev, anchor.cloned(), op)?;
            out.push(encoded(&entry, Entry::encode));
            entries.push(entry);
        }
        Ok(out)
    }

    /// docs/spec/sync/keys.yaml, Anchored: whether every verifier admits an entry this device
    /// signs on the audience `log` at `anchor`, its account `own`'s log as it holds it: the anchor
    /// behind no entry of its account the audience holds, its account's log holding the generation
    /// the audience's newest `Key` wraps it at, and that generation admitting this device; until
    /// its own log is read so far it signs nothing there, so it never signs an entry every
    /// verifier refuses and holds against it (Split).
    fn admits(&self, log: &Log, own: &Digest, anchor: &Anchor) -> bool {
        let length = u64::from(anchor.length);
        if log.reached(own).is_some_and(|reached| reached > length) {
            return false;
        }
        let Some((id, _)) = log.key() else {
            return true;
        };
        let keyed = self
            .holdings
            .accounts
            .get(own)
            .zip(log.recipient(id, own))
            .and_then(|(account, public)| account.keyed(public));
        keyed.is_some_and(|at| at <= length)
            && log.signs_for(&self.holdings, &self.device.key()) == Some(*own)
    }

    /// docs/spec/sync/keys.yaml, Anchored: this device's account log `root` as it holds it
    /// verified, which every audience entry it signs names.
    fn position(&self, root: &Digest) -> Result<Anchor, seal::SealError> {
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::anchor)
            .ok_or(seal::SealError::Malformed("an account log"))
    }

    fn account_op(&self) -> Op {
        Op::Root {
            name: Name::Account {
                user: self.user.clone(),
            },
            member: Member {
                kind: Kind::Device,
                key: self.device.key(),
            },
        }
    }

    /// The root this device's account record would carry, known before it is appended, for its
    /// signature is deterministic (docs/spec/sync/keys.yaml, Recovery).
    fn account_root(&self) -> Result<Digest, seal::SealError> {
        Entry::signed(&self.device, [0; 32], None, self.account_op())?.digest()
    }

    /// docs/spec/sync/keys.yaml, Unlocked: the refusal that ended this device's wait on its own
    /// account's root while it holds none, with nothing left to come that would root it.
    fn halted(&self) -> Option<&Failure> {
        self.unrootable
            .as_ref()
            .or(self.unrooted.as_ref())
            .or(self.blind.as_ref())
    }

    /// The recovery code the slot answered for the account root `root` this device owes, and
    /// whether the keys took it: their next advance roots the account.
    pub(crate) fn recover(&mut self, root: &Digest, code: &Code) -> bool {
        let took = self.recovering.as_ref() == Some(root) && self.recovery.is_none();
        if took {
            self.recovery = Some(code.clone());
        }
        took
    }

    /// The account root this device owes and holds no recovery code for yet.
    pub(crate) const fn recovering(&self) -> Option<&Digest> {
        match (&self.recovering, &self.recovery) {
            (Some(root), None) => Some(root),
            _ => None,
        }
    }

    /// Roots this user's account in one append: its root naming this device, the recovery member
    /// `code` derives, a first key wrapped to both, the account's link sealed under that key and
    /// wrapped it, and this device's label (docs/spec/sync/keys.yaml, Linked, Labeled, Recovery).
    fn root_account(&mut self, entropy: &mut Entropy, code: &Code) -> Result<(), seal::SealError> {
        let device = self.device.key();
        let mut entries = Vec::new();
        let mut bytes = self.signed(&mut entries, None, vec![self.account_op()])?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an account with no root"))?
            .digest()?;
        let rescue = rescuer(code, &root)?;
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let recipient = *self.device.holder().public();
        let mut committed = vec![
            Recipient {
                member: Member {
                    kind: Kind::Device,
                    key: device,
                },
                recipient,
            },
            rescue.clone(),
        ];
        committed.sort_by_key(|each| each.member.key);
        let members = seal::committed(&committed)?;
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        let (label_nonce, label) = seal::label(entropy, &root, &key, &device, &self.label)?;
        bytes.extend(self.signed(
            &mut entries,
            None,
            vec![
                Op::Add {
                    member: rescue.member.clone(),
                    recipient: None,
                    via: Vec::new(),
                },
                Op::Key {
                    id: *key.id(),
                    recipient: *holder.public(),
                    members,
                    prev: None,
                },
                linked,
                Op::Labeled {
                    nonce: label_nonce,
                    sealed: label,
                },
            ],
        )?);
        let wrap = seal::wrap(entropy, &root, &recipient, &key)?;
        let rescue_wrap = seal::wrap(entropy, &root, &rescue.recipient, &key)?;
        self.counted.wrapped += 2;
        let recipients: Vec<KeyringRecipient> = committed
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(each.member.kind),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let stored = keyed(&bytes, 2, &recipients);
        let own = KeyringWrap {
            root,
            key: *key.id(),
            member: device,
            recipient,
            bytes: encoded(&wrap, Wrap::encode),
        };
        let wraps = vec![
            Self::wrap_row(key.id(), Kind::Device, &device, &recipient, &wrap),
            Self::wrap_row(
                key.id(),
                Kind::Recovery,
                &rescue.member.key,
                &rescue.recipient,
                &rescue_wrap,
            ),
            link_wrap,
        ];
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an account with no key"))?
            .digest()?;
        let appended = self.append(None, bytes, wraps, Vec::new());
        self.rootings.insert(
            appended,
            Rooting {
                name: None,
                root,
                tip,
                entries: stored,
                opened: (key, holder),
                wrap: own,
                owed: Vec::new(),
            },
        );
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Ordered: a root the deployment answered the head of, taken as
    /// the log it roots.
    fn rooted(&mut self, rooting: Rooting) -> Result<(), seal::SealError> {
        let Rooting {
            name,
            root,
            entries,
            tip: _,
            opened,
            wrap,
            owed,
        } = rooting;
        let Some(name) = name else {
            if self
                .rings
                .get(&root)
                .is_none_or(|ring| ring.entries.is_empty())
            {
                let mut ring = Ring::default();
                for entry in &entries {
                    ring.push(entry.clone())?;
                }
                self.holdings
                    .accounts
                    .insert(root, Log::verify(&ring.entries, &Holdings::default())?);
                self.holdings.index(&root, 0);
                ring.kept = ring.stored.len();
                self.rings.insert(root, ring);
                self.logs.entry(self.user.clone()).or_default().insert(root);
                self.unkept.logs.push((root, entries));
            }
            self.unkept.wraps.push(wrap);
            self.account = Some(Account {
                root,
                opened: Some(opened),
                older: BTreeMap::new(),
            });
            return Ok(());
        };
        let held = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        // docs/spec/sync/keys.yaml, Succeeded: a successor of the log held is read beside it.
        let audience = if held.ring.root().is_some_and(|held| held != root) {
            if held
                .next
                .as_ref()
                .is_none_or(|next| next.root() != Some(root))
            {
                held.next = Some(Box::new(Audience::new()));
            }
            match held.next.as_deref_mut() {
                Some(next) => next,
                None => return Ok(()),
            }
        } else {
            held
        };
        // A read of the log may have answered it before the append did: its entries are these.
        if audience.ring.entries.is_empty() {
            for entry in &entries {
                audience.ring.push(entry.clone())?;
            }
            audience.ring.kept = audience.ring.stored.len();
            self.unkept.logs.push((root, entries));
        }
        audience.found = Found::Rooted(root);
        audience.wrap = Some(wrap.clone());
        audience.wrapped = true;
        audience.opened.insert(0, opened);
        audience.ring.ordered = Some(Ordered {
            length: audience.ring.length(),
            owed,
            rekeyed: None,
            rekeys: false,
        });
        self.roots.insert(root, name.clone());
        self.unkept.wraps.push(wrap);
        self.verify_audience(&name);
        self.settle();
        Ok(())
    }

    /// The newest generation of `user`'s account the directory answered and this device verified,
    /// its root naming `user`: its root and public half. With `verified`, only a root this device's
    /// own account log pins (docs/spec/sync/keys.yaml, Added).
    fn member(&self, user: &str, verified: bool) -> Option<(Digest, [u8; 32])> {
        let own = self.account.as_ref()?.root;
        if user == self.user {
            let (_, public) = self.holdings.accounts.get(&own)?.key()?;
            return Some((own, *public));
        }
        let pins = self.holdings.accounts.get(&own)?;
        let named = Name::Account {
            user: user.to_owned(),
        };
        let root = self.pins.get(user)?;
        let log = self.holdings.accounts.get(root)?;
        let split = self.rings.get(root).is_some_and(|ring| ring.split);
        if split || !log.names(&named) || (verified && !pins.pinned(root)) {
            return None;
        }
        let (_, public) = log.key()?;
        Some((*root, *public))
    }

    /// Settles what each owed membership can now append: an audience with no keyring rooted with
    /// its first members, a member added with a wrap of the newest generation.
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over every owed membership, each the root, removal, pending or add it owes"
    )]
    fn add(&mut self, store: &EmbeddedStore, entropy: &mut Entropy) -> bool {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let owed: Vec<Owed> = self.owed.values().cloned().collect();
        self.counted.owing += u64::try_from(owed.len()).unwrap_or(u64::MAX);
        let mut moved = false;
        let mut rooting: BTreeMap<(String, String), Vec<(Joining, Owed)>> = BTreeMap::new();
        for each in owed {
            let Some(row) = super::hosted(store, &each.table, &each.row) else {
                continue;
            };
            let name = (each.table.clone(), row);
            self.audiences
                .entry(name.clone())
                .or_insert_with(Audience::new);
            if each.removed {
                let gone = !each.members.is_empty() && gone(store, &each.members, &each.member);
                moved |= self.remove(entropy, &name, each, gone).unwrap_or(false);
                continue;
            }
            // docs/spec/sync/keys.yaml, Added: a membership row a push of this device deleted since
            // owes nothing. A row the device no longer holds is no delete: a settlement files the
            // minted id under its hosted one and keeps the row only while a page discloses it
            // (docs/spec/storage/ids.md, Settled).
            if !each.members.is_empty()
                && (deleted(store, &each.members, &each.member)
                    || self.delivered_deleted(store, &name, &each))
            {
                self.pay(each);
                continue;
            }
            // docs/spec/sync/keys.yaml, Sealer: a sealer is added only once this account pinned it.
            let sealer = self.sealers.contains(&each.members);
            let Some(member) = self.member(&each.user, sealer) else {
                continue;
            };
            let resolve = |table: &str, row: &str| super::hosted(store, table, row);
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            let in_flight = self
                .rootings
                .values()
                .any(|rooting| rooting.name.as_ref() == Some(&name));
            match (&audience.found, &audience.ring.log) {
                (Found::Unrooted, _)
                    if audience.ring.entries.is_empty() && !audience.refused && !in_flight =>
                {
                    // docs/spec/sync/keys.yaml, Added: a fresh audience's first members are
                    // pinned direct, for no log yet names an introducer.
                    if sealer || self.direct(&member.0) {
                        rooting.entry(name).or_default().push((member, each));
                    }
                }
                (_, Some(log)) => {
                    if !audience.ring.settled(log.length())
                        || (log
                            .rooted(
                                &Name::Audience {
                                    table: name.0.clone(),
                                    row: name.1.clone(),
                                },
                                &account,
                            )
                            .is_ok()
                            && !self.trusted(&name, log, &account, &resolve))
                    {
                        continue;
                    }
                    let named = audience.ring.name().cloned();
                    let current = |root: &Digest| {
                        named
                            .as_ref()
                            .is_some_and(|named| log.rooted(named, root).is_ok())
                    };
                    // docs/spec/sync/keys.yaml, Added: an `Add` or `Remove` of the account the log
                    // ordered since the membership was owed settles it, so an owe never re-adds a
                    // member removed after it.
                    let since = log.admitted(&member.0).is_some_and(|(_, at)| at >= each.at)
                        || log.removed(&member.0).is_some_and(|at| at >= each.at);
                    let joined = if sealer {
                        log.sealer(&member.0).is_some() || since
                    } else {
                        current(&member.0) || since
                    };
                    let waiting = audience.opened.is_empty() && current(&account) && !joined;
                    if joined || audience.opened.is_empty() {
                        if !waiting {
                            self.pay(each);
                        }
                        continue;
                    }
                    let Some((id, _)) = log.key() else {
                        continue;
                    };
                    let id = *id;
                    // docs/spec/sync/keys.yaml, Added: a user no fitting pin names is a pending
                    // add, looked at again as the log or this device's pins move.
                    let via = if sealer {
                        Some(Vec::new())
                    } else {
                        named
                            .as_ref()
                            .and_then(|named| self.fitting(log, named, &member.0))
                    };
                    let Some(via) = via else {
                        continue;
                    };
                    moved |= self
                        .join(entropy, &name, (member, sealer), (&id, via), Some(each))
                        .unwrap_or(false);
                }
                _ => {}
            }
        }
        self.root_owed(entropy, account, rooting) || moved
    }

    /// Roots each audience `rooting` holds owes for, lifting an owe only once the append
    /// carrying it is staged.
    fn root_owed(
        &mut self,
        entropy: &mut Entropy,
        account: Digest,
        rooting: BTreeMap<(String, String), Vec<(Joining, Owed)>>,
    ) -> bool {
        let mut moved = false;
        // docs/spec/sync/keys.yaml, Ordered: an owe leaves `owed` only once the append carrying
        // it is staged, so one an append fails to sign stays owed and no audience's failure
        // stops another's.
        for (name, members) in rooting {
            let (members, owed): (Vec<Joining>, Vec<Owed>) = members.into_iter().unzip();
            let staged: Vec<Owing> = owed.iter().map(owing).collect();
            if self
                .root_audience(entropy, &name, account, &members, owed, None)
                .is_ok()
            {
                for each in &staged {
                    self.lift(each);
                }
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Added: whether the membership row `owed` names was delivered
    /// deleted, so the `Add` it owes is never appended.
    fn delivered_deleted(
        &self,
        store: &EmbeddedStore,
        name: &(String, String),
        owed: &Owed,
    ) -> bool {
        let member = super::hosted(store, &owed.members, &owed.member);
        self.deleted
            .get(&(name.0.clone(), name.1.clone(), owed.user.clone()))
            .is_some_and(|deleted| {
                deleted.member == owed.member || member.as_deref() == Some(deleted.member.as_str())
            })
    }

    /// docs/spec/sync/keys.yaml, Added: an `Add` of `member` and one wrap of the newest generation
    /// to its account's newest public half, whatever the audience's size; a sealer's `Add` names
    /// that public half and is wrapped nothing (Sealer).
    fn join(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        (member, sealer): ((Digest, [u8; 32]), bool),
        (id, via): (&[u8; KEY_ID], Vec<Digest>),
        owed: Option<Owed>,
    ) -> Result<bool, seal::SealError> {
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let Some(log) = audience
            .ring
            .log
            .as_ref()
            .filter(|log| audience.ring.settled(log.length()))
        else {
            return Ok(false);
        };
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let newest = *audience
            .opened
            .keys()
            .next_back()
            .ok_or(seal::SealError::Malformed("a key"))?;
        let Some((key, _)) = audience.opened.get(&newest) else {
            return Ok(false);
        };
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let anchor = self.position(&own.root)?;
        if !self.admits(log, &own.root, &anchor) {
            return Ok(false);
        }
        let wrap = if sealer {
            None
        } else {
            self.counted.wrapped += 1;
            Some(seal::wrap(entropy, &root, &member.1, key)?)
        };
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Add {
                member: Member {
                    kind: if sealer { Kind::Sealer } else { Kind::Account },
                    key: member.0,
                },
                recipient: Some(member.1),
                via,
            }],
        )?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let wraps: Vec<_> = wrap
            .iter()
            .map(|wrap| Self::wrap_row(id, Kind::Account, &member.0, &member.1, wrap))
            .collect();
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an add"))?
            .digest()?;
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        if let Some(each) = &owed {
            self.lift(&owing(each));
        }
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                length,
                entries: stored,
                owed: owed.into_iter().collect(),
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        self.hold(name);
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Added: the `Remove` of `owed`'s user from the audience `name` and
    /// a fresh generation past it; owed until the audience's log is held and settled. One of a user
    /// the log names no member, once its row is `gone` from the deployment, is kept as a pending
    /// delete instead, looked at only as that log moves.
    fn remove(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        owed: Owed,
        gone: bool,
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Ok(false);
        };
        if !audience.ring.settled(log.length()) {
            return Ok(false);
        }
        let user = Name::Account {
            user: owed.user.clone(),
        };
        // docs/spec/sync/keys.yaml, Added: every current account root naming the user, however
        // many name it, leaves in the one append.
        let removed: Vec<Digest> = audience
            .ring
            .named
            .iter()
            .copied()
            .filter(|root| {
                (log.rooted(named, root).is_ok() || log.sealer(root).is_some())
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            })
            .collect();
        let newest = audience.opened.keys().next_back().copied();
        if removed.is_empty() {
            // docs/spec/sync/keys.yaml, Added: a removal of a user the log names no member stays
            // owed until the log removes it past the owe, so an `Add` ordered later pays it.
            let cleared = audience.ring.named.iter().any(|root| {
                log.removed(root).is_some_and(|at| at >= owed.at)
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            });
            // docs/spec/sync/keys.yaml, Added: only a `Key` past the `Remove` pays the owe.
            if (cleared && !log.removing()) || log.rooted(named, &own).is_err() {
                self.pay(owed);
            } else if gone {
                // docs/spec/sync/keys.yaml, Added: once the deployment holds no such row, the
                // removal is kept as a pending delete, which an `Add` ordered later still owes.
                let key = (name.0.clone(), name.1.clone(), owed.user.clone());
                self.pend(key, &owed.member, Some(owed.at), owed.push);
                self.pay(owed);
            }
            return Ok(false);
        }
        if newest.is_none() {
            if log.rooted(named, &own).is_err() {
                self.pay(owed);
            }
            return Ok(false);
        }
        self.rekey(entropy, name, &removed, vec![owed])
    }

    /// docs/spec/sync/keys.yaml, Generation: a fresh generation of the audience `name`, after the
    /// `Remove` of each of `removed`, linked to the one it replaces and wrapped to every remaining
    /// account member at its newest generation, its wraps staged ahead of the one append carrying
    /// the `Remove`s and the `Key` (Paged); a member whose account log is split is wrapped nothing,
    /// and nothing is signed until it agrees.
    #[expect(
        clippy::too_many_lines,
        reason = "one fresh generation and every remaining member's wrap, as one append carries them"
    )]
    fn rekey(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        removed: &[Digest],
        owed: Vec<Owed>,
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Ok(false);
        };
        let Some((older, _)) = audience.opened.last_key_value().map(|(_, opened)| opened) else {
            return Ok(false);
        };
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
        let anchor = self.position(&own)?;
        if !self.admits(log, &own, &anchor) {
            return Ok(false);
        }
        let undone: Vec<Member> = log
            .members()
            .filter(|member| {
                member.key != own
                    && !removed.contains(&member.key)
                    && unvouched(log, &self.holdings, &member.key)
            })
            .collect();
        let users = self.owners(&undone);
        let (readd, undone): (Vec<Member>, Vec<Member>) = undone.into_iter().partition(|member| {
            users.get(&member.key).is_some_and(|user| {
                let key = (name.0.clone(), name.1.clone(), user.clone());
                self.rows.contains_key(&key) && !self.deleted.contains_key(&key)
            })
        });
        let dropped: BTreeSet<Digest> = undone.iter().map(|member| member.key).collect();
        // docs/spec/sync/keys.yaml, Anchored: a member a since-removed device removed, whose
        // membership row this device holds, is added again, as one a since-removed device added
        // is kept; one whose row it holds none of stays removed.
        let unremoved: Vec<Member> = log
            .removers()
            .filter(|(member, device, by)| {
                **member != own
                    && !removed.contains(*member)
                    && self
                        .holdings
                        .accounts
                        .get(*by)
                        .is_some_and(|account| !account.device(device))
                    && self.holdings.accounts.contains_key(*member)
                    && self.rings.get(*member).is_none_or(|ring| !ring.split)
            })
            .map(|(member, _, _)| Member {
                kind: Kind::Account,
                key: *member,
            })
            .collect();
        let owners = self.owners(&unremoved);
        let unremoved: Vec<Member> = unremoved
            .into_iter()
            .filter(|member| {
                owners.get(&member.key).is_some_and(|user| {
                    let key = (name.0.clone(), name.1.clone(), user.clone());
                    self.rows.contains_key(&key) && !self.deleted.contains_key(&key)
                })
            })
            .collect();
        let rejoined: BTreeSet<Digest> = unremoved.iter().map(|member| member.key).collect();
        let mut recipients = Vec::with_capacity(audience.ring.named.len());
        for member in audience.ring.named.iter().filter(|member| {
            rejoined.contains(*member)
                || (!removed.contains(member)
                    && !dropped.contains(*member)
                    && log.rooted(named, member).is_ok())
        }) {
            if self.rings.get(member).is_some_and(|ring| ring.split) {
                return Ok(false);
            }
            let (_, public) = self
                .holdings
                .accounts
                .get(member)
                .and_then(Log::key)
                .ok_or(seal::SealError::Malformed("a member account's key"))?;
            recipients.push(Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: *member,
                },
                recipient: *public,
            });
        }
        // docs/spec/sync/keys.yaml, Staged: the recipients filed are those the newest generation
        // wraps at another key, or not at all.
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .filter(|each| log.wrapped(&each.member.key) != Some(&each.recipient))
            .map(|each| KeyringRecipient {
                kind: kind_byte(Kind::Account),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let marks: BTreeSet<Digest> = filed.iter().map(|each| each.member).collect();
        let current: BTreeMap<Digest, [u8; 32]> = recipients
            .iter()
            .map(|each| (each.member.key, each.recipient))
            .collect();
        let older_id = *older.id();
        let kept = audience
            .staging
            .as_ref()
            .filter(|staging| staging.holds(&older_id, &current));
        let fresh = if kept.is_some() {
            None
        } else {
            let key = Key::fresh(entropy)?;
            let holder = key.holder()?;
            let link = seal::link(entropy, &root, &key, older)?;
            Some((key, holder, link))
        };
        let (id, public, link) = match (&fresh, kept) {
            (Some((key, holder, link)), _) => (*key.id(), *holder.public(), link.clone()),
            (None, Some(kept)) => (*kept.key.id(), *kept.holder.public(), kept.link.clone()),
            (None, None) => return Err(seal::SealError::Malformed("a staging")),
        };
        let mut ops: Vec<Op> = removed
            .iter()
            .map(|key| Member {
                kind: if log.sealer(key).is_some() {
                    Kind::Sealer
                } else {
                    Kind::Account
                },
                key: *key,
            })
            .chain(undone)
            .chain(readd.iter().cloned())
            .map(|member| Op::Remove { member })
            .collect();
        let leaving = ops.len();
        // docs/spec/sync/keys.yaml, Invited: a `Key` that removes nobody voids no invite and
        // wraps its generation to each live one's recipient, so an escrow never falls behind.
        let escrowed: Vec<(Digest, [u8; 32])> = if leaving == 0 {
            log.escrows(&self.holdings)
                .map(|(invite, recipient)| (*invite, *recipient))
                .collect()
        } else {
            Vec::new()
        };
        for member in readd.iter().chain(&unremoved) {
            let (_, public) = self
                .holdings
                .accounts
                .get(&member.key)
                .and_then(Log::key)
                .ok_or(seal::SealError::Malformed("a member account's key"))?;
            ops.push(Op::Add {
                member: member.clone(),
                recipient: Some(*public),
                via: Vec::new(),
            });
        }
        ops.push(Op::Key {
            id,
            recipient: public,
            members: seal::committed(&recipients)?,
            prev: Some(link),
        });
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(&mut entries, Some(&anchor), ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a fresh generation"))?
            .digest()?;
        let kept = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.staging.take());
        let mut staging = match (fresh, kept) {
            (Some((key, holder, link)), _) => Box::new(Staging::new(key, holder, link, older_id)),
            (None, Some(kept)) => kept,
            (None, None) => return Err(seal::SealError::Malformed("a staging")),
        };
        let mut wraps = Vec::with_capacity(recipients.len());
        for recipient in &recipients {
            let member = recipient.member.key;
            if staging.filed.contains(&member) {
                continue;
            }
            if let Some((_, row)) = staging.wraps.get(&member) {
                wraps.push((member, row.clone()));
                continue;
            }
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &staging.key)?;
            self.counted.wrapped += 1;
            if member == own {
                staging.own = Some(KeyringWrap {
                    root,
                    key: id,
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            let row = Self::wrap_row(&id, Kind::Account, &member, &recipient.recipient, &wrap);
            let row = if marks.contains(&member) {
                marked(row)
            } else {
                row
            };
            staging
                .wraps
                .insert(member, (recipient.recipient, row.clone()));
            wraps.push((member, row));
        }
        let stored = keyed(&bytes, bytes.len().saturating_sub(1), &filed);
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        // Members the entries add again are named only past a staged `Remove`, so their wraps ride the
        // `Key`'s call, after the `Add`s.
        let rides: BTreeSet<Digest> = rejoined
            .iter()
            .copied()
            .chain(readd.iter().map(|member| member.key))
            .collect();
        wraps.sort_by_key(|(member, _)| rides.contains(member));
        let tail = wraps
            .iter()
            .filter(|(member, _)| rides.contains(member))
            .count();
        let escrows = self.escrows(entropy, &root, &escrowed, &staging.key)?;
        let (appended, pages) = self.paged(Some(&root), &id, bytes, leaving, (wraps, tail));
        if !escrows.is_empty()
            && let Some(append) = self.appends.iter_mut().find(|each| each.id == appended)
        {
            append.args.insert("escrows", Value::Array(escrows));
        }
        self.proposals.insert(appended, root);
        for (page, members) in pages {
            self.pages.insert(page, root);
            staging.pages.insert(page, members);
        }
        for each in &owed {
            self.lift(&owing(each));
        }
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                length,
                entries: stored,
                owed,
                rekeyed: None,
                rekeys: true,
                staging: Some(staging),
            });
        }
        self.hold(name);
        Ok(true)
    }

    /// The user each of `members` names, by the account logs held.
    fn owners(&self, members: &[Member]) -> BTreeMap<Digest, String> {
        if members.is_empty() {
            return BTreeMap::new();
        }
        let keys: BTreeSet<Digest> = members.iter().map(|member| member.key).collect();
        self.logs
            .iter()
            .flat_map(|(user, roots)| roots.iter().map(move |root| (*root, user)))
            .filter(|(root, _)| keys.contains(root))
            .map(|(root, user)| (root, user.clone()))
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Generation: each audience this account is a member of whose
    /// newest generation is wrapped to an older generation of the account, or which holds a
    /// `Remove` past it, re-keyed past it, so a device the account removed, or a member the log
    /// removed, opens no value sealed after; derived from the logs and wraps held, so a restart
    /// between the account's `Key` and an audience's re-keys it still.
    fn rekey_stale(&mut self, entropy: &mut Entropy) -> bool {
        if self.stale() {
            return false;
        }
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some((_, public)) = self.holdings.accounts.get(&own).and_then(Log::key) else {
            return false;
        };
        let public = *public;
        let stale: Vec<(String, String)> = self
            .audiences
            .iter()
            .filter(|(_, audience)| {
                let (Some(log), Some(named), Some(wrap)) =
                    (&audience.ring.log, audience.ring.name(), &audience.wrap)
                else {
                    return false;
                };
                audience.ring.settled(log.length())
                    && log.rooted(named, &own).is_ok()
                    && log.key().is_some_and(|(id, _)| *id == wrap.key)
                    && (log.removing() || log.recipient(&wrap.key, &own) != Some(&public))
                    && audience
                        .opened
                        .last_key_value()
                        .is_some_and(|(at, _)| ordinal(log, &wrap.key) == Some(*at))
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut moved = false;
        for name in stale {
            moved |= self.rekey(entropy, &name, &[], Vec::new()).unwrap_or(false);
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Added: the `Remove`, and a fresh generation past it, of each
    /// account of a user whose membership row this device holds deleted that the log added since
    /// the delete was delivered, so a delete never forgets an `Add` ordered after it.
    fn unadd(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let mut removals: BTreeMap<(String, String), Vec<Digest>> = BTreeMap::new();
        for key in &self.unadded {
            let name = (key.0.clone(), key.1.clone());
            let (Some(audience), Some(accounts)) = (
                self.audiences.get(&name),
                self.deleted
                    .get(key)
                    .and_then(|deleted| deleted.accounts.as_ref()),
            ) else {
                continue;
            };
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            if !audience.ring.settled(log.length())
                || log.rooted(named, &own).is_err()
                || audience.opened.is_empty()
            {
                continue;
            }
            removals.entry(name).or_default().extend(
                accounts
                    .iter()
                    .filter(|root| **root != own && log.rooted(named, root).is_ok()),
            );
        }
        let mut moved = false;
        for (name, removed) in removals {
            if !removed.is_empty() {
                moved |= self
                    .rekey(entropy, &name, &removed, Vec::new())
                    .unwrap_or(false);
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Generation and Linked: the `Remove` of this account's device
    /// `device`, the `Remove` of the link it knew, a fresh generation of the account linked to the
    /// one it replaces and wrapped to every remaining member, and the next link sealed under it,
    /// in one append; each audience the account reads is re-keyed once the deployment orders it.
    #[expect(
        clippy::too_many_lines,
        reason = "one removal, the account's fresh generation and every remaining member's wrap, as one append carries them"
    )]
    pub(crate) fn revoke(
        &mut self,
        entropy: &mut Entropy,
        device: &[u8; 32],
    ) -> Result<bool, seal::SealError> {
        let own = self.device.key();
        if *device == own || self.stale() {
            return Ok(false);
        }
        let Some(Account {
            root,
            opened: Some((older, _)),
            ..
        }) = &self.account
        else {
            return Ok(false);
        };
        let root = *root;
        let (Some(ring), Some(log)) = (self.rings.get(&root), self.holdings.accounts.get(&root))
        else {
            return Ok(false);
        };
        let Some(gone) = log.members().find(|member| {
            member.key == *device && matches!(member.kind, Kind::Device | Kind::Link)
        }) else {
            return Ok(false);
        };
        if !ring.settled(log.length()) {
            return Ok(false);
        }
        let mut recipients = Vec::new();
        let mut known = None;
        for member in log.members().filter(|member| member.key != *device) {
            if member.kind == Kind::Link {
                known = Some(member);
                continue;
            }
            let recipient = seal::agreement(&member.key)?;
            recipients.push(Recipient { member, recipient });
        }
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let link = seal::link(entropy, &root, &key, older)?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops = vec![Op::Remove { member: gone }];
        ops.extend(known.map(|member| Op::Remove { member }));
        let at = ops.len();
        ops.push(Op::Key {
            id: *key.id(),
            recipient: *holder.public(),
            members: seal::committed(&recipients)?,
            prev: Some(link),
        });
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a removal"))?
            .digest()?;
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for recipient in &recipients {
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &key)?;
            self.counted.wrapped += 1;
            if recipient.member.key == own {
                own_wrap = Some(KeyringWrap {
                    root,
                    key: *key.id(),
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            wraps.push(Self::wrap_row(
                key.id(),
                recipient.member.kind,
                &recipient.member.key,
                &recipient.recipient,
                &wrap,
            ));
        }
        wraps.push(link_wrap);
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(each.member.kind),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let mut filed = Some(filed);
        let stored = bytes
            .iter()
            .enumerate()
            .map(|(index, entry)| KeyringEntry {
                bytes: entry.clone(),
                recipients: if index == at {
                    filed.take().unwrap_or_default()
                } else {
                    Vec::new()
                },
            })
            .collect();
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        if let Some(ring) = self.rings.get_mut(&root) {
            ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                length,
                entries: stored,
                owed: Vec::new(),
                rekeyed: own_wrap.map(|wrap| (key, holder, wrap)),
                rekeys: true,
                staging: None,
            });
        }
        self.owe_anchors(&root);
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Linked: this account's current link code, shown only once it opens
    /// under the generation it is sealed under, reached from the newest through each `Key`'s link,
    /// and derives the member its entry names, and none once that member added its device.
    fn shown(&self) -> Option<Code> {
        let account = self.account.as_ref()?;
        let (newest, _) = account.opened.as_ref()?;
        let log = self.holdings.accounts.get(&account.root)?;
        let coded = log.coded().filter(|coded| !log.spent(&coded.key))?;
        let mut at = log.newest()?;
        if log.generation(at)?.0 != newest.id() {
            return None;
        }
        let mut key = newest.clone();
        while at > coded.generation {
            let older = *log.generation(at - 1)?.0;
            key = seal::unlink(&account.root, &key, log.link(at)?, &older).ok()?;
            at -= 1;
        }
        Code::open(&account.root, &key, &coded.key, &coded.nonce, &coded.sealed).ok()
    }

    /// docs/spec/sync/keys.yaml, Linked: a fresh link code's `Linked` entry, the code sealed under
    /// `key`, and the wrap of `key` to the member it derives; the code itself is never kept, for
    /// the log holds it.
    fn linking(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        key: &Key,
    ) -> Result<(Op, Value), seal::SealError> {
        let code = Code::fresh(entropy);
        let link = code.member(root, Kind::Link)?;
        let (nonce, sealed) = code.seal(entropy, root, key, &link.key())?;
        let recipient = *link.holder().public();
        let wrap = seal::wrap(entropy, root, &recipient, key)?;
        self.counted.wrapped += 1;
        let row = Self::wrap_row(key.id(), Kind::Link, &link.key(), &recipient, &wrap);
        Ok((
            Op::Linked {
                key: link.key(),
                nonce,
                sealed,
            },
            row,
        ))
    }

    /// docs/spec/sync/keys.yaml, Linked: a device holding its account's newest generation and no
    /// link it can show appends the `Remove` of the link held and a `Linked` of a fresh one, the
    /// newest generation wrapped to it, once its log is settled and holds no `Reset` its `Key` has
    /// not followed; a tip it found a link at is not opened again until the log moves.
    fn relink(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        if self.stale() {
            return Ok(false);
        }
        let Some(Account {
            root,
            opened: Some((key, _)),
            ..
        }) = &self.account
        else {
            return Ok(false);
        };
        let (root, key) = (*root, key.clone());
        let (Some(ring), Some(log)) = (self.rings.get(&root), self.holdings.accounts.get(&root))
        else {
            return Ok(false);
        };
        let tip = *log.tip();
        if self.shows == Some(tip) || !ring.settled(log.length()) || log.unkeyed() {
            return Ok(false);
        }
        if self.shown().is_some() {
            self.shows = Some(tip);
            return Ok(false);
        }
        let known = log.members().find(|member| member.kind == Kind::Link);
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops: Vec<Op> = known
            .map(|member| Op::Remove { member })
            .into_iter()
            .collect();
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a link"))?
            .digest()?;
        let wraps = vec![link_wrap];
        let stored = bytes
            .iter()
            .map(|entry| KeyringEntry {
                bytes: entry.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        if let Some(ring) = self.rings.get_mut(&root) {
            ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                length,
                entries: stored,
                owed: Vec::new(),
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Succeeded: a successor of each split audience this account is a
    /// member of and no device of whose answer split it, unless one is named or was refused: a
    /// root of the row, its `Succeeds` of the kept tip, an `Add` of each account member there but
    /// those whose devices signed the entries held apart, and a `Key` wrapped to them.
    fn reroot(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let mut successors = Vec::new();
        for (name, audience) in &self.audiences {
            let Some(log) = audience.ring.log.as_ref() else {
                continue;
            };
            let rooting = self
                .rootings
                .values()
                .any(|rooting| rooting.name.as_ref() == Some(name));
            if !audience.ring.split || audience.next.is_some() || audience.refused || rooting {
                continue;
            }
            let apart: BTreeSet<Digest> = audience
                .ring
                .apart
                .iter()
                .filter_map(|signer| log.signs_for(&self.holdings, signer))
                .collect();
            if apart.contains(&own)
                || log
                    .rooted(
                        &Name::Audience {
                            table: name.0.clone(),
                            row: name.1.clone(),
                        },
                        &own,
                    )
                    .is_err()
            {
                continue;
            }
            let members: Vec<Joining> = log
                .members()
                .filter(|member| {
                    member.kind == Kind::Account
                        && member.key != own
                        && !apart.contains(&member.key)
                })
                .filter_map(|member| {
                    let (_, public) = self.holdings.accounts.get(&member.key)?.key()?;
                    Some((member.key, *public))
                })
                .collect();
            let length = u32::try_from(log.length())
                .map_err(|_| seal::SealError::Malformed("a log past an ordinal"))?;
            let (successions, base) = log.succession();
            let generations = log
                .newest()
                .map_or_default(|newest| newest.saturating_add(1));
            successors.push((
                name.clone(),
                members,
                Op::Succeeds {
                    root: *log.root(),
                    length,
                    tip: *log.tip(),
                    successions: successions.saturating_add(1),
                    generations: base.saturating_add(generations),
                },
            ));
        }
        let moved = !successors.is_empty();
        for (name, members, succeeds) in successors {
            self.root_audience(entropy, &name, own, &members, Vec::new(), Some(succeeds))?;
        }
        Ok(moved)
    }

    /// Roots the audience `name` with this account and `members`, its first key wrapped to each.
    #[expect(
        clippy::too_many_lines,
        reason = "one root, its first members and their wraps, in the calls that carry them"
    )]
    fn root_audience(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        account: Digest,
        members: &[(Digest, [u8; 32])],
        owed: Vec<Owed>,
        succeeds: Option<Op>,
    ) -> Result<(), seal::SealError> {
        let Some((own_public, own)) = self
            .holdings
            .accounts
            .get(&account)
            .and_then(Log::key)
            .map(|(_, public)| (*public, account))
        else {
            return Ok(());
        };
        let mut joined: BTreeMap<Digest, [u8; 32]> = BTreeMap::from([(own, own_public)]);
        for (root, public) in members {
            joined.insert(*root, *public);
        }
        let mut ops = vec![Op::Root {
            name: Name::Audience {
                table: name.0.clone(),
                row: name.1.clone(),
            },
            member: Member {
                kind: Kind::Account,
                key: own,
            },
        }];
        ops.extend(succeeds);
        for root in joined.keys().filter(|root| **root != own) {
            ops.push(Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: None,
                via: Vec::new(),
            });
        }
        let recipients: Vec<Recipient> = joined
            .iter()
            .map(|(root, public)| Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: *public,
            })
            .collect();
        let anchor = self.position(&account)?;
        let mut entries = Vec::new();
        let mut bytes = self.signed(&mut entries, Some(&anchor), ops)?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an audience with no root"))?
            .digest()?;
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        bytes.extend(self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Key {
                id: *key.id(),
                recipient: *holder.public(),
                members: seal::committed(&recipients)?,
                prev: None,
            }],
        )?);
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for recipient in &recipients {
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &key)?;
            self.counted.wrapped += 1;
            if recipient.member.key == own {
                own_wrap = Some(KeyringWrap {
                    root,
                    key: *key.id(),
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            wraps.push((
                recipient.member.key,
                marked(Self::wrap_row(
                    key.id(),
                    Kind::Account,
                    &recipient.member.key,
                    &recipient.recipient,
                    &wrap,
                )),
            ));
        }
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(Kind::Account),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let stored = keyed(&bytes, bytes.len().saturating_sub(1), &filed);
        let wrap = own_wrap.ok_or(seal::SealError::Malformed("a root's own wrap"))?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an audience with no key"))?
            .digest()?;
        // docs/spec/sync/keys.yaml, Paged: a root naming more members than one call holds files its
        // entries `STAGED` a call, the root's first, then stages its first generation on the
        // keyring they make; nothing seals under it before its `Key`, the last call's.
        let whole = bytes.len() <= STAGED && wraps.len() <= STAGED;
        let last = if whole {
            std::mem::take(&mut bytes)
        } else {
            bytes.pop().into_iter().collect()
        };
        let paged = (!whole).then_some(&root);
        for (at, page) in bytes.chunks(STAGED).enumerate() {
            let mut call = Object::with_capacity(4);
            if at > 0 {
                call.insert("root", text(&Hex::encode(&root)));
            }
            call.insert(
                "entries",
                Value::Array(page.iter().cloned().map(Value::Bytes).collect()),
            );
            call.insert("wraps", Value::Array(Vec::new()));
            call.insert("senders", Value::Array(Vec::new()));
            self.sent(call);
        }
        let (appended, _) = self.paged(paged, key.id(), last, 0, (wraps, 0));
        self.rootings.insert(
            appended,
            Rooting {
                name: Some(name.clone()),
                root,
                tip,
                entries: stored,
                opened: (key, holder),
                wrap,
                owed,
            },
        );
        Ok(())
    }

    /// The reads this device holds: its own account roots, each audience's root, entries, its
    /// wrap and the sender records a value waits on, each member account's log through the
    /// audience naming it, and each user's directory row a membership waits on.
    pub(crate) fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        let mut reads = BTreeMap::new();
        reads.insert("find".to_owned(), read(FIND, Object::new()));
        if self.unkeyed().is_some() || self.stale() {
            let device = Hex::encode(&self.device.key());
            let roots = match &self.account {
                Some(account) => vec![account.root],
                None => self.found.clone().unwrap_or_default(),
            };
            for root in roots {
                let hex = Hex::encode(&root);
                let held = self.rings.get(&root).map_or_default(Ring::from);
                reads.insert(
                    format!("entries:{hex}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&hex)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
                reads.insert(
                    format!("wrap:{hex}"),
                    read(
                        WRAP,
                        args(&[("root", text(&hex)), ("member", text(&device))]),
                    ),
                );
            }
        }
        if let Some(account) = &self.account {
            let root = Hex::encode(&account.root);
            let held = self.rings.get(&account.root).map_or_default(Ring::from);
            reads.insert(
                format!("entries:{root}"),
                read(
                    ENTRIES,
                    args(&[
                        ("root", text(&root)),
                        ("from", float(held)),
                        ("count", float(PAGE.unsigned_abs())),
                    ]),
                ),
            );
        }
        for ((table, row), audience) in &self.audiences {
            if audience.root().is_none() {
                let mut name = Object::with_capacity(2);
                name.insert("table", text(table));
                name.insert("row", text(row));
                reads.insert(
                    format!("find:{table}:{row}"),
                    read(FIND, args(&[("name", Value::Object(name))])),
                );
                continue;
            }
            self.read_audience(audience, true, &mut reads);
            if let Some(next) = &audience.next {
                self.read_audience(next, true, &mut reads);
            }
            let mut prior = audience.prior.as_deref();
            while let Some(each) = prior {
                self.read_audience(each, false, &mut reads);
                prior = each.prior.as_deref();
            }
        }
        for (user, roots) in &self.users {
            let mut name = Object::with_capacity(1);
            name.insert("user", text(user));
            reads.insert(
                format!("user:{user}"),
                read(FIND, args(&[("user", text(user))])),
            );
            for root in roots.iter().flatten() {
                if self.pins.get(user).is_some_and(|pin| pin != root) {
                    continue;
                }
                let account = Hex::encode(root);
                let held = self.rings.get(root).map_or_default(Ring::from);
                reads.insert(
                    format!("entries:{account}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&account)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
        self.act_reads(&mut reads);
        self.invite_reads(&mut reads);
        reads
    }

    /// An audience log's entries, this account's wrap of it and its members' account logs.
    fn read_log(
        &self,
        audience: &Audience,
        hex: &str,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        // docs/spec/sync/keys.yaml, Invited: a joiner no member yet reads the audience's log, and
        // each member's account log through it, by its invite's token.
        let token = fixed::<32>(hex).and_then(|root| self.joining(&root));
        let named = |mut args: Object| {
            if let Some(token) = token {
                args.insert("token", text(token));
            }
            args
        };
        reads.insert(
            format!("entries:{hex}"),
            read(
                ENTRIES,
                named(args(&[
                    ("root", text(hex)),
                    ("from", float(audience.ring.from())),
                    ("count", float(PAGE.unsigned_abs())),
                ])),
            ),
        );
        if let Some(account) = &self.account {
            reads.insert(
                format!("wrap:{hex}"),
                read(
                    WRAP,
                    args(&[
                        ("root", text(hex)),
                        ("member", text(&Hex::encode(&account.root))),
                    ]),
                ),
            );
        }
        // docs/spec/sync/keys.yaml, Staged: each `Key` held without its recipients reads them from
        // the last member read, so a page filed is read once.
        for (id, (_, rows)) in &audience.ring.reading {
            let key = Hex::encode(id);
            let after = rows.last().map(|row| Hex::encode(&row.member));
            reads.insert(
                format!("recipients:{hex}:{key}"),
                read(
                    RECIPIENTS,
                    named(args(&[
                        ("root", text(hex)),
                        ("key", text(&key)),
                        ("after", Value::String(after.unwrap_or_default())),
                        ("count", float(PAGE.unsigned_abs())),
                    ])),
                ),
            );
        }
        for member in &audience.ring.named {
            let held = self.rings.get(member).map_or_default(Ring::from);
            let account = Hex::encode(member);
            reads.insert(
                format!("entries:{account}"),
                read(
                    ENTRIES,
                    named(args(&[
                        ("root", text(&account)),
                        ("from", float(held)),
                        ("count", float(PAGE.unsigned_abs())),
                        ("via", text(hex)),
                    ])),
                ),
            );
        }
    }

    /// The reads of one audience log `audience`: with `whole`, its entries, this account's wrap and
    /// its members' account logs; always the sender records a value waits on.
    fn read_audience(
        &self,
        audience: &Audience,
        whole: bool,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        let Some(root) = audience.root() else {
            return;
        };
        let hex = Hex::encode(&root);
        if whole {
            self.read_log(audience, &hex, reads);
        }
        // docs/spec/sync/keys.yaml, Sender: a handle's read pages the records its handle
        // prefixes, in id order from the prefix, past each whole page of them, so a record filed
        // after the last one held under a lower id is read all the same.
        for (at, handles) in &audience.missing {
            let Some((id, _)) = audience
                .ring
                .log
                .as_ref()
                .and_then(|log| log.generation(*at))
            else {
                continue;
            };
            let id = Hex::encode(id);
            for handle in handles {
                let prefix = Hex::encode(handle);
                let after = audience
                    .paged
                    .get(&(*at, *handle))
                    .map_or_else(|| prefix.clone(), |last| Hex::encode(last));
                reads.insert(
                    format!("senders:{hex}:{id}:{prefix}"),
                    read(
                        SENDERS,
                        args(&[
                            ("root", text(&hex)),
                            ("key", text(&id)),
                            ("after", Value::String(after)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
    }

    pub(crate) fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        std::mem::take(&mut self.appends)
    }

    /// Takes the deployment's answers: each verified before the store keeps it.
    pub(crate) fn answered(
        &mut self,
        store: &EmbeddedStore,
        answers: Vec<remote::KeyringAnswer>,
    ) -> Result<bool, StorageError> {
        let moved = self.took(answers);
        self.keep(store)?;
        Ok(moved)
    }

    /// Takes the deployment's answers, each verified before it moves a log.
    fn took(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut moved = false;
        let mut answering = false;
        for answer in answers {
            answering |= matches!(
                &answer,
                remote::KeyringAnswer::Read { result: Ok(_), .. }
                    | remote::KeyringAnswer::Appended { result: Ok(_), .. }
            );
            match answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => moved |= self.read_answered(&key, &value),
                remote::KeyringAnswer::Appended { id, result } => {
                    moved |= self.append_answered(id, result.as_ref());
                }
                remote::KeyringAnswer::Read {
                    key,
                    result: Err(refusal),
                } => moved |= self.read_refused(&key, &refusal),
            }
        }
        // docs/spec/sync/keys.yaml, Ordered: a sender record an append errored on is sent again
        // with the next answer the deployment gives, never in a loop of its own.
        if answering {
            for unsent in std::mem::take(&mut self.resending) {
                let bytes = self.held_record(&unsent);
                match bytes {
                    Some(bytes) => self.send(&unsent, bytes),
                    None => self.unkept.sent.push(unsent),
                }
            }
        }
        if moved {
            let touched: Vec<Digest> = self.touched.iter().copied().collect();
            let keyed: Vec<(Digest, Option<[u8; KEY_ID]>)> = touched
                .iter()
                .map(|root| {
                    let key = self.holdings.accounts.get(root).and_then(Log::key);
                    (*root, key.map(|(id, _)| *id))
                })
                .collect();
            self.verify_accounts();
            for (root, before) in keyed {
                let after = self.holdings.accounts.get(&root).and_then(Log::key);
                if before.is_some() && after.map(|(id, _)| *id) != before {
                    self.rotated(&root);
                }
            }
            self.settle();
            let mut audiences: BTreeSet<(String, String)> = BTreeSet::new();
            for root in touched {
                audiences.extend(self.waiting.remove(&root).into_iter().flatten());
                audiences.extend(self.roots.get(&root).cloned());
            }
            self.pin();
            if self
                .account
                .as_ref()
                .is_none_or(|account| account.opened.is_none())
                || self.stale()
            {
                let wraps = std::mem::take(&mut self.account_wraps);
                self.adopt(&wraps);
                self.account_wraps = wraps;
                if self.unkeyed().is_none() {
                    audiences.extend(self.audiences.keys().cloned());
                }
            }
            for name in audiences {
                self.verify_audience(&name);
                self.open_audience(&name);
            }
            self.settle();
            self.anchor();
            self.restate();
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Ordered: each log's ordered entries of this device's, once the
    /// log verifies them: the memberships they carry paid and the generation they open taken at its
    /// verified ordinal; dropped and owed again once the log refuses them or splits.
    fn settle(&mut self) {
        let mut settled = Vec::new();
        for (name, audience) in &mut self.audiences {
            let verified = audience.ring.log.as_ref().map_or_default(Log::length);
            let Some(ordered) = audience.ring.ordered.as_ref() else {
                continue;
            };
            if verified >= ordered.length
                || audience.ring.split
                || audience.ring.length() < ordered.length
            {
                let ordered = audience.ring.ordered.take();
                settled
                    .extend(ordered.map(|ordered| (Some(name.clone()), None, ordered, verified)));
            }
        }
        for (root, ring) in &mut self.rings {
            let verified = self.holdings.accounts.get(root).map_or_default(Log::length);
            let Some(ordered) = ring.ordered.as_ref() else {
                continue;
            };
            if verified >= ordered.length || ring.split || ring.length() < ordered.length {
                let ordered = ring.ordered.take();
                settled.extend(ordered.map(|ordered| (None, Some(*root), ordered, verified)));
            }
        }
        for (name, account, ordered, verified) in settled {
            if verified < ordered.length {
                self.reowe(ordered.owed);
                continue;
            }
            for each in ordered.owed {
                if each.removed {
                    self.readd(&each, ordered.length);
                }
                self.pay(each);
            }
            let Some((key, holder, wrap)) = ordered.rekeyed else {
                continue;
            };
            if let Some(audience) = name.and_then(|name| self.audiences.get_mut(&name)) {
                let at = audience
                    .ring
                    .log
                    .as_ref()
                    .and_then(|log| ordinal(log, key.id()));
                if let Some(at) = at {
                    audience.opened.insert(at, (key, holder));
                    audience.wrap = Some(wrap.clone());
                    self.unkept.wraps.push(wrap);
                }
            } else if let Some(root) = account {
                let own = self.account.get_or_insert(Account {
                    root,
                    opened: None,
                    older: BTreeMap::new(),
                });
                if own.root == root {
                    self.counted.adopted += 1;
                    let public = *holder.public();
                    if let Some(before) = own.opened.replace((key, holder))
                        && *before.1.public() != public
                    {
                        own.older.insert(*before.1.public(), before);
                    }
                    self.unkept.wraps.push(wrap);
                }
            }
        }
    }

    /// The bytes of this device's own sender record `unsent` the keys hold.
    fn held_record(&mut self, unsent: &KeyringUnsent) -> Option<Vec<u8>> {
        let audience = self.audience(&unsent.root)?;
        let log = audience.ring.log.as_ref()?;
        let at = ordinal(log, &unsent.key)?;
        audience
            .records
            .get(&at)?
            .get(&fixed::<KEY_ID>(&unsent.sender)?)
            .cloned()
    }

    /// docs/spec/sync/keys.yaml, Held: a read the deployment refused ends the wait on it, so what
    /// it held back refuses rather than loading: an audience's `EMBEDDED_PENDING`, this device's
    /// own account's with that refusal (docs/spec/sync/keys.yaml, Unlocked).
    fn read_refused(&mut self, key: &str, refusal: &remote::KeyringRefusal) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                self.blind = Some(refused(refusal));
                self.found.get_or_insert_with(Vec::new);
                true
            }
            "find" => {
                let Some((table, row)) = rest.split_once(':') else {
                    return false;
                };
                let Some(audience) = self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                else {
                    return false;
                };
                audience.failed = true;
                true
            }
            "entries" | "wrap" | "senders" | "recipients" => {
                let Some(root) = fixed::<32>(rest.split(':').next().unwrap_or("")) else {
                    return false;
                };
                if self
                    .account
                    .as_ref()
                    .is_some_and(|account| account.root == root)
                    || self
                        .found
                        .as_ref()
                        .is_some_and(|found| found.contains(&root))
                {
                    self.account_wrapped = true;
                    self.blind = Some(refused(refusal));
                    return true;
                }
                // docs/spec/sync/keys.yaml, Appended: a read refused for this account's `Remove`
                // carries the log through it, verified as an answer is, so the room it seated
                // leaves (docs/spec/sync/peers.yaml, Room).
                let removed = kind == "entries"
                    && refusal
                        .removed
                        .as_ref()
                        .is_some_and(|removed| self.entries_answered(root, removed));
                let Some(audience) = self.audience(&root) else {
                    return removed;
                };
                audience.failed = true;
                audience.wrapped = true;
                true
            }
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, &Value::Null))
            }
            "escrow" => self.unescrowed(rest, refusal),
            _ => false,
        }
    }

    fn read_answered(&mut self, key: &str, value: &Value) -> bool {
        let recovered = self.recovered(key);
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let own = match kind {
            "find" => rest.is_empty(),
            "entries" | "wrap" => fixed::<32>(rest).is_some_and(|root| {
                self.account
                    .as_ref()
                    .is_some_and(|account| account.root == root)
                    || self
                        .found
                        .as_ref()
                        .is_some_and(|found| found.contains(&root))
            }),
            _ => false,
        };
        // docs/spec/sync/keys.yaml, Held: an answer of this device's own account ends a refused
        // read of it.
        let seen = own && self.blind.take().is_some();
        self.read_taken(key, value) || recovered || seen
    }

    /// Whether `key` read a keyring a refused read had failed: its answer is the event that ends
    /// the refusal, so what waited on it is delivered again.
    fn recovered(&mut self, key: &str) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let audience = match kind {
            "find" => rest.split_once(':').and_then(|(table, row)| {
                self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
            }),
            "entries" | "wrap" | "senders" | "recipients" => {
                let Some(root) = fixed::<32>(rest.split(':').next().unwrap_or("")) else {
                    return false;
                };
                self.audience(&root)
            }
            _ => None,
        };
        audience.is_some_and(|audience| std::mem::take(&mut audience.failed))
    }

    fn read_taken(&mut self, key: &str, value: &Value) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                let roots = roots_of(value);
                let moved = self.found.as_ref() != Some(&roots);
                if moved {
                    self.unrooted = None;
                }
                self.found = Some(roots);
                moved
            }
            "find" => {
                let Some((table, row)) = rest.split_once(':') else {
                    return false;
                };
                let Some(audience) = self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                else {
                    return false;
                };
                let found = roots_of(value)
                    .first()
                    .copied()
                    .map_or(Found::Unrooted, Found::Rooted);
                let moved = audience.found != found;
                audience.refused &= !moved;
                audience.found = found;
                if let Found::Rooted(root) = found {
                    self.roots.insert(root, (table.to_owned(), row.to_owned()));
                }
                moved
            }
            "user" => {
                let roots = roots_of(value);
                let entry = self.users.entry(rest.to_owned()).or_insert(None);
                let moved = entry.as_ref() != Some(&roots);
                *entry = Some(roots);
                if moved {
                    self.named.insert(rest.to_owned());
                }
                moved
            }
            "entries" => fixed::<32>(rest).is_some_and(|root| self.entries_answered(root, value)),
            "escrow" => self.escrowed(rest, value),
            "recipients" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                ) {
                    (Some(root), Some(id)) => self.recipients_answered(root, &id, value),
                    _ => false,
                }
            }
            "wrap" => fixed::<32>(rest).is_some_and(|root| self.wrap_answered(root, value)),
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, value))
            }
            "senders" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                    parts.next().and_then(fixed::<HANDLE>),
                ) {
                    (Some(root), Some(id), Some(handle)) => {
                        self.senders_answered(root, id, handle, value)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered: an append's answer, which joins this device's entries to
    /// the log only when it names them the head past the tip they were signed on; otherwise they
    /// are dropped, the log read to the length answered, and what they settled owed again.
    #[expect(
        clippy::too_many_lines,
        reason = "one answer, a staged page's or a proposal's, ordered or not, as the deployment returns it"
    )]
    fn append_answered(
        &mut self,
        id: u64,
        result: Result<&Value, &remote::KeyringRefusal>,
    ) -> bool {
        let answered = result.ok().and_then(|value| {
            Some((
                fixed::<32>(value.get("head")?.as_str()?)?,
                number(value.get("length"))?,
            ))
        });
        if let Some(moved) = self.filed(id, result) {
            return moved;
        }
        if let Some(sent) = self.unsent.remove(&id) {
            if result.is_ok() {
                self.unkept.sent.push(sent);
            } else {
                self.resending.push(sent);
            }
            if self.unsent.is_empty() && self.resending.is_empty() {
                self.sealing = None;
                self.unbound = false;
            }
        }
        if let Some(rooting) = self.rootings.remove(&id) {
            let length = u64::try_from(rooting.entries.len()).unwrap_or(u64::MAX);
            if answered == Some((rooting.tip, length)) {
                if let Err(error) = self.rooted(rooting) {
                    self.unrootable = Some(unrootable(&error));
                }
                return true;
            }
            match &rooting.name {
                None => {
                    self.unrooted = Some(result.map_or_else(refused, |_| unordered()));
                }
                Some(name) => {
                    if let Some(audience) = self.audiences.get_mut(name) {
                        audience.refused = true;
                    }
                    self.reowe(rooting.owed);
                }
            }
            return true;
        }
        if let Some(root) = self.pages.remove(&id) {
            self.staged(&root, id, result.is_ok());
            return false;
        }
        if let Err(refusal) = result {
            self.invite_refused(id, refusal);
        }
        let Some(root) = self.proposals.remove(&id) else {
            return false;
        };
        if self.roots.contains_key(&root) {
            self.answered_proposal(root);
        }
        let ring = match self.roots.get(&root) {
            Some(name) => match self
                .audiences
                .get_mut(name)
                .and_then(|audience| audience.chained(&root))
            {
                Some(audience) => &mut audience.ring,
                None => return false,
            },
            None => match self.rings.get_mut(&root) {
                Some(ring) => ring,
                None => return false,
            },
        };
        let Some(proposed) = ring.proposed.take_if(|proposed| proposed.id == id) else {
            return false;
        };
        let Proposed {
            prev,
            tip: signed,
            length,
            entries,
            owed,
            rekeyed,
            rekeys,
            staging,
            ..
        } = proposed;
        let tip = ring.tip();
        let ordered = tip == Some(signed)
            || (tip == Some(prev) && answered.is_some_and(|(head, _)| head == signed));
        if !ordered {
            let length = answered.map_or_else(|| ring.length() + 1, |(_, length)| length);
            ring.behind = ring.behind.max(length);
            self.reowe(owed);
            // docs/spec/sync/keys.yaml, Staged: the refused `Key`'s staging is signed again on the
            // tip its answer names; a staging any page of which went unfiled starts afresh.
            if let Some(staging) = staging.filter(|staging| staging.pages.is_empty())
                && let Some(audience) = self.audience(&root)
            {
                audience.staging = Some(staging);
            }
            return false;
        }
        let rekeyed = rekeyed.or_else(|| staging.and_then(|staging| staging.opened()));
        if tip == Some(prev) {
            for entry in &entries {
                if ring.push(entry.clone()).is_err() {
                    self.reowe(owed);
                    return false;
                }
            }
        }
        ring.ordered = Some(Ordered {
            length: if tip == Some(signed) {
                length
            } else {
                ring.length()
            },
            owed,
            rekeyed,
            rekeys,
        });
        self.touched.insert(root);
        true
    }

    /// docs/spec/sync/keys.yaml, Staged: the deployment answered the staging page `id` of the
    /// audience `root`: filed, what it carried is staged; refused, the staging ends at its `Key`.
    fn staged(&mut self, root: &Digest, id: u64, filed: bool) {
        let Some(staging) = self
            .audience(root)
            .and_then(|audience| audience.ring.proposed.as_mut())
            .and_then(|proposed| proposed.staging.as_mut())
        else {
            return;
        };
        let Some(wrapped) = staging.pages.remove(&id) else {
            return;
        };
        if filed {
            staging.filed.extend(wrapped);
        } else {
            staging.pages.insert(id, Vec::new());
        }
    }

    fn entries_answered(&mut self, root: Digest, value: &Value) -> bool {
        let Some(Value::Array(entries)) = value.get("entries") else {
            return false;
        };
        self.touched.insert(root);
        let successor = value
            .get("successor")
            .and_then(Value::as_str)
            .and_then(fixed::<32>);
        let named = successor.is_some_and(|successor| self.successor(&root, successor));
        let ring = match self.roots.get(&root) {
            Some(name) => match self
                .audiences
                .get_mut(name)
                .and_then(|audience| audience.chained(&root))
            {
                Some(audience) => &mut audience.ring,
                None => return named,
            },
            None => self.rings.entry(root).or_default(),
        };
        let rooted = !ring.entries.is_empty();
        let mut kept = 0_usize;
        let mut branch = None;
        for entry in entries {
            let Some(at) = number(entry.get("at")) else {
                continue;
            };
            let Some(bytes) = entry.get("bytes").and_then(bytes_of) else {
                break;
            };
            if at < ring.length() {
                let held = usize::try_from(at).ok().and_then(|at| ring.stored.get(at));
                if held.is_some_and(|held| held.bytes != bytes) {
                    diverged(ring, &mut branch, at, bytes);
                    if !ring.split {
                        ring.split = true;
                        kept += 1;
                    }
                }
                continue;
            }
            if ring.split {
                diverged(ring, &mut branch, at, bytes);
                continue;
            }
            if at != ring.length() {
                continue;
            }
            // This device's own entry carries the recipients it filed, whether its append is
            // answered before this read or after; another's are read apart.
            let own = ring
                .proposed
                .iter()
                .flat_map(|proposed| &proposed.entries)
                .chain(
                    self.rootings
                        .values()
                        .filter(|rooting| rooting.root == root)
                        .flat_map(|rooting| &rooting.entries),
                )
                .find(|own| own.bytes == bytes)
                .cloned();
            let whole = own.is_some();
            let held = own.unwrap_or_else(|| KeyringEntry {
                bytes: bytes.to_vec(),
                recipients: Vec::new(),
            });
            if ring.pushed(held, whole).is_err() {
                break;
            }
            kept += 1;
        }
        if ring.root() != Some(root) {
            // docs/spec/sync/keys.yaml, Rooted: an answer of another log under this root's read.
            if !rooted {
                ring.clear();
            }
            return named;
        }
        // docs/spec/sync/keys.yaml, Ordered: a read's length bounds what an append's answer
        // claimed, so neither an error nor an inflated length stops signing on the log for good.
        let read = number(value.get("length"));
        let stalled = ring.behind > ring.length();
        if let Some(read) = read {
            ring.behind = ring.behind.min(read.max(ring.length()));
        }
        let moved = named || kept > 0 || (stalled && ring.behind <= ring.length());
        let named = ring.name().cloned();
        let Some(Name::Account { user }) = named else {
            return moved;
        };
        self.logs.entry(user).or_default().insert(root);
        // docs/spec/sync/keys.yaml, Anchored: an audience waiting on this log looks again once a
        // read names its length, so an entry it lacks is refused rather than waited on forever.
        if let Some(read) = read {
            self.holdings.answered.insert(root, read);
        }
        moved || (read.is_some() && self.waiting.contains_key(&root))
    }

    /// docs/spec/sync/keys.yaml, Staged: a page of the recipients of the audience `root`'s `Key`
    /// `id`; its last touches the log, whose verification waited on them.
    fn recipients_answered(&mut self, root: Digest, id: &[u8; KEY_ID], value: &Value) -> bool {
        let (Some(Value::Array(rows)), Some(done)) = (
            value.get("recipients"),
            value.get("done").and_then(Value::as_bool),
        ) else {
            return false;
        };
        let page = rows
            .iter()
            .filter_map(|each| {
                Some(KeyringRecipient {
                    kind: kind_byte(kind_named(each.get("kind")?.as_str()?)?),
                    member: fixed::<32>(each.get("member")?.as_str()?)?,
                    recipient: each.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                })
            })
            .collect();
        let Some(name) = self.roots.get(&root) else {
            return false;
        };
        let Some(audience) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.chained(&root))
        else {
            return false;
        };
        let moved = audience.ring.recipients(id, page, done);
        if moved && done {
            self.touched.insert(root);
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the successor the deployment names of the audience
    /// log `root`, read from now on beside it.
    fn successor(&mut self, root: &Digest, successor: Digest) -> bool {
        let Some(name) = self.roots.get(root).cloned() else {
            return false;
        };
        let Some(audience) = self.audiences.get_mut(&name) else {
            return false;
        };
        if audience.root() != Some(*root)
            || successor == *root
            || audience
                .next
                .as_ref()
                .is_some_and(|next| next.root() == Some(successor))
        {
            return false;
        }
        let mut next = Audience::new();
        next.found = Found::Rooted(successor);
        audience.next = Some(Box::new(next));
        self.roots.insert(successor, name);
        true
    }

    fn wrap_answered(&mut self, root: Digest, value: &Value) -> bool {
        let device = self.device.key();
        let own = match &self.account {
            Some(account) => account.root == root,
            None => self
                .found
                .as_ref()
                .is_some_and(|found| found.contains(&root)),
        };
        if own {
            self.account_wrapped = true;
            let wrap = (|| {
                Some(KeyringWrap {
                    root,
                    key: fixed::<KEY_ID>(value.get("key")?.as_str()?)?,
                    member: device,
                    recipient: value.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                    bytes: value.get("bytes").and_then(bytes_of)?.to_vec(),
                })
            })();
            if let Some(wrap) = wrap {
                self.unkept.wraps.push(wrap.clone());
                self.account_wraps.entry(root).or_default().push(wrap);
            }
            return true;
        }
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        self.touched.insert(root);
        let Some(audience) = self.audience(&root) else {
            return false;
        };
        let wrap = (|| {
            Some(KeyringWrap {
                root,
                key: fixed::<KEY_ID>(value.get("key")?.as_str()?)?,
                member: account,
                recipient: value.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                bytes: value.get("bytes").and_then(bytes_of)?.to_vec(),
            })
        })();
        audience.wrapped = true;
        let moved = wrap.is_some() && audience.wrap != wrap;
        if moved {
            audience.wrap.clone_from(&wrap);
            self.unkept.wraps.extend(wrap);
        }
        moved
    }

    fn senders_answered(
        &mut self,
        root: Digest,
        id: [u8; KEY_ID],
        handle: [u8; HANDLE],
        value: &Value,
    ) -> bool {
        let Value::Array(records) = value else {
            return false;
        };
        let device = self.device.key();
        self.touched.insert(root);
        let Some(name) = self.roots.get(&root) else {
            return false;
        };
        let Some(audience) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.chained(&root))
        else {
            return false;
        };
        let mut walked = 0;
        let at = audience
            .ring
            .log
            .as_ref()
            .and_then(|log| walk(log, &id, &mut walked));
        self.counted.walked += walked;
        let Some(at) = at else {
            return false;
        };
        let mut moved = false;
        let mut last = None;
        for record in records {
            let sender = record
                .get("sender")
                .and_then(Value::as_str)
                .and_then(fixed::<KEY_ID>);
            let bytes = record.get("bytes").and_then(bytes_of);
            let (Some(sender), Some(bytes)) = (sender, bytes) else {
                continue;
            };
            last = Some(sender);
            let held = audience.records.entry(at).or_default();
            if held.contains_key(&sender) {
                continue;
            }
            held.insert(sender, bytes.to_vec());
            let prefix: [u8; HANDLE] = sender[..HANDLE].try_into().unwrap_or_default();
            if sender_of(bytes).is_some_and(|record| record.signer == device) {
                self.handles.entry(prefix).or_default().insert(name.clone());
            }
            audience.exhausted.remove(&(at, prefix));
            self.unkept.senders.push(KeyringSender {
                root,
                key: id,
                sender: Hex::encode(&sender),
                bytes: bytes.to_vec(),
            });
            moved = true;
        }
        let waiting = audience
            .missing
            .get(&at)
            .is_some_and(|waiting| waiting.contains(&handle));
        let whole = last.filter(|_| usize::try_from(PAGE).is_ok_and(|page| records.len() >= page));
        let paged = match whole {
            Some(last) if waiting => audience.paged.insert((at, handle), last) != Some(last),
            Some(_) => audience.paged.remove(&(at, handle)).is_some(),
            None => false,
        };
        if !waiting || whole.is_some() {
            return moved || paged;
        }
        audience.exhausted.insert((at, handle)) || moved || paged
    }

    /// Keeps what was verified or signed since the last keep, in one commit.
    pub(crate) fn keep(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.unkept.logs.is_empty()
            && self.unkept.wraps.is_empty()
            && self.unkept.senders.is_empty()
            && self.unkept.owed.is_empty()
            && self.unkept.cleared.is_empty()
            && self.unkept.unsent.is_empty()
            && self.unkept.sent.is_empty()
            && self.unkept.pins.is_empty()
            && self.unkept.deleted.is_empty()
            && self.unkept.undeleted.is_empty()
            && self.unkept.joins.is_empty()
            && self.unkept.unjoined.is_empty()
            && self.unkept.minted.is_empty()
            && self.unkept.unminted.is_empty()
            && self.unkept.links.is_empty()
            && self.unkept.anchors.is_empty()
            && self.unkept.anchored.is_empty()
            && self.unkept.device.is_none()
            && self.unkept.confirmed.is_none()
            && self.unkept.heals.is_empty()
            && self.unkept.healed.is_empty()
            && self.unkept.predecessors.is_empty()
            && self.unkept.unpredecessors.is_empty()
        {
            return Ok(());
        }
        let kept = std::mem::take(&mut self.unkept);
        if !kept.logs.is_empty() || !kept.wraps.is_empty() || !kept.senders.is_empty() {
            self.moves += 1;
        }
        store.keyrings().keep(&self.partition, &kept)
    }

    /// The appends this device owes now: its account rooted once the deployment answered it has
    /// none, and each membership whose audience and member it holds.
    pub(crate) fn advance(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
    ) -> Result<bool, StorageError> {
        let mut moved = false;
        let rooting = self.rootings.values().any(|rooting| rooting.name.is_none());
        // docs/spec/sync/keys.yaml, Unlock: a locked device's invite starts its user over, rooting
        // a fresh account beside the one the directory answers.
        let over = !self.unlocked() && self.starting_over();
        if (self.account.is_none() || over)
            && self.halted().is_none()
            && !rooting
            && (over || self.found.as_ref().is_some_and(Vec::is_empty))
        {
            let signed = match self.recovery.take() {
                Some(code) => {
                    self.recovering = None;
                    self.root_account(entropy, &code)
                }
                None => self.account_root().map(|root| {
                    self.recovering = Some(root);
                }),
            };
            if let Err(error) = &signed {
                self.unrootable = Some(unrootable(error));
            }
            moved |= signed.is_ok() && self.recovering.is_none();
            moved |= self.unrootable.is_some();
        }
        self.prune();
        // docs/spec/sync/keys.yaml, Slot: a restore's predecessor is removed before any other
        // append.
        if let Some(appended) = self.unpredecessor(entropy) {
            self.keep(store)?;
            if appended {
                self.restate();
            }
            return Ok(appended);
        }
        // docs/spec/sync/keys.yaml, Leave: a convicted device of this account is removed before
        // any other append.
        if self.unconvict(entropy) {
            self.keep(store)?;
            self.restate();
            return Ok(true);
        }
        moved |= self.heal(entropy);
        moved |= self.add(store, entropy);
        moved |= self.rekey_stale(entropy);
        moved |= self.rekey_behind(entropy);
        moved |= self.unadd(entropy);
        moved |= self.complete(entropy);
        moved |= self.reanchor();
        moved |= self.register(entropy);
        moved |= self.relink(entropy).unwrap_or(false);
        moved |= self.relabel(entropy).unwrap_or(false);
        moved |= self.reroot(entropy).unwrap_or(false);
        self.keep(store)?;
        if moved {
            self.restate();
        }
        Ok(moved)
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

/// `keys.state` as `(unlocked, link, recovery, fingerprint)`.
#[cfg(feature = "counters")]
type Stated = (bool, Option<String>, Option<String>, String);

/// docs/spec/sync/keys.yaml, Held: the keys as `bench-core scale sealer` drives them, with no store and
/// no deployment: loaded from what a store holds, a log extended by the entries an answer adds, a
/// member added, and each value sealed and opened, every one counted.
#[cfg(feature = "counters")]
pub struct Bench {
    keys: Keys,
    entropy: Entropy,
    /// The pushes `owe` stood for so far, each its own, in call order.
    pushed: u64,
}

#[cfg(feature = "counters")]
impl Bench {
    /// The keys `held` holds for `user` on the device whose seed is `seed`, as a reopen loads them.
    ///
    /// # Errors
    /// A seed that is not a device key.
    pub fn load(seed: &[u8; 32], user: &str, held: KeyringsHeld) -> Result<Self, String> {
        let seed = seal::Seed::take(seed.to_vec()).ok_or("a seed of 32 bytes")?;
        let pushed = held
            .owed
            .iter()
            .map(|owed| owed.push)
            .filter(|push| *push < u64::MAX)
            .max()
            .unwrap_or(0);
        let mut keys = Keys::load("bench".to_owned(), user.to_owned(), &seed, held)
            .map_err(|error| error.to_string())?;
        keys.label("Bench");
        Ok(Self {
            keys,
            entropy: Entropy::new(*seed.bytes()),
            pushed,
        })
    }

    /// What the keys counted so far: entries verified, keys unwrapped, values opened, values
    /// sealed and keys wrapped.
    #[must_use]
    pub const fn counted(&self) -> [u64; 5] {
        let counted = self.keys.counted;
        [
            counted.verified,
            counted.unwrapped,
            counted.opened,
            counted.sealed,
            counted.wrapped,
        ]
    }

    /// Seals `plaintext` to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// What this device does not hold.
    pub fn seal(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, false)
    }

    /// Seals `plaintext` as a call while a session runs: what is still to be answered loads, so
    /// the call waits (docs/spec/fields/sealed.yaml, Pending).
    ///
    /// # Errors
    /// `loading` while an answer it waits on is to come, else what this device does not hold.
    pub fn seal_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, true)
    }

    fn sealed(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, String> {
        self.keys
            .seal(
                &mut self.entropy,
                audience,
                place,
                plaintext,
                &|_, row| Some(row.to_owned()),
                asking,
            )
            .map_err(|unsealed| match unsealed {
                Unopened::Loading => "loading".to_owned(),
                Unopened::Pending(what) => what.to_owned(),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered deleted.
    pub fn deleted(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.deleted(audience.0, audience.1, user, member, 0);
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered deleted
    /// while the newest queued push held the commit sequence `queued`.
    pub fn deleted_at(&mut self, audience: (&str, &str), user: &str, member: &str, queued: u64) {
        self.keys
            .deleted(audience.0, audience.1, user, member, queued);
    }

    /// The audience whose sender key this device drew for `envelope`'s generation and handle, as
    /// a sealed file's read looks it up.
    #[must_use]
    pub fn own(&mut self, envelope: &[u8]) -> Option<(String, String)> {
        let (at, handle) = seal::sealed_under(envelope)?;
        self.keys.own(at, handle)
    }

    /// The generations sender records' ordinal lookups visited, the audiences own-sender lookups
    /// visited, and the audiences a member account's fresh generation was looked at in.
    #[must_use]
    pub const fn visited(&self) -> [u64; 3] {
        let counted = self.keys.counted;
        [counted.walked, counted.scanned, counted.restaled]
    }

    /// Opens `envelope`, sealed to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// An envelope this device does not open.
    pub fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, false)
            .map_err(|unopened| match unopened {
                Unopened::Loading => "loading".to_owned(),
                Unopened::Pending(what) => format!("pending {what}"),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// Opens `envelope` as a delivery while a session runs: a key still to be answered loads.
    ///
    /// # Errors
    /// An envelope this device does not open now.
    pub fn open_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, true)
            .map_err(|unopened| match unopened {
                Unopened::Loading => "loading".to_owned(),
                Unopened::Pending(what) => format!("pending {what}"),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// The answer of the audience row `row`'s log past what the keys hold: `entries`, verified
    /// past the tip alone.
    pub fn extend(&mut self, audience: (&str, &str), entries: Vec<KeyringEntry>) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        if let Some(held) = self.keys.audiences.get_mut(&name) {
            for entry in entries {
                if held.ring.push(entry).is_err() {
                    break;
                }
            }
        }
        self.keys.verify_audience(&name);
    }

    /// The keys `store` keeps for the bench's partition, as an open loads them, their sealing
    /// stream the draw `drawn` this open hands them (docs/spec/sync/keys.yaml, Entropy).
    ///
    /// # Errors
    /// A store that could not be read, or a seed that is not a device key.
    pub fn reopen(
        seed: &[u8; 32],
        user: &str,
        store: &EmbeddedStore,
        drawn: [u8; 32],
    ) -> Result<Self, String> {
        let held = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?;
        let mut keys = Self::load(seed, user, held)?;
        keys.entropy = Entropy::new(drawn);
        Ok(keys)
    }

    /// Keeps in `store` what this turn verified or signed, as the end of a turn does.
    ///
    /// # Errors
    /// A store that could not keep it.
    pub fn keep(&mut self, store: &EmbeddedStore) -> Result<(), String> {
        self.keys.keep(store).map_err(|error| error.to_string())
    }

    /// The pending deletes, and account logs scanned for their users, the turns so far looked at.
    #[must_use]
    pub const fn pruned(&self) -> u64 {
        self.keys.counted.pruned
    }

    /// The owed memberships the turns so far looked at.
    #[must_use]
    pub const fn owing(&self) -> u64 {
        self.keys.counted.owing
    }

    /// The membership deletes the keys hold pending.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.keys.deleted.len()
    }

    /// The entries the keys would write to the store at the end of this turn.
    #[must_use]
    pub fn unkept(&self) -> usize {
        self.keys
            .unkept
            .logs
            .iter()
            .map(|(_, entries)| entries.len())
            .sum()
    }

    /// Adds `user`, whose account log the keys hold, to the audience row `row` of `table`: its
    /// `Add` signed and its one wrap.
    ///
    /// # Errors
    /// An audience or member the keys do not hold.
    pub fn add(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
        verified: bool,
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        self.keys.pin();
        let member = self
            .keys
            .member(user, verified)
            .ok_or("a member account held")?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(
                &mut self.entropy,
                &name,
                (member, false),
                (&id, Vec::new()),
                None,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Enrols `user`, whose account log the keys hold, as a sealer of the audience row `row` of
    /// `table`: its `Add` signed, wrapped nothing, and only once this account's log pins it
    /// (docs/spec/sync/keys.yaml, Sealer).
    ///
    /// # Errors
    /// An audience the keys do not hold, or a sealer this account never pinned.
    pub fn enrol(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        self.keys.pin();
        let member = self
            .keys
            .member(user, true)
            .ok_or("a sealer account this account pinned")?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(
                &mut self.entropy,
                &name,
                (member, true),
                (&id, Vec::new()),
                None,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Roots this user's account, as a turn does once `find` answered it has none.
    ///
    /// # Errors
    /// A root the keys could not sign.
    pub fn root(&mut self) -> Result<(), String> {
        self.keys.found = Some(Vec::new());
        let code = Code::fresh(&mut self.entropy);
        self.keys
            .root_account(&mut self.entropy, &code)
            .map_err(|error| error.to_string())
    }

    /// Roots this user's account under the recovery code `code`, as a turn does once its slot
    /// was filled with it.
    ///
    /// # Errors
    /// A root the keys could not sign.
    pub fn root_with(&mut self, code: [u8; seal::CODE]) -> Result<(), String> {
        self.keys.found = Some(Vec::new());
        self.keys
            .root_account(&mut self.entropy, &Code::new(code))
            .map_err(|error| error.to_string())
    }

    /// The answer of `find` for this user: the account roots its directory names.
    pub fn found(&mut self, roots: &[[u8; 32]]) -> bool {
        let value = Value::Array(
            roots
                .iter()
                .map(|root| Value::String(Hex::encode(root)))
                .collect(),
        );
        self.keys.took(vec![remote::KeyringAnswer::Read {
            key: "find".to_owned(),
            result: Ok(value),
        }])
    }

    /// The account root the keys pinned for `user`, if any.
    #[must_use]
    pub fn pinned(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// Whether the keys hold this user's account.
    #[must_use]
    pub const fn account(&self) -> bool {
        self.keys.account.is_some()
    }

    /// `user` owed to the audience row `row` of `table`, as a push after every one before it
    /// inserting its membership row `member` of `members` owes, or with `removed` as one deleting
    /// it.
    pub fn owe(&mut self, audience: (&str, &str), user: &str, member: (&str, &str), removed: bool) {
        let at = self.keys.length(audience.0, Some(audience.1.to_owned()));
        self.pushed = self.pushed.saturating_add(1);
        self.keys.owe(Owed {
            table: audience.0.to_owned(),
            row: audience.1.to_owned(),
            user: user.to_owned(),
            verified: false,
            removed,
            members: member.0.to_owned(),
            member: member.1.to_owned(),
            push: self.pushed,
            at,
            settled: false,
        });
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered live.
    pub fn deliver(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.delivered(audience.0, audience.1, user, member);
    }

    /// Removes `user`, whose account log the keys hold, from the audience row `row` of `table`:
    /// its `Remove`, a fresh generation, and a wrap to each remaining member, as one removal a push
    /// after every one `owe` stood for owes, however many times it is signed again.
    ///
    /// # Errors
    /// A removal the keys could not sign.
    pub fn remove(&mut self, audience: (&str, &str), user: &str) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let owed = Owed {
            table: name.0.clone(),
            row: name.1.clone(),
            user: user.to_owned(),
            verified: false,
            removed: true,
            members: String::new(),
            member: String::new(),
            push: u64::MAX,
            at: 0,
            settled: false,
        };
        self.keys
            .remove(&mut self.entropy, &name, owed, false)
            .map_err(|error| error.to_string())
    }

    /// Removes this account's device `device`: its `Remove` and a fresh account generation wrapped
    /// to every remaining member.
    ///
    /// # Errors
    /// A removal the keys could not sign.
    pub fn revoke(&mut self, device: &[u8; 32]) -> Result<bool, String> {
        self.keys
            .revoke(&mut self.entropy, device)
            .map_err(|error| error.to_string())
    }

    /// Appends the link this account owes, as a turn does (docs/spec/sync/keys.yaml, Linked).
    ///
    /// # Errors
    /// A link the keys could not sign.
    pub fn relink(&mut self) -> Result<bool, String> {
        self.keys
            .relink(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// Appends the `Labeled` a device an `Approved` added owes, as a turn does
    /// (docs/spec/sync/keys.yaml, Labeled, Approved).
    ///
    /// # Errors
    /// A label the keys could not seal.
    pub fn relabel(&mut self) -> Result<bool, String> {
        self.keys
            .relabel(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// The request `keys.state` shows, none while the device is unlocked.
    #[must_use]
    pub fn request(&self) -> Option<String> {
        match self.keys.status(true) {
            Read::Held(status) => status.request,
            Read::Loading | Read::Pending | Read::Refused(_) => None,
        }
    }

    /// The link code this device shows, none while its account's log holds none it opens.
    #[must_use]
    pub fn shown(&self) -> Option<[u8; seal::CODE]> {
        self.keys.shown().map(|code| *code.bytes())
    }

    /// Re-keys each audience wrapped to an older generation of this account, as a turn does.
    ///
    /// # Errors
    /// A generation the keys could not sign.
    pub fn rotate(&mut self) -> Result<bool, String> {
        Ok(self.keys.rekey_stale(&mut self.entropy))
    }

    /// Appends a successor of each split audience, as a turn does (docs/spec/sync/keys.yaml,
    /// Succeeded).
    ///
    /// # Errors
    /// A successor the keys could not sign.
    pub fn reroot(&mut self) -> Result<bool, String> {
        self.keys
            .reroot(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// The root of the log the keys seal to the audience row `row` under, and how many successors
    /// they adopted.
    #[must_use]
    pub fn sealing_root(&self, audience: (&str, &str)) -> (Option<[u8; 32]>, u64) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        (
            self.keys.audiences.get(&name).and_then(Audience::root),
            self.keys.counted.succeeded,
        )
    }

    /// The memberships the keys owe.
    #[must_use]
    pub fn owed(&self) -> usize {
        self.keys.owed.len()
    }

    /// The memberships `store`'s queued pushes owe, as an open rebuilds them: each row of the
    /// membership table `table` whose `field` names a user and whose `audience` field names a row
    /// of the audience table `audiences`.
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        field: &str,
        audience: (&str, &str),
    ) {
        let readers = BTreeMap::from([(
            table.to_owned(),
            super::Readers {
                field: field.to_owned(),
                audience: audience.0.to_owned(),
                table: audience.1.to_owned(),
                verified: false,
            },
        )]);
        super::queued(&readers, store, &mut self.keys);
    }

    /// What the keys owe `store` now, appended as a turn does: each membership whose audience and
    /// member they hold.
    ///
    /// # Errors
    /// A membership the keys could not sign.
    pub fn advance(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        Ok(self.keys.add(store, &mut self.entropy))
    }

    /// One turn's advance over `store` as the core runs it: the account's root once `find`
    /// answered none, each membership owed, each stale audience re-keyed, all kept in `store`; a
    /// root waiting on its recovery code is answered a fresh one, as an empty slot is filled, and
    /// advanced again, as the turn the core owes then is.
    ///
    /// # Errors
    /// A store that could not keep them.
    pub fn turn(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        let moved = self
            .keys
            .advance(store, &mut self.entropy)
            .map_err(|error| error.to_string())?;
        let Some(root) = self.keys.recovering().copied() else {
            return Ok(moved);
        };
        let code = Code::fresh(&mut self.entropy);
        self.keys.recover(&root, &code);
        self.keys
            .advance(store, &mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// What the keys would write to the store at the end of this turn, taken.
    pub fn kept(&mut self) -> KeyringsHeld {
        std::mem::take(&mut self.keys.unkept)
    }

    /// The appends signed since this was last asked, as the driver carries them.
    pub fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        self.keys.appends()
    }

    /// The reads the keys hold now, by the key each answer names.
    #[must_use]
    pub fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        self.keys.reads()
    }

    /// Takes the deployment's answers as a keyring turn does, with no store to keep them in; the
    /// recipients an entries answer names inline on a `Key` answered after it as that `Key`'s
    /// recipients read, whole.
    pub fn answer(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut answered = Vec::with_capacity(answers.len());
        for answer in answers {
            let read = match &answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => key
                    .strip_prefix("entries:")
                    .map(|root| (root.to_owned(), value.clone())),
                _ => None,
            };
            answered.push(answer);
            let Some((root, Some(Value::Array(entries)))) =
                read.map(|(root, value)| (root, value.get("entries").cloned()))
            else {
                continue;
            };
            for entry in &entries {
                let (Some(Value::Array(recipients)), Some(bytes)) = (
                    entry.get("recipients"),
                    entry.get("bytes").and_then(bytes_of),
                ) else {
                    continue;
                };
                let mut input = Reader::new(bytes);
                let Ok(Entry {
                    body:
                        seal::layout::Body {
                            op: Op::Key { id, .. },
                            ..
                        },
                    ..
                }) = Entry::decode(&mut input)
                else {
                    continue;
                };
                let mut page = Object::with_capacity(2);
                page.insert("recipients", Value::Array(recipients.clone()));
                page.insert("done", Value::Boolean(true));
                answered.push(remote::KeyringAnswer::Read {
                    key: format!("recipients:{root}:{}", Hex::encode(&id)),
                    result: Ok(Value::Object(page)),
                });
            }
        }
        self.keys.took(answered)
    }

    /// `keys.unlock` of `text`: whether its act ended, or the code it was refused.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn unlock(&mut self, text: &str) -> Result<bool, String> {
        Self::ended(self.keys.unlock(&mut self.entropy, text, true))
    }

    /// `keys.remove` of the device `device`, in hex: whether its act ended.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn leave(&mut self, device: &str) -> Result<bool, String> {
        Self::ended(self.keys.leave(&mut self.entropy, device, true))
    }

    fn ended(moved: Moved) -> Result<bool, String> {
        match moved {
            Moved::Done | Moved::Token(_) | Moved::Entered(_) => Ok(true),
            Moved::Waits => Ok(false),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
        }
    }

    /// `keys.invite` of the audience row `audience` whose link `url` carries: its token once the
    /// log ordered the `Invite`, none while it waits.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn invite(&mut self, audience: (&str, &str), url: &str) -> Result<Option<String>, String> {
        let name = Some((audience.0.to_owned(), audience.1.to_owned()));
        match self.keys.invite(&mut self.entropy, name, url, true) {
            Moved::Token(token) => Ok(Some(token)),
            Moved::Done | Moved::Entered(_) | Moved::Waits => Ok(None),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
        }
    }

    /// Hands each link a minted invite owes to `host`, the share a host implements.
    pub fn present(&mut self, host: &mut dyn Share) {
        self.keys.present(host);
    }

    /// The newest commit sequence a queued record may hold and still be pushed while a `Remove`
    /// this device owes is unordered, none while it owes none (docs/spec/sync/keys.yaml, Added).
    #[must_use]
    pub fn withheld(&self) -> Option<u64> {
        self.keys.withheld()
    }

    /// docs/spec/sync/peers.yaml, Room: each room the logs seat the device `device` in: the
    /// audience log's lengths the room order is fed from 0, and this device's own deletes.
    #[must_use]
    pub fn rooms(&self, device: &[u8; 32]) -> Vec<(usize, usize)> {
        self.keys
            .seated(device)
            .into_iter()
            .map(|seated| (seated.log.len(), seated.deleted.len()))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Ranked: the era a room frame anchored at the tip of the audience
    /// row `row` of `table`'s newest verified log states, `(successions, removals)`.
    #[must_use]
    pub fn era(&self, (table, row): (&str, &str)) -> Option<(u32, u32)> {
        let held = self
            .keys
            .audiences
            .get(&(table.to_owned(), row.to_owned()))?;
        let (chain, _) = eras(held, held.ring.log.as_ref()?);
        chain.last().map(|(_, era)| (era.successions, era.removals))
    }

    /// A commit queued its push at the sequence `push`, as the core's commit tells the keys.
    pub fn bind(&mut self, push: u64) {
        self.keys.bind(push);
    }

    /// The devices restores found the store's keys held under, while their `Remove`s are owed
    /// (docs/spec/sync/keys.yaml, Slot).
    #[must_use]
    pub fn predecessors(&self) -> Vec<[u8; 32]> {
        self.keys.predecessors()
    }

    /// The newest commit sequence a restore's open found queued, which records past it wait on
    /// the predecessor's `Remove`.
    #[must_use]
    pub fn restored_at(&self) -> Option<u64> {
        self.keys.restored_at()
    }

    /// The open found the queue's newest commit sequence at `queued`, as the core's open does.
    pub fn restored(&mut self, queued: u64) {
        self.keys.restored(queued);
    }

    /// The other devices of this account a room's proof convicts, as the rooms hand them over each
    /// turn (docs/spec/sync/keys.yaml, Leave); whether they moved.
    pub fn convicted(&mut self, devices: &[[u8; 32]]) -> bool {
        self.keys.convict(devices.iter().copied().collect())
    }

    /// The keyless audiences an `Anchor{}` is owed in (docs/spec/sync/keys.yaml, Anchored).
    #[must_use]
    pub fn anchors(&self) -> usize {
        self.keys.anchors.len()
    }

    /// The heal a direct pin owes, as a turn signs it: whether it signed (docs/spec/sync/keys.yaml,
    /// Added).
    pub fn heal(&mut self) -> bool {
        self.keys.heal(&mut self.entropy)
    }

    /// The account root the keys pin for `user` and seal under, none while they pin none.
    #[must_use]
    pub fn account_of(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// The directory's answer for `user`: the account roots it names.
    pub fn directory(&mut self, user: &str, roots: &[[u8; 32]]) {
        self.keys
            .users
            .insert(user.to_owned(), Some(roots.to_vec()));
        self.keys.named.insert(user.to_owned());
        self.keys.pin();
    }

    /// The joins this device filed completed, the invites it shared before an open registered, and
    /// the removals and anchors it owes appended, as a turn does: whether any was signed.
    pub fn settle_owed(&mut self) -> bool {
        self.keys.prune();
        let unadded = self.keys.unadd(&mut self.entropy);
        let completed = self.keys.complete(&mut self.entropy);
        let registered = self.keys.register(&mut self.entropy);
        unadded | completed | registered | self.keys.reanchor()
    }

    /// The `via` an `Add` of the account `root` to the audience row `audience` would name, none
    /// while no pin of it fits there (docs/spec/sync/keys.yaml, Trusted, Added).
    #[must_use]
    pub fn fits(&self, audience: (&str, &str), root: &Digest) -> Option<Vec<Digest>> {
        let held = self
            .keys
            .audiences
            .get(&(audience.0.to_owned(), audience.1.to_owned()))?;
        let (log, named) = (held.ring.log.as_ref()?, held.ring.name()?);
        self.keys.fitting(log, named, root)
    }

    /// Whether this device trusts the audience row `audience`: seals to it.
    #[must_use]
    pub fn trusts(&self, audience: (&str, &str)) -> bool {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let (Some(held), Some(own)) = (
            self.keys.audiences.get(&name),
            self.keys.account.as_ref().map(|account| account.root),
        ) else {
            return false;
        };
        held.ring.log.as_ref().is_some_and(|log| {
            self.keys
                .trusted(&name, log, &own, &|_, row| Some(row.to_owned()))
        })
    }

    /// A fresh generation of the audience row `audience` removing nobody, as a member account's
    /// newer generation owes one: its `Key` escrows every live invite.
    ///
    /// # Errors
    /// A generation the keys could not sign.
    pub fn rekey(&mut self, audience: (&str, &str)) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .rekey(&mut self.entropy, &name, &[], Vec::new())
            .map_err(|error| error.to_string())
    }

    /// The users `keys.state` lists as pending adds.
    #[must_use]
    pub fn unverified(&self) -> Vec<String> {
        match self.keys.status(true) {
            Read::Held(status) => status.unverified,
            Read::Loading | Read::Pending | Read::Refused(_) => Vec::new(),
        }
    }

    /// `keys.state` as `(unlocked, link, recovery, fingerprint)`, none while it loads.
    #[must_use]
    pub fn state(&self) -> Option<Stated> {
        self.state_when(true).ok().flatten()
    }

    /// `keys.state` while the deployment is reachable (`answerable`) or not: none while it loads,
    /// and `EMBEDDED_PENDING` where nothing can answer it.
    ///
    /// # Errors
    /// The refusal, whole: its code, refusal and words.
    pub fn state_when(&self, answerable: bool) -> Result<Option<Stated>, Failure> {
        match self.keys.status(answerable) {
            Read::Held(status) => Ok(Some((
                status.unlocked,
                status.link,
                status.recovery,
                status.fingerprint,
            ))),
            Read::Loading => Ok(None),
            Read::Pending => Err(Failure::coded(
                "EMBEDDED_PENDING",
                "the device's keys, which only the deployment answers",
            )),
            Read::Refused(failure) => Err(failure),
        }
    }

    /// The generations this device took as its account's newest.
    #[must_use]
    pub const fn adopted(&self) -> u64 {
        self.keys.counted.adopted
    }

    /// How many times what `_embedded/keys` reads moved: an answer, an append signed, a slot's
    /// answer or an act ending.
    #[must_use]
    pub const fn restatements(&self) -> u64 {
        self.keys.restatements()
    }

    /// What the recovery slot is asked: `mint`, `show`, `renew`, `forget` or `leave`.
    pub fn slot(&mut self) -> Option<&'static str> {
        self.keys.recovery_wanted().map(|wanted| match wanted {
            Wanted::Mint(_) => "mint",
            Wanted::Show(_) => "show",
            Wanted::Renew(_) => "renew",
            Wanted::Leave => "leave",
        })
    }

    /// The recovery slot answered `code` for the account root `root`.
    pub fn slotted(&mut self, root: &Digest, code: Option<[u8; seal::CODE]>) {
        let code = code.map(Code::new);
        if let Some(code) = &code {
            self.keys.recover(root, code);
        }
        self.keys.slotted(root, code.as_ref());
    }

    /// Both slots of a device that removed itself answered their `empty`.
    pub fn left(&mut self) {
        self.keys.left(Ok(()));
    }

    /// The audience row `row`'s log as the keys hold it, its verified prefix: each entry's bytes,
    /// in order. An entry a split left past the verified tip is not held
    /// (docs/spec/sync/keys.yaml, Held, Split).
    #[must_use]
    pub fn log(&self, audience: (&str, &str)) -> Vec<Vec<u8>> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .audiences
            .get(&name)
            .map_or_else(Vec::new, |held| {
                let verified = held.ring.log.as_ref().map_or_default(Log::length);
                held.ring
                    .stored
                    .iter()
                    .take(usize::try_from(verified).unwrap_or(usize::MAX))
                    .map(|entry| entry.bytes.clone())
                    .collect()
            })
    }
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
