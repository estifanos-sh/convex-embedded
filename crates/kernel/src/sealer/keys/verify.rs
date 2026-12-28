//! docs/spec/sync/sealer.yaml, Holdings

use super::chain;
use super::{
    Account, Anchor, Audience, BTreeMap, BTreeSet, Chain, Counted, Digest, Entropy, Found, Held,
    Holder, Holdings, KEY_ID, Key, KeyringPin, KeyringUnsent, KeyringWrap, Keys, Kind, Log, Member,
    Name, Op, Recipient, Resend, Resolve, Ring, Seated, Successor, Tended, eras, ordinal, room,
    wrap_of,
};

/// docs/spec/sync/keys.yaml, Reappended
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
    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn chain(
        &mut self,
        name: &(String, String),
        logs: Vec<(Digest, Ring)>,
        wraps: &BTreeMap<Digest, Vec<KeyringWrap>>,
    ) -> bool {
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
        let mut waits = false;
        while let Some((root, ring)) = next.take() {
            let mut audience = Audience::new();
            audience.ring = ring;
            audience.found = Found::Rooted(root);
            if current {
                self.audiences.hold(name, Tended::kept).audience = audience;
            } else if let Some(held) = self.audiences.get_mut(name) {
                held.next = Successor::Held(Box::new(audience));
            }
            waits = self.verify_audience(name);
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
            audience.newest(wraps, waits);
            let mut prior = audience.prior.as_deref_mut();
            while let Some(each) = prior {
                each.newest(wraps, waits);
                prior = each.prior.as_deref_mut();
            }
        }
        // docs/spec/sync/sealer.yaml, Needed
        let joined = self.audiences.get(name).is_some_and(|held| {
            std::iter::successors(Some(&held.audience), |each| each.prior.as_deref())
                .filter_map(Audience::root)
                .any(|root| self.joined_room(&root))
        });
        if joined {
            self.need(name);
        }
        waits
    }

    /// docs/spec/sync/keys.yaml, Appended
    pub(super) fn pin_held(&mut self) {
        let own = self.account.as_ref().map(|account| account.root);
        for added in [true, false] {
            let mut pinned = Vec::new();
            for (root, ring) in &*self.rings {
                if let Some(Name::Account { user }) = ring.name()
                    && *user != self.user
                    && !self.pins.contains_key(user)
                    && self.holdings.accounts.contains_key(root)
                    && (!added
                        || own
                            .and_then(|own| self.admissions.get(&own))
                            .is_some_and(|added| added.contains(root)))
                {
                    pinned.push((user.clone(), *root));
                }
            }
            for (user, root) in pinned {
                if !self.pins.contains_key(&user) {
                    self.pin_user(&user, root);
                    self.unkept.pins.push(KeyringPin { user, root });
                }
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Held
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

    /// docs/spec/sync/sealer.yaml, Holdings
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

    /// docs/spec/sync/keys.yaml, Declined
    pub(super) fn woken(&mut self) {
        for (.., resend) in &mut self.resending {
            if *resend == Resend::Append {
                *resend = Resend::Answer;
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Declined
    pub(super) fn resent(&mut self) -> bool {
        let (resending, dormant): (Vec<_>, Vec<_>) = std::mem::take(&mut self.resending)
            .into_iter()
            .partition(|(.., resend)| *resend != Resend::Append);
        self.resending = dormant;
        let resending = resending
            .into_iter()
            .map(|(unsent, bytes, _)| (unsent, bytes))
            .collect();
        self.resend(resending)
    }

    /// docs/spec/sync/keys.yaml, Unfiled
    pub(super) fn resend(&mut self, unsent: Vec<(KeyringUnsent, Vec<u8>)>) -> bool {
        let mut moved = false;
        for (unsent, bytes) in unsent {
            // docs/spec/sync/keys.yaml, Borne
            if self.signing.contains_key(&unsent.root)
                || self.replayed.roots.contains_key(&unsent.root)
            {
                self.resending.push((unsent, bytes, Resend::Root));
            } else {
                self.send(&unsent, bytes);
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Borne
    fn chains(&self, held: &Audience, log: &Log, root: &Digest) -> (Chain, Vec<Chain>) {
        let (mut chain, before) = eras(held, log);
        if let Some(heads) = self
            .signing
            .get(root)
            .and_then(|signed| signed.rooted().heads())
        {
            chain.truncate(heads + 1);
        }
        (chain, before)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn seated(&self, device: &[u8; 32], name: &(String, String)) -> Option<Seated> {
        let own = self.account.as_ref().map(|account| account.root)?;
        let held = self.audiences.get(name)?;
        let (log, root) = (held.ring.log.as_ref()?, held.ring.root()?);
        // docs/spec/sync/sealer.yaml, Needed
        if !held.needed() || !self.trusted(name, log, &own, &|_, row| Some(row.to_owned())) {
            return None;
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
            if let Some(Name::Account { user }) = self.rings.get(&member.key).and_then(Ring::name) {
                users.insert(member.key, user.clone());
            }
            let seat = |at: u64| room::Author {
                account: place,
                device: u32::try_from(at.saturating_add(1)).unwrap_or(u32::MAX),
            };
            let mut devices = Vec::new();
            for device_member in account.members() {
                if device_member.kind != Kind::Device {
                    continue;
                }
                let Some(seated) = account.seated(&device_member.key) else {
                    continue;
                };
                let author = seat(seated);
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
                removed: account.vacated().map(seat).collect(),
            });
        }
        let me = me?;
        let withheld = self
            .deleted
            .range((name.0.clone(), name.1.clone(), String::new())..)
            .take_while(|((table, row, _), _)| *table == name.0 && *row == name.1)
            .flat_map(|(_, deleted)| deleted.accounts.iter().flatten())
            .filter_map(|account| places.get(account).copied())
            .collect();
        let (chain, before) = self.chains(held, log, &root);
        let read = log.length() >= held.ring.length().max(held.ring.behind);
        let deleted = self.own_deletes(name, &places);
        Some(Seated {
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
            rule: std::rc::Rc::new(
                |_: &remote::link::room::Resolve<'_>,
                 _: &str,
                 _: &str,
                 _: Option<&value::Value>| Ok(false),
            ),
        })
    }

    /// docs/spec/sync/peers.yaml, Admitted
    pub(crate) fn added(&self, device: &[u8; 32]) -> Option<Digest> {
        let root = self.account.as_ref()?.root;
        self.holdings.accounts.get(&root)?.added(device).copied()
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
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
        let vacated: Vec<u32> = log
            .vacated()
            .filter_map(|at| u32::try_from(at.saturating_add(1)).ok())
            .collect();
        let read = log.length() >= ring.length().max(ring.behind);
        Some(crate::rooms::Approval::seat(
            root,
            (&devices, &vacated),
            device,
            (chain(ring, log, 0), read),
            own,
        ))
    }

    /// docs/spec/sync/keys.yaml, Inherited
    pub(super) fn own_deletes(
        &self,
        name: &(String, String),
        places: &BTreeMap<Digest, u32>,
    ) -> Vec<(Digest, u32)> {
        let flying = self
            .audiences
            .get(name)
            .into_iter()
            .flat_map(|held| held.flying());
        let deleted: BTreeMap<Digest, u32> = self
            .owed
            .about(name)
            .chain(flying)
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

    /// docs/spec/sync/sealer.yaml, Holdings
    pub(super) fn verify_accounts(&mut self) {
        let empty = Holdings::default();
        let device = self.device.key();
        for root in std::mem::take(&mut self.touched) {
            let Some(ring) = self.rings.get(&root).filter(|ring| !ring.split()) else {
                continue;
            };
            if let Some(Name::Account { user }) = ring.name() {
                self.named.insert(user.clone());
            }
            let root = &root;
            let indexed = self.holdings.accounts.get(root).map_or_default(Log::length);
            // docs/spec/sync/keys.yaml, Trusted
            let own = (self.account.as_ref()).is_some_and(|account| account.root == *root);
            let devices = own.then(|| self.held_devices(root));
            let expelled = (self.holdings.accounts.get(root)).and_then(|log| log.expelled(&device));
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
            // docs/spec/fields/sealed.yaml, Suited
            let unsuited = match &verified {
                Err(seal::SealError::Unsuited(suite)) => Some(*suite),
                _ => None,
            };
            let refused = verified.is_err() && unsuited.is_none();
            if let Ok(verified) = verified {
                self.counted.verified += verified;
            }
            if refused {
                self.holdings.stopped.insert(*root);
            }
            self.holdings.index(root, indexed);
            self.seats_of(root);
            // docs/spec/sync/keys.yaml, Anchored
            if (self.holdings.accounts.get(root)).and_then(|log| log.expelled(&device)) != expelled
            {
                self.anchors.extend(self.audiences.keys().cloned());
            }
            if let Some(before) = devices {
                let changed = &before ^ &self.held_devices(root);
                let repinned: Vec<Digest> = changed
                    .iter()
                    .filter_map(|device| self.vouched.get(&(*root, *device)))
                    .flatten()
                    .copied()
                    .collect();
                self.rejudge(&repinned, BTreeSet::new());
            }
            let length = self.holdings.accounts.get(root).map_or_default(Log::length);
            if let Some(ring) = self.rings.get_mut(root) {
                if refused {
                    ring.refused(length);
                }
                if let Some(suite) = unsuited {
                    let _: bool = ring.stop(*root, suite, &mut self.unkept);
                }
                if ring.kept < usize::try_from(length).unwrap_or(usize::MAX) {
                    self.unanchored.insert(*root);
                }
            }
        }
        // docs/spec/sync/keys.yaml, Trusted
        let _: bool = self.open_joins();
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn pin(&mut self) {
        let mut pinned = Vec::new();
        for (user, roots) in &*self.users {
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
            pinned.extend(first.map(|root| (user.clone(), *root)));
        }
        for (user, root) in pinned {
            self.pin_user(&user, root);
            self.named.insert(user.clone());
            self.unkept.pins.push(KeyringPin { user, root });
        }
    }

    /// docs/spec/sync/keys.yaml, Rooted
    pub(super) fn audience(&mut self, root: &Digest) -> Option<&mut Audience> {
        let name = self.roots.get(root)?;
        self.audiences.get_mut(name)?.chained(root)
    }

    /// docs/spec/sync/keys.yaml, Approved, Trusted
    pub(super) fn entered(&self, root: &Digest) -> bool {
        let device = self.device.key();
        self.holdings.accounts.get(root).is_some_and(|log| {
            log.device(&device)
                && log.recipient_of(&device) == Some(self.device.holder().public())
                && match log.approval(&device) {
                    Some(proof) => seal::Request::new(&self.device, root)
                        .is_ok_and(|request| request.proves(root, proof)),
                    None => log.signed(&device),
                }
        })
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(super) fn opening(&self) -> Option<Digest> {
        if self.account.is_some() {
            return None;
        }
        self.logs
            .get(&self.user)?
            .iter()
            .find(|root| self.entered(root))
            .copied()
    }

    /// docs/spec/sync/keys.yaml, Generation, Approved, Trusted
    pub(super) fn adopt(
        &mut self,
        wraps: &mut dyn Iterator<Item = &KeyringWrap>,
    ) -> Option<KeyringWrap> {
        let device = self.device.key();
        let held = self.account.as_ref().map(|account| account.root);
        let own = self.logs.get(&self.user);
        let opened = wraps
            .filter(|wrap| {
                wrap.member == device
                    && match held {
                        Some(held) => held == wrap.root,
                        None => own.is_some_and(|roots| roots.contains(&wrap.root)),
                    }
            })
            .find_map(|wrap| {
                if !self.entered(&wrap.root) {
                    return None;
                }
                let log = self.holdings.accounts.get(&wrap.root)?;
                let (id, _) = log.key()?;
                (wrap.key == *id).then_some(())?;
                let opened = log
                    .unwrap(self.device.holder(), &wrap_of(&wrap.bytes)?)
                    .ok()?;
                Some((wrap.clone(), opened))
            });
        let (wrap, opened) = opened?;
        self.counted.unwrapped += 1;
        self.counted.adopted += 1;
        self.open_account(wrap.root, opened);
        Some(wrap)
    }

    /// docs/spec/sync/sealer.yaml, Opened
    pub(super) fn open_account(&mut self, root: Digest, opened: (Key, Holder)) {
        if let Some(account) = self.account.as_mut() {
            let before = std::mem::replace(&mut account.opened, opened);
            if before.1.public() != account.opened.1.public() {
                account.older.insert(*before.1.public(), before);
            }
        } else {
            *self.account = Some(Account {
                root,
                opened,
                older: BTreeMap::new(),
            });
            self.unlocks();
        }
        // docs/spec/sync/keys.yaml, Trusted
        let _: bool = self.open_joins();
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub(super) fn stale(&self) -> bool {
        let Some(Account {
            root,
            opened: (key, _),
            ..
        }) = &*self.account
        else {
            return false;
        };
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::key)
            .is_some_and(|(id, _)| id != key.id())
    }

    /// docs/spec/sync/keys.yaml, Generation; docs/spec/sync/sealer.yaml, Opened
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
        let (newest, holder) = &account.opened;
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

    /// docs/spec/sync/keys.yaml, Succeeded, Anchored
    pub(super) fn verify_audience(&mut self, name: &(String, String)) -> bool {
        self.pruning.insert(name.clone());
        self.anchors.insert(name.clone());
        self.owed.wake_row(name);
        let awaits = self.verify_ring(name, false);
        self.verify_ring(name, true);
        // docs/spec/sync/keys.yaml, Held, Borne
        let roots: Vec<Digest> = (self.audiences.get(name).into_iter())
            .flat_map(|held| held.links().filter_map(Audience::root))
            .collect();
        for root in roots {
            for sender in self.replayed.records.remove(&root).into_iter().flatten() {
                self.sender_held(sender);
            }
        }
        // docs/spec/sync/keys.yaml, Ordered
        let unreached = self.audiences.get_mut(name).and_then(|audience| {
            let verified = audience.ring.log.as_ref().map_or_default(Log::length);
            audience.ring.unsuited().filter(|_| !awaits)?;
            audience
                .ring
                .ordered
                .take_if(|ordered| verified < ordered.length)
        });
        if let Some(ordered) = unreached {
            self.reowe(ordered.owed);
        }
        self.succeed(name);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.landed();
        }
        self.index(name);
        awaits
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub(super) fn index(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        let own = (self.account.as_ref())
            .map(|account| account.root)
            .filter(|own| audience.admits(own));
        // docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/peers.yaml, Room
        let by = own.and_then(|own| admitter(audience, &own));
        for account in &audience.ring.named {
            let (leant, member) = (
                by.as_ref() == Some(account),
                own.is_some() && audience.admits(account),
            );
            file(&mut self.leans, account, name, leant);
            file(&mut self.membership, account, name, leant || member);
            let added = member
                && audience
                    .heard(account)
                    .any(|held| admitter(held, account).is_some());
            file(&mut self.added_in, account, name, added);
        }
        // docs/spec/sync/keys.yaml, Hosted
        let rooted = match audience.ring.name() {
            Some(Name::Row { row, .. }) => Some(row.as_str()),
            _ => None,
        };
        if let Some(row) = rooted.filter(|row| *row != name.1) {
            self.aliases
                .entry((name.0.clone(), row.to_owned()))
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

    /// docs/spec/sync/keys.yaml, Generation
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

    /// docs/spec/sync/keys.yaml, Generation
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

    /// docs/spec/sync/keys.yaml, Generation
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
    pub(super) fn verify_ring(&mut self, name: &(String, String), successor: bool) -> bool {
        let Some(Audience {
            ring: outer,
            next,
            prior,
            unanchored,
            ..
        }) = self
            .audiences
            .get_mut(name)
            .map(|tended| &mut tended.audience)
        else {
            return false;
        };
        // docs/spec/sync/keys.yaml, Reappended
        let (ring, old) = if successor {
            let Some(next) = next.held_mut() else {
                return false;
            };
            (&mut next.ring, Some(&*outer))
        } else {
            (outer, prior.as_deref().map(|prior| &prior.ring))
        };
        if ring.entries.is_empty() || ring.split() {
            return false;
        }
        for (id, recipients) in ring.filed.drain(..) {
            self.holdings.recipients.insert(id, recipients);
        }
        let mut waits = false;
        let mut unread = None;
        *unanchored = None;
        for account in &ring.named {
            if self.holdings.accounts.contains_key(account) {
                continue;
            }
            // docs/spec/sync/keys.yaml, Split
            if let Some(suite) = self.rings.get(account).and_then(Ring::unsuited) {
                unread.get_or_insert(suite);
            } else {
                if awaited(
                    &mut self.waiting,
                    &self.rings,
                    &mut self.counted,
                    *account,
                    name,
                ) {
                    unanchored.get_or_insert(*account);
                }
                waits = true;
            }
        }
        if let Some(suite) = unread {
            ring.stopped(suite, &mut self.unkept);
            return false;
        }
        if waits {
            return true;
        }
        let before = ring.log.as_ref().map_or_default(Log::length);
        let keyed = ring.log.as_ref().and_then(Log::newest).is_some();
        let verified = ring.verify(&Witnessed {
            held: &self.holdings,
            old,
        });
        let after = ring.log.as_ref().map_or_default(Log::length);
        self.counted.verified += after.saturating_sub(before);
        // docs/spec/sync/keys.yaml, Staged
        ring.verified((before, after));
        let mut awaits = false;
        match verified {
            // docs/spec/sync/keys.yaml, Staged
            Ok(()) | Err(seal::SealError::Unread(_)) => {}
            Err(seal::SealError::Split) => ring.parted(None, &mut self.unkept),
            // docs/spec/fields/sealed.yaml, Suited
            Err(seal::SealError::Unsuited(suite)) => ring.stopped(suite, &mut self.unkept),
            // docs/spec/sync/keys.yaml, Anchored
            Err(seal::SealError::Behind(account)) => {
                // docs/spec/fields/sealed.yaml, Suited
                if let Some(suite) = self.rings.get(&account).and_then(Ring::unsuited) {
                    ring.stopped(suite, &mut self.unkept);
                } else {
                    if awaited(
                        &mut self.waiting,
                        &self.rings,
                        &mut self.counted,
                        account,
                        name,
                    ) {
                        unanchored.get_or_insert(account);
                    }
                    awaits = true;
                }
            }
            Err(_) => {
                let length = ring.log.as_ref().map_or_default(Log::length);
                let tip = ring.log.as_ref().map(|log| *log.tip());
                let refused = usize::try_from(length)
                    .ok()
                    .and_then(|at| ring.entries.get(at))
                    .filter(|entry| Some(entry.body.prev) == tip)
                    .map(|entry| (entry.authored(), entry.body.signer));
                // docs/spec/sync/keys.yaml, Split
                match refused {
                    Some((authored, signer)) => {
                        ring.parted(authored.then_some(signer), &mut self.unkept);
                    }
                    None => ring.refused(length),
                }
            }
        }
        if let (Some(root), Some(log)) = (ring.root(), &ring.log) {
            let length = log.length();
            // docs/spec/sync/keys.yaml, Generation
            let from = if keyed { before } else { 0 };
            // docs/spec/sync/keys.yaml, Trusted
            let unread = if log.newest().is_some() { from } else { before };
            let own = self.account.as_ref().map(|account| account.root);
            let (mut named, mut invited) = (Vec::new(), Vec::new());
            let mut leaning = BTreeSet::new();
            let (mut every, mut voids) = (false, false);
            let verified = usize::try_from(from).unwrap_or(usize::MAX)
                ..usize::try_from(length).unwrap_or(usize::MAX);
            for (at, entry) in (from..).zip(ring.entries.get(verified).into_iter().flatten()) {
                let fresh = at >= unread;
                // docs/spec/sync/keys.yaml, Invited
                let member = match &entry.body.op {
                    Op::Root { member, .. } | Op::Add { member, .. }
                        if member.kind == Kind::Account =>
                    {
                        member.key
                    }
                    Op::Invited { member, .. } => *member,
                    // docs/spec/sync/keys.yaml, Trusted
                    Op::Remove { member } if fresh && member.kind == Kind::Account => {
                        leaning.insert(member.key);
                        every |= Some(member.key) == own;
                        continue;
                    }
                    // docs/spec/sync/keys.yaml, Anchored
                    Op::Anchor => {
                        voids |= fresh;
                        continue;
                    }
                    _ => continue,
                };
                if let Some((by, _)) = log.admitted(&member) {
                    self.admitted.insert(member);
                    // docs/spec/sync/keys.yaml, Trusted
                    if *by != member {
                        if fresh {
                            leaning.insert(member);
                            every |= Some(member) == own;
                        }
                        self.admissions.entry(*by).or_default().insert(member);
                    }
                    // docs/spec/sync/keys.yaml, Trusted
                    if let Op::Invited { invite, .. } = &entry.body.op
                        && let Some((by, signer)) = log.minted(invite)
                    {
                        invited.push(((*by, *signer), member));
                    }
                    // docs/spec/sync/keys.yaml, Trusted
                    if Some(member) == own
                        && Some(*by) != own
                        && let Some(Name::Account { user }) =
                            self.rings.get(by).and_then(Ring::name)
                        && *user != self.user
                        && !self.pins.contains_key(user)
                    {
                        named.push(user.clone());
                    }
                }
            }
            // docs/spec/sync/keys.yaml, Anchored
            if voids {
                let voided = ring
                    .named
                    .iter()
                    .filter(|member| log.removed(member).is_some_and(|at| at >= unread));
                for member in voided {
                    leaning.insert(*member);
                    every |= Some(*member) == own;
                }
            }
            if every {
                self.counted.leaned += u64::try_from(ring.named.len()).unwrap_or(u64::MAX);
                leaning.extend(&ring.named);
            }
            if !successor {
                ring.keep(root, length, &mut self.unkept);
            }
            for user in named {
                self.named_user(&user);
            }
            // docs/spec/sync/keys.yaml, Trusted
            let mut vouched: Vec<Digest> = (invited.iter())
                .map(|(_, member)| *member)
                .filter(|member| !self.direct(member))
                .collect();
            for (invite, member) in invited {
                self.vouched.entry(invite).or_default().insert(member);
            }
            vouched.retain(|member| self.direct(member));
            self.rejudge(&vouched, leaning);
        }
        awaits
    }

    /// docs/spec/sync/keys.yaml, Trusted
    fn rejudge(&mut self, repinned: &[Digest], mut leaning: BTreeSet<Digest>) {
        if !repinned.is_empty() {
            self.counted.leaned += u64::try_from(self.owed.len()).unwrap_or(u64::MAX);
            self.owed.wake_all();
        }
        for root in repinned {
            self.leaning(root);
        }
        for members in repinned.iter().filter_map(|by| self.admissions.get(by)) {
            self.counted.leaned += u64::try_from(members.len()).unwrap_or(u64::MAX);
            leaning.extend(members);
        }
        for member in leaning {
            self.unsettled(&member);
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    fn held_devices(&self, root: &Digest) -> BTreeSet<[u8; 32]> {
        self.holdings
            .accounts
            .get(root)
            .into_iter()
            .flat_map(Log::members)
            .filter(|member| member.kind == Kind::Device)
            .map(|member| member.key)
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn succeed(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        let (Some(log), Some(next)) = (audience.ring.log.as_ref(), audience.next.held()) else {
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
        // docs/spec/sync/keys.yaml, Reappended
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
        if stated != Some(successor.succession()) {
            return;
        }
        if let Some(left) = derived {
            self.supplant(name, left);
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded, Trusted
    fn supplant(&mut self, name: &(String, String), left: BTreeSet<Digest>) {
        let Some(audience) = self.audiences.get_mut(name) else {
            return;
        };
        let Some(next) = audience.next.take() else {
            return;
        };
        let prior = std::mem::replace(&mut audience.audience, *next);
        // docs/spec/sync/keys.yaml, Trusted
        for account in &prior.ring.named {
            file(&mut self.leans, account, name, false);
            file(&mut self.membership, account, name, false);
            file(&mut self.added_in, account, name, false);
        }
        audience.prior = Some(Box::new(prior));
        // docs/spec/sync/sealer.yaml, Needed
        audience.restart();
        self.counted.succeeded += 1;
        let members: Vec<Digest> = audience.ring.named.union(&left).copied().collect();
        audience.left = left;
        if let (Some(root), Some(length)) = (
            audience.ring.root(),
            audience.ring.log.as_ref().map(Log::length),
        ) {
            audience.ring.keep(root, length, &mut self.unkept);
        }
        for member in members {
            self.unsettled(&member);
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn derived(
        &self,
        audience: &Audience,
        (log, kept): (&Log, usize),
        touched: &BTreeMap<Digest, bool>,
        next: &Audience,
        creator: &Digest,
    ) -> Option<BTreeSet<Digest>> {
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
            .chain(audience.ring.apart())
            .filter_map(|signer| log.signs_for(&*self.holdings, signer))
            .collect();
        let left: BTreeSet<Digest> = log
            .members()
            .filter(|each| each.kind == Kind::Account)
            .map(|each| each.key)
            .chain(touched.keys().copied())
            .filter(|key| member(key) && key != creator && !adds.contains(key))
            .collect();
        (added && left.is_subset(&apart)).then_some(left)
    }

    /// docs/spec/sync/sealer.yaml, Opened; docs/spec/sync/keys.yaml, Held
    pub(super) fn open_audience(
        &mut self,
        name: &(String, String),
        waits: bool,
    ) -> Vec<KeyringWrap> {
        let mut opened = Vec::new();
        let mut depth = 0;
        while let Some(audience) = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
        {
            audience.narrow(waits);
            opened.extend(self.open_era(name, depth));
            depth += 1;
        }
        opened
    }

    /// docs/spec/sync/keys.yaml, Succeeded; docs/spec/sync/sealer.yaml, Opened
    pub(super) fn open_era(
        &mut self,
        name: &(String, String),
        depth: usize,
    ) -> Option<KeyringWrap> {
        let own = self.account.as_ref().map(|account| account.root)?;
        let recipient = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))
            .and_then(|audience| {
                let log = audience.ring.log.as_ref()?;
                let (id, _) = log.key()?;
                log.recipient(&audience.wrap.keyed(id)?.key, &own).copied()
            })?;
        self.reach(&recipient);
        let account = self.account.as_ref()?;
        let holder = match &account.opened {
            (_, holder) if *holder.public() == recipient => holder,
            _ => &account.older.get(&recipient)?.1,
        };
        let audience = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.nth(depth))?;
        let log = audience.ring.log.as_ref()?;
        let ((id, _), newest) = log.key().zip(log.newest())?;
        let wrap = audience.wrap.keyed(id)?;
        if audience.opened.contains_key(&newest) {
            return None;
        }
        let wrapped = wrap_of(&wrap.bytes)?;
        let opened = log.unwrap(holder, &wrapped).ok()?;
        let wrap = wrap.clone();
        self.counted.unwrapped += 1;
        audience.opened.insert(newest, opened);
        Some(wrap)
    }
}

/// docs/spec/sync/keys.yaml, Anchored, Split
#[must_use]
pub(super) fn awaited(
    waiting: &mut BTreeMap<Digest, BTreeSet<(String, String)>>,
    rings: &BTreeMap<Digest, Ring>,
    counted: &mut Counted,
    account: Digest,
    name: &(String, String),
) -> bool {
    counted.anchored += 1;
    waiting.entry(account).or_default().insert(name.clone());
    rings.get(&account).is_some_and(Ring::split)
}

/// docs/spec/sync/keys.yaml, Trusted
fn admitter(audience: &Audience, own: &Digest) -> Option<Digest> {
    let (by, _) = audience.ring.log.as_ref()?.admitted(own)?;
    (by != own).then_some(*by)
}

/// docs/spec/sync/keys.yaml, Trusted
fn file(
    filed: &mut BTreeMap<Digest, BTreeSet<(String, String)>>,
    account: &Digest,
    name: &(String, String),
    stands: bool,
) {
    if stands {
        filed.entry(*account).or_default().insert(name.clone());
    } else if let Some(names) = filed.get_mut(account) {
        names.remove(name);
        if names.is_empty() {
            filed.remove(account);
        }
    }
}
