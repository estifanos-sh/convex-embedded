//! Joining, removing and rekeying: the acts that move an audience's key.

use super::{
    Account, Anchor, BTreeMap, BTreeSet, Digest, Draft, Entropy, Entry, KEY_ID, Key, KeyringEntry,
    KeyringRecipient, KeyringWrap, Keys, Kind, Log, Member, Name, Op, Owed, Proposed, Recipient,
    Value, Wrap, encoded, keyed, kind_byte, marked, ordinal, owing, unvouched,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Added: an `Add` of `member` and one wrap of the newest generation
    /// to its account's newest public half, whatever the audience's size; a sealer's `Add` names
    /// that public half and is wrapped nothing (Sealer).
    pub(super) fn join(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        (member, sealer): ((Digest, [u8; 32]), bool),
        (id, via): (&[u8; KEY_ID], Vec<Digest>),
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
        let newest = *audience
            .opened
            .keys()
            .next_back()
            .ok_or(seal::SealError::Malformed("a key"))?;
        let Some((key, _)) = audience.opened.get(&newest) else {
            return Ok(false);
        };
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let anchor = self.position(&own.root)?;
        if !self.admits(log, &own.root, &anchor) {
            return Ok(false);
        }
        let wrap = if sealer {
            None
        } else {
            self.counted.wrapped += 1;
            Some(seal::wrap(entropy, &root, &member.1, key)?)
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
            .map(|wrap| Self::wrap_row(id, Kind::Account, &member.0, &member.1, wrap))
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
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                id: appended,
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

    /// docs/spec/sync/keys.yaml, Added: the `Remove` of `owed`'s user from the audience `name` and
    /// a fresh generation past it; owed until the audience's log is held and settled. One of a user
    /// the log names no member, once its row is `gone` from the deployment, is kept as a pending
    /// delete instead, looked at only as that log moves.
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
        // docs/spec/sync/keys.yaml, Added: every current account root naming the user, however
        // many name it, leaves in the one append.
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
            // docs/spec/sync/keys.yaml, Added: a removal of a user the log names no member stays
            // owed until the log removes it past the owe, so an `Add` ordered later pays it.
            let cleared = audience.ring.named.iter().any(|root| {
                log.removed(root).is_some_and(|at| at >= owed.at)
                    && self
                        .holdings
                        .accounts
                        .get(root)
                        .is_some_and(|account| account.names(&user))
            });
            // docs/spec/sync/keys.yaml, Added: only a `Key` past the `Remove` pays the owe.
            if (cleared && !log.removing()) || log.rooted(named, &own).is_err() {
                self.pay(owed);
            } else if gone {
                // docs/spec/sync/keys.yaml, Added: once the deployment holds no such row, the
                // removal is kept as a pending delete, which an `Add` ordered later still owes.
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
        self.rekey(entropy, name, &removed, vec![owed], None)
    }

    /// docs/spec/sync/keys.yaml, Generation: a fresh generation of the audience `name`, after the
    /// `Remove` of each of `removed`, linked to the one it replaces and wrapped to every remaining
    /// account member at its newest generation, its wraps staged ahead of the one append carrying
    /// the `Remove`s and the `Key` (Paged); a member whose account log is split is wrapped nothing,
    /// and nothing is signed until it agrees.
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
        let users = self.owners(&undone);
        let (readd, undone): (Vec<Member>, Vec<Member>) = undone.into_iter().partition(|member| {
            users.get(&member.key).is_some_and(|user| {
                let key = (name.0.clone(), name.1.clone(), user.clone());
                self.rows.contains_key(&key) && !self.deleted.contains_key(&key)
            })
        });
        let dropped: BTreeSet<Digest> = undone.iter().map(|member| member.key).collect();
        // docs/spec/sync/keys.yaml, Anchored: a member a since-removed device removed, whose
        // membership row this device holds, is added again, as one a since-removed device added
        // is kept; one whose row it holds none of stays removed.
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
                    && self.rings.get(*member).is_none_or(|ring| !ring.split)
            })
            .map(|(member, _, _)| Member {
                kind: Kind::Account,
                key: *member,
            })
            .collect();
        let owners = self.owners(&unremoved);
        let unremoved: Vec<Member> = unremoved
            .into_iter()
            .filter(|member| {
                owners.get(&member.key).is_some_and(|user| {
                    let key = (name.0.clone(), name.1.clone(), user.clone());
                    self.rows.contains_key(&key) && !self.deleted.contains_key(&key)
                })
            })
            .collect();
        let rejoined: BTreeSet<Digest> = unremoved.iter().map(|member| member.key).collect();
        let mut recipients = Vec::with_capacity(audience.ring.named.len());
        for member in audience.ring.named.iter().filter(|member| {
            rejoined.contains(*member)
                || (!removed.contains(member)
                    && !dropped.contains(*member)
                    && log.rooted(named, member).is_ok())
        }) {
            if self.rings.get(member).is_some_and(|ring| ring.split) {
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
        // docs/spec/sync/keys.yaml, Staged: the recipients filed are those the newest generation
        // wraps at another key, or not at all.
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
            (Some((key, holder, link)), _) => (*key.id(), *holder.public(), link.clone()),
            (None, Some(kept)) => (*kept.key.id(), *kept.holder.public(), kept.link.clone()),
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
        // docs/spec/sync/keys.yaml, Invited: a `Key` that removes nobody voids no invite and
        // wraps its generation to each live one's recipient, so an escrow never falls behind.
        let escrowed: Vec<(Digest, [u8; 32])> = if leaving == 0 {
            log.escrows(&self.holdings)
                .map(|(invite, recipient)| (*invite, *recipient))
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
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &staging.key)?;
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
        // Members the entries add again are named only past a staged `Remove`, so their wraps ride the
        // `Key`'s call, after the `Add`s.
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
        if !escrows.is_empty()
            && let Some(append) = self.appends.iter_mut().find(|each| each.id == appended)
        {
            append.args.insert("escrows", Value::Array(escrows));
        }
        self.proposals.insert(appended, root);
        for (page, members) in pages {
            self.pages.insert(page, root);
            staging.pages.insert(page, members);
        }
        for each in &owed {
            self.lift(&owing(each));
        }
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                id: appended,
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

    /// The user each of `members` names, by the account logs held.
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

    /// docs/spec/sync/keys.yaml, Generation: each audience this account is a member of whose
    /// newest generation is wrapped to an older generation of the account, or which holds a
    /// `Remove` past it, re-keyed past it, so a device the account removed, or a member the log
    /// removed, opens no value sealed after; derived from the logs and wraps held, so a restart
    /// between the account's `Key` and an audience's re-keys it still.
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

    /// docs/spec/sync/keys.yaml, Added: the `Remove`, and a fresh generation past it, of each
    /// account of a user whose membership row this device holds deleted that the log added since
    /// the delete was delivered, so a delete never forgets an `Add` ordered after it.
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

    /// docs/spec/sync/keys.yaml, Generation and Linked: the `Remove` of this account's device
    /// `device`, the `Remove` of the link it knew, a fresh generation of the account linked to the
    /// one it replaces and wrapped to every remaining member, and the next link sealed under it,
    /// in one append; each audience the account reads is re-keyed once the deployment orders it.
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
            opened: Some((older, _)),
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
        let mut known = None;
        for member in log.members().filter(|member| member.key != *device) {
            if member.kind == Kind::Link {
                known = Some(member);
                continue;
            }
            let recipient = seal::agreement(&member.key)?;
            recipients.push(Recipient { member, recipient });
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
            recipient: *holder.public(),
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
        for recipient in &recipients {
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &key)?;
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
        if let Some(ring) = self.rings.get_mut(&root) {
            ring.proposed = Some(Proposed {
                id: appended,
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
