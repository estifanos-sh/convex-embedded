//! docs/spec/sync/keys.yaml, Linked, Succeeded

use seal::Item;

use super::owed::planned;
use super::{
    Account, BTreeMap, BTreeSet, Claim, Code, Digest, Entropy, Entry, Generation, Grantee, Key,
    KeyringEntry, Keys, Kind, Member, Name, Op, Owed, Ringed, Rooted, Rooter, Successor, Value,
    audience_name,
};

/// docs/spec/sync/keys.yaml, Succeeded
type Heir = (Op, BTreeMap<Digest, Vec<Digest>>, Vec<Digest>);

/// docs/spec/sync/keys.yaml, Linked
pub(crate) struct Shown {
    moved: (u64, u64),
    code: Option<Code>,
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Linked
    pub(super) fn shown(&self) -> Option<Code> {
        let moved = (self.account.moved(), self.holdings.moved());
        if let Some(held) = self
            .shown
            .borrow()
            .as_ref()
            .filter(|held| held.moved == moved)
        {
            return held.code.clone();
        }
        let code = self.opened_link();
        *self.shown.borrow_mut() = Some(Shown {
            moved,
            code: code.clone(),
        });
        code
    }

    /// docs/spec/sync/keys.yaml, Linked
    fn opened_link(&self) -> Option<Code> {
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
        #[cfg(feature = "counters")]
        self.opens.set(self.opens.get() + 1);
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
        }) = &*self.account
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
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let mut ops: Vec<Op> = known
            .map(|member| Op::Remove { member })
            .into_iter()
            .collect();
        let (linked, link_wrap) = self.linking(entropy, &root, &key)?;
        ops.push(linked);
        let bytes = self.signed(&mut entries, None, ops)?;
        self.proposed(
            Ringed::Account(root),
            (&entries, bytes),
            vec![link_wrap],
            Generation::Kept,
            Vec::new(),
            None,
        )?;
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn reroot(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let mut successors = Vec::new();
        // docs/spec/sync/keys.yaml, Succeeded
        let rooted = (self.device.key(), self.position(&own)?);
        let mut unmoved = false;
        for (name, audience) in &*self.audiences {
            let (Some(log), Some(named)) = (audience.ring.log.as_ref(), audience.ring.name())
            else {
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
                .filter_map(|signer| log.signs_for(&*self.holdings, signer))
                .collect();
            // docs/spec/sync/keys.yaml, Succeeded, Trusted
            if apart.contains(&own)
                || log.rooted(&audience_name(name), &own).is_err()
                || !self.vouched(name, log, &own, &|_, row| Some(row.to_owned()))
            {
                continue;
            }
            if audience
                .links()
                .filter_map(|held| held.ring.entries.first())
                .any(|root| {
                    (&root.body.signer, root.body.anchor.as_ref()) == (&rooted.0, Some(&rooted.1))
                })
            {
                unmoved = true;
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
            let bases: BTreeMap<Digest, Vec<Digest>> = members
                .iter()
                .map(|(member, _)| (*member, self.basis(log, named, (&own, member))))
                .collect();
            let length = u32::try_from(log.length())
                .map_err(|_| seal::SealError::Malformed("a log past an ordinal"))?;
            let (successions, base) = log.succession();
            let generations = log
                .newest()
                .map_or_default(|newest| newest.saturating_add(1));
            let keyed = !matches!(named, Name::Row { keyed: false, .. });
            let succeeds = Op::Succeeds {
                root: *log.root(),
                length,
                tip: *log.tip(),
                successions: successions.saturating_add(1),
                generations: base.saturating_add(generations),
            };
            let left: Vec<Digest> = apart
                .into_iter()
                .filter(|account| log.admits(account))
                .collect();
            successors.push(((name.clone(), keyed), members, (succeeds, bases, left)));
        }
        let mut moved = !successors.is_empty();
        if unmoved && self.settled(&own) {
            self.propose(&own, vec![Op::Pin { root: own }], Vec::new())?;
            moved = true;
        }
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
    ) -> Result<bool, seal::SealError> {
        let rooting = self.rooting(name);
        self.counted.rooting += 1;
        let held = self
            .audiences
            .get(name)
            .is_some_and(|audience| !audience.ring.entries.is_empty());
        if rooting || held {
            return Ok(true);
        }
        let Some(account) = self
            .account
            .as_ref()
            .map(|account| account.root)
            .filter(|root| {
                self.holdings
                    .accounts
                    .get(root)
                    .and_then(|log| log.key())
                    .is_some()
            })
        else {
            return Ok(false);
        };
        let before = self.appended;
        let root = self.root_audience(entropy, (name, keyed), account, &[], Vec::new(), None)?;
        if let Some(root) = root.filter(|_| carried) {
            self.bear(root, name, before);
        }
        Ok(true)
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
        succeeds: Option<Heir>,
    ) -> Result<Option<Digest>, seal::SealError> {
        let Some((own_public, own)) = self
            .holdings
            .accounts
            .get(&account)
            .and_then(|log| log.key())
            .map(|(_, public)| (*public, account))
        else {
            return Ok(None);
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
        // docs/spec/sync/keys.yaml, Borne
        let heads = 1 + usize::from(succeeds.is_some());
        let (succeeds, bases, left) =
            succeeds.map_or_default(|(succeeds, bases, left)| (Some(succeeds), bases, left));
        let successor = succeeds.is_some();
        ops.extend(succeeds);
        for root in joined.keys().filter(|root| **root != own) {
            ops.push(Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                seen: Some(self.seen_of(root)?),
                via: bases.get(root).cloned().unwrap_or_default(),
                public: None,
            });
        }
        // docs/spec/sync/keys.yaml, Succeeded
        let prior = self
            .audiences
            .get(name)
            .filter(|_| successor)
            .and_then(|audience| Some((audience.ring.log.as_ref()?, &audience.ring.named)));
        let mut marks: Vec<Digest> = prior
            .into_iter()
            .flat_map(|(log, named)| named.iter().filter(|member| log.fallen(member)).copied())
            .collect();
        marks.sort_by_key(|member| prior.and_then(|(log, _)| log.rests(member)));
        let prior = prior.map(|(log, _)| log);
        let claims: Vec<Claim> = left
            .into_iter()
            .map(Claim::Left)
            .chain(marks.into_iter().map(Claim::Mark))
            .chain(
                joined
                    .iter()
                    .map(|(member, published)| Claim::Wrap(*member, *published)),
            )
            .collect();
        // docs/spec/sync/keys.yaml, Succeeded
        let unreached = prior.map(|log| {
            let asked = claims
                .iter()
                .filter(|claim| !matches!(claim, Claim::Left(_)))
                .filter_map(Claim::account);
            let length = u32::try_from(log.length()).unwrap_or(u32::MAX);
            (*log.root(), log.claimed(asked, [], length))
        });
        let rows = ops.iter().skip(heads).map(Item::Entry);
        let adds = seal::pages((None, prior), self.context, rows);
        let asked = unreached.map(|(old, nodes)| (old, self.node_rows(&nodes)));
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
                })
                .collect();
            let first = self.appended + 1;
            self.claim_ahead(asked);
            let appended = self.cut(&root, bytes, (heads, adds));
            let calls = self.calls_since(first);
            let rooting = |owed| Rooted {
                name: Rooter::Audience(name.clone()),
                root,
                tip,
                entries: stored.clone(),
                opened: None,
                owed,
                calls: calls.clone(),
            };
            self.sign(appended, rooting(owed));
            // docs/spec/sync/keys.yaml, Hosted, Ordered; docs/spec/fields/sealed.yaml, Unkeyed
            self.rooted(rooting(Vec::new()))?;
            return Ok(Some(root));
        }
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let key_op = Op::Key {
            id: *key.id(),
            recipient: holder.published().clone(),
            prev: None,
        };
        let plan = planned((None, prior), self.context, &[], &claims, &key_op);
        bytes.extend(self.signed(&mut entries, Some(&anchor), vec![key_op])?);
        let (rows, own_wrap) =
            self.claim_rows(entropy, (root, &key), claims, &mut BTreeMap::new())?;
        let stored = super::keyed(&bytes);
        let wrap = own_wrap.ok_or(seal::SealError::Malformed("a root's own wrap"))?;
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an audience with no key"))?
            .digest()?;
        let first = self.appended + 1;
        self.claim_ahead(asked);
        let key_call: Vec<Vec<u8>> = bytes.pop().into_iter().collect();
        self.cut(&root, bytes, (heads, adds));
        let (appended, _) = self.paged(&root, key.id(), key_call, rows, plan);
        let eager = Rooted {
            name: Rooter::Audience(name.clone()),
            root,
            tip,
            entries: stored.clone(),
            opened: Some((key.clone(), key.holder()?, wrap.clone())),
            owed: Vec::new(),
            calls: Vec::new(),
        };
        let calls = self.calls_since(first);
        self.sign(
            appended,
            Rooted {
                name: Rooter::Audience(name.clone()),
                root,
                tip,
                entries: stored,
                opened: Some((key, holder, wrap)),
                owed,
                calls,
            },
        );
        // docs/spec/sync/keys.yaml, Hosted; docs/spec/fields/sealed.yaml, Unkeyed
        if value::Minted::decode(&name.1).is_some() {
            self.rooted(eager)?;
        }
        Ok(Some(root))
    }
}
