//! docs/spec/sync/keys.yaml, Ordered

use crate::handlers::Appended;
use crate::sealer::Seatings;

use super::verify::awaited;

use super::{
    BTreeMap, BTreeSet, Debt, Digest, Entry, Filed, Generation, Held, Hex, Holder, KEY_ID, Key,
    KeyringOwed, KeyringProposed, KeyringRecipient, KeyringWrap, Keys, Log, Name, Object, Op, Owed,
    Proposed, Reheld, Resolve, Rooted, Rooter, Sent, Settled, Signed, Unopened, Value, Wraps,
    bytes_of, fixed, kind_byte, kind_named, owing, settled, staging, text, wrap_of,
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
        let name = (audience.0.to_owned(), audience.1.to_owned());
        if asking
            && log != *root
            && !self.holdings.read(&log)
            && !awaited(
                &mut self.waiting,
                &self.rings,
                &mut self.counted,
                log,
                &name,
            )
        {
            return Unopened::Unloaded;
        }
        Unopened::Unheld("signer's log")
    }

    /// docs/spec/sync/keys.yaml, Held
    pub(crate) fn unkeyed(&self) -> Option<bool> {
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

    /// docs/spec/sync/keys.yaml, Owed
    pub(crate) fn owe(&mut self, owed: Owed) {
        if owed.user != self.user {
            self.named_user(&owed.user);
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

    /// docs/spec/sync/keys.yaml, Owed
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
    pub(crate) fn root_name(&self, audience: &(String, String)) -> Option<String> {
        match self.audiences.get(audience)?.ring.name()? {
            Name::Row { row, .. } => Some(row.clone()),
            Name::Account { .. } => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(crate) fn owed_about(&self, name: &(String, String)) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        for owed in self.owed.about(name) {
            #[cfg(feature = "counters")]
            self.resolving.set(self.resolving.get() + 1);
            rows.push((owed.table.clone(), owed.row.clone()));
            if !owed.members.is_empty() {
                rows.push((owed.members.clone(), owed.member.clone()));
            }
        }
        rows
    }

    /// docs/spec/sync/keys.yaml, Owed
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
        let name = (owed.table.clone(), owed.row.clone());
        self.need(&name);
        self.seats.touch(&name);
        self.owed.insert(owed);
    }

    pub(super) fn lift(&mut self, key: &Debt) -> Option<Owed> {
        let (owed, hosted) = self.owed.remove(key)?;
        self.seats.touch(&(owed.table.clone(), owed.row.clone()));
        if let Some(hosted) = &hosted {
            self.seats.touch(&(owed.table.clone(), hosted.clone()));
        }
        // docs/spec/sync/keys.yaml, Trusted
        if !owed.removed && owed.user == self.user {
            self.owed.wake_row(&(owed.table.clone(), owed.row.clone()));
            if let Some(hosted) = hosted {
                self.owed.wake_row(&(owed.table.clone(), hosted));
            }
        }
        Some(owed)
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(crate) fn wake_row(&mut self, table: &str, row: &str) {
        self.owed.wake_row(&(table.to_owned(), row.to_owned()));
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(super) fn concerns(&self, answers: &[remote::KeyringAnswer]) -> Vec<Concern> {
        let rooted = |id: u64| {
            self.sent_call(id)
                .and_then(|call| call.args.get("root")?.as_str().and_then(fixed::<32>))
                .map(Concern::Root)
        };
        answers
            .iter()
            .filter_map(|answer| match answer {
                remote::KeyringAnswer::Read { read, .. } => match read {
                    remote::KeyringRead::Row { table, row } => {
                        Some(Concern::Row((table.clone(), row.clone())))
                    }
                    remote::KeyringRead::User(user) => Some(Concern::User(user.clone())),
                    remote::KeyringRead::Entries(ring)
                    | remote::KeyringRead::Past { ring, .. }
                    | remote::KeyringRead::Wrap(ring)
                    | remote::KeyringRead::Senders { ring, .. }
                    | remote::KeyringRead::Recipients { ring, .. }
                    | remote::KeyringRead::Link(ring)
                    | remote::KeyringRead::Rescue(ring) => Some(Concern::Root(*ring.as_bytes())),
                    remote::KeyringRead::Escrow(_)
                    | remote::KeyringRead::Find
                    | remote::KeyringRead::Page { .. }
                    | remote::KeyringRead::Published(_)
                    | remote::KeyringRead::Ring { .. } => None,
                },
                remote::KeyringAnswer::Appended { id, .. }
                | remote::KeyringAnswer::Unanswered { id } => rooted(*id),
                remote::KeyringAnswer::Restarted => Some(Concern::Every),
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Unpaid
    pub(super) fn concerned(&mut self, concerns: Vec<Concern>) {
        for concern in concerns {
            match concern {
                Concern::Row(name) => self.owed.wake_row(&name),
                Concern::User(user) => self.wake_user(&user),
                Concern::Root(root) => {
                    if let Some(name) = self.roots.get(&root) {
                        self.owed.wake_row(name);
                    }
                    let user = match self.rings.get(&root).and_then(|ring| ring.name()) {
                        Some(Name::Account { user }) => Some(user.clone()),
                        _ => None,
                    };
                    if let Some(user) = user {
                        self.wake_user(&user);
                    }
                }
                Concern::Every => self.owed.wake_all(),
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Unpaid
    pub(super) fn under(&mut self, under: Option<(Digest, u64)>) {
        self.owed.under(under);
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(super) fn owed_woken(&mut self) -> Vec<Owed> {
        self.owed.take()
    }

    /// docs/spec/storage/ids.md, Settled
    pub(super) fn host(&mut self, owed: &Owed, hosted: Option<String>) {
        if let Some(hosted) = &hosted {
            self.seats.touch(&(owed.table.clone(), hosted.clone()));
        }
        self.owed.host(&owing(owed), hosted);
    }

    /// docs/spec/storage/ids.md, Settled
    pub(super) fn hosted(&self, table: &str, row: &str) -> Option<String> {
        self.owed.hosted(table, row)
    }

    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/sync/sealer.yaml, Owes
    pub(super) fn pay(&mut self, mut owed: Owed) {
        let debt = owing(&owed);
        self.lift(&debt);
        self.owed.removing.remove(&(owed.push, debt));
        self.seats.touch(&(owed.table.clone(), owed.row.clone()));
        owed.settled = true;
        self.settled.insert(settled(&owed), owed.clone());
        self.unkept.owed.push(owed);
    }

    /// docs/spec/sync/keys.yaml, Requeued
    pub(super) fn readd(&mut self, removed: &Owed, length: u64) {
        self.seats
            .touch(&(removed.table.clone(), removed.row.clone()));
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
        replaces: Option<&Digest>,
        entries: Vec<Vec<u8>>,
        wraps: Vec<Value>,
        senders: Vec<Value>,
    ) -> u64 {
        self.appended += 1;
        let mut call = Object::with_capacity(5);
        if let Some(root) = root {
            call.insert("root", text(&Hex::encode(root)));
        }
        // docs/spec/sync/keys.yaml, Appended
        if let Some(replaces) = replaces {
            call.insert("replaces", text(&Hex::encode(replaces)));
        }
        call.insert(
            "entries",
            Value::Array(entries.into_iter().map(Value::Bytes).collect()),
        );
        call.insert("wraps", Value::Array(wraps));
        call.insert("senders", Value::Array(senders));
        self.sent(call)
    }

    /// docs/spec/sync/keys.yaml, Borne, Paged
    pub(super) fn cut(&mut self, root: &Digest, mut entries: Vec<Vec<u8>>, heads: usize) -> u64 {
        let mut adds = entries.split_off(heads.min(entries.len())).into_iter();
        let mut appended = self.append(None, None, entries, Vec::new(), Vec::new());
        loop {
            let page: Vec<Vec<u8>> = adds.by_ref().take(Appended::Page.rows()).collect();
            if page.is_empty() {
                return appended;
            }
            appended = self.append(Some(root), None, page, Vec::new(), Vec::new());
        }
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
        let (per, held) = (Appended::Staged.rows(), Appended::Key.rows());
        let removes: Vec<Vec<u8>> = if root.is_some() && entries.len() + wraps.len() > held {
            entries.drain(..removes.min(entries.len())).collect()
        } else {
            Vec::new()
        };
        let staged = if root.is_some() {
            wraps
                .len()
                .saturating_sub(held.saturating_sub(entries.len()).max(tail))
        } else {
            0
        };
        let stage = (Hex::encode(id), Hex::encode(&self.device.key()));
        let mut pages = Vec::with_capacity(staged.div_ceil(per) + removes.len().div_ceil(per));
        for run in removes.chunks(per) {
            let page = staging(root, &stage, Vec::new(), run.to_vec(), Vec::new());
            pages.push((self.sent(page), Vec::new()));
        }
        let mut wraps = wraps.into_iter();
        for at in (0..staged).step_by(per) {
            let (wrapped, wraps): (Vec<Digest>, Vec<Value>) =
                wraps.by_ref().take(per.min(staged - at)).unzip();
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
        self.sent_to(remote::KeyringWrite::Append, args)
    }

    pub(super) fn sent_to(&mut self, write: remote::KeyringWrite, args: Object) -> u64 {
        self.appended += 1;
        self.appends.push(remote::KeyringAppend {
            id: self.appended,
            write,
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
        let Some((last, staged)) = rooted
            .calls
            .split_last()
            .filter(|_| rooted.name.audience().is_some())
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
        (resolve, seated): (Resolve<'_>, &Seatings),
    ) -> Vec<KeyringProposed> {
        let mut rest = Vec::with_capacity(proposed.len());
        for kept in proposed {
            let first = kept
                .entries
                .first()
                .and_then(|entry| seal::read(&entry.bytes, Entry::decode).ok());
            match first {
                Some(entry) if matches!(entry.body.op, Op::Root { .. }) => {
                    self.rerooted(kept, (resolve, seated));
                }
                _ => rest.push(kept),
            }
        }
        rest
    }

    /// docs/spec/sync/keys.yaml, Ordered, Hosted
    fn rerooted(&mut self, kept: KeyringProposed, (resolve, seated): (Resolve<'_>, &Seatings)) {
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
        // docs/spec/storage/outbox.md, Seals
        let mut entries = entries;
        if let Some(stored) = (decoded.iter())
            .position(|entry| matches!(entry.body.op, Op::Key { .. }))
            .and_then(|at| entries.get_mut(at))
            && stored.recipients.is_empty()
        {
            stored.recipients = recipients_in(&calls);
        }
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
                .or_else(|| {
                    let row = resolve(table, row).unwrap_or_else(|| row.clone());
                    seated.get(&(table.clone(), row)).cloned()
                })
        };
        if let Some(carrier) = carrier {
            self.borne.insert(root, carrier);
        }
        let key = decoded.iter().find_map(|entry| match &entry.body.op {
            Op::Key { id, .. } => Some(*id),
            _ => None,
        });
        let reheld = Reheld {
            name,
            keyed: *keyed,
            key,
            root,
            tip,
            entries,
            owed,
            calls,
        };
        // docs/spec/sync/keys.yaml, Borne
        if reheld.keyed && self.account.is_none() {
            self.replayed.roots.insert(root, reheld);
        } else {
            self.rehold(reheld);
        }
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn rehold(&mut self, reheld: Reheld) {
        let Reheld {
            name,
            keyed,
            key,
            root,
            tip,
            entries,
            owed,
            calls,
        } = reheld;
        let opened = key.and_then(|id| self.own_wrap(root, id, &mut calls.iter()));
        if keyed && opened.is_none() {
            return self.answered_proposal(root);
        }
        // docs/spec/sync/keys.yaml, Hosted; docs/spec/fields/sealed.yaml, Unkeyed
        let installed = (!keyed || value::Minted::decode(&name.1).is_some()).then(|| Rooted {
            name: Rooter::Audience(name.clone()),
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
            name: Rooter::Audience(name),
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
                    self.named_user(&owed.user);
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

/// docs/spec/sync/keys.yaml, Owed
pub(super) enum Concern {
    Row((String, String)),
    Root(Digest),
    User(String),
    Every,
}

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
#[derive(Default)]
pub(super) struct Ledger {
    debts: BTreeMap<Debt, Lodged>,
    rows: BTreeMap<(String, String), BTreeSet<Debt>>,
    /// docs/spec/sync/keys.yaml, Borne
    users: BTreeMap<String, BTreeSet<(u64, Debt)>>,
    woken: BTreeSet<Debt>,
    /// docs/spec/sync/keys.yaml, Trusted
    trusting: BTreeSet<(String, String)>,
    /// docs/spec/sync/keys.yaml, Trusted
    barred: BTreeSet<(String, String)>,
    under: Option<(Digest, u64)>,
    /// docs/spec/sync/keys.yaml, Preceded
    removing: BTreeSet<(u64, Debt)>,
}

struct Lodged {
    owed: Owed,
    /// docs/spec/storage/ids.md, Settled
    hosted: Option<String>,
}

fn indexed(owed: &Owed, hosted: Option<&str>) -> Vec<(String, String)> {
    let mut rows = vec![(owed.table.clone(), owed.row.clone())];
    if !owed.members.is_empty() {
        rows.push((owed.members.clone(), owed.member.clone()));
    }
    if let Some(hosted) = hosted.filter(|hosted| *hosted != owed.row) {
        rows.push((owed.table.clone(), hosted.to_owned()));
    }
    rows
}

fn unindex<K: Ord, D: Ord>(index: &mut BTreeMap<K, BTreeSet<D>>, at: &K, key: &D) {
    if let Some(debts) = index.get_mut(at) {
        debts.remove(key);
        if debts.is_empty() {
            index.remove(at);
        }
    }
}

impl Ledger {
    /// docs/spec/sync/keys.yaml, Preceded
    pub(super) fn removing(&self) -> impl Iterator<Item = &(u64, Debt)> {
        self.removing.iter()
    }

    fn insert(&mut self, owed: Owed) {
        let key = owing(&owed);
        self.remove(&key);
        if owed.removed && !owed.settled {
            self.removing.insert((owed.push, key.clone()));
        }
        for row in indexed(&owed, None) {
            self.rows.entry(row).or_default().insert(key.clone());
        }
        self.users
            .entry(owed.user.clone())
            .or_default()
            .insert((owed.push, key.clone()));
        if let Some(debts) = self.rows.get(&(owed.members.clone(), owed.member.clone())) {
            self.woken.extend(debts.iter().cloned());
        }
        self.woken.insert(key.clone());
        self.debts.insert(key, Lodged { owed, hosted: None });
    }

    fn remove(&mut self, key: &Debt) -> Option<(Owed, Option<String>)> {
        let Lodged { owed, hosted } = self.debts.remove(key)?;
        for row in indexed(&owed, hosted.as_deref()) {
            unindex(&mut self.rows, &row, key);
        }
        unindex(&mut self.users, &owed.user, &(owed.push, key.clone()));
        self.woken.remove(key);
        Some((owed, hosted))
    }

    /// docs/spec/storage/ids.md, Settled
    fn host(&mut self, key: &Debt, hosted: Option<String>) {
        let Some(lodged) = self.debts.get_mut(key) else {
            return;
        };
        if lodged.hosted == hosted {
            return;
        }
        let (table, row) = (&lodged.owed.table, &lodged.owed.row);
        if let Some(old) = lodged.hosted.as_ref().filter(|old| *old != row) {
            unindex(&mut self.rows, &(table.clone(), old.clone()), key);
        }
        if let Some(new) = hosted.as_ref().filter(|new| *new != row) {
            self.rows
                .entry((table.clone(), new.clone()))
                .or_default()
                .insert(key.clone());
        }
        lodged.hosted = hosted;
    }

    /// docs/spec/storage/ids.md, Settled
    fn hosted(&self, table: &str, row: &str) -> Option<String> {
        let at = (table.to_owned(), row.to_owned());
        self.rows
            .get(&at)?
            .iter()
            .filter_map(|key| self.debts.get(key))
            .find(|lodged| lodged.owed.table == table && lodged.owed.row == row)?
            .hosted
            .clone()
    }

    fn reopen(&mut self) {
        self.barred.clear();
        for name in std::mem::take(&mut self.trusting) {
            if let Some(debts) = self.rows.get(&name) {
                self.woken.extend(debts.iter().cloned());
            }
        }
    }

    pub(super) fn wake_row(&mut self, row: &(String, String)) {
        if let Some(debts) = self.rows.get(row) {
            self.woken.extend(debts.iter().cloned());
        }
        self.reopen();
    }

    pub(super) fn wake_user(&mut self, user: &str) {
        if let Some(debts) = self.users.get(user) {
            self.woken.extend(debts.iter().map(|(_, key)| key.clone()));
        }
        self.reopen();
    }

    pub(super) fn wake_all(&mut self) {
        self.barred.clear();
        self.woken.extend(self.debts.keys().cloned());
    }

    /// docs/spec/sync/keys.yaml, Unpaid
    fn under(&mut self, under: Option<(Digest, u64)>) {
        if self.under != under {
            self.under = under;
            self.wake_all();
        }
    }

    fn take(&mut self) -> Vec<Owed> {
        std::mem::take(&mut self.woken)
            .iter()
            .filter_map(|key| self.debts.get(key))
            .map(|lodged| lodged.owed.clone())
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn barred(&self, name: &(String, String)) -> bool {
        self.barred.contains(name)
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn bar(&mut self, name: &(String, String)) {
        self.barred.insert(name.clone());
        self.trust(name);
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn trust(&mut self, name: &(String, String)) {
        self.trusting.insert(name.clone());
    }

    pub(super) fn woke(&self) -> bool {
        !self.woken.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn about(&self, row: &(String, String)) -> impl Iterator<Item = &Owed> {
        self.rows
            .get(row)
            .into_iter()
            .flatten()
            .filter_map(|key| self.debts.get(key))
            .map(|lodged| &lodged.owed)
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(super) fn of(&self, user: &str) -> impl Iterator<Item = &Owed> {
        self.users
            .get(user)
            .into_iter()
            .flatten()
            .filter_map(|(_, key)| self.debts.get(key))
            .map(|lodged| &lodged.owed)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Owed> {
        self.debts.values().map(|lodged| &lodged.owed)
    }

    pub(super) fn contains_key(&self, key: &Debt) -> bool {
        self.debts.contains_key(key)
    }

    pub(super) fn range(
        &self,
        from: std::ops::RangeFrom<Debt>,
    ) -> impl Iterator<Item = (&Debt, &Owed)> {
        self.debts
            .range(from)
            .map(|(key, lodged)| (key, &lodged.owed))
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(super) fn range_mut(
        &mut self,
        from: std::ops::RangeFrom<Debt>,
    ) -> impl Iterator<Item = (&Debt, &mut Owed)> {
        self.debts
            .range_mut(from)
            .map(|(key, lodged)| (key, &mut lodged.owed))
    }

    pub(super) fn len(&self) -> usize {
        self.debts.len()
    }
}

/// docs/spec/storage/outbox.md, Seals
fn recipients_in(calls: &[Object]) -> Vec<KeyringRecipient> {
    let mut recipients: Vec<KeyringRecipient> = calls
        .iter()
        .filter_map(|call| match call.get("wraps") {
            Some(Value::Array(wraps)) => Some(wraps),
            _ => None,
        })
        .flatten()
        .filter_map(|row| {
            let kind = row
                .get("kind")
                .and_then(Value::as_str)
                .and_then(kind_named)?;
            Some(KeyringRecipient {
                kind: kind_byte(kind),
                member: row.get("member").and_then(Value::as_str).and_then(fixed)?,
                recipient: row.get("recipient").and_then(bytes_of)?.try_into().ok()?,
            })
        })
        .collect();
    recipients.sort_by_key(|each| each.member);
    recipients
}
