//! What the keyrings owe the deployment: appends, resends and the restore of what is unsent.

use super::{
    APPEND, Account, BTreeSet, Debt, Digest, Entry, Filed, Held, Hex, KEY_ID, KeyringOwed,
    KeyringProposed, KeyringWrap, Keys, Log, Name, Object, Op, Owed, Proposed, Reader, STAGED,
    Settled, Unopened, Value, Wraps, bytes_of, fixed, owing, settled, staging, text, wrap_of,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Sender: a value whose record's signer the held logs do not yet
    /// cover waits on `log`, whose later entry could still admit it, its handle's read held: online
    /// it loads until that account log is read as far as the deployment answered, whose answer
    /// looks at the audience again.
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

    /// Whether this device holds no opened key of its account: `None` when it holds one, else
    /// whether none is coming (docs/spec/sync/keys.yaml, Held): no root of the account admits this
    /// device, its root was refused, or the deployment answered no wrap of its newest generation.
    pub(super) fn unkeyed(&self) -> Option<bool> {
        match &self.account {
            Some(Account {
                opened: Some(_), ..
            }) => None,
            Some(account) => Some(
                self.account_wraps
                    .get(&account.root)
                    .is_some_and(Wraps::answered),
            ),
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

    /// Whether the audience `name`'s verified log names an account of `user` a member: unknown
    /// while the log or an account it names is not held.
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
    pub(super) fn reowe(&mut self, owed: Vec<Owed>) {
        for each in owed {
            self.lodge(each);
        }
    }

    pub(super) fn lodge(&mut self, owed: Owed) {
        self.owed.insert(owing(&owed), owed);
    }

    pub(super) fn lift(&mut self, key: &Debt) -> Option<Owed> {
        self.owed.remove(key)
    }

    /// A membership whose entry the deployment ordered, or which owes nothing more, settled: kept
    /// while a queued push names its row (docs/spec/sync/keys.yaml, Ordered).
    pub(super) fn pay(&mut self, mut owed: Owed) {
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

    /// docs/spec/sync/keys.yaml, Paged: an append of `entries` keying the audience generation `id`,
    /// the first `removes` of them `Remove`s, with its `wraps`, in pages of `STAGED`. On a log the
    /// deployment holds, every page of wraps but the last is staged ahead, and the `Remove`s too,
    /// as a run, when they and the last page's wraps are more than one page holds, each page a call
    /// of its own, all sent at once, which the deployment runs in order; the last `tail` wraps, of
    /// members the entries add, ride the entries' own call, and a root carries them whole. Answers
    /// the number of the call carrying the entries and those of the pages before it, each with the
    /// members whose wraps it files.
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

    pub(super) fn sent(&mut self, args: Object) -> u64 {
        self.sent_to(APPEND, args)
    }

    pub(super) fn sent_to(&mut self, path: &'static str, args: Object) -> u64 {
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
    pub(super) fn hold(&mut self, name: &(String, String)) {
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
    pub(super) fn answered_proposal(&mut self, root: Digest) {
        self.unkept.proposed.retain(|each| each.root != root);
        self.unkept.answered.push(root);
    }

    /// The owes and unanswered appends the store keeps, held again at an open: an append's owes
    /// move back out of `owed` while it is sent again.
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
}
