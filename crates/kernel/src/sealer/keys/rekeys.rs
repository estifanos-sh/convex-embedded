//! docs/spec/sync/keys.yaml, Added, Generation

use super::{
    Account, Anchor, BTreeMap, BTreeSet, Digest, Draft, Entropy, Entry, KEY_ID, Key, KeyringEntry,
    KeyringRecipient, KeyringWrap, Keys, Kind, Log, Member, Name, Op, Owed, Proposed, Public,
    Recipient, Sent, Value, Wrap, encoded, keyed, kind_byte, marked, ordinal, owing, unvouched,
};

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
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let anchor = self.position(&own.root)?;
        if !self.admits(log, &own.root, &anchor) {
            return Ok(false);
        }
        // docs/spec/sync/keys.yaml, Generation
        let wrap = match (sealer, id) {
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
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Add {
                member: Member {
                    kind: if sealer { Kind::Sealer } else { Kind::Account },
                    key: member.0,
                },
                recipient: Some(member.1),
                via,
                public: None,
            }],
        )?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let wraps: Vec<_> = wrap
            .iter()
            .map(|(id, wrap)| Self::wrap_row(id, Kind::Account, &member.0, &member.1, wrap))
            .collect();
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an add"))?
            .digest()?;
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        if let Some(each) = &owed {
            self.lift(&owing(each));
        }
        let calls = self.calls_since(appended);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
                prev,
                tip,
                length,
                entries: stored,
                owed: owed.into_iter().collect(),
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        self.hold(name);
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

    /// docs/spec/sync/keys.yaml, Added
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
        // docs/spec/sync/keys.yaml, Added
        let removed: Vec<Digest> = audience
            .ring
            .named
            .iter()
            .copied()
            .filter(|root| {
                (log.rooted(named, root).is_ok() || log.sealer(root).is_some())
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            })
            .collect();
        let newest = audience.opened.keys().next_back().copied();
        if removed.is_empty() {
            // docs/spec/sync/keys.yaml, Added
            let cleared = audience.ring.named.iter().any(|root| {
                log.removed(root).is_some_and(|at| at >= owed.at)
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            });
            // docs/spec/sync/keys.yaml, Added
            if (cleared && !log.removing()) || log.rooted(named, &own).is_err() {
                self.pay(owed);
            } else if gone {
                // docs/spec/sync/keys.yaml, Added
                let key = (name.0.clone(), name.1.clone(), owed.user.clone());
                self.pend(key, &owed.member, Some(owed.at), owed.push);
                self.pay(owed);
            }
            return Ok(false);
        }
        if newest.is_none() {
            if log.rooted(named, &own).is_err() {
                self.pay(owed);
            }
            return Ok(false);
        }
        if removed.contains(&own) {
            return self.depart(name, &removed, owed);
        }
        self.rekey(entropy, name, &removed, vec![owed], None)
    }

    /// docs/spec/sync/keys.yaml, Added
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
        let anchor = self.position(&own)?;
        if !self.admits(log, &own, &anchor) {
            return Ok(false);
        }
        let ops: Vec<Op> = removed
            .iter()
            .map(|key| Op::Remove {
                member: Member {
                    kind: if log.sealer(key).is_some() {
                        Kind::Sealer
                    } else {
                        Kind::Account
                    },
                    key: *key,
                },
            })
            .collect();
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(&mut entries, Some(&anchor), ops)?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a removal"))?
            .digest()?;
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, Vec::new(), Vec::new());
        self.proposals.insert(appended, root);
        self.lift(&owing(&owed));
        let calls = self.calls_since(appended);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
                prev,
                tip,
                length,
                entries: stored,
                owed: vec![owed],
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        self.hold(name);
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
        from: Option<Anchor>,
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
        let anchor = self.position(&own)?;
        if !self.admits(log, &own, &anchor) {
            return Ok(false);
        }
        let undone: Vec<Member> = log
            .members()
            .filter(|member| {
                member.key != own
                    && !removed.contains(&member.key)
                    && unvouched(log, &self.holdings, &member.key)
            })
            .collect();
        let voided: BTreeSet<Digest> = undone.iter().map(|member| member.key).collect();
        let standing: Vec<Member> = log
            .members()
            .filter(|member| {
                member.kind == Kind::Account
                    && !removed.contains(&member.key)
                    && !voided.contains(&member.key)
            })
            .collect();
        let mut seated: BTreeSet<String> = self.owners(&standing).into_values().collect();
        let (readd, undone) = self.rejoining(name, undone, &mut seated);
        let dropped: BTreeSet<Digest> = undone.iter().map(|member| member.key).collect();
        // docs/spec/sync/keys.yaml, Anchored
        let unremoved: Vec<Member> = log
            .removers()
            .filter(|(member, device, by)| {
                **member != own
                    && !removed.contains(*member)
                    && self
                        .holdings
                        .accounts
                        .get(*by)
                        .is_some_and(|account| !account.device(device))
                    && self.holdings.accounts.contains_key(*member)
                    && self.rings.get(*member).is_none_or(|ring| !ring.split())
            })
            .map(|(member, _, _)| Member {
                kind: Kind::Account,
                key: *member,
            })
            .collect();
        let (unremoved, _) = self.rejoining(name, unremoved, &mut seated);
        let rejoined: BTreeSet<Digest> = unremoved.iter().map(|member| member.key).collect();
        let mut recipients = Vec::with_capacity(audience.ring.named.len());
        for member in audience.ring.named.iter().filter(|member| {
            rejoined.contains(*member)
                || (!removed.contains(member)
                    && !dropped.contains(*member)
                    && log.rooted(named, member).is_ok())
        }) {
            // docs/spec/sync/keys.yaml, Added, Generation
            if self.rings.get(member).is_some_and(|ring| !ring.active()) {
                return Ok(false);
            }
            let (_, public) = self
                .holdings
                .accounts
                .get(member)
                .and_then(Log::key)
                .ok_or(seal::SealError::Malformed("a member account's key"))?;
            recipients.push(Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: *member,
                },
                recipient: *public,
            });
        }
        // docs/spec/sync/keys.yaml, Staged
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .filter(|each| log.wrapped(&each.member.key) != Some(&each.recipient))
            .map(|each| KeyringRecipient {
                kind: kind_byte(Kind::Account),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let marks: BTreeSet<Digest> = filed.iter().map(|each| each.member).collect();
        let current: BTreeMap<Digest, [u8; 32]> = recipients
            .iter()
            .map(|each| (each.member.key, each.recipient))
            .collect();
        let older_id = *older.id();
        let kept = audience
            .staging
            .as_ref()
            .filter(|staging| staging.holds(&older_id, &current));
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
        let mut ops: Vec<Op> = removed
            .iter()
            .map(|key| Member {
                kind: if log.sealer(key).is_some() {
                    Kind::Sealer
                } else {
                    Kind::Account
                },
                key: *key,
            })
            .chain(undone)
            .chain(readd.iter().cloned())
            .map(|member| Op::Remove { member })
            .collect();
        let leaving = ops.len();
        // docs/spec/sync/keys.yaml, Invited
        let escrowed: Vec<(Digest, Public)> = if leaving == 0 {
            log.escrows(&self.holdings)
                .filter_map(|(invite, recipient)| Some((*invite, log.public(recipient)?.clone())))
                .collect()
        } else {
            Vec::new()
        };
        for member in readd.iter().chain(&unremoved) {
            let (_, public) = self
                .holdings
                .accounts
                .get(&member.key)
                .and_then(Log::key)
                .ok_or(seal::SealError::Malformed("a member account's key"))?;
            ops.push(Op::Add {
                member: member.clone(),
                recipient: Some(*public),
                via: Vec::new(),
                public: None,
            });
        }
        let mut ops: Vec<(Op, Option<Anchor>)> = ops.into_iter().map(|op| (op, None)).collect();
        ops.push((
            Op::Key {
                id,
                recipient: public,
                members: seal::committed(&recipients)?,
                prev: Some(link),
            },
            from,
        ));
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.carried(&mut entries, Some(&anchor), ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a fresh generation"))?
            .digest()?;
        let kept = self
            .audiences
            .get_mut(name)
            .and_then(|audience| audience.staging.take());
        let mut staging = match (fresh, kept) {
            (Some((key, holder, link)), _) => Box::new(Draft::new(key, holder, link, older_id)),
            (None, Some(kept)) => kept,
            (None, None) => return Err(seal::SealError::Malformed("a staging")),
        };
        let mut wraps = Vec::with_capacity(recipients.len());
        for recipient in &recipients {
            let member = recipient.member.key;
            if staging.filed.contains(&member) {
                continue;
            }
            if let Some((_, row)) = staging.wraps.get(&member) {
                wraps.push((member, row.clone()));
                continue;
            }
            let public = self.holdings.public(&member, &recipient.recipient)?;
            let wrap = seal::wrap(entropy, &root, &public, &staging.key)?;
            self.counted.wrapped += 1;
            if member == own {
                staging.own = Some(KeyringWrap {
                    root,
                    key: id,
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            let row = Self::wrap_row(&id, Kind::Account, &member, &recipient.recipient, &wrap);
            let row = if marks.contains(&member) {
                marked(row)
            } else {
                row
            };
            staging
                .wraps
                .insert(member, (recipient.recipient, row.clone()));
            wraps.push((member, row));
        }
        let stored = keyed(&bytes, bytes.len().saturating_sub(1), &filed);
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        // docs/spec/sync/keys.yaml, Staged, Paged
        let rides: BTreeSet<Digest> = rejoined
            .iter()
            .copied()
            .chain(readd.iter().map(|member| member.key))
            .collect();
        wraps.sort_by_key(|(member, _)| rides.contains(member));
        let tail = wraps
            .iter()
            .filter(|(member, _)| rides.contains(member))
            .count();
        let escrows = self.escrows(entropy, &root, &escrowed, &staging.key)?;
        let (appended, pages) = self.paged(Some(&root), &id, bytes, leaving, (wraps, tail));
        if !escrows.is_empty() {
            self.counted.rooting += 1;
            let at = self.appends.partition_point(|each| each.id < appended);
            if let Some(append) = self.appends.get_mut(at).filter(|each| each.id == appended) {
                append.args.insert("escrows", Value::Array(escrows));
            }
        }
        self.proposals.insert(appended, root);
        let first = pages.iter().map(|(page, _)| *page).fold(appended, u64::min);
        for (page, members) in pages {
            self.pages.insert(page, root);
            staging.pages.insert(page, members);
        }
        for each in &owed {
            self.lift(&owing(each));
        }
        let calls = self.calls_since(first);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
                prev,
                tip,
                length,
                entries: stored,
                owed,
                rekeyed: None,
                rekeys: true,
                staging: Some(staging),
            });
        }
        self.hold(name);
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Added
    /// docs/spec/sync/keys.yaml, Anchored, Trusted
    fn rejoining(
        &self,
        name: &(String, String),
        members: Vec<Member>,
        seated: &mut BTreeSet<String>,
    ) -> (Vec<Member>, Vec<Member>) {
        let users = self.owners(&members);
        let mut roots: BTreeMap<&String, usize> = BTreeMap::new();
        for user in users.values() {
            *roots.entry(user).or_default() += 1;
        }
        members.into_iter().partition(|member| {
            let Some(user) = users.get(&member.key) else {
                return false;
            };
            let key = (name.0.clone(), name.1.clone(), user.clone());
            let rejoins = !seated.contains(user)
                && (roots.get(user) == Some(&1) || self.direct(&member.key))
                && self.rows.contains_key(&key)
                && !self.deleted.contains_key(&key);
            if rejoins {
                seated.insert(user.clone());
            }
            rejoins
        })
    }

    pub(super) fn owners(&self, members: &[Member]) -> BTreeMap<Digest, String> {
        if members.is_empty() {
            return BTreeMap::new();
        }
        let keys: BTreeSet<Digest> = members.iter().map(|member| member.key).collect();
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
        let Some((_, public)) = self.holdings.accounts.get(&own).and_then(Log::key) else {
            return false;
        };
        let public = *public;
        let stale: Vec<(String, String)> = self
            .audiences
            .iter()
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
    #[expect(
        clippy::too_many_lines,
        reason = "one removal, the account's fresh generation and every remaining member's wrap, as one append carries them"
    )]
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
        }) = &self.account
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
            recipients.push(Recipient { member, recipient });
            publics.push(public);
        }
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let link = seal::link(entropy, &root, &key, older)?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops = vec![Op::Remove { member: gone }];
        ops.extend(known.map(|member| Op::Remove { member }));
        let at = ops.len();
        ops.push(Op::Key {
            id: *key.id(),
            recipient: holder.published().clone(),
            members: seal::committed(&recipients)?,
            prev: Some(link),
        });
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a removal"))?
            .digest()?;
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for (recipient, public) in recipients.iter().zip(&publics) {
            let wrap = seal::wrap(entropy, &root, public, &key)?;
            self.counted.wrapped += 1;
            if recipient.member.key == own {
                own_wrap = Some(KeyringWrap {
                    root,
                    key: *key.id(),
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            wraps.push(Self::wrap_row(
                key.id(),
                recipient.member.kind,
                &recipient.member.key,
                &recipient.recipient,
                &wrap,
            ));
        }
        wraps.push(link_wrap);
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(each.member.kind),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let mut filed = Some(filed);
        let stored = bytes
            .iter()
            .enumerate()
            .map(|(index, entry)| KeyringEntry {
                bytes: entry.clone(),
                recipients: if index == at {
                    filed.take().unwrap_or_default()
                } else {
                    Vec::new()
                },
            })
            .collect();
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        let calls = self.calls_since(appended);
        if let Some(ring) = self.rings.get_mut(&root) {
            ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
                prev,
                tip,
                length,
                entries: stored,
                owed: Vec::new(),
                rekeyed: own_wrap.map(|wrap| (key, holder, wrap)),
                rekeys: true,
                staging: None,
            });
        }
        self.owe_anchors(&root);
        Ok(true)
    }
}
