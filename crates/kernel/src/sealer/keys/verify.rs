//! Verifying the logs and rings the keyring tables hold, and the audiences and eras they open.

#[cfg(feature = "counters")]
use super::chain;
use super::{
    Account, Anchor, Audience, BTreeMap, BTreeSet, Digest, Entropy, Found, Held, Holdings, KEY_ID,
    KeyringPin, KeyringUnsent, KeyringWrap, Keys, Kind, Log, Member, Name, Op, Recipient, Resolve,
    Ring, Seated, eras, ordinal, room, wrap_of,
};

/// The holdings beside the log a successor succeeds as this device verified it, whose entries a
/// re-append is checked against (docs/spec/sync/keys.yaml, Reappended).
struct Witnessed<'a> {
    held: &'a Holdings,
    old: Option<&'a Ring>,
}

impl Held for Witnessed<'_> {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.held.account(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.held.recipients(key)
    }

    fn holders(&self, device: &[u8; 32]) -> Vec<Digest> {
        self.held.holders(device)
    }

    fn anchored(&self, tip: &Digest) -> Option<&Log> {
        self.held.anchored(tip)
    }

    fn read(&self, root: &Digest) -> bool {
        self.held.read(root)
    }

    fn reappends(&self, from: &Anchor) -> Option<(&Op, &Digest)> {
        let old = self.old?;
        let at = usize::try_from(from.length.checked_sub(1)?).ok()?;
        let tip = old.log.as_ref()?.digests().get(at)?;
        Some((&old.entries.get(at)?.body.op, tip))
    }

    fn skips(&self, after: u64, before: u64, names: &dyn Fn(&Member) -> bool) -> bool {
        let Some((old, log)) = self.old.and_then(|old| Some((old, old.log.as_ref()?))) else {
            return false;
        };
        let (Ok(from), Ok(to)) = (
            usize::try_from(after),
            usize::try_from(before.saturating_sub(1).min(log.length())),
        ) else {
            return false;
        };
        old.entries
            .get(from..to)
            .into_iter()
            .flatten()
            .any(|entry| matches!(&entry.body.op, Op::Remove { member } if names(member)))
    }
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Succeeded: the store's logs of the row `name` from the one
    /// succeeding none it holds, each successor read beside the log before it and adopted as it
    /// was.
    pub(super) fn chain(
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
    pub(super) fn pin_held(&mut self) {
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
    pub(super) fn anchored(&self, root: &Digest) -> bool {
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
    pub(super) fn anchor(&mut self) {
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
    pub(super) fn resend(&mut self, unsent: Vec<(KeyringUnsent, Option<Vec<u8>>)>) {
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
                scope: crate::rooms::Scope::Audience {
                    audience: name.clone(),
                },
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
                tables: room::Tables::new(),
                rule: std::rc::Rc::new(|_: &str, _: &str, _: Option<&value::Value>| false),
            });
        }
        rooms
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
    #[cfg(feature = "counters")]
    pub(crate) fn account(
        &self,
        device: &[u8; 32],
        own: (room::Tables, room::Rule),
    ) -> Option<crate::rooms::Approval> {
        let root = self.account.as_ref()?.root;
        let log = self.holdings.accounts.get(&root)?;
        let ring = self.rings.get(&root)?;
        let devices: Vec<([u8; 32], u32)> = log
            .members()
            .filter(|member| member.kind == Kind::Device)
            .filter_map(|member| {
                let place = log.seated(&member.key)?.saturating_add(1);
                Some((member.key, u32::try_from(place).ok()?))
            })
            .collect();
        let removed = log.removers().map(|(member, _, _)| *member).collect();
        let read = log.length() >= ring.length().max(ring.behind);
        Some(crate::rooms::Approval::seat(
            root,
            &devices,
            device,
            (chain(ring, log, 0), removed, read),
            own,
        ))
    }

    /// docs/spec/sync/keys.yaml, Added: the membership deletes of the audience `name` this
    /// device's own runs made that its log has not ordered, each a seated account's root, `places`,
    /// once, with the log's length at the delete.
    pub(super) fn own_deletes(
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
    pub(super) fn verify_accounts(&mut self) {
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
    pub(super) fn pin(&mut self) {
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
    pub(super) fn audience(&mut self, root: &Digest) -> Option<&mut Audience> {
        let name = self.roots.get(root)?;
        self.audiences.get_mut(name)?.chained(root)
    }

    /// Takes this user's own account: the first held, verified log naming it of which this device
    /// is a current member, its newest generation opened under the device key. A device it no
    /// longer names takes none (docs/spec/sync/keys.yaml, Generation).
    pub(super) fn adopt(&mut self, wraps: &BTreeMap<[u8; 32], Vec<KeyringWrap>>) {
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
    pub(super) fn stale(&self) -> bool {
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
    pub(super) fn reach(&mut self, recipient: &[u8; 32]) {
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
    pub(super) fn verify_audience(&mut self, name: &(String, String)) {
        self.pruning.insert(name.clone());
        self.verify_ring(name, false);
        self.verify_ring(name, true);
        self.succeed(name);
        self.index(name);
    }

    /// docs/spec/sync/keys.yaml, Generation: the audience `name` noted in each account it names,
    /// and whether its newest generation wraps another member account behind its newest one.
    pub(super) fn index(&mut self, name: &(String, String)) {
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
    pub(super) fn lags(&self, name: &(String, String), account: &Digest) -> bool {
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
    pub(super) fn rotated(&mut self, account: &Digest) {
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
    pub(super) fn rekey_behind(&mut self, entropy: &mut Entropy) -> bool {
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
            moved |= self
                .rekey(entropy, &name, &[], Vec::new(), None)
                .unwrap_or(false);
        }
        moved
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one log's verification and the admissions its verified entries carry"
    )]
    pub(super) fn verify_ring(&mut self, name: &(String, String), successor: bool) {
        let Some(Audience {
            ring: outer,
            next,
            prior,
            ..
        }) = self.audiences.get_mut(name)
        else {
            return;
        };
        // docs/spec/sync/keys.yaml, Reappended: the log a successor succeeds, held beside it.
        let (ring, old) = if successor {
            let Some(next) = next.as_deref_mut() else {
                return;
            };
            (&mut next.ring, Some(&*outer))
        } else {
            (outer, prior.as_deref().map(|prior| &prior.ring))
        };
        if ring.entries.is_empty() || ring.split {
            return;
        }
        for (id, recipients) in ring.filed.drain(..) {
            self.holdings.recipients.insert(id, recipients);
        }
        let mut waits = false;
        for account in &ring.named {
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
        let before = ring.log.as_ref().map_or_default(Log::length);
        let keyed = ring.log.as_ref().and_then(Log::newest).is_some();
        let verified = ring.verify(&Witnessed {
            held: &self.holdings,
            old,
        });
        self.counted.verified += ring
            .log
            .as_ref()
            .map_or_default(Log::length)
            .saturating_sub(before);
        match verified {
            // docs/spec/sync/keys.yaml, Staged: a `Key` whose recipients are not yet read whole
            // waits for the read's last page, which touches the log again.
            Ok(()) | Err(seal::SealError::Unread(_)) => {}
            Err(seal::SealError::Split) => ring.split = true,
            // docs/spec/sync/keys.yaml, Anchored: an anchor past the account log held waits for
            // that log, the entries before it verified.
            Err(seal::SealError::Behind(account)) => {
                self.waiting
                    .entry(account)
                    .or_default()
                    .insert(name.clone());
            }
            Err(_) => {
                let length = ring.log.as_ref().map_or_default(Log::length);
                let tip = ring.log.as_ref().map(|log| *log.tip());
                let refused = usize::try_from(length)
                    .ok()
                    .and_then(|at| ring.entries.get(at))
                    .filter(|entry| Some(entry.body.prev) == tip)
                    .map(|entry| (entry.authored(), entry.body.signer));
                // docs/spec/sync/keys.yaml, Split: an entry on the verified tip the log refuses
                // is a split, held against its signer when its device signed it, so the log ends
                // in a successor and never waits on an entry every verifier refuses.
                match refused {
                    Some((authored, signer)) => {
                        if authored {
                            ring.apart.insert(signer);
                        }
                        ring.split = true;
                    }
                    None => ring.refused(length),
                }
            }
        }
        if let (Some(root), Some(log)) = (ring.root(), &ring.log) {
            let length = log.length();
            // Admissions before a log's first `Key` are known only once it verifies.
            let from = if keyed { before } else { 0 };
            let own = self.account.as_ref().map(|account| account.root);
            let verified = usize::try_from(from).unwrap_or(usize::MAX)
                ..usize::try_from(length).unwrap_or(usize::MAX);
            for entry in ring.entries.get(verified).into_iter().flatten() {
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
                ring.keep(root, length, &mut self.unkept);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded: adopts the audience's verified successor when its
    /// `Succeeds` names the log this device verified at a length it holds and the tip there, one
    /// succession past it and its generations past that log's through that length, its creator is a
    /// member there whom this device trusts, and the accounts its entries before its first `Key`
    /// add are the members there, but those a device of which signed an entry past that length;
    /// the log it succeeds is kept, its values opening as before, and the entries it holds past
    /// that length are re-appended (Reappended).
    pub(super) fn succeed(&mut self, name: &(String, String)) {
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
        let length = u64::from(succeeds.length);
        let Some(kept) = usize::try_from(length)
            .ok()
            .filter(|kept| *kept >= 1 && length <= log.length())
        else {
            return;
        };
        if succeeds.root != *log.root() || log.digests().get(kept - 1) != Some(&succeeds.tip) {
            return;
        }
        // docs/spec/sync/keys.yaml, Reappended: the log at the stated length is read back from the
        // entries this device verified past it: each member they touch as the first of them found
        // it, and the `Key`s among them.
        let verified = usize::try_from(log.length()).unwrap_or(usize::MAX);
        let mut touched: BTreeMap<Digest, bool> = BTreeMap::new();
        let mut keys = 0_u32;
        for entry in audience
            .ring
            .entries
            .get(kept..verified)
            .unwrap_or_default()
        {
            match &entry.body.op {
                Op::Add { member, .. } if member.kind == Kind::Account => {
                    touched.entry(member.key).or_insert(false);
                }
                Op::Invited { member, .. } => {
                    touched.entry(*member).or_insert(false);
                }
                Op::Remove { member } if member.kind == Kind::Account => {
                    touched.entry(member.key).or_insert(true);
                }
                Op::Key { .. } => keys = keys.saturating_add(1),
                _ => {}
            }
        }
        let member = |key: &Digest| {
            touched.get(key).copied().unwrap_or_else(|| {
                log.members()
                    .any(|member| member.kind == Kind::Account && member.key == *key)
            })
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
        let derived = self.derived(audience, (log, kept), &touched, next, &creator.key);
        let generations = log
            .newest()
            .map_or_default(|newest| newest.saturating_add(1))
            .saturating_sub(keys);
        let (successions, base) = log.succession();
        let stated = successions
            .checked_add(1)
            .zip(base.checked_add(generations));
        if !derived || stated != Some(successor.succession()) {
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

    /// docs/spec/sync/keys.yaml, Succeeded: whether the accounts the successor `next` adds before
    /// its first `Key` are the account members of `log` at the length `kept`, `touched` holding
    /// whether each account the entries past it name was a member there, but its `creator` and
    /// those a device of which signed an entry this device holds past that length or held apart.
    fn derived(
        &self,
        audience: &Audience,
        (log, kept): (&Log, usize),
        touched: &BTreeMap<Digest, bool>,
        next: &Audience,
        creator: &Digest,
    ) -> bool {
        let member = |key: &Digest| {
            touched.get(key).copied().unwrap_or_else(|| {
                log.members()
                    .any(|member| member.kind == Kind::Account && member.key == *key)
            })
        };
        let mut adds = BTreeSet::new();
        let added = next
            .ring
            .entries
            .iter()
            .take_while(|entry| !matches!(entry.body.op, Op::Key { .. }))
            .all(|entry| match &entry.body.op {
                Op::Add { member: added, .. } => {
                    adds.insert(added.key);
                    member(&added.key)
                }
                _ => true,
            });
        let apart: BTreeSet<Digest> = audience
            .ring
            .entries
            .get(kept..)
            .unwrap_or_default()
            .iter()
            .map(|entry| &entry.body.signer)
            .chain(&audience.ring.apart)
            .filter_map(|signer| log.signs_for(&self.holdings, signer))
            .collect();
        added
            && log
                .members()
                .filter(|each| each.kind == Kind::Account)
                .map(|each| each.key)
                .chain(touched.keys().copied())
                .filter(|key| member(key))
                .all(|key| key == *creator || adds.contains(&key) || apart.contains(&key))
    }

    /// Opens the audience's newest generation under the generation of the account key it is
    /// wrapped to, once.
    pub(super) fn open_audience(&mut self, name: &(String, String)) {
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
    pub(super) fn open_era(&mut self, name: &(String, String), depth: usize) {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return;
        };
        let Some(recipient) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
            .and_then(|audience| {
                let wrap = audience.wrap.held()?;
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
        let Some(wrap) = audience.wrap.held() else {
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
}
