//! docs/spec/sync/keys.yaml, Ordered

use super::{
    APPEND, BTreeSet, Debt, Digest, Entry, Filed, Generation, Held, Hex, Holder, KEY_ID, Key,
    KeyringOwed, KeyringProposed, KeyringWrap, Keys, Log, Name, Object, Op, Owed, Proposed,
    Resolve, Rooted, STAGED, Sent, Settled, Signed, Unopened, Value, Wraps, bytes_of, fixed, owing,
    settled, staging, text, wrap_of,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Sender
    pub(super) fn uncovered(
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
            return Unopened::Unloaded;
        }
        Unopened::Unheld("signer's log")
    }

    /// docs/spec/sync/keys.yaml, Held
    pub(super) fn unkeyed(&self) -> Option<bool> {
        if self.account.is_some() {
            return None;
        }
        match self.opening() {
            Some(root) => Some(self.account_wraps.get(&root).is_some_and(Wraps::answered)),
            None => Some(match &*self.found {
                None => false,
                Some(roots) if roots.is_empty() => self.halted().is_some(),
                Some(roots) => roots
                    .iter()
                    .all(|root| self.holdings.accounts.contains_key(root)),
            }),
        }
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(crate) fn owe(&mut self, owed: Owed) {
        if owed.user != self.user {
            self.users.entry(owed.user.clone()).or_insert(None);
        }
        if owed.removed {
            let mut from = owing(&owed);
            from.0 = true;
            from.6 = 0;
            let cancelled: Vec<Debt> = self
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

    /// docs/spec/sync/keys.yaml, Added
    pub(super) fn names(&self, name: &(String, String), user: &str) -> Option<bool> {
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

    /// docs/spec/sync/keys.yaml, Trusted
    pub(crate) fn owed_rows<'a>(&'a self, table: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.owed
            .values()
            .filter(move |owed| owed.table == table)
            .map(|owed| owed.row.as_str())
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(crate) fn length(&self, table: &str, row: Option<String>) -> u64 {
        row.and_then(|row| self.audiences.get(&(table.to_owned(), row)))
            .and_then(|audience| audience.ring.log.as_ref())
            .map_or_default(Log::length)
    }

    /// docs/spec/sync/sealer.yaml, Owes
    pub(crate) fn settles(&self, removed: bool, member: &str, user: &str, push: u64) -> bool {
        self.settled
            .contains_key(&(removed, member.to_owned(), user.to_owned(), push))
    }

    /// docs/spec/sync/sealer.yaml, Owes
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

    /// docs/spec/sync/sealer.yaml, Owes
    pub(super) fn reowe(&mut self, owed: Vec<Owed>) {
        for each in owed {
            self.lodge(each);
        }
    }

    pub(super) fn lodge(&mut self, owed: Owed) {
        self.need(&(owed.table.clone(), owed.row.clone()));
        self.owed.insert(owing(&owed), owed);
    }

    pub(super) fn lift(&mut self, key: &Debt) -> Option<Owed> {
        self.owed.remove(key)
    }

    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/sync/sealer.yaml, Owes
    pub(super) fn pay(&mut self, mut owed: Owed) {
        self.lift(&owing(&owed));
        owed.settled = true;
        self.settled.insert(settled(&owed), owed.clone());
        self.unkept.owed.push(owed);
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(super) fn readd(&mut self, removed: &Owed, length: u64) {
        let from: Debt = (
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

    pub(super) fn append(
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

    /// docs/spec/sync/keys.yaml, Paged
    pub(super) fn paged(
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

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn sent_call(&self, id: u64) -> Option<&remote::KeyringAppend> {
        let at = self.appends.partition_point(|append| append.id < id);
        self.appends.get(at).filter(|append| append.id == id)
    }

    pub(super) fn sent(&mut self, args: Object) -> u64 {
        self.sent_to(APPEND, args)
    }

    pub(super) fn sent_to(&mut self, path: &'static str, args: Object) -> u64 {
        self.appended += 1;
        self.appends.push(remote::KeyringAppend {
            id: self.appended,
            path,
            args,
            carried: None,
        });
        self.appended
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn hold(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get(name) else {
            return;
        };
        let (Some(root), Some(proposed)) = (audience.ring.root(), &audience.ring.proposed) else {
            return;
        };
        let Sent::Out(id) = proposed.sent else {
            return;
        };
        let Some(append) = self
            .sent_call(id)
            .map(|append| Value::Object(append.args.clone()).encode())
        else {
            return;
        };
        let staged: Vec<Vec<u8>> = proposed
            .generation
            .staging()
            .into_iter()
            .flat_map(|staging| staging.pages.keys())
            .filter_map(|page| self.sent_call(*page))
            .map(|each| Value::Object(each.args.clone()).encode())
            .collect();
        self.counted.rooting += 1 + u64::try_from(staged.len()).unwrap_or(u64::MAX);
        self.unkept.answered.remove(&root);
        self.unkept.proposed.insert(
            root,
            KeyringProposed {
                root,
                append,
                entries: proposed.entries.clone(),
                owed: proposed.owed.clone(),
                staged,
            },
        );
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn answered_proposal(&mut self, root: Digest) {
        self.unkept.proposed.remove(&root);
        self.unkept.answered.insert(root);
    }

    /// docs/spec/sync/keys.yaml, Paged
    fn own_wrap(
        &self,
        root: Digest,
        id: [u8; KEY_ID],
        calls: &mut dyn Iterator<Item = &Object>,
    ) -> Option<(Key, Holder, KeyringWrap)> {
        let (account, holder) = self
            .account
            .as_ref()
            .map(|account| (account.root, &account.opened.1))?;
        let row = calls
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
    }

    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/sync/sealer.yaml, Turn
    pub(super) fn hold_root(&mut self, rooted: &Rooted) {
        let Some((last, staged)) = rooted.calls.split_last().filter(|_| rooted.name.is_some())
        else {
            return;
        };
        let root = rooted.root;
        self.counted.rooting += 1;
        self.unkept.answered.remove(&root);
        self.unkept.proposed.insert(
            root,
            KeyringProposed {
                root,
                append: Value::Object(last.clone()).encode(),
                entries: rooted.entries.clone(),
                owed: rooted.owed.clone(),
                staged: staged
                    .iter()
                    .map(|call| Value::Object(call.clone()).encode())
                    .collect(),
            },
        );
    }

    /// docs/spec/sync/keys.yaml, Ordered, Hosted
    pub(super) fn reroot_held(
        &mut self,
        proposed: Vec<KeyringProposed>,
        resolve: Resolve<'_>,
    ) -> Vec<KeyringProposed> {
        let mut rest = Vec::with_capacity(proposed.len());
        for kept in proposed {
            let first = kept
                .entries
                .first()
                .and_then(|entry| seal::read(&entry.bytes, Entry::decode).ok());
            match first {
                Some(entry) if matches!(entry.body.op, Op::Root { .. }) => {
                    self.rerooted(kept, resolve);
                }
                _ => rest.push(kept),
            }
        }
        rest
    }

    /// docs/spec/sync/keys.yaml, Ordered, Hosted
    fn rerooted(&mut self, kept: KeyringProposed, resolve: Resolve<'_>) {
        let KeyringProposed {
            root,
            append,
            entries,
            owed,
            staged,
        } = kept;
        let calls = kept_calls(&staged, &append);
        let decoded: Vec<Entry> = entries
            .iter()
            .map_while(|entry| seal::read(&entry.bytes, Entry::decode).ok())
            .collect();
        let (Some(calls), Some(first), Some(last), true) = (
            calls,
            decoded.first(),
            decoded.last(),
            decoded.len() == entries.len(),
        ) else {
            return self.answered_proposal(root);
        };
        let (
            Op::Root {
                name: Name::Row { table, row, keyed },
                ..
            },
            Ok(digest),
            Ok(tip),
        ) = (&first.body.op, first.digest(), last.digest())
        else {
            return self.answered_proposal(root);
        };
        if digest != root {
            return self.answered_proposal(root);
        }
        let name = (table.clone(), row.clone());
        // docs/spec/sync/keys.yaml, Borne
        let unfiled = |table: &str, row: &str| {
            value::Minted::decode(row).is_some() && resolve(table, row).as_deref() == Some(row)
        };
        let carrier = if unfiled(table, row) {
            Some(name.clone())
        } else {
            owed.iter()
                .find(|each| {
                    !each.removed && each.user == self.user && unfiled(&each.members, &each.member)
                })
                .map(|each| (each.members.clone(), each.member.clone()))
        };
        if let Some(carrier) = carrier {
            self.borne.insert(root, carrier);
        }
        let key = decoded.iter().find_map(|entry| match &entry.body.op {
            Op::Key { id, .. } => Some(*id),
            _ => None,
        });
        let opened = key.and_then(|id| self.own_wrap(root, id, &mut calls.iter()));
        if *keyed && opened.is_none() {
            return self.answered_proposal(root);
        }
        // docs/spec/sync/keys.yaml, Hosted; docs/spec/fields/sealed.yaml, Unkeyed
        let installed = (!*keyed || value::Minted::decode(row).is_some()).then(|| Rooted {
            name: Some(name.clone()),
            root,
            tip,
            entries: entries.clone(),
            opened: opened
                .as_ref()
                .and_then(|(key, _, wrap)| Some((key.clone(), key.holder().ok()?, wrap.clone()))),
            owed: Vec::new(),
            calls: Vec::new(),
        });
        self.hold_signed(Signed::Asked(Rooted {
            name: Some(name),
            root,
            tip,
            entries,
            opened,
            owed,
            calls,
        }));
        if installed.is_some_and(|installed| self.rooted(installed).is_err()) {
            self.unsign(&root);
            self.answered_proposal(root);
        }
    }

    /// docs/spec/sync/sealer.yaml, Owes
    pub(super) fn reowe_held(&mut self, owes: Vec<KeyringOwed>, proposed: Vec<KeyringProposed>) {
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
        // docs/spec/sync/keys.yaml, Ordered
        let rooting: Vec<Debt> = self
            .rootings()
            .flat_map(|rooting| rooting.owed.iter().map(owing))
            .collect();
        for debt in rooting {
            self.lift(&debt);
        }
        self.unkept.owed.clear();
        for each in proposed {
            self.restore(each);
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn restore(&mut self, kept: KeyringProposed) {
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
            .map_while(|entry| seal::read(&entry.bytes, Entry::decode).ok())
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
        // docs/spec/sync/keys.yaml, Paged
        let rekeyed =
            rekeys.and_then(|id| self.own_wrap(root, id, &mut staged.iter().chain([&args])));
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
        let first = self.appended + 1;
        // docs/spec/sync/keys.yaml, Paged
        for page in staged {
            self.sent(page);
        }
        let id = self.sent(args);
        self.proposals.insert(id, root);
        let calls = self.calls_since(first);
        if let Some(audience) = self.audience(&root) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(id),
                calls,
                prev,
                tip,
                length,
                entries,
                owed,
                generation: if rekeys.is_some() {
                    Generation::Fresh(rekeyed)
                } else {
                    Generation::Kept
                },
            });
        }
    }
}

/// docs/spec/sync/keys.yaml, Ordered
pub(crate) fn kept_calls(staged: &[Vec<u8>], append: &[u8]) -> Option<Vec<Object>> {
    staged
        .iter()
        .map(Vec::as_slice)
        .chain([append])
        .map(|call| match Value::decode(call) {
            Ok(Value::Object(call)) => Some(call),
            _ => None,
        })
        .collect()
}
