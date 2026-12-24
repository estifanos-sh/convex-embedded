//! docs/spec/sync/keys.yaml, Ordered

use remote::{KeyringAnswer, KeyringRefusal};

use super::{
    Audience, BTreeSet, Digest, Entropy, Found, Generation, HANDLE, KEY_ID, KeyringEntry,
    KeyringRecipient, KeyringUnsent, KeyringWrap, Keys, Name, Ordered, PAGE, Proposed, Resend,
    Ring, Rooted, Rooter, Sent, Signed, StorageError, Successor, Tended, Value, Wrapped, Wraps,
    agrees, apart, bytes_of, diverged, fixed, kind_byte, kind_named, number, placed, refused,
    sender_of, unordered, unrootable, unrun, walk,
};

/// docs/spec/sync/keys.yaml, Ordered, Filed
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Appended {
    Ordered { tip: Digest, length: u64 },
    Filed,
}

impl Appended {
    pub(crate) fn decode(value: &Value) -> Option<Self> {
        match (value.get("filed"), value.get("head"), value.get("length")) {
            (Some(Value::Boolean(true)), None, None) => Some(Self::Filed),
            (None, Some(tip), length) => Some(Self::Ordered {
                tip: fixed::<32>(tip.as_str()?)?,
                length: number(length)?,
            }),
            _ => None,
        }
    }
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Filed
    pub(super) fn shaped(&self, answer: KeyringAnswer) -> KeyringAnswer {
        match answer {
            KeyringAnswer::Appended {
                id,
                result: Ok(value),
            } if self.unsent.contains_key(&id)
                != (Appended::decode(&value) == Some(Appended::Filed)) =>
            {
                KeyringAnswer::Appended {
                    id,
                    result: Err(KeyringRefusal::plain(
                        "an append answered as one of another kind".to_owned(),
                    )),
                }
            }
            answer => answer,
        }
    }

    /// docs/spec/sync/remote.yaml, Ended; docs/spec/sync/keys.yaml, Ordered
    pub(super) fn unanswered(&mut self, id: u64) -> bool {
        if let Some(rooting) = self.answered_root(id) {
            self.hold_signed(Signed::Asked(rooting));
            return true;
        }
        if let Some(sent) = self.unsent.remove(&id) {
            let (sent, bytes) = sent;
            self.resending.push((sent, bytes, Resend::Answer));
            return true;
        }
        if let Some(root) = self.pages.remove(&id) {
            self.staged(&root, id, false);
            return false;
        }
        if self.unfiled(id) {
            return true;
        }
        self.proposal_lapsed(id)
    }

    /// docs/spec/sync/keys.yaml, Ordered, Succeeded
    pub(super) fn asked(
        &mut self,
        root: &Digest,
        result: Result<&Value, &remote::KeyringRefusal>,
        unqueued: bool,
    ) -> bool {
        if !matches!(self.signing.get(root), Some(Signed::Asked(_))) {
            return false;
        }
        let Some(rooting) = self.unsign(root) else {
            return false;
        };
        let held = result.ok().and_then(|value| number(value.get("length")));
        let length = u64::try_from(rooting.entries.len()).unwrap_or(u64::MAX);
        if held.is_some_and(|held| held >= length) {
            self.borne.remove(&rooting.root);
            self.answered_proposal(rooting.root);
            if let Err(error) = self.rooted(rooting) {
                *self.unrootable = Some(unrootable(&error));
            }
            return true;
        }
        // docs/spec/sync/keys.yaml, Borne
        let heads = rooting
            .heads()
            .map_or_default(|heads| u64::try_from(heads).unwrap_or(u64::MAX));
        if held.is_some_and(|held| held >= heads) {
            self.borne.remove(&rooting.root);
        } else if unqueued && self.borne.remove(&rooting.root).is_some() {
            self.unroot(rooting);
            return true;
        }
        let carrier = self.borne.get(&rooting.root).cloned();
        let mut skipped = 0;
        let mut sent = None;
        for call in &rooting.calls {
            let entries = match call.get("entries") {
                Some(Value::Array(entries)) => u64::try_from(entries.len()).unwrap_or(u64::MAX),
                _ => 0,
            };
            if sent.is_none() && entries > 0 && skipped + entries <= held.unwrap_or(0) {
                skipped += entries;
                continue;
            }
            let id = self.sent(call.clone());
            sent = Some(id);
            // docs/spec/sync/keys.yaml, Borne
            if let Some((table, row)) = &carrier {
                for append in self.appends.iter_mut().filter(|each| each.id == id) {
                    append.carried = Some(remote::Ridden {
                        table: table.clone(),
                        row: row.clone(),
                        root: rooting.root,
                    });
                }
                break;
            }
        }
        match sent {
            Some(id) => {
                self.sign(id, rooting);
            }
            None => self.unroot(rooting),
        }
        true
    }

