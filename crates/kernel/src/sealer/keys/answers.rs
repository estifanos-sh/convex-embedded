//! The deployment's answers to appends, entries, recipients, wraps and senders.

use super::{
    Asked, Audience, Digest, EmbeddedStore, Entropy, Found, HANDLE, Hex, KEY_ID, KeyringEntry,
    KeyringRecipient, KeyringSender, KeyringWrap, Keys, Name, Ordered, PAGE, Proposed,
    StorageError, Value, Wraps, bytes_of, diverged, fixed, kind_byte, kind_named, number, refused,
    sender_of, unordered, unrootable, walk,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Ordered: an append's answer, which joins this device's entries to
    /// the log only when it names them the head past the tip they were signed on; otherwise they
    /// are dropped, the log read to the length answered, and what they settled owed again.
    #[expect(
        clippy::too_many_lines,
        reason = "one answer, a staged page's or a proposal's, ordered or not, as the deployment returns it"
    )]
    pub(super) fn append_answered(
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
    pub(super) fn staged(&mut self, root: &Digest, id: u64, filed: bool) {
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

    pub(super) fn entries_answered(&mut self, root: Digest, value: &Value) -> bool {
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
    pub(super) fn recipients_answered(
        &mut self,
        root: Digest,
        id: &[u8; KEY_ID],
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

    pub(super) fn wrap_answered(&mut self, root: Digest, value: &Value) -> bool {
        let device = self.device.key();
        let own = match &self.account {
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
        let wrap = (|| {
            Some(KeyringWrap {
                root,
                key: fixed::<KEY_ID>(value.get("key")?.as_str()?)?,
                member: account,
                recipient: value.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                bytes: value.get("bytes").and_then(bytes_of)?.to_vec(),
            })
        })();
        let moved = wrap.is_some() && audience.wrap.held() != wrap.as_ref();
        if moved {
            audience.wrap = Asked::Answered(wrap.clone());
            self.unkept.wraps.extend(wrap);
        } else if !audience.wrap.answered() {
            audience.wrap = Asked::Answered(None);
        }
        moved
    }

    pub(super) fn senders_answered(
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
        moved |= self.reappend(entropy).unwrap_or(false);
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
