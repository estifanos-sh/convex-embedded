//! docs/spec/sync/keys.yaml, Rooted, Recovery

use storage::StorageError;

use super::{
    Account, Anchor, Audience, BTreeMap, Code, Debt, Digest, Entropy, Entry, Failure, Found,
    Grantee, Hex, Holdings, KEY_ID, Key, KeyringEntry, KeyringRecipient, KeyringUnsent,
    KeyringWrap, Keys, Kind, Log, Member, Name, Object, Op, Ordered, Owed, Proposed, Recipient,
    Rooted, Sent, Signed, Successor, Value, Wrap, Wrapped, deleted, encoded, gone, keyed,
    kind_byte, kind_name, owing, rescuer, text,
};

/// docs/spec/sync/keys.yaml, Rooted, Generation
type Rootings = BTreeMap<((String, String), bool), Vec<(Grantee, Owed)>>;
/// docs/spec/sync/keys.yaml, Borne
type Carriers = BTreeMap<(String, String), (String, String)>;

/// docs/spec/sync/keys.yaml, Borne
pub(crate) enum Barred {
    Every,
    From(u64),
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn send(&mut self, unsent: &KeyringUnsent, bytes: Vec<u8>) {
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
        // docs/spec/sync/keys.yaml, Borne
        if let Some(carrier) = self.borne.get(&unsent.root) {
            let carrier = carrier.clone();
            for append in self.appends.iter_mut().filter(|each| each.id == appended) {
                append.carried = Some(carrier.clone());
            }
        }
        self.unsent.insert(appended, unsent.clone());
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn bear(
        &mut self,
        name: &(String, String),
        carrier: &(String, String),
        before: u64,
    ) {
        let mut bore = false;
        for append in self.appends.iter_mut().filter(|each| each.id > before) {
            append.carried = Some(carrier.clone());
            bore = true;
        }
        if let Some(root) = self.audiences.get(name).and_then(Audience::root)
            && bore
        {
            self.borne.insert(root, carrier.clone());
        }
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn borne_alone(&self) -> bool {
        self.unsent
            .values()
            .all(|unsent| self.borne.contains_key(&unsent.root))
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

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn signed(
        &self,
        entries: &mut Vec<Entry>,
        anchor: Option<&Anchor>,
        ops: Vec<Op>,
    ) -> Result<Vec<Vec<u8>>, seal::SealError> {
        self.carried(
            entries,
            anchor,
            ops.into_iter().map(|op| (op, None)).collect(),
        )
    }

    /// docs/spec/sync/keys.yaml, Reappended
    pub(super) fn carried(
        &self,
        entries: &mut Vec<Entry>,
        anchor: Option<&Anchor>,
        ops: Vec<(Op, Option<Anchor>)>,
    ) -> Result<Vec<Vec<u8>>, seal::SealError> {
        let mut out = Vec::with_capacity(ops.len());
        for (op, from) in ops {
            let prev = match entries.last() {
                Some(last) => last.digest()?,
                None => [0; 32],
            };
            let entry = Entry::reappended(&self.device, prev, anchor.cloned(), op, from)?;
            out.push(encoded(&entry, Entry::encode));
            entries.push(entry);
        }
        Ok(out)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn admits(&self, log: &Log, own: &Digest, anchor: &Anchor) -> bool {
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

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn position(&self, root: &Digest) -> Result<Anchor, seal::SealError> {
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::anchor)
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
                    public: Some(rescue_public.clone()),
                },
                Op::Key {
                    id: *key.id(),
                    recipient: holder.published().clone(),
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
        let wrap = seal::wrap(entropy, &root, self.device.holder().published(), &key)?;
        let rescue_wrap = seal::wrap(entropy, &root, &rescue_public, &key)?;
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
        let calls = self.calls_since(appended);
        self.sign(
            appended,
            Rooted {
                name: None,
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
        let Some(name) = name else {
            let Some((key, holder, wrap)) = opened else {
                return Err(seal::SealError::Malformed("an account root's key"));
            };
            let opened = (key, holder);
            // docs/spec/sync/keys.yaml, Condition
            let ring = self.rings.entry(root).or_default();
            if ring.entries.is_empty() {
                for entry in &entries {
                    ring.push(entry.clone())?;
                }
                self.holdings
                    .accounts
                    .insert(root, Log::verify(&ring.entries, &Holdings::default())?);
                self.holdings.index(&root, 0);
                ring.kept = ring.stored.len();
                self.logs.entry(self.user.clone()).or_default().insert(root);
                self.unkept.logs.push((root, entries));
            }
            self.unkept.wraps.push(wrap);
            self.account = Some(Account {
                root,
                opened,
                older: BTreeMap::new(),
            });
            return Ok(());
        };
        let held = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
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
            rekeyed: None,
            rekeys: false,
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

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over every owed membership, each the root, removal, pending or add it owes"
    )]
    pub(super) fn add(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
    ) -> Result<bool, StorageError> {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let owed: Vec<Owed> = self.owed.values().cloned().collect();
        let mut hosts: BTreeMap<(String, String), String> = BTreeMap::new();
        for each in &owed {
            if let Some(row) = crate::sealer::named(store, &each.table, &each.row)? {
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
                && unfiled_row(store, &each.members, &each.member)?
            {
                born.entry(name.clone())
                    .or_insert_with(|| (each.members.clone(), each.member.clone()));
            }
            let audience = self
                .audiences
                .entry(name.clone())
                .or_insert_with(Audience::new);
            // docs/spec/sync/keys.yaml, Rooted; docs/spec/fields/sealed.yaml, Unkeyed
            if audience.found == Found::Asked && unfiled {
                audience.found = Found::Unrooted;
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
            let resolve =
                |table: &str, row: &str| hosts.get(&(table.to_owned(), row.to_owned())).cloned();
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            let in_flight = self.rooting(&name);
            match (&audience.found, &audience.ring.log) {
                (Found::Unrooted, _) if audience.ring.entries.is_empty() && !in_flight => {
                    // docs/spec/sync/keys.yaml, Added; docs/spec/fields/sealed.yaml, Audience
                    if (sealer || self.direct(&member.0))
                        && let Some(keyed) = self.keyed_row(store, &name.0, &name.1)?
                    {
                        rooting
                            .entry((name, keyed))
                            .or_default()
                            .push((member, each));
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
                    // docs/spec/sync/keys.yaml, Added, Invited
                    if member.0 == account && !current(&account) {
                        continue;
                    }
                    // docs/spec/sync/keys.yaml, Added
                    let since = log.admitted(&member.0).is_some_and(|(_, at)| at >= each.at)
                        || log.removed(&member.0).is_some_and(|at| at >= each.at);
                    let joined = if sealer {
                        log.sealer(&member.0).is_some() || since
                    } else {
                        current(&member.0) || since
                    };
                    // docs/spec/sync/keys.yaml, Generation
                    let keyless =
                        matches!(audience.ring.name(), Some(Name::Row { keyed: false, .. }));
                    let unopened = audience.opened.is_empty() && !keyless;
                    let waiting = unopened && current(&account) && !joined;
                    if joined || unopened {
                        if !waiting {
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
    pub(crate) fn borne(&self, store: &storage::Step<'_>) -> Result<Option<Barred>, StorageError> {
        if self.account.is_none() {
            return Ok(None);
        }
        if self
            .borne
            .keys()
            .any(|root| matches!(self.signing.get(root), Some(Signed::Asked(_))))
        {
            return Ok(Some(Barred::Every));
        }
        let mut oldest: Option<u64> = None;
        for each in self.owed.values() {
            if each.removed
                || each.user != self.user
                || oldest.is_some_and(|oldest| oldest <= each.push)
                || !unfiled_row(store, &each.members, &each.member)?
            {
                continue;
            }
            let name = (
                each.table.clone(),
                crate::sealer::named(store, &each.table, &each.row)?
                    .unwrap_or_else(|| each.row.clone()),
            );
            let signed = self.rooting(&name)
                || self.audiences.get(&name).is_some_and(|audience| {
                    audience.found == Found::Refused
                        || audience.ring.log.is_some()
                        || !audience.ring.entries.is_empty()
                });
            if !signed {
                oldest = Some(each.push);
            }
        }
        Ok(oldest.map(Barred::From))
    }

    /// docs/spec/fields/sealed.yaml, Audience
    fn keyed_row(
        &self,
        store: &storage::Step<'_>,
        table: &str,
        row: &str,
    ) -> Result<Option<bool>, StorageError> {
        let Some((field, keyed)) = self.keyed_tables.get(table) else {
            return Ok(Some(true));
        };
        Ok(store
            .doc()
            .image(table, row)?
            .map(|doc| doc.get(field) == Some(keyed)))
    }

    /// docs/spec/sync/keys.yaml, Hosted
    pub(super) fn name_hosted(&mut self, store: &storage::Step<'_>) -> Result<bool, StorageError> {
        let device = self.device.key();
        let mut naming: Vec<((String, String), String)> = Vec::new();
        for (name, audience) in &self.audiences {
            let Some(log) = audience.ring.log.as_ref() else {
                continue;
            };
            let Some(Name::Row { table, row, .. }) = audience.ring.name() else {
                continue;
            };
            let signer = audience.ring.entries.first().map(|entry| entry.body.signer);
            if log.hosted().is_some()
                || signer != Some(device)
                || audience.ring.proposed.is_some()
                || !audience.ring.settled(log.length())
                || audience
                    .ring
                    .root()
                    .is_some_and(|root| self.signing.contains_key(&root))
            {
                continue;
            }
            let Some(decoded) = value::RowId::decode(row) else {
                continue;
            };
            if let Some(hosted) = store.id().resolve(table, decoded)?.hosted()
                && hosted != *row
            {
                naming.push((name.clone(), hosted));
            }
        }
        let mut moved = false;
        for (name, hosted) in naming {
            moved |= self.named_row(&name, hosted).unwrap_or(false);
        }
        Ok(moved)
    }

    /// docs/spec/sync/keys.yaml, Hosted; docs/spec/sync/sealer.yaml, Asked
    pub(super) fn unmint(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        let mut retired = Vec::new();
        for (name, audience) in &self.audiences {
            if audience.root().is_some()
                || !audience.ring.entries.is_empty()
                || audience.ring.proposed.is_some()
                || audience.staging.is_some()
                || self.rooting(name)
                || value::Minted::decode(&name.1).is_none()
            {
                continue;
            }
            if crate::sealer::hosted(store, &name.0, &name.1)?.is_some()
                || store.doc().image(&name.0, &name.1)?.is_none()
            {
                retired.push(name.clone());
            }
        }
        for name in &retired {
            self.audiences.remove(name);
            self.behind.remove(name);
            self.wanted.remove(name);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Hosted
    fn named_row(
        &mut self,
        name: &(String, String),
        hosted: String,
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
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
        let anchor = self.position(&own)?;
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(&mut entries, Some(&anchor), vec![Op::Named { row: hosted }])?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a naming"))?
            .digest()?;
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, Vec::new(), Vec::new());
        self.proposals.insert(appended, root);
        let calls = self.calls_since(appended);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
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
        self.hold(name);
        Ok(true)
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
            let (members, owed): (Vec<Grantee>, Vec<Owed>) = members.into_iter().unzip();
            let staged: Vec<Debt> = owed.iter().map(owing).collect();
            let before = self.appended;
            if self
                .root_audience(entropy, (&name, keyed), account, &members, owed, None)
                .is_ok()
            {
                // docs/spec/sync/keys.yaml, Borne
                if let Some(carrier) = born.get(&name) {
                    self.bear(&name, &carrier.clone(), before);
                }
                for each in &staged {
                    self.lift(each);
                }
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Added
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
fn unfiled_row(store: &storage::Step<'_>, table: &str, row: &str) -> Result<bool, StorageError> {
    Ok(value::Minted::decode(row).is_some() && crate::sealer::hosted(store, table, row)?.is_none())
}

/// docs/spec/sync/keys.yaml, Borne
pub(super) fn queued(
    store: &storage::Step<'_>,
    (table, row): &(String, String),
) -> Result<bool, StorageError> {
    if !unfiled_row(store, table, row)? {
        return Ok(false);
    }
    let envelope = store.remote().envelope();
    let mut previous: Option<(i64, String)> = None;
    while let Some(queued) =
        envelope.whole(previous.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
    {
        if queued
            .push
            .inserts
            .iter()
            .any(|insert| insert.table == *table && insert.local_id == *row)
        {
            return Ok(true);
        }
        previous = Some((queued.push.commit_seq, queued.push.mutation_id));
    }
    Ok(false)
}
