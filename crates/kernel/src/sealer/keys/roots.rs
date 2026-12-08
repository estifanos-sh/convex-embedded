//! Roots and accounts: the wrap rows, the root's own account and its members.

use super::{
    Account, Anchor, Audience, BTreeMap, Code, Digest, EmbeddedStore, Entropy, Entry, Failure,
    Found, Hex, Holdings, Joining, KEY_ID, Key, KeyringRecipient, KeyringUnsent, KeyringWrap, Keys,
    Kind, Log, Member, Name, Object, Op, Ordered, Owed, Owing, Recipient, Ring, Rooting, Value,
    Wrap, deleted, encoded, gone, keyed, kind_byte, kind_name, owing, rescuer, text,
};

impl Keys {
    /// Appends this device's sender record `unsent`, `bytes`, again until the deployment answers.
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
        self.unsent.insert(appended, unsent.clone());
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

    /// Signs `ops` onto `entries` from `prev`, an audience's at `anchor`, answering each entry's
    /// bytes.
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

    /// [`Self::signed`], each op re-appending the entry of a succeeded log its `from` names
    /// (docs/spec/sync/keys.yaml, Reappended).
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

    /// docs/spec/sync/keys.yaml, Anchored: whether every verifier admits an entry this device
    /// signs on the audience `log` at `anchor`, its account `own`'s log as it holds it: the anchor
    /// behind no entry of its account the audience holds, its account's log holding the generation
    /// the audience's newest `Key` wraps it at, and that generation admitting this device; until
    /// its own log is read so far it signs nothing there, so it never signs an entry every
    /// verifier refuses and holds against it (Split).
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

    /// docs/spec/sync/keys.yaml, Anchored: this device's account log `root` as it holds it
    /// verified, which every audience entry it signs names.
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
        }
    }

    /// The root this device's account record would carry, known before it is appended, for its
    /// signature is deterministic (docs/spec/sync/keys.yaml, Recovery).
    pub(super) fn account_root(&self) -> Result<Digest, seal::SealError> {
        Entry::signed(&self.device, [0; 32], None, self.account_op())?.digest()
    }

    /// docs/spec/sync/keys.yaml, Unlocked: the refusal that ended this device's wait on its own
    /// account's root while it holds none, with nothing left to come that would root it.
    pub(super) fn halted(&self) -> Option<&Failure> {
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
    pub(super) fn rooted(&mut self, rooting: Rooting) -> Result<(), seal::SealError> {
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
    pub(super) fn add(&mut self, store: &EmbeddedStore, entropy: &mut Entropy) -> bool {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let owed: Vec<Owed> = self.owed.values().cloned().collect();
        self.counted.owing += u64::try_from(owed.len()).unwrap_or(u64::MAX);
        let mut moved = false;
        let mut rooting: BTreeMap<(String, String), Vec<(Joining, Owed)>> = BTreeMap::new();
        for each in owed {
            let Some(row) = crate::sealer::hosted(store, &each.table, &each.row) else {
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
            let resolve = |table: &str, row: &str| crate::sealer::hosted(store, table, row);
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
    pub(super) fn root_owed(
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
    pub(super) fn delivered_deleted(
        &self,
        store: &EmbeddedStore,
        name: &(String, String),
        owed: &Owed,
    ) -> bool {
        let member = crate::sealer::hosted(store, &owed.members, &owed.member);
        self.deleted
            .get(&(name.0.clone(), name.1.clone(), owed.user.clone()))
            .is_some_and(|deleted| {
                deleted.member == owed.member || member.as_deref() == Some(deleted.member.as_str())
            })
    }
}
