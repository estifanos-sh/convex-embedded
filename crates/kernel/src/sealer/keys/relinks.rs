//! docs/spec/sync/keys.yaml, Linked, Succeeded

use super::{
    Account, BTreeMap, BTreeSet, Code, Digest, Entropy, Entry, Grantee, Hex, Key, KeyringEntry,
    KeyringRecipient, KeyringWrap, Keys, Kind, Log, Member, Name, Object, Op, Owed, Proposed,
    Recipient, Rooted, STAGED, Sent, Successor, Value, Wrap, encoded, kind_byte, marked, text,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Linked
    pub(super) fn shown(&self) -> Option<Code> {
        let account = self.account.as_ref()?;
        let (newest, _) = &account.opened;
        let log = self.holdings.accounts.get(&account.root)?;
        let coded = log.coded().filter(|coded| !log.spent(&coded.key))?;
        let mut at = log.newest()?;
        if log.generation(at)?.0 != newest.id() {
            return None;
        }
        let mut key = newest.clone();
        while at > coded.generation {
            let older = *log.generation(at - 1)?.0;
            key = seal::unlink(&account.root, &key, log.link(at)?, &older).ok()?;
            at -= 1;
        }
        Code::open(&account.root, &key, &coded.key, &coded.nonce, &coded.sealed).ok()
    }

    /// docs/spec/sync/keys.yaml, Linked
    pub(super) fn linking(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        key: &Key,
    ) -> Result<(Op, Value), seal::SealError> {
        let code = Code::fresh(entropy);
        let link = code.member(root, Kind::Link)?;
        let (nonce, sealed) = code.seal(entropy, root, key, &link.key())?;
        let recipient = *link.holder().public();
        let wrap = seal::wrap(entropy, root, link.holder().published(), key)?;
        self.counted.wrapped += 1;
        let row = Self::wrap_row(key.id(), Kind::Link, &link.key(), &recipient, &wrap);
        Ok((
            Op::Linked {
                key: link.key(),
                nonce,
                sealed,
                public: link.holder().published().clone(),
            },
            row,
        ))
    }

    /// docs/spec/sync/keys.yaml, Linked
    pub(super) fn relink(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        if self.stale() {
            return Ok(false);
        }
        let Some(Account {
            root,
            opened: (key, _),
            ..
        }) = &self.account
        else {
            return Ok(false);
        };
        let (root, key) = (*root, key.clone());
        let (Some(ring), Some(log)) = (self.rings.get(&root), self.holdings.accounts.get(&root))
        else {
            return Ok(false);
        };
        let tip = *log.tip();
        if self.shows == Some(tip) || !ring.settled(log.length()) || log.unkeyed() {
            return Ok(false);
        }
        if self.shown().is_some() {
            self.shows = Some(tip);
            return Ok(false);
        }
        let known = log.members().find(|member| member.kind == Kind::Link);
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops: Vec<Op> = known
            .map(|member| Op::Remove { member })
            .into_iter()
            .collect();
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("a link"))?
            .digest()?;
        let wraps = vec![link_wrap];
        let stored = bytes
            .iter()
            .map(|entry| KeyringEntry {
                bytes: entry.clone(),
                recipients: Vec::new(),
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
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn reroot(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let mut successors = Vec::new();
        for (name, audience) in &self.audiences {
            let Some(log) = audience.ring.log.as_ref() else {
                continue;
            };
            if !audience.ring.split()
                || !matches!(audience.next, Successor::Unsigned)
                || self.rooting(name)
            {
                continue;
            }
            let apart: BTreeSet<Digest> = audience
                .ring
                .apart()
                .filter_map(|signer| log.signs_for(&self.holdings, signer))
                .collect();
            if apart.contains(&own)
                || log
                    .rooted(
                        &Name::Audience {
                            table: name.0.clone(),
                            row: name.1.clone(),
                        },
                        &own,
                    )
                    .is_err()
            {
                continue;
            }
            let members: Vec<Grantee> = log
                .members()
                .filter(|member| {
                    member.kind == Kind::Account
                        && member.key != own
                        && !apart.contains(&member.key)
                })
                .filter_map(|member| {
                    let (_, public) = self.holdings.accounts.get(&member.key)?.key()?;
                    Some((member.key, *public))
                })
                .collect();
            let length = u32::try_from(log.length())
                .map_err(|_| seal::SealError::Malformed("a log past an ordinal"))?;
            let (successions, base) = log.succession();
            let generations = log
                .newest()
                .map_or_default(|newest| newest.saturating_add(1));
            let keyed = !matches!(audience.ring.name(), Some(Name::Row { keyed: false, .. }));
            successors.push((
                (name.clone(), keyed),
                members,
                Op::Succeeds {
                    root: *log.root(),
                    length,
                    tip: *log.tip(),
                    successions: successions.saturating_add(1),
                    generations: base.saturating_add(generations),
                },
            ));
        }
        let moved = !successors.is_empty();
        for ((name, keyed), members, succeeds) in successors {
            self.root_audience(
                entropy,
                (&name, keyed),
                own,
                &members,
                Vec::new(),
                Some(succeeds),
            )?;
        }
        Ok(moved)
    }

    /// docs/spec/sync/keys.yaml, Rooted, Hosted; docs/spec/fields/sealed.yaml, Call
    pub(crate) fn root_row(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        (keyed, carried): (bool, bool),
    ) -> Result<(), seal::SealError> {
        let rooting = self.rooting(name);
        self.counted.rooting += 1;
        let held = self
            .audiences
            .get(name)
            .is_some_and(|audience| !audience.ring.entries.is_empty());
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return Ok(());
        };
        if rooting || held {
            return Ok(());
        }
        let before = self.appended;
        self.root_audience(entropy, (name, keyed), account, &[], Vec::new(), None)?;
        if carried {
            self.bear(name, name, before);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Rooted, Paged
    #[expect(
        clippy::too_many_lines,
        reason = "one root, its first members and their wraps, in the calls that carry them"
    )]
    pub(super) fn root_audience(
        &mut self,
        entropy: &mut Entropy,
        (name, keyed): (&(String, String), bool),
        account: Digest,
        members: &[(Digest, [u8; 32])],
        owed: Vec<Owed>,
        succeeds: Option<Op>,
    ) -> Result<(), seal::SealError> {
        let Some((own_public, own)) = self
            .holdings
            .accounts
            .get(&account)
            .and_then(Log::key)
            .map(|(_, public)| (*public, account))
        else {
            return Ok(());
        };
        let mut joined: BTreeMap<Digest, [u8; 32]> = BTreeMap::from([(own, own_public)]);
        for (root, public) in members {
            joined.insert(*root, *public);
        }
        let mut ops = vec![Op::Root {
            name: Name::Row {
                table: name.0.clone(),
                row: name.1.clone(),
                keyed,
            },
            member: Member {
                kind: Kind::Account,
                key: own,
            },
            public: None,
        }];
        ops.extend(succeeds);
        for (root, public) in joined.iter().filter(|(root, _)| **root != own) {
            ops.push(Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: (!keyed).then_some(*public),
                via: Vec::new(),
                public: None,
            });
        }
        let recipients: Vec<Recipient> = joined
            .iter()
            .map(|(root, public)| Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: *public,
            })
            .collect();
        let anchor = self.position(&account)?;
        let mut entries = Vec::new();
        let mut bytes = self.signed(&mut entries, Some(&anchor), ops)?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an audience with no root"))?
            .digest()?;
        // docs/spec/sync/keys.yaml, Generation
        if !keyed {
            let tip = entries
                .last()
                .ok_or(seal::SealError::Malformed("an audience with no root"))?
                .digest()?;
            let stored: Vec<KeyringEntry> = bytes
                .iter()
                .map(|bytes| KeyringEntry {
                    bytes: bytes.clone(),
                    recipients: Vec::new(),
                })
                .collect();
            let appended = self.append(None, bytes, Vec::new(), Vec::new());
            let calls = self.calls_since(appended);
            let rooting = |owed| Rooted {
                name: Some(name.clone()),
                root,
                tip,
                entries: stored.clone(),
                opened: None,
                owed,
                calls: calls.clone(),
            };
            // docs/spec/sync/keys.yaml, Hosted
            if value::Minted::decode(&name.1).is_some() {
                self.rooted(rooting(Vec::new()))?;
            }
            self.sign(appended, rooting(owed));
            return Ok(());
        }
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        bytes.extend(self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Key {
                id: *key.id(),
                recipient: holder.published().clone(),
                members: seal::committed(&recipients)?,
                prev: None,
            }],
        )?);
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for recipient in &recipients {
            let public = self
                .holdings
                .public(&recipient.member.key, &recipient.recipient)?;
            let wrap = seal::wrap(entropy, &root, &public, &key)?;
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
            wraps.push((
                recipient.member.key,
                marked(Self::wrap_row(
                    key.id(),
                    Kind::Account,
                    &recipient.member.key,
                    &recipient.recipient,
                    &wrap,
                )),
            ));
        }
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(Kind::Account),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let stored = super::keyed(&bytes, bytes.len().saturating_sub(1), &filed);
        let wrap = own_wrap.ok_or(seal::SealError::Malformed("a root's own wrap"))?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an audience with no key"))?
            .digest()?;
        // docs/spec/sync/keys.yaml, Paged
        let whole = bytes.len() <= STAGED && wraps.len() <= STAGED;
        let last = if whole {
            std::mem::take(&mut bytes)
        } else {
            bytes.pop().into_iter().collect()
        };
        let paged = (!whole).then_some(&root);
        let first = self.appended + 1;
        for (at, page) in bytes.chunks(STAGED).enumerate() {
            let mut call = Object::with_capacity(4);
            if at > 0 {
                call.insert("root", text(&Hex::encode(&root)));
            }
            call.insert(
                "entries",
                Value::Array(page.iter().cloned().map(Value::Bytes).collect()),
            );
            call.insert("wraps", Value::Array(Vec::new()));
            call.insert("senders", Value::Array(Vec::new()));
            self.sent(call);
        }
        let (appended, _) = self.paged(paged, key.id(), last, 0, (wraps, 0));
        // docs/spec/sync/keys.yaml, Hosted; docs/spec/fields/sealed.yaml, Unkeyed
        if value::Minted::decode(&name.1).is_some() {
            self.rooted(Rooted {
                name: Some(name.clone()),
                root,
                tip,
                entries: stored.clone(),
                opened: Some((key.clone(), key.holder()?, wrap.clone())),
                owed: Vec::new(),
                calls: Vec::new(),
            })?;
        }
        let calls = self.calls_since(first);
        self.sign(
            appended,
            Rooted {
                name: Some(name.clone()),
                root,
                tip,
                entries: stored,
                opened: Some((key, holder, wrap)),
                owed,
                calls,
            },
        );
        Ok(())
    }
}
