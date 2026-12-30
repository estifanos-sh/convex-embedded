//! docs/spec/sync/keys.yaml, Removed, Detached, Generation

use seal::Now;

use super::owed::planned;
use super::run::Run;
use super::{
    Account, BTreeMap, BTreeSet, Claim, Digest, Draft, Entropy, Entry, Fold, Generation, Grantee,
    KEY_ID, Key, Keys, Kind, Member, Name, Op, Owed, Proposed, Public, Ringed, Seen, Value, keyed,
    ordinal,
};

/// docs/spec/sync/keys.yaml, Removed
fn removal(log: &Fold, key: Digest) -> Op {
    let kind = log.kind(&key).unwrap_or(Kind::Account);
    Op::Remove {
        member: Member { kind, key },
    }
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Added, Sealer
    pub(super) fn join(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        (member, sealer): ((Digest, [u8; 32]), bool),
        (id, via): (Option<&[u8; KEY_ID]>, Vec<Digest>),
        owed: Option<Owed>,
    ) -> Result<bool, seal::SealError> {
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let Some(log) = audience
            .ring
            .log
            .as_ref()
            .filter(|log| audience.ring.settled(log.length()))
        else {
            return Ok(false);
        };
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let anchor = self.positioned(log, &own.root)?;
        let seen = self.seen_of(&member.0)?;
        let cut = log
            .kills(&*self.holdings, &member.0, seen.length)
            .then(|| self.position(&member.0))
            .transpose()?;
        let op = Op::Add {
            member: Member {
                kind: if sealer { Kind::Sealer } else { Kind::Account },
                key: member.0,
            },
            seen: Some(seen),
            via,
            public: None,
        };
        let tail = (log, audience.ring.entries.last());
        let mut run = Run::new(&self.device, &*self.holdings, tail, anchor);
        if let Some(seen) = cut {
            run.push(Op::Anchor { seen: Some(seen) }, None)?;
        }
        let added = run.push(op, None)?;
        if run.is_empty() {
            return Ok(false);
        }
        // docs/spec/sync/keys.yaml, Generation
        let wrap = match (sealer || !added, id) {
            (false, Some(id)) => {
                let newest = *audience
                    .opened
                    .keys()
                    .next_back()
                    .ok_or(seal::SealError::Malformed("a key"))?;
                let Some((key, _)) = audience.opened.get(&newest) else {
                    return Ok(false);
                };
                self.counted.wrapped += 1;
                let public = self.holdings.public(&member.0, &member.1)?;
                Some((id, seal::wrap(entropy, &root, &public, key)?))
            }
            _ => None,
        };
        let (entries, bytes) = run.signed();
        let wraps: Vec<_> = wrap
            .iter()
            .map(|(id, wrap)| Self::wrap_row(id, Kind::Account, &member.0, &member.1, wrap))
            .collect();
        self.proposed(
            Ringed::Audience(name),
            (&entries, bytes),
            wraps,
            Generation::Kept,
            owed.filter(|_| added).into_iter().collect(),
            None,
        )?;
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub(crate) fn outpaced(&self, name: &(String, String), user: &str) -> Option<u32> {
        let audience = self.audiences.get(name)?;
        if let Some(suite) = audience.ring.unsuited() {
            return Some(suite);
        }
        if user == self.user {
            return None;
        }
        let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
        let user = Name::Account {
            user: user.to_owned(),
        };
        audience
            .ring
            .named
            .iter()
            .filter(|member| log.rooted(named, member).is_ok())
            .filter(|member| {
                self.holdings
                    .accounts
                    .get(*member)
                    .is_none_or(|account| !account.names(&user))
            })
            .find_map(|member| self.rings.get(member)?.unsuited())
    }

    /// docs/spec/sync/keys.yaml, Removed
    pub(super) fn remove(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        owed: Owed,
        gone: bool,
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Ok(false);
        };
        if !audience.ring.settled(log.length()) {
            return Ok(false);
        }
        let user = Name::Account {
            user: owed.user.clone(),
        };
        // docs/spec/sync/keys.yaml, Removed
        let removed: Vec<Digest> = audience
            .ring
            .named
            .iter()
            .copied()
            .filter(|root| {
                (log.rooted(named, root).is_ok()
                    || log.sealer(root).is_some()
                    || log.now(root) == Some(Now::Dropped))
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            })
            .collect();
        let newest = audience.opened.keys().next_back().copied();
        if removed.is_empty() {
            // docs/spec/sync/keys.yaml, Removed
            let cleared = audience.ring.named.iter().any(|root| {
                log.now(root) == Some(Now::Gone)
                    && log.removed(root).is_some_and(|at| at >= owed.at)
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            });
            // docs/spec/sync/keys.yaml, Removed
            if (cleared && !log.removing()) || log.rooted(named, &own).is_err() {
                self.pay(owed);
            } else if gone {
                // docs/spec/sync/keys.yaml, Owed
                let key = (name.0.clone(), name.1.clone(), owed.user.clone());
                self.pend(key, &owed.member, Some(owed.at), owed.push);
                self.pay(owed);
            }
            return Ok(false);
        }
        // docs/spec/sync/keys.yaml, Departed, Generation
        if removed.contains(&own) || matches!(named, Name::Row { keyed: false, .. }) {
            return self.depart(name, &removed, owed);
        }
        if newest.is_none() {
            if log.rooted(named, &own).is_err() {
                self.pay(owed);
            }
            return Ok(false);
        }
        // docs/spec/sync/keys.yaml, Trusted
        if !self.vouched(name, log, &own, &|_, row| Some(row.to_owned())) {
            self.owed.bar(name);
            return Ok(false);
        }
        self.rekey(entropy, name, &removed, vec![owed], None)
    }

    /// docs/spec/sync/keys.yaml, Departed
    fn depart(
        &mut self,
        name: &(String, String),
        removed: &[Digest],
        owed: Owed,
    ) -> Result<bool, seal::SealError> {
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let Some(log) = audience.ring.log.as_ref() else {
            return Ok(false);
        };
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?
            .root;
        let Some(anchor) = self.placed(log, &own) else {
            return self.anchor_only(name, &own);
        };
        let tail = (log, audience.ring.entries.last());
        let mut run = Run::new(&self.device, &*self.holdings, tail, anchor);
        // docs/spec/sync/keys.yaml, Anchored
        let mut removed = removed.to_vec();
        removed.sort_by_key(|key| *key == own);
        let count = removed.len();
        let removals = removed.into_iter().map(|key| (None, removal(log, key)));
        if run.push_each(removals)? < count {
            return Ok(false);
        }
        let (entries, bytes) = run.signed();
        self.proposed(
            Ringed::Audience(name),
            (&entries, bytes),
            Vec::new(),
            Generation::Kept,
            vec![owed],
            None,
        )?;
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Generation
    #[expect(
        clippy::too_many_lines,
        reason = "one fresh generation and every remaining member's wrap, as one append carries them"
    )]
    pub(super) fn rekey(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        removed: &[Digest],
        owed: Vec<Owed>,
        from: Option<Seen>,
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let Some(log) = &audience.ring.log else {
            return Ok(false);
        };
        let Some((older, _)) = audience.opened.last_key_value().map(|(_, opened)| opened) else {
            return Ok(false);
        };
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
        let Some(anchor) = self.placed(log, &own) else {
            return self.anchor_only(name, &own);
        };
        let moves = self.moves(&audience.ring, log, &own);
        let rotated: BTreeSet<Digest> = moves.iter().map(|(each, _)| each.account).collect();
        // docs/spec/sync/keys.yaml, Anchored, Generation
        let mut current: BTreeMap<Digest, [u8; 32]> = BTreeMap::new();
        for member in log
            .members()
            .filter(|member| member.kind == Kind::Account && !removed.contains(&member.key))
        {
            // docs/spec/sync/keys.yaml, Judged, Generation
            if self
                .rings
                .get(&member.key)
                .is_some_and(|ring| !ring.active())
            {
                return Ok(false);
            }
            let account = self.holdings.accounts.get(&member.key);
            let Some((_, newest)) = account.and_then(|account| account.key()) else {
                return Err(seal::SealError::Malformed("a member account's key"));
            };
            let placed = log
                .latest_recipient(&member.key)
                .filter(|_| !rotated.contains(&member.key));
            current.insert(member.key, *placed.unwrap_or(newest));
        }
        let older_id = *older.id();
        let kept = audience
            .staging
            .as_ref()
            .filter(|staging| staging.holds(log, &older_id, &current));
        let fresh = if kept.is_some() {
            None
        } else {
            let key = Key::fresh(entropy)?;
            let holder = key.holder()?;
            let link = seal::link(entropy, &root, &key, older)?;
            Some((key, holder, link))
        };
        let (id, public, link) = match (&fresh, kept) {
            (Some((key, holder, link)), _) => (*key.id(), holder.published().clone(), link.clone()),
            (None, Some(kept)) => (
                *kept.key.id(),
                kept.holder.published().clone(),
                kept.link.clone(),
            ),
            (None, None) => return Err(seal::SealError::Malformed("a staging")),
        };
        let key_op = Op::Key {
            id,
            recipient: public,
            prev: Some(link),
        };
        let mut run = Run::new(
            &self.device,
            &*self.holdings,
            (log, audience.ring.entries.last()),
            anchor,
        );
        let removals = removed.iter().map(|key| (None, removal(log, *key)));
        if run.push_each(removals.chain(Self::anchors(&own, moves)))? < removed.len() {
            return Ok(false);
        }
        if !run.push(key_op.clone(), from)? {
            if run.is_empty() {
                return Ok(false);
            }
            // docs/spec/sync/keys.yaml, Anchored
            let (entries, bytes) = run.signed();
            self.proposed(
                Ringed::Audience(name),
                (&entries, bytes),
                Vec::new(),
                Generation::Kept,
                owed,
                None,
            )?;
            return Ok(true);
        }
        // docs/spec/sync/keys.yaml, Invited
        let escrowed: Vec<(Digest, Public)> = if removed.is_empty() {
            log.escrows(&*self.holdings)
                .filter_map(|(invite, recipient)| Some((*invite, log.public(recipient)?.clone())))
                .collect()
        } else {
            Vec::new()
        };
        // docs/spec/sync/keys.yaml, Staged
        let mut marks: Vec<Digest> = audience
            .ring
            .named
            .iter()
            .copied()
            .filter(|member| log.fallen(member) && !removed.contains(member))
            .collect();
        marks.sort_by_key(|member| log.rests(member));
        let mut members: Vec<(Digest, [u8; 32])> = current.into_iter().collect();
        members.sort_by_key(|(member, _)| log.rests(member));
        let chains = std::iter::once(&own)
            .chain(&marks)
            .chain(members.iter().map(|(member, _)| member));
        let nodes = log.claimed(chains, [], log.killed());
        let filed = kept.map(|kept| &kept.filed);
        let claims: Vec<Claim> = nodes
            .into_iter()
            .map(Claim::Node)
            .chain(marks.into_iter().map(Claim::Mark))
            .chain(
                members
                    .into_iter()
                    .map(|(member, recipient)| Claim::Wrap(member, recipient)),
            )
            .filter(|claim| {
                filed.is_none_or(|filed| {
                    claim
                        .account()
                        .is_none_or(|account| !filed.contains(account))
                })
            })
            .collect();
        let (entries, bytes) = run.signed();
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a fresh generation"))?
            .digest()?;
        let removals: Vec<&Op> = entries
            .iter()
            .skip(1)
            .take(entries.len().saturating_sub(2))
            .map(|entry| &entry.body.op)
            .collect();
        let plan = planned((Some(log), None), self.context, &removals, &claims, &key_op);
        let kept = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.staging.take());
        let mut staging = match (fresh, kept) {
            (Some((key, holder, link)), _) => Box::new(Draft::new(
                key,
                holder,
                link,
                older_id,
                u32::try_from(held).unwrap_or(u32::MAX),
            )),
            (None, Some(kept)) => kept,
            (None, None) => return Err(seal::SealError::Malformed("a staging")),
        };
        let (rows, drawn) =
            self.claim_rows(entropy, (root, &staging.key), claims, &mut staging.wraps)?;
        staging.own = drawn.or_else(|| staging.own.take());
        let stored = keyed(&bytes);
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let escrows = self.escrows(entropy, &root, &escrowed, &staging.key)?;
        // docs/spec/sync/keys.yaml, Staged, Paged
        let first = self.appended + 1;
        let (appended, pages) = self.paged(&root, &id, bytes, rows, plan);
        if !escrows.is_empty() {
            self.counted.rooting += 1;
            self.amend(appended, "escrows", Value::Array(escrows));
        }
        for (page, members) in pages {
            self.pages.insert(page, root);
            staging.pages.insert(page, members);
        }
        let proposed = Proposed {
            owed,
            generation: Generation::Staged(staging),
            ..Proposed::out(appended, Vec::new(), (prev, tip), length, stored)
        };
        self.ordering(Ringed::Audience(name), root, (appended, first), proposed);
        Ok(true)
    }

    pub(super) fn owners(&self, keys: &BTreeSet<Digest>) -> BTreeMap<Digest, String> {
        if keys.is_empty() {
            return BTreeMap::new();
        }
        self.logs
            .iter()
            .flat_map(|(user, roots)| roots.iter().map(move |root| (*root, user)))
            .filter(|(root, _)| keys.contains(root))
            .map(|(root, user)| (root, user.clone()))
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub(super) fn rekey_stale(&mut self, entropy: &mut Entropy) -> bool {
        if self.stale() {
            return false;
        }
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some((_, public)) = self.holdings.accounts.get(&own).and_then(|log| log.key()) else {
            return false;
        };
        let public = *public;
        let stale: Vec<(String, String)> = self
            .audiences
            .iter()
            // docs/spec/sync/sealer.yaml, Needed
            .filter(|(_, audience)| audience.asked())
            .filter(|(_, audience)| {
                let (Some(log), Some(named), Some(wrap)) = (
                    &audience.ring.log,
                    audience.ring.name(),
                    audience.wrap.held(),
                ) else {
                    return false;
                };
                audience.ring.settled(log.length())
                    && log.rooted(named, &own).is_ok()
                    && log.key().is_some_and(|(id, _)| *id == wrap.key)
                    && (log.removing() || log.recipient(&wrap.key, &own) != Some(&public))
                    && audience
                        .opened
                        .last_key_value()
                        .is_some_and(|(at, _)| ordinal(log, &wrap.key) == Some(*at))
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut moved = false;
        for name in stale {
            moved |= self
                .rekey(entropy, &name, &[], Vec::new(), None)
                .unwrap_or(false);
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn pay_dismissal(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let dismissal = self
            .holdings
            .accounts
            .get(&own)
            .map_or_default(seal::Log::dismissal);
        let due: Vec<((String, String), Option<bool>)> = self
            .audiences
            .iter()
            .filter_map(|(name, audience)| {
                let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
                if !audience.ring.settled(log.length()) {
                    return None;
                }
                let keyed = matches!(named, Name::Row { keyed: true, .. });
                // docs/spec/sync/keys.yaml, Anchored
                let at = if keyed {
                    log.place_at_key(&own)
                } else {
                    log.place(&own)
                };
                let member = log.rooted(named, &own).is_ok();
                let owed = member
                    && (at > 0 && u64::from(at) < dismissal
                        || self
                            .moves(&audience.ring, log, &own)
                            .iter()
                            .any(|(each, kills)| *kills && each.account != own));
                if owed {
                    return Some((name.clone(), Some(keyed)));
                }
                // docs/spec/sync/keys.yaml, Anchored
                (member
                    && !log
                        .claimed([&own], log.unended_invites(), log.killed())
                        .is_empty())
                .then(|| (name.clone(), None))
            })
            .collect();
        let mut moved = false;
        for (name, keyed) in due {
            moved |= match keyed {
                Some(true) => self.rekey(entropy, &name, &[], Vec::new(), None),
                Some(false) => self.anchor_only(&name, &own),
                None => self
                    .proposed(
                        Ringed::Audience(&name),
                        (&[], Vec::new()),
                        Vec::new(),
                        Generation::Kept,
                        Vec::new(),
                        None,
                    )
                    .map(|_| true),
            }
            .unwrap_or(false);
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn anchor_only(
        &mut self,
        name: &(String, String),
        own: &Digest,
    ) -> Result<bool, seal::SealError> {
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let Some(log) = audience.ring.log.as_ref() else {
            return Ok(false);
        };
        let (anchor, moves) = if let Some(anchor) = self.placed(log, own) {
            (anchor, self.moves(&audience.ring, log, own))
        } else {
            let latest = self.position(own)?;
            (latest.clone(), vec![(latest, true)])
        };
        let tail = (log, audience.ring.entries.last());
        let mut run = Run::new(&self.device, &*self.holdings, tail, anchor);
        run.push_each(Self::anchors(own, moves))?;
        if run.is_empty() {
            return Ok(false);
        }
        let (entries, bytes) = run.signed();
        self.proposed(
            Ringed::Audience(name),
            (&entries, bytes),
            Vec::new(),
            Generation::Kept,
            Vec::new(),
            None,
        )?;
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn dropped_held(
        &self,
        name: &(String, String),
        log: &Fold,
    ) -> BTreeMap<Digest, String> {
        let mut dropped = self.owners(&log.dropped().copied().collect());
        dropped.retain(|root, user| {
            let key = (name.0.clone(), name.1.clone(), user.clone());
            self.rows.contains_key(&key)
                && !self.deleted.contains_key(&key)
                && log.kind(root) == Some(Kind::Account)
        });
        dropped
    }

    /// docs/spec/sync/keys.yaml, Anchored, Added, Unverified
    pub(super) fn add_dropped(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let held: Vec<((String, String), BTreeMap<Digest, String>)> = self
            .audiences
            .iter()
            .filter_map(|(name, audience)| {
                let log = audience.ring.log.as_ref()?;
                Some((name.clone(), self.dropped_held(name, log)))
            })
            .collect();
        for user in held.iter().flat_map(|(_, dropped)| dropped.values()) {
            self.named_user(user);
        }
        let due: Vec<((String, String), Grantee, Vec<Digest>)> = held
            .into_iter()
            .filter_map(|(name, dropped)| {
                let audience = self.audiences.get(&name)?;
                let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
                if dropped.is_empty()
                    || !audience.ring.settled(log.length())
                    || log.rooted(named, &own).is_err()
                    || !self.vouched(&name, log, &own, &|_, row| Some(row.to_owned()))
                {
                    return None;
                }
                let (member, via) = dropped.into_iter().find_map(|(root, user)| {
                    let member = self
                        .member(&user, false)
                        .filter(|member| member.0 == root)?;
                    Some((member, self.fitting(log, named, &root)?))
                })?;
                Some((name, member, via))
            })
            .collect();
        let mut moved = false;
        for (name, member, via) in due {
            let id = (self.audiences.get(&name))
                .and_then(|audience| audience.ring.log.as_ref())
                .and_then(|log| log.key())
                .map(|(id, _)| *id);
            moved |= self
                .join(entropy, &name, (member, false), (id.as_ref(), via), None)
                .unwrap_or(false);
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(super) fn unadd(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let mut removals: BTreeMap<(String, String), Vec<Digest>> = BTreeMap::new();
        for key in &self.unadded {
            let name = (key.0.clone(), key.1.clone());
            let (Some(audience), Some(accounts)) = (
                self.audiences.get(&name),
                self.deleted
                    .get(key)
                    .and_then(|deleted| deleted.accounts.as_ref()),
            ) else {
                continue;
            };
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            if !audience.ring.settled(log.length())
                || log.rooted(named, &own).is_err()
                || audience.opened.is_empty()
            {
                continue;
            }
            removals.entry(name).or_default().extend(
                accounts
                    .iter()
                    .filter(|root| **root != own && log.rooted(named, root).is_ok()),
            );
        }
        let mut moved = false;
        for (name, removed) in removals {
            if !removed.is_empty() {
                moved |= self
                    .rekey(entropy, &name, &removed, Vec::new(), None)
                    .unwrap_or(false);
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Generation, Linked
    pub(crate) fn revoke(
        &mut self,
        entropy: &mut Entropy,
        device: &[u8; 32],
    ) -> Result<bool, seal::SealError> {
        let own = self.device.key();
        if *device == own || self.stale() {
            return Ok(false);
        }
        let Some(Account {
            root,
            opened: (older, _),
            ..
        }) = &*self.account
        else {
            return Ok(false);
        };
        let root = *root;
        let (Some(ring), Some(log)) = (self.rings.get(&root), self.holdings.accounts.get(&root))
        else {
            return Ok(false);
        };
        let Some(gone) = log.members().find(|member| {
            member.key == *device && matches!(member.kind, Kind::Device | Kind::Link)
        }) else {
            return Ok(false);
        };
        if !ring.settled(log.length()) {
            return Ok(false);
        }
        let mut recipients = Vec::new();
        let mut publics = Vec::new();
        let mut known = None;
        for member in log.members().filter(|member| member.key != *device) {
            if member.kind == Kind::Link {
                known = Some(member);
                continue;
            }
            let (recipient, public) = log
                .recipient_of(&member.key)
                .and_then(|name| Some((*name, log.public(name)?.clone())))
                .ok_or(seal::SealError::Malformed("a member with no public"))?;
            recipients.push((member, recipient));
            publics.push(public);
        }
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let link = seal::link(entropy, &root, &key, older)?;
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops = vec![Op::Remove { member: gone }];
        ops.extend(known.map(|member| Op::Remove { member }));
        ops.push(Op::Key {
            id: *key.id(),
            recipient: holder.published().clone(),
            prev: Some(link),
        });
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for ((member, recipient), public) in recipients.iter().zip(&publics) {
            let wrap = seal::wrap(entropy, &root, public, &key)?;
            self.counted.wrapped += 1;
            if member.key == own {
                own_wrap = Some(Self::keyring_wrap(root, *key.id(), own, *recipient, &wrap));
            }
            wraps.push(Self::wrap_row(
                key.id(),
                member.kind,
                &member.key,
                recipient,
                &wrap,
            ));
        }
        wraps.push(link_wrap);
        self.proposed(
            Ringed::Account(root),
            (&entries, bytes),
            wraps,
            Generation::Fresh(own_wrap.map(|wrap| (key, holder, wrap))),
            Vec::new(),
            None,
        )?;
        Ok(true)
    }
}