    /// docs/spec/sync/keys.yaml, Hosted
    fn unroot(&mut self, rooting: Rooted) {
        if let Some(name) = rooting.name.audience() {
            self.answered_proposal(rooting.root);
            let audience = self.audiences.hold(name, Tended::kept);
            if audience.root() == Some(rooting.root) {
                **audience = Audience::new();
                audience.found = Found::Refused;
            } else if audience.root().is_none() {
                audience.found = Found::Refused;
            } else if audience
                .next
                .held()
                .is_none_or(|next| next.root() == Some(rooting.root))
            {
                audience.next = Successor::Refused {
                    against: audience.ring.answered,
                };
            }
            self.roots.release(&rooting.root, name);
            self.unkept.logs.retain(|(root, _)| *root != rooting.root);
            self.unkept.wraps.retain(|wrap| wrap.root != rooting.root);
            let (gone, resending): (Vec<_>, Vec<_>) = std::mem::take(&mut self.resending)
                .into_iter()
                .partition(|(unsent, ..)| unsent.root == rooting.root);
            self.resending = resending;
            for (unsent, ..) in gone {
                self.unfile(unsent);
            }
        }
        self.reowe(rooting.owed);
    }

    /// docs/spec/sync/keys.yaml, Declined
    pub(super) fn unfile(&mut self, unsent: KeyringUnsent) {
        if let Some(id) = fixed::<KEY_ID>(&unsent.sender) {
            if let Some(audience) = self.audience(&unsent.root)
                && audience
                    .own
                    .as_ref()
                    .is_some_and(|(_, own)| *own.id() == id)
            {
                audience.own = None;
            }
            self.unsealing.insert(id);
        }
        self.unkept.refused.push(unsent);
    }

