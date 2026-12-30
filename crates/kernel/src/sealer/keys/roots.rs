//! docs/spec/sync/keys.yaml, Rooted, Recovery

use std::collections::BTreeSet;

use seal::{History as _, Item};
use storage::StorageError;

use super::{
    Account, Anchor, Audience, BTreeMap, Claim, Code, Debt, Digest, Entropy, Entry, Failure, Fold,
    Found, Generation, Grantee, Hex, KEY_ID, Key, KeyringUnsent, KeyringWrap, Keys, Kind, Log,
    Member, Name, Object, Op, Ordered, Owed, Resolve, Ring, Rooted, Rooter, Seen, Signed,
    Successor, Tended, Value, Wrap, Wrapped, audience_name, deleted, encoded, float, gone, keyed,
    kind_name, owing, rescuer, text,
};

/// docs/spec/sync/keys.yaml, Rooted, Generation
type Rootings = BTreeMap<((String, String), bool), Vec<(Grantee, Owed)>>;
/// docs/spec/sync/keys.yaml, Borne
type Carriers = BTreeMap<(String, String), (String, String)>;

/// docs/spec/sync/keys.yaml, Staged
type Claimed = (Vec<(Claim, Value)>, Option<KeyringWrap>);

/// docs/spec/sync/keys.yaml, Borne
pub(crate) enum Barred {
    Every,
    From(u64),
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Unfiled
    pub(super) fn send(&mut self, unsent: &KeyringUnsent, bytes: Vec<u8>) {
        let mut entry = Object::with_capacity(3);
        entry.insert("key", text(&Hex::encode(&unsent.key)));
        entry.insert("sender", text(&unsent.sender));
        entry.insert("bytes", Value::Bytes(bytes.clone()));
        let appended = self.append(
            Some(&unsent.root),
            None,
            Vec::new(),
            Vec::new(),
            vec![Value::Object(entry)],
        );
        self.unsent.insert(appended, (unsent.clone(), bytes));
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn bear(&mut self, root: Digest, carrier: &(String, String), before: u64) {
        let at = self.appends.partition_point(|each| each.id <= before);
        let Some(first) = self.appends.get_mut(at) else {
            return;
        };
        first.carried = Some(remote::Ridden {
            table: carrier.0.clone(),
            row: carrier.1.clone(),
            root,
        });
        let id = first.id;
        self.appends.truncate(at + 1);
        self.borne.insert(root, carrier.clone());
        if let Some(Signed::Sent { id: sent, .. }) = self.signing.get_mut(&root) {
            self.signed.remove(sent);
            *sent = id;
            self.signed.insert(id, root);
        }
    }

    pub(super) fn keyring_wrap(
        root: Digest,
        key: [u8; KEY_ID],
        member: [u8; 32],
        recipient: [u8; 32],
        wrap: &Wrap,
    ) -> KeyringWrap {
        KeyringWrap {
            root,
            key,
            member,
            recipient,
            bytes: encoded(wrap, Wrap::encode),
        }
    }

    pub(super) fn wrap_row(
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

    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn claim_rows(
        &mut self,
        entropy: &mut Entropy,
        (root, key): (Digest, &Key),
        claims: Vec<Claim>,
        kept: &mut BTreeMap<Digest, ([u8; 32], Value)>,
    ) -> Result<Claimed, seal::SealError> {
        let own = self.account.as_ref().map(|account| account.root);
        let (id, mut own_wrap) = (*key.id(), None);
        let mut rows = Vec::with_capacity(claims.len());
        for claim in claims {
            let row = match claim {
                Claim::Wrap(member, recipient) => {
                    if let Some((_, row)) = kept.get(&member) {
                        row.clone()
                    } else {
                        let public = self.holdings.public(&member, &recipient)?;
                        let wrap = seal::wrap(entropy, &root, &public, key)?;
                        self.counted.wrapped += 1;
                        if Some(member) == own {
                            own_wrap = Some(Self::keyring_wrap(root, id, member, recipient, &wrap));
                        }
                        let row = Self::wrap_row(&id, Kind::Account, &member, &recipient, &wrap);
                        kept.insert(member, (recipient, row.clone()));
                        row
                    }
                }
                Claim::Mark(member) => Self::claim_row(&id, &member, "mark"),
                Claim::Left(member) => Self::claim_row(&id, &member, "left"),
                Claim::Node(at) => Self::node_row(at),
            };
            rows.push((claim, row));
        }
        Ok((rows, own_wrap))
    }

    /// docs/spec/sync/keys.yaml, Staged
    fn claim_row(id: &[u8; KEY_ID], member: &[u8; 32], claim: &str) -> Value {
        let mut row = Object::with_capacity(3);
        row.insert("key", text(&Hex::encode(id)));
        row.insert("member", text(&Hex::encode(member)));
        row.insert("claim", text(claim));
        Value::Object(row)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn signed(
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

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn position(&self, root: &Digest) -> Result<Anchor, seal::SealError> {
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::anchor)
            .ok_or(seal::SealError::Malformed("an account log"))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn placed(&self, log: &Fold, root: &Digest) -> Option<Anchor> {
        let seen = log.seen(root)?;
        let account = self.holdings.accounts.get(root)?;
        account.tenure(&self.device.key(), seen.length)?;
        Some(Anchor {
            account: *root,
            length: seen.length,
            tip: seen.tip,
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn positioned(&self, log: &Fold, root: &Digest) -> Result<Anchor, seal::SealError> {
        let latest = self.position(root)?;
        let placed = self
            .placed(log, root)
            .filter(|_| log.kills(&*self.holdings, root, latest.length));
        Ok(placed.unwrap_or(latest))
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn anchors(
        own: &Digest,
        moves: Vec<(Anchor, bool)>,
    ) -> impl Iterator<Item = (Option<Anchor>, Op)> {
        let own = *own;
        moves.into_iter().map(move |(each, _)| {
            let (anchor, seen) = if each.account == own {
                (Some(each), None)
            } else {
                (None, Some(each))
            };
            (anchor, Op::Anchor { seen })
        })
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn moves(&self, ring: &Ring, log: &Fold, own: &Digest) -> Vec<(Anchor, bool)> {
        let mut moves: Vec<(Anchor, bool)> = ring
            .named
            .iter()
            .filter_map(|root| {
                let account = self.holdings.accounts.get(root)?;
                let newest = account.anchor()?;
                let place = log.place(root);
                if place == 0 || newest.length <= place || log.kind(root) != Some(Kind::Account) {
                    return None;
                }
                let kills = if root == own {
                    u64::from(place) < account.dismissal()
                } else {
                    log.kills(&*self.holdings, root, newest.length)
                };
                let rotated = log.member(root)
                    && log.latest_recipient(root) != account.key().map(|(_, named)| named);
                (kills || rotated).then_some((newest, kills))
            })
            .collect();
        moves.sort_by_key(|(each, _)| each.account == *own);
        moves
    }

    /// docs/spec/sync/keys.yaml, Anchored, Paged
    pub(super) fn node_rows(&self, nodes: &BTreeSet<u32>) -> Vec<Value> {
        let claims: Vec<Claim> = nodes.iter().copied().map(Claim::Node).collect();
        let taken = seal::pages((None, None), self.context, claims.iter().map(Item::Claim));
        nodes
            .iter()
            .take(taken.first().copied().unwrap_or_default())
            .map(|at| Self::node_row(*at))
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn claim_ahead(&mut self, asked: Option<(Digest, Vec<Value>)>) {
        let Some((old, rows)) = asked.filter(|(_, rows)| !rows.is_empty()) else {
            return;
        };
        let id = self.append(Some(&old), None, Vec::new(), Vec::new(), Vec::new());
        self.amend(id, "claims", Value::Array(rows));
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn node_row(at: u32) -> Value {
        let mut row = Object::with_capacity(2);
        row.insert("claim", text("node"));
        row.insert("node", float(u64::from(at)));
        Value::Object(row)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn seen_of(&self, root: &Digest) -> Result<Seen, seal::SealError> {
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::seen)
            .ok_or(seal::SealError::Malformed("an account log"))
    }

    pub(super) fn account_op(&self) -> Op {
        Op::Root {
            name: Name::Account {
                user: self.user.clone(),
            },
            member: Member {
                kind: Kind::Device,
                key: self.device.key(),
            },
            public: Some(self.device.holder().published().clone()),
        }
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(super) fn account_root(&self) -> Result<Digest, seal::SealError> {
        Entry::signed(&self.device, [0; 32], None, self.account_op())?.digest()
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(super) fn halted(&self) -> Option<&Failure> {
        self.unrootable
            .as_ref()
            .or(self.unrooted.as_ref())
            .or(self.blind.as_ref())
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) fn recover(&mut self, root: &Digest, code: &Code) -> bool {
        let took = self.recovering.as_ref() == Some(root) && self.recovery.is_none();
        if took {
            self.recovery = Some(code.clone());
        }
        took
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) const fn recovering(&self) -> Option<&Digest> {
        match (&self.recovering, &self.recovery) {
            (Some(root), None) => Some(root),
            _ => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Linked, Labeled, Recovery
    pub(super) fn root_account(
        &mut self,
        entropy: &mut Entropy,
        code: &Code,
        replaces: Option<Digest>,
    ) -> Result<(), seal::SealError> {
        let device = self.device.key();
        let mut entries = Vec::new();
        let mut bytes = self.signed(&mut entries, None, vec![self.account_op()])?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an account with no root"))?
            .digest()?;
        let (rescue, rescue_public) = rescuer(code, &root)?;
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let recipient = *self.device.holder().public();
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        let (label_nonce, label) = seal::label(entropy, &root, &key, &device, &self.label)?;
        bytes.extend(self.signed(
            &mut entries,
            None,
            vec![
                Op::Add {
                    member: rescue.0.clone(),
                    seen: None,
                    via: Vec::new(),
                    public: Some(rescue_public.clone()),
                },
                Op::Key {
                    id: *key.id(),
                    recipient: holder.published().clone(),
                    prev: None,
                },
                linked,
                Op::Labeled {
                    nonce: label_nonce,
                    sealed: label,
                },
            ],
        )?);
        let wrap = seal::wrap(entropy, &root, self.device.holder().published(), &key)?;
        let rescue_wrap = seal::wrap(entropy, &root, &rescue_public, &key)?;
        self.counted.wrapped += 2;
        let stored = keyed(&bytes);
        let own = Self::keyring_wrap(root, *key.id(), device, recipient, &wrap);
        let wraps = vec![
            Self::wrap_row(key.id(), Kind::Device, &device, &recipient, &wrap),
            Self::wrap_row(
                key.id(),
                Kind::Recovery,
                &rescue.0.key,
                &rescue.1,
                &rescue_wrap,
            ),
            link_wrap,
        ];
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an account with no key"))?
            .digest()?;
        let appended = self.append(None, replaces.as_ref(), bytes, wraps, Vec::new());
        let calls = self.calls_since(appended);
        self.sign(
            appended,
            Rooted {
                name: Rooter::Account { replaces },
                root,
                tip,
                entries: stored,
                opened: Some((key, holder, own)),
                owed: Vec::new(),
                calls,
            },
        );
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn rooted(&mut self, rooting: Rooted) -> Result<(), seal::SealError> {
        let Rooted {
            name,
            root,
            entries,
            tip: _,
            opened,
            owed,
            calls: _,
        } = rooting;
        let Rooter::Audience(name) = name else {
            let Some((key, holder, wrap)) = opened else {
                return Err(seal::SealError::Malformed("an account root's key"));
            };
            let opened = (key, holder);
            // docs/spec/sync/keys.yaml, Condition
            let ring = self.rings.hold(&root, Ring::default);
            if ring.entries.is_empty() {
                for entry in &entries {
                    ring.push(entry.clone())?;
                }
                self.holdings
                    .accounts
                    .insert(root, Log::verify(&ring.entries)?);
                self.holdings.index(&root);
                ring.kept = ring.stored.len();
                self.logs.entry(self.user.clone()).or_default().insert(root);
                self.unkept.logs.push((root, entries));
            }
            self.unkept.wraps.push(wrap);
            *self.account = Some(Account {
                root,
                opened,
                older: BTreeMap::new(),
            });
            self.unlocks();
            return Ok(());
        };
        let held = self.audiences.hold(&name, Tended::kept);
        // docs/spec/sync/keys.yaml, Succeeded
        let audience = if held.ring.root().is_some_and(|held| held != root) {
            if held
                .next
                .held()
                .is_none_or(|next| next.root() != Some(root))
            {
                held.next = Successor::Held(Box::new(Audience::new()));
            }
            match held.next.held_mut() {
                Some(next) => next,
                None => return Ok(()),
            }
        } else {
            held
        };
        // docs/spec/sync/keys.yaml, Ordered
        if audience.ring.entries.is_empty() {
            for entry in &entries {
                audience.ring.push(entry.clone())?;
            }
            audience.ring.kept = audience.ring.stored.len();
            self.unkept.logs.push((root, entries));
        }
        audience.found = Found::Rooted(root);
        if let Some((key, holder, wrap)) = opened {
            audience.wrap = Wrapped::Answered(Some(wrap.clone()));
            audience.opened.insert(0, (key, holder));
            self.unkept.wraps.push(wrap);
        }
        audience.ring.ordered = Some(Ordered {
            length: audience.ring.length(),
            owed,
            generation: Generation::Kept,
        });
        self.roots.insert(root, name.clone());
        self.verify_audience(&name);
        self.settle();
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(super) fn member(&self, user: &str, verified: bool) -> Option<(Digest, [u8; 32])> {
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
        // docs/spec/sync/keys.yaml, Generation
        let unread = self.rings.get(root).is_some_and(|ring| !ring.active());
        if unread || !log.names(&named) || (verified && !pins.pinned(root)) {
            return None;
        }
        let (_, public) = log.key()?;
        Some((*root, *public))
    }

    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over every woken membership, each the root, removal, pending or add it owes"
    )]
    pub(super) fn add(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
    ) -> Result<bool, StorageError> {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let under = self
            .holdings
            .accounts
            .get(&account)
            .map(|log| (account, log.length()));
        self.under(under);
        let mut owed = self.owed_woken();
        // docs/spec/sync/keys.yaml, Trusted
        let user = self.user.clone();
        owed.sort_by_key(|each| (!each.removed, each.user != user));
        let mut hosts: BTreeMap<(String, String), String> = BTreeMap::new();
        for each in &owed {
            // docs/spec/sync/keys.yaml, Removed; docs/spec/storage/outbox.md, Seals
            let named = if each.removed {
                crate::sealer::room(store, &each.table, &each.row)?
            } else {
                crate::sealer::named(store, &each.table, &each.row)?
            };
            self.host(each, named.clone());
            if let Some(row) = named {
                hosts.insert((each.table.clone(), each.row.clone()), row);
            }
        }
        self.counted.owing += u64::try_from(owed.len()).unwrap_or(u64::MAX);
        let mut moved = false;
        let mut rooting: Rootings = BTreeMap::new();
        let mut born: Carriers = BTreeMap::new();
        for each in owed {
            let Some(row) = hosts.get(&(each.table.clone(), each.row.clone())) else {
                continue;
            };
            let name = (each.table.clone(), row.clone());
            let unfiled = value::Minted::decode(&name.1).is_some()
                && crate::sealer::hosted(store, &name.0, &name.1)?.is_none();
            // docs/spec/sync/keys.yaml, Borne
            if !each.removed
                && each.user == self.user
                && let Some(carrier) = Self::carrier(
                    store,
                    (&each.table, &each.row),
                    (&each.members, &each.member),
                )?
            {
                if carrier.0 == each.table {
                    born.insert(name.clone(), carrier);
                } else {
                    born.entry(name.clone()).or_insert(carrier);
                }
            }
            let audience = self.audiences.hold(&name, Tended::kept);
            // docs/spec/sync/keys.yaml, Rooted; docs/spec/fields/sealed.yaml, Unkeyed
            if audience.found == Found::Asked && unfiled {
                audience.found = Found::Unrooted;
                self.unrooted_rows.insert(name.clone());
            }
            if each.removed {
                let gone = !each.members.is_empty() && gone(store, &each.members, &each.member)?;
                moved |= self.remove(entropy, &name, each, gone).unwrap_or(false);
                continue;
            }
            // docs/spec/sync/keys.yaml, Added; docs/spec/storage/ids.md, Settled
            if !each.members.is_empty()
                && (deleted(store, &each.members, &each.member)?
                    || self.delivered_deleted(store, &name, &each)?)
            {
                self.pay(each);
                continue;
            }
            // docs/spec/sync/keys.yaml, Sealer
            let sealer = self.sealers.contains(&each.members);
            let Some(member) = self.member(&each.user, sealer) else {
                continue;
            };
            let resolve = |table: &str, row: &str| {
                hosts
                    .get(&(table.to_owned(), row.to_owned()))
                    .cloned()
                    .or_else(|| self.hosted(table, row))
            };
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            let in_flight = self.rooting(&name);
            match (&audience.found, &audience.ring.log) {
                (Found::Unrooted, _) if audience.ring.entries.is_empty() && !in_flight => {
                    // docs/spec/sync/keys.yaml, Added; docs/spec/fields/sealed.yaml, Audience
                    if (sealer || self.direct(&member.0))
                        && let Some(keyed) = self.keyed_row(store, (&name.0, &name.1), each.push)?
                    {
                        rooting
                            .entry((name, keyed))
                            .or_default()
                            .push((member, each));
                    }
                }
                (_, Some(log)) => {
                    if !audience.ring.settled(log.length()) {
                        continue;
                    }
                    let named = audience.ring.name().cloned();
                    let current = |root: &Digest| {
                        named
                            .as_ref()
                            .is_some_and(|named| log.rooted(named, root).is_ok())
                    };
                    // docs/spec/sync/keys.yaml, Added, Invited
                    if member.0 == account && !current(&account) {
                        continue;
                    }
                    // docs/spec/sync/keys.yaml, Owed
                    let since = log.admitted(&member.0).is_some_and(|(_, at)| at >= each.at)
                        || log.removed(&member.0).is_some_and(|at| at >= each.at);
                    let joined = if sealer {
                        log.sealer(&member.0).is_some() || since
                    } else {
                        current(&member.0) || since
                    };
                    // docs/spec/sync/keys.yaml, Trusted
                    if joined {
                        self.pay(each);
                        continue;
                    }
                    if log.rooted(&audience_name(&name), &account).is_ok()
                        && !self.vouched(&name, log, &account, &resolve)
                    {
                        self.owed.bar(&name);
                        continue;
                    }
                    // docs/spec/sync/keys.yaml, Generation
                    let keyless =
                        matches!(audience.ring.name(), Some(Name::Row { keyed: false, .. }));
                    let unopened = audience.opened.is_empty() && !keyless;
                    if unopened {
                        if !current(&account) {
                            self.pay(each);
                        }
                        continue;
                    }
                    let id = match log.key() {
                        Some((id, _)) => Some(*id),
                        None if keyless => None,
                        None => continue,
                    };
                    // docs/spec/sync/keys.yaml, Added
                    let via = if sealer {
                        Some(Vec::new())
                    } else {
                        named
                            .as_ref()
                            .and_then(|named| self.fitting(log, named, &member.0))
                    };
                    let Some(via) = via else {
                        self.owed.trust(&name);
                        continue;
                    };
                    moved |= self
                        .join(
                            entropy,
                            &name,
                            (member, sealer),
                            (id.as_ref(), via),
                            Some(each),
                        )
                        .unwrap_or(false);
                }
                _ => {}
            }
        }
        Ok(self.root_owed(entropy, account, (rooting, born)) || moved)
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn carries(&self, name: &(String, String), resolve: Resolve<'_>) -> bool {
        let unfiled = |table: &str, row: &str| {
            value::Minted::decode(row).is_some() && resolve(table, row).is_none()
        };
        self.owed.about(name).any(|owed| {
            #[cfg(feature = "counters")]
            self.carrying.set(self.carrying.get() + 1);
            self.joins(owed, name, resolve)
                && (unfiled(&owed.table, &owed.row) || unfiled(&owed.members, &owed.member))
        })
    }

    /// docs/spec/sync/keys.yaml, Unfiled, Withheld
    #[must_use]
    pub(crate) fn sends(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Borne
    #[must_use]
    pub(crate) fn signs(&self) -> bool {
        self.account.is_some()
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn borne(
        &self,
        store: &storage::Step<'_>,
        queue: &crate::sealer::queue::Queue,
    ) -> Result<Option<Barred>, StorageError> {
        // docs/spec/storage/outbox.md, Seals
        for (root, (table, row)) in &self.borne {
            if matches!(self.signing.get(root), Some(Signed::Asked(_)))
                && unfiled_row(store, table, row)?
            {
                return Ok(Some(Barred::Every));
            }
        }
        if self.account.is_none() {
            // docs/spec/storage/outbox.md, Seals
            let mut carriers = BTreeSet::new();
            for root in self.replayed.roots.keys() {
                if let Some(carrier) = self.borne.get(root)
                    && unfiled_row(store, &carrier.0, &carrier.1)?
                {
                    carriers.insert(carrier);
                }
            }
            if carriers.is_empty() {
                return Ok(None);
            }
            return Ok((queue.inserting(&carriers))
                .and_then(|seq| u64::try_from(seq).ok())
                .map(Barred::From));
        }
        for each in self.owed.of(&self.user) {
            if each.removed || !queue.holds(&(each.members.clone(), each.member.clone())) {
                continue;
            }
            let name = (
                each.table.clone(),
                crate::sealer::named(store, &each.table, &each.row)?
                    .unwrap_or_else(|| each.row.clone()),
            );
            if !self.root_signed(&name) {
                return Ok(Some(Barred::From(each.push)));
            }
        }
        Ok(None)
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn root_signed(&self, name: &(String, String)) -> bool {
        self.rooting(name)
            || self.audiences.get(name).is_some_and(|audience| {
                audience.found == Found::Refused
                    || audience.ring.log.is_some()
                    || !audience.ring.entries.is_empty()
            })
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn carrier(
        store: &storage::Step<'_>,
        (table, row): (&str, &str),
        (members, member): (&str, &str),
    ) -> Result<Option<(String, String)>, StorageError> {
        Ok(if unfiled_row(store, table, row)? {
            Some((table.to_owned(), row.to_owned()))
        } else if unfiled_row(store, members, member)? {
            Some((members.to_owned(), member.to_owned()))
        } else {
            None
        })
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/runtime/limits/transactions.yaml, Replay
    pub(crate) fn borne_by(
        &self,
        store: &storage::Step<'_>,
        (rows, seated): (&[(String, String)], &[crate::sealer::Seat]),
        inserted: &dyn Fn(&(String, String)) -> bool,
    ) -> Result<usize, StorageError> {
        if !self.signs() {
            return Ok(0);
        }
        let mut audiences: BTreeSet<(String, String)> = rows
            .iter()
            .filter(|name| {
                self.audiences
                    .get(*name)
                    .and_then(|audience| audience.root())
                    .and_then(|root| self.borne.get(&root))
                    == Some(*name)
            })
            .cloned()
            .collect();
        for seat in seated {
            if seat.user != self.user {
                continue;
            }
            let (audience, membership) = (&seat.audience, &seat.membership);
            let Some(carrier) = Self::carrier(
                store,
                (&audience.0, &audience.1),
                (&membership.0, &membership.1),
            )?
            else {
                continue;
            };
            if !inserted(&carrier) {
                continue;
            }
            let name = (
                audience.0.clone(),
                crate::sealer::named(store, &audience.0, &audience.1)?
                    .unwrap_or_else(|| audience.1.clone()),
            );
            if carrier.0 == audience.0 || !self.root_signed(&name) {
                audiences.insert(name);
            }
        }
        Ok(audiences.len())
    }

    /// docs/spec/fields/sealed.yaml, Audience; docs/spec/storage/outbox.md, Hidden
    fn keyed_row(
        &self,
        store: &storage::Step<'_>,
        (table, row): (&str, &str),
        push: u64,
    ) -> Result<Option<bool>, StorageError> {
        let Some((field, keyed)) = self.keyed_tables.get(table) else {
            return Ok(Some(true));
        };
        if let Some(doc) =
            crate::handlers::ids::at(store, table, row, |doc| store.documents().image(doc))?
        {
            return Ok(Some(doc.get(field) == Some(keyed)));
        }
        let queued = store
            .writes()
            .after(push.checked_sub(1))?
            .filter(|(seq, _)| *seq == push);
        Ok(queued.and_then(|(_, queued)| {
            queued
                .push
                .after_images
                .iter()
                .find_map(|image| match image {
                    storage::push::Image::Value {
                        table: written,
                        row_id,
                        value,
                        ..
                    } if written == table && row_id == row => Some(value.get(field) == Some(keyed)),
                    _ => None,
                })
        }))
    }

    /// docs/spec/sync/keys.yaml, Hosted; docs/spec/sync/sealer.yaml, Asked
    pub(super) fn unmint(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        let mut retired = Vec::new();
        self.counted.unminting += u64::try_from(self.unrooted_rows.len()).unwrap_or(u64::MAX);
        let mut standing = std::collections::BTreeSet::new();
        for name in std::mem::take(&mut self.unrooted_rows) {
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            if audience.root().is_some()
                || audience.found != Found::Unrooted
                || audience.valued()
                || value::Minted::decode(&name.1).is_none()
            {
                continue;
            }
            let held = !audience.ring.entries.is_empty()
                || audience.ring.proposed.is_some()
                || audience.staging.is_some()
                || self.sought.contains(&name)
                || self.rooting(&name);
            if !held
                && crate::handlers::ids::at(store, &name.0, &name.1, |doc| {
                    store.documents().image(doc)
                })?
                .is_none()
            {
                retired.push(name);
            } else {
                standing.insert(name);
            }
        }
        self.unrooted_rows = standing;
        for name in &retired {
            self.audiences.remove(name);
            self.behind.remove(name);
            self.wanted.remove(name);
        }
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Owes
    pub(super) fn root_owed(
        &mut self,
        entropy: &mut Entropy,
        account: Digest,
        (rooting, born): (Rootings, Carriers),
    ) -> bool {
        let mut moved = false;
        // docs/spec/sync/keys.yaml, Ordered; docs/spec/sync/sealer.yaml, Owes
        for ((name, keyed), members) in rooting {
            // docs/spec/sync/keys.yaml, Borne
            let Some(carrier) = born.get(&name) else {
                continue;
            };
            let (members, owed): (Vec<Grantee>, Vec<Owed>) = members.into_iter().unzip();
            let staged: Vec<Debt> = owed.iter().map(owing).collect();
            let before = self.appended;
            if let Ok(root) =
                self.root_audience(entropy, (&name, keyed), account, &members, owed, None)
            {
                if let Some(root) = root {
                    self.bear(root, &carrier.clone(), before);
                }
                for each in &staged {
                    self.lift(each);
                }
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(super) fn delivered_deleted(
        &self,
        store: &storage::Step<'_>,
        name: &(String, String),
        owed: &Owed,
    ) -> Result<bool, StorageError> {
        let member = crate::sealer::named(store, &owed.members, &owed.member)?;
        Ok(self
            .deleted
            .get(&(name.0.clone(), name.1.clone(), owed.user.clone()))
            .is_some_and(|deleted| {
                deleted.member == owed.member || member.as_deref() == Some(deleted.member.as_str())
            }))
    }
}

/// docs/spec/sync/keys.yaml, Borne
pub(crate) fn unfiled_row(
    store: &storage::Step<'_>,
    table: &str,
    row: &str,
) -> Result<bool, StorageError> {
    Ok(value::Minted::decode(row).is_some() && crate::sealer::hosted(store, table, row)?.is_none())
}