    /// docs/spec/sync/keys.yaml, Ordered, Declined
    pub(super) fn append_answered(
        &mut self,
        id: u64,
        result: Result<&Value, &remote::KeyringRefusal>,
    ) -> bool {
        let answered = result
            .ok()
            .and_then(Appended::decode)
            .and_then(|appended| match appended {
                Appended::Ordered { tip, length } => Some((tip, length)),
                Appended::Filed => None,
            });
        if let Some(moved) = self.filed(id, result) {
            return moved;
        }
        if let Some(sent) = self.unsent.remove(&id) {
            let (sent, bytes) = sent;
            match result {
                Ok(_) => self.unkept.sent.push(sent),
                Err(refusal) if refusal.sender_refused => {
                    self.unfile(sent);
                    return true;
                }
                Err(_) => self.resending.push((sent, bytes, Resend::Append)),
            }
        }
        if let Some(rooting) = self.answered_root(id) {
            let length = u64::try_from(rooting.entries.len()).unwrap_or(u64::MAX);
            if answered == Some((rooting.tip, length)) {
                if rooting.name.audience().is_some() {
                    self.answered_proposal(rooting.root);
                }
                if let Err(error) = self.rooted(rooting) {
                    *self.unrootable = Some(unrootable(&error));
                }
                return true;
            }
            match (&rooting.name, result) {
                // docs/spec/sync/keys.yaml, Unlock, Unlocked
                (
                    Rooter::Account {
                        replaces: Some(replaced),
                    },
                    Err(refusal),
                ) => {
                    self.over_refused(*replaced, refusal);
                    if refusal.code != "EMBEDDED_UNHELD" {
                        *self.unrooted = Some(refused(refusal));
                    }
                }
                (Rooter::Account { .. }, _) => {
                    *self.unrooted = Some(result.map_or_else(refused, |_| unordered()));
                }
                (Rooter::Audience(_), _) => self.unroot(rooting),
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
        self.proposal_answered(id, answered)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn reread(&mut self, root: Digest, value: &Value) -> bool {
        let (Some(length), Some(Value::Array(entries))) =
            (number(value.get("length")), value.get("entries"))
        else {
            return false;
        };
        let Some(tip) = placed(entries)
            .last()
            .and_then(|(_, bytes)| seal::read(bytes, seal::layout::Entry::decode).ok())
            .and_then(|entry| entry.digest().ok())
        else {
            return false;
        };
        let Some(audience) = self
            .roots
            .get(&root)
            .and_then(|name| self.audiences.get_mut(name))
            .filter(|audience| audience.root() == Some(root))
        else {
            return false;
        };
        let read = Some((length, tip));
        audience.ring.answered = read;
        match audience.next {
            Successor::Refused { against } if against != read => {
                audience.next = Successor::Unsigned;
                true
            }
            _ => false,
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn proposing(&mut self, root: &Digest) -> Option<&mut Ring> {
        match self.roots.get(root) {
            Some(name) => self
                .audiences
                .get_mut(name)
                .and_then(|audience| audience.chained(root))
                .map(|audience| &mut audience.ring),
            None => self.rings.get_mut(root),
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn proposal_answered(&mut self, id: u64, answered: Option<(Digest, u64)>) -> bool {
        let Some(root) = self.proposals.remove(&id) else {
            return false;
        };
        if self.roots.contains_key(&root) {
            self.answered_proposal(root);
        }
        let Some(proposed) = self.proposing(&root).and_then(|ring| {
            ring.proposed
                .take_if(|proposed| proposed.sent == Sent::Out(id))
        }) else {
            return false;
        };
        self.decided(root, proposed, answered)
    }

    /// docs/spec/sync/remote.yaml, Ended; docs/spec/sync/keys.yaml, Ordered
    fn proposal_lapsed(&mut self, id: u64) -> bool {
        let Some(root) = self.proposals.remove(&id) else {
            return false;
        };
        let Some(proposed) = self
            .proposing(&root)
            .and_then(|ring| ring.proposed.as_mut())
            .filter(|proposed| proposed.sent == Sent::Out(id))
        else {
            return false;
        };
        proposed.sent = Sent::Lapsed(id);
        true
    }

    /// docs/spec/sync/keys.yaml, Ordered, Succeeded
    pub(super) fn reproposed(&mut self, root: Digest, value: &Value) -> bool {
        let read = number(value.get("length"));
        let Some(ring) = self.proposing(&root) else {
            return false;
        };
        let (length, tip, active) = (ring.length(), ring.tip(), ring.active());
        let Some(mut proposed) = ring.proposed.take_if(|proposed| {
            matches!(proposed.sent, Sent::Lapsed(_))
                && (!active || read.is_some_and(|read| read <= length))
        }) else {
            return false;
        };
        let Sent::Lapsed(lapsed) = proposed.sent else {
            return false;
        };
        if !active || read != Some(length) || tip != Some(proposed.prev) {
            if self.roots.contains_key(&root) {
                self.answered_proposal(root);
            }
            return self.decided(root, proposed, tip.map(|tip| (tip, length)));
        }
        proposed.generation = proposed.generation.opened();
        let mut sent = lapsed;
        for call in proposed.calls.clone() {
            sent = self.sent(call);
        }
        proposed.sent = Sent::Out(sent);
        self.proposals.insert(sent, root);
        self.invite_resent(lapsed, sent);
        if let Some(ring) = self.proposing(&root) {
            ring.proposed = Some(proposed);
        }
        true
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn decided(
        &mut self,
        root: Digest,
        proposed: Proposed,
        answered: Option<(Digest, u64)>,
    ) -> bool {
        let Some(ring) = self.proposing(&root) else {
            return false;
        };
        let Proposed {
            prev,
            tip: signed,
            length,
            entries,
            owed,
            generation,
            ..
        } = proposed;
        let tip = ring.tip();
        // docs/spec/sync/keys.yaml, Ordered
        let held = tip == Some(signed) || ring.tip_at(length) == Some(signed);
        let ordered =
            held || (tip == Some(prev) && answered.is_some_and(|(head, _)| head == signed));
        if !ordered {
            let length = answered.map_or_else(|| ring.length() + 1, |(_, length)| length);
            ring.behind = ring.behind.max(length);
            self.reowe(owed);
            // docs/spec/sync/keys.yaml, Staged
            if let Generation::Staged(staging) = generation
                && staging.pages.is_empty()
                && let Some(audience) = self.audience(&root)
            {
                audience.staging = Some(staging);
            }
            return false;
        }
        let generation = generation.opened();
        if tip == Some(prev) {
            for entry in &entries {
                if ring.push(entry.clone()).is_err() {
                    self.reowe(owed);
                    return false;
                }
            }
        }
        ring.ordered = Some(Ordered {
            length: if held { length } else { ring.length() },
            owed,
            generation,
        });
        self.touched.insert(root);
        true
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn staged(&mut self, root: &Digest, id: u64, filed: bool) {
        let Some(staging) = self
            .audience(root)
            .and_then(|audience| audience.ring.proposed.as_mut())
            .and_then(|proposed| match &mut proposed.generation {
                Generation::Staged(staging) => Some(staging),
                _ => None,
            })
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

    #[expect(
        clippy::too_many_lines,
        reason = "one page of a log: each entry's way of joining it, then whether it read the root whole"
    )]
    pub(super) fn entries_answered(&mut self, root: Digest, value: &Value, standing: bool) -> bool {
        let Some(Value::Array(entries)) = value.get("entries") else {
            return false;
        };
        self.touched.insert(root);
        let successor = value
            .get("successor")
            .and_then(Value::as_str)
            .and_then(fixed::<32>);
        let named = successor.is_some_and(|successor| self.successor(&root, successor));
        let account = !self.roots.contains_key(&root);
        let ring = match self.roots.get(&root) {
            Some(name) => match self
                .audiences
                .get_mut(name)
                .and_then(|audience| audience.chained(&root))
            {
                Some(audience) => &mut audience.ring,
                None => return named,
            },
            None => self.rings.hold(&root, Ring::default),
        };
        let rooted = !ring.entries.is_empty();
        let mut kept = 0_usize;
        let mut stopped = false;
        let mut branch = None;
        let answer = placed(entries);
        let unrun = unrun(&answer);
        let agrees = account && !unrun && agrees(ring, &answer);
        if agrees && ring.split() {
            ring.agree(root, &mut self.unkept);
            kept += 1;
        }
        if !agrees && ring.active() && (unrun || apart(ring, &answer)) {
            ring.part(root, &mut self.unkept);
            kept += 1;
        }
        for (next, &(at, bytes)) in (1..).zip(&answer) {
            if at < ring.length() {
                let held = usize::try_from(at).ok().and_then(|at| ring.stored.get(at));
                if !agrees && held.is_some_and(|held| held.bytes != bytes) {
                    diverged(ring, (root, &mut self.unkept), &mut branch, at, bytes);
                }
                continue;
            }
            // docs/spec/sync/keys.yaml, Condition
            if !ring.active() {
                // docs/spec/sync/keys.yaml, Split
                if ring.split() && (branch.is_some() || !unrun) {
                    diverged(ring, (root, &mut self.unkept), &mut branch, at, bytes);
                }
                continue;
            }
            // docs/spec/sync/keys.yaml, Judged
            let twice = answer.get(next).is_some_and(|(place, _)| *place == at);
            if at != ring.length() || twice {
                break;
            }
            // docs/spec/sync/keys.yaml, Staged
            let own = ring
                .proposed
                .iter()
                .flat_map(|proposed| &proposed.entries)
                .chain(
                    self.signing
                        .get(&root)
                        .map(Signed::rooted)
                        .into_iter()
                        .flat_map(|rooting| &rooting.entries),
                )
                .find(|own| own.bytes == bytes)
                .cloned();
            let whole = own.is_some();
            let held = own.unwrap_or_else(|| KeyringEntry {
                bytes: bytes.to_vec(),
                recipients: Vec::new(),
            });
            if let Err(error) = ring.pushed(held, whole) {
                stopped = ring.unread(root, &error, &mut self.unkept);
                break;
            }
            kept += 1;
        }
        if ring.root() != Some(root) {
            // docs/spec/sync/keys.yaml, Rooted
            if !rooted {
                ring.clear();
            }
            return named || stopped;
        }
        // docs/spec/sync/keys.yaml, Ordered
        let read = number(value.get("length"));
        // docs/spec/sync/sealer.yaml, Needed
        let stood = ring.named(standing, read);
        let whole = !stopped
            && branch.is_none()
            && ring.active()
            && stood.is_some_and(|stood| ring.length() >= stood);
        // docs/spec/sync/keys.yaml, Anchored
        let read = read.map(|read| ring.answered(read));
        let stalled = ring.behind > ring.length();
        if let Some(read) = read {
            ring.behind = ring.behind.min(read.max(ring.length()));
        }
        let moved = named || kept > 0 || stopped || (stalled && ring.behind <= ring.length());
        let named = ring.name().cloned();
        let moved = whole && self.answered_in_session(&root) || moved;
        let Some(Name::Account { user }) = named else {
            return moved;
        };
        self.logs.entry(user).or_default().insert(root);
        // docs/spec/sync/keys.yaml, Anchored
        if let Some(read) = read {
            let answered = self.holdings.answered.entry(root).or_default();
            *answered = (*answered).max(read);
        }
        moved || (read.is_some() && self.waiting.contains_key(&root))
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(super) fn recipients_answered(
        &mut self,
        root: Digest,
        cursor: (&[u8; KEY_ID], super::paged::Cursor),
        value: &Value,
    ) -> bool {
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
        let Some(audience) = self
            .roots
            .get(&root)
            .and_then(|name| self.audiences.get_mut(name))
            .and_then(|audience| audience.chained(&root))
        else {
            return false;
        };
        let filed = audience
            .ring
            .recipients(cursor, page, done, &mut self.unkept);
        if filed == Some(true) {
            self.touched.insert(root);
        }
        filed.is_some()
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn successor(&mut self, root: &Digest, successor: Digest) -> bool {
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
                .held()
                .is_some_and(|next| next.root() == Some(successor))
        {
            return false;
        }
        let mut next = Audience::new();
        next.found = Found::Rooted(successor);
        audience.next = Successor::Held(Box::new(next));
        self.roots.insert(successor, name);
        true
    }

    pub(super) fn wrap_answered(&mut self, root: Digest, value: &Value) -> bool {
        let device = self.device.key();
        let own = match &*self.account {
            Some(account) => account.root == root,
            None => self
                .found
                .as_ref()
                .is_some_and(|found| found.contains(&root)),
        };
        if own {
            let wraps = self
                .account_wraps
                .entry(root)
                .or_insert(Wraps::Asked(Vec::new()));
            wraps.answer();
            let wrap = answered_wrap(root, device, value);
            if let Some(wrap) = wrap {
                wraps.push(wrap);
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
        let wrap = answered_wrap(root, account, value);
        let moved = wrap.is_some() && audience.wrap.held() != wrap.as_ref();
        if moved {
            audience.wrap = Wrapped::Answered(wrap);
        } else if !audience.wrap.answered() {
            audience.wrap = Wrapped::Answered(None);
            return true;
        }
        moved
    }

    pub(super) fn senders_answered(
        &mut self,
        root: Digest,
        id: [u8; KEY_ID],
        handle: Option<[u8; HANDLE]>,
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
            // docs/spec/sync/keys.yaml, Held
            audience.arrived.insert((at, sender));
            moved = true;
        }
        let Some(handle) = handle else {
            return moved;
        };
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

    /// docs/spec/sync/sealer.yaml, Turn
    pub(crate) fn keep(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        // docs/spec/sync/keys.yaml, Ordered
        let signing = &*self.signing;
        let (logs, ordered): (Vec<_>, Vec<_>) = std::mem::take(&mut self.unkept.logs)
            .into_iter()
            .partition(|(root, _)| signing.contains_key(root));
        let (wraps, opened): (Vec<_>, Vec<_>) = std::mem::take(&mut self.unkept.wraps)
            .into_iter()
            .partition(|wrap| signing.contains_key(&wrap.root));
        self.unkept.logs = ordered;
        self.unkept.wraps = opened;
        let kept = self.kept(store);
        self.unkept.logs.extend(logs);
        self.unkept.wraps.extend(wraps);
        kept
    }

    /// docs/spec/sync/sealer.yaml, Turn
    fn kept(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        if self.unkept.is_empty() {
            return Ok(());
        }
        store.keyrings().keep(&self.partition, &self.unkept)?;
        let kept = std::mem::take(&mut self.unkept);
        let roots: BTreeSet<Digest> = (kept.logs.iter().map(|(root, _)| *root))
            .chain(kept.wraps.iter().map(|wrap| wrap.root))
            .chain(kept.senders.iter().map(|sender| sender.root))
            .collect();
        for root in roots {
            self.keeps.touch(&root);
            match self.roots.get(&root) {
                Some(name) => self.seats.touch(name),
                None => self.seats_of(&root),
            }
        }
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Turn
    pub(crate) fn advance(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
    ) -> Result<bool, StorageError> {
        let mut moved = false;
        let rooting = self
            .rootings()
            .any(|rooting| rooting.name.audience().is_none());
        // docs/spec/sync/keys.yaml, Unlock
        let over = (!self.unlocked()).then(|| self.starting_over()).flatten();
        if (self.account.is_none() || over.is_some())
            && self.halted().is_none()
            && !rooting
            && (over.is_some() || self.found.as_ref().is_some_and(Vec::is_empty))
        {
            let signed = match self.recovery.take() {
                Some(code) => {
                    self.recovering = None;
                    self.root_account(entropy, &code, over)
                }
                None => self.account_root().map(|root| {
                    self.recovering = Some(root);
                }),
            };
            if let Err(error) = &signed {
                *self.unrootable = Some(unrootable(error));
            }
            moved |= signed.is_ok() && self.recovering.is_none();
            moved |= self.unrootable.is_some();
        }
        self.prune();
        // docs/spec/sync/keys.yaml, Slot
        if let Some(appended) = self.unpredecessor(entropy) {
            if appended {
                self.restate();
            }
            self.untold |= appended;
            self.keep(store)?;
            return Ok(appended);
        }
        // docs/spec/sync/keys.yaml, Leave
        if self.unconvict(entropy) {
            self.restate();
            self.untold = true;
            self.keep(store)?;
            return Ok(true);
        }
        moved |= self.heal(entropy);
        moved |= self.reappend(entropy).unwrap_or(false);
        moved |= self.add(store, entropy)?;
        self.unmint(store)?;
        moved |= self.rekey_stale(entropy);
        moved |= self.rekey_behind(entropy);
        moved |= self.unadd(entropy);
        moved |= self.complete(entropy);
        moved |= self.reanchor();
        moved |= self.register(entropy);
        moved |= self.relink(entropy).unwrap_or(false);
        moved |= self.relabel(entropy).unwrap_or(false);
        moved |= self.joined(entropy).unwrap_or(false);
        moved |= self.reroot(entropy).unwrap_or(false);
        // docs/spec/sync/keys.yaml, Owed
        if self.owed.woke() {
            moved |= self.add(store, entropy)?;
        }
        if moved {
            self.restate();
        }
        self.untold |= moved;
        self.keep(store)?;
        Ok(moved)
    }
}

/// docs/spec/sync/keys.yaml, Rooted
fn answered_wrap(root: Digest, member: [u8; 32], value: &Value) -> Option<KeyringWrap> {
    Some(KeyringWrap {
        root,
        key: fixed::<KEY_ID>(value.get("key")?.as_str()?)?,
        member,
        recipient: value.get("recipient").and_then(bytes_of)?.try_into().ok()?,
        bytes: value.get("bytes").and_then(bytes_of)?.to_vec(),
    })
}
