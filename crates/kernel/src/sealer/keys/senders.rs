//! docs/spec/sync/keys.yaml, Sender, Trusted

use super::{
    Audience, BTreeSet, Bound, Condition, Digest, Entropy, Fold, Found, HANDLE, Hex, Hunt, KEY_ID,
    Key, KeyringDeleted, KeyringSender, Keys, Name, Owed, Record, Recorded, Resolve, Sender,
    Tended, Under, Unopened, Wrapped, audience_name, pending, removed_since, sender_of,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn accounts(&mut self, user: &str) -> Option<Vec<Digest>> {
        let answered = self.users.get(user).cloned().flatten();
        let mut roots = answered.clone().unwrap_or_default();
        roots.extend(self.pins.get(user).filter(|pin| !roots.contains(pin)));
        if roots.is_empty() {
            self.counted.pruned += 1;
            roots.extend(self.logs.get(user).into_iter().flatten());
        }
        (answered.is_some() || !roots.is_empty()).then_some(roots)
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(super) fn prune(&mut self) {
        let mut keys = BTreeSet::new();
        for (table, row) in std::mem::take(&mut self.pruning) {
            let from = (table.clone(), row.clone(), String::new());
            keys.extend(
                self.deleted
                    .range(from..)
                    .map(|(key, _)| key)
                    .take_while(|(each, at, _)| *each == table && *at == row)
                    .cloned(),
            );
        }
        for user in std::mem::take(&mut self.named) {
            let from = (user.clone(), String::new(), String::new());
            keys.extend(
                self.unknown
                    .range(from..)
                    .take_while(|(each, _, _)| *each == user)
                    .map(|(user, table, row)| (table.clone(), row.clone(), user.clone())),
            );
        }
        for key in keys {
            self.counted.pruned += 1;
            self.resolve(key);
        }
    }

    pub(super) fn resolve(&mut self, key: (String, String, String)) {
        let Some(known) = self
            .deleted
            .get(&key)
            .map(|deleted| deleted.accounts.clone())
        else {
            return;
        };
        let Some(accounts) = known.or_else(|| self.accounts(&key.2)) else {
            self.unknown
                .insert((key.2.clone(), key.0.clone(), key.1.clone()));
            return;
        };
        self.unknown
            .remove(&(key.2.clone(), key.0.clone(), key.1.clone()));
        let name = (key.0.clone(), key.1.clone());
        let log = self
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref());
        let at = match (log, self.deleted.get(&key).and_then(|deleted| deleted.at)) {
            _ if accounts.is_empty() => return self.undelete(key),
            (Some(log), at) => {
                let at = at.unwrap_or_else(|| log.length());
                if !pending(&name, log, &accounts, at) && removed_since(log, &accounts, at) {
                    return self.undelete(key);
                }
                // docs/spec/sync/keys.yaml, Deleted
                if pending(&name, log, &accounts, at) {
                    self.unadded.insert(key.clone());
                }
                Some(at)
            }
            (None, _) => None,
        };
        let Some(deleted) = self.deleted.get_mut(&key) else {
            return;
        };
        if deleted.accounts.as_ref() != Some(&accounts) {
            self.seats.touch(&name);
        }
        deleted.accounts = Some(accounts);
        if deleted.at.is_none() && at.is_some() {
            deleted.at = at;
            self.unkept.deleted.push(KeyringDeleted {
                table: key.0,
                row: key.1,
                user: key.2,
                member: deleted.member.clone(),
                at,
                queued: deleted.queued,
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn trusted(
        &self,
        name: &(String, String),
        log: &Fold,
        account: &Digest,
        resolve: Resolve<'_>,
    ) -> bool {
        log.admitted(account)
            .is_some_and(|(by, _)| self.link_pins(name, log, (account, by)))
            || self.vouched(name, log, account, resolve)
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(super) fn joins(&self, owed: &Owed, name: &(String, String), resolve: Resolve<'_>) -> bool {
        !owed.removed
            && owed.user == self.user
            && owed.table == name.0
            && (owed.row == name.1
                || resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn vouched(
        &self,
        name: &(String, String),
        log: &Fold,
        account: &Digest,
        resolve: Resolve<'_>,
    ) -> bool {
        let Some((by, _)) = log.admitted(account) else {
            return false;
        };
        if by == account {
            return true;
        }
        // docs/spec/storage/ids.md, Settled
        let rooted = match self.audiences.get(name).and_then(|held| held.ring.name()) {
            Some(Name::Row { row, .. }) => Some(row.as_str()),
            _ => None,
        };
        let rows = [Some(name.1.as_str()), rooted];
        let joined = rows.into_iter().flatten().any(|row| {
            self.owed
                .about(&(name.0.clone(), row.to_owned()))
                .any(|owed| {
                    #[cfg(feature = "counters")]
                    self.trusting.set(self.trusting.get() + 1);
                    self.joins(owed, name, resolve)
                })
        });
        // docs/spec/sync/keys.yaml, Trusted
        let named = audience_name(name);
        !joined
            && (self.direct(by)
                || self
                    .via(by)
                    .any(|basis| basis.iter().all(|each| log.rooted(&named, each).is_ok())))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn direct(&self, root: &Digest) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        *root == own
            || (self.holdings.accounts.get(&own)).is_some_and(|log| log.pinned(root))
            || (self.added_in.get(root).into_iter().flatten())
                .filter_map(|name| self.audiences.get(name))
                .flat_map(|held| held.heard(root))
                .filter_map(|held| held.ring.log.as_ref())
                .any(|log| {
                    log.admitted_invite(root).is_some()
                        && log.admitted(root).is_some_and(|(by, _)| *by == own)
                        && !log.dead_as_held(&*self.holdings, root)
                })
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn via<'v>(&'v self, root: &'v Digest) -> impl Iterator<Item = Vec<Digest>> + 'v {
        let own = self.account.as_ref().map(|account| account.root);
        let heard = self
            .added_in
            .get(root)
            .into_iter()
            .flatten()
            .filter_map(|name| self.audiences.get(name))
            .flat_map(|held| held.heard(root));
        heard.filter_map(move |audience| {
            #[cfg(feature = "counters")]
            self.trusting.set(self.trusting.get() + 1);
            let own = own?;
            let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
            if log.rooted(named, &own).is_err() || log.rooted(named, root).is_err() {
                return None;
            }
            let (by, _) = log.admitted(root)?;
            if by == root || !self.direct(by) || log.dead_as_held(&*self.holdings, root) {
                return None;
            }
            let basis = log.basis(root)?;
            Some(basis.iter().copied().filter(|each| *each != own).collect())
        })
    }

    /// docs/spec/sync/keys.yaml, Unverified
    pub(super) fn fitting(&self, log: &Fold, named: &Name, root: &Digest) -> Option<Vec<Digest>> {
        if self.direct(root) {
            return Some(Vec::new());
        }
        self.via(root)
            .filter(|basis| basis.iter().all(|each| log.rooted(named, each).is_ok()))
            .min_by_key(Vec::len)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn basis(
        &self,
        log: &Fold,
        named: &Name,
        (own, member): (&Digest, &Digest),
    ) -> Vec<Digest> {
        let mut via = log
            .basis(member)
            .map(<[Digest]>::to_vec)
            .or_else(|| self.fitting(log, named, member))
            .or_else(|| log.basis(own).map(<[Digest]>::to_vec))
            .unwrap_or_default();
        via.retain(|each| each != own);
        via
    }

    /// docs/spec/sync/keys.yaml, Drawn
    pub(super) fn apart<Named>(
        handles: &std::collections::BTreeMap<[u8; HANDLE], Named>,
        entropy: &mut Entropy,
    ) -> Result<Key, seal::SealError> {
        loop {
            let key = Key::fresh(entropy)?;
            let held = (key.id().first_chunk::<HANDLE>())
                .is_some_and(|handle| handles.contains_key(handle));
            if !held {
                return Ok(key);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Sender
    pub(super) fn own_sender(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        at: u32,
    ) -> Result<Key, &'static str> {
        let device = self.device.key();
        let Some(audience) = self.audiences.get_mut(name) else {
            return Err("verified keyring");
        };
        if let Some((own, key)) = &audience.own
            && *own == at
        {
            return Ok(key.clone());
        }
        let root = audience.ring.root().ok_or("verified keyring")?;
        let records: Vec<([u8; KEY_ID], Vec<u8>)> = audience
            .records
            .get(&at)
            .into_iter()
            .flatten()
            .filter(|(id, _)| !self.unsealing.contains(*id))
            .map(|(id, record)| (*id, record.bytes.clone()))
            .collect();
        let (generation_key, generation_id, generation_public) = {
            let (key, holder) = Self::generation(audience, at).ok_or("newest generation")?;
            (key.clone(), *key.id(), holder.published().clone())
        };
        let generation_holder = generation_key.holder().map_err(|_| "generation")?;
        let log = audience.ring.log.as_ref().ok_or("verified keyring")?;
        for (id, bytes) in records {
            let Some(record) = sender_of(&bytes) else {
                continue;
            };
            if record.signer != device {
                continue;
            }
            if let Ok(key) = log.sender(
                &*self.holdings,
                (&generation_key, &generation_holder),
                &id,
                &record,
            ) {
                audience.own = Some((at, key.clone()));
                // docs/spec/sync/keys.yaml, Held
                if (audience.records.get_mut(&at))
                    .and_then(|records| records.get_mut(&id))
                    .is_some_and(Record::keep)
                {
                    self.unkept.senders.push(KeyringSender {
                        root,
                        key: generation_id,
                        sender: Hex::encode(&id),
                        bytes,
                    });
                }
                return Ok(key);
            }
        }
        let key = Self::apart(&self.handles, entropy).map_err(|_| "sender key")?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(
            &self.device,
            entropy,
            &root,
            (&generation_id, &generation_public),
            &writer,
            &key,
        )
        .map_err(|_| "sender record")?;
        self.counted.wrapped += 1;
        audience.own = Some((at, key.clone()));
        self.file_sender(name, at, (root, generation_id), &key, &record);
        Ok(key)
    }

    /// docs/spec/fields/sealed.yaml, Suited
    fn past(&self, audience: (&str, &str), unopened: Unopened) -> Unopened {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let unsuited = self
            .audiences
            .get(&name)
            .and_then(|held| held.ring.unsuited());
        match (unopened, unsuited) {
            (Unopened::Unheld(_), Some(suite)) => Unopened::Unsuited(suite),
            (unopened, _) => unopened,
        }
    }

    /// docs/spec/sync/keys.yaml, Sender
    pub(crate) fn forges(&self, (table, row, under): &super::Lacked) -> bool {
        self.audiences
            .get(&(table.clone(), row.clone()))
            .and_then(|held| held.era_of(under.generation))
            .is_some_and(|(held, generation)| match &held.ring.condition {
                Condition::Active(paged) => paged.unordered.forged(&Under {
                    generation,
                    ..*under
                }),
                Condition::Split { .. } | Condition::Unsuited(_) => false,
            })
    }

    /// docs/spec/fields/sealed.yaml, Delivered
    pub(crate) fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let under = seal::sealed_under(envelope).map_err(|error| match error {
            seal::SealError::Unsuited(suite) => Unopened::Unsuited(suite),
            _ => Unopened::Forged,
        })?;
        let mut out = Vec::new();
        self.sender(audience, under, asking, &mut |root, key| {
            out.clear();
            Bound::new(root, place.0, place.1)
                .and_then(|bound| bound.open(key, envelope, &mut out))
                .is_ok()
        })?;
        self.counted.opened += 1;
        Ok(out)
    }

    /// docs/spec/fields/sealed.yaml, Suited
    pub(crate) fn sender(
        &mut self,
        audience: (&str, &str),
        under: Under,
        asking: bool,
        opens: &mut dyn FnMut(&Digest, &Key) -> bool,
    ) -> Result<(), Unopened> {
        self.sought(audience, under, asking, opens)
            .map_err(|unopened| self.past(audience, unopened))
    }

    /// docs/spec/sync/sealer.yaml, Opened
    #[expect(
        clippy::too_many_lines,
        reason = "one lookup, the held keys then each record under the handle, to the wait it ends in"
    )]
    fn sought(
        &mut self,
        audience: (&str, &str),
        under: Under,
        asking: bool,
        opens: &mut dyn FnMut(&Digest, &Key) -> bool,
    ) -> Result<(), Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let handle = under.handle;
        let wait = |what| {
            if asking {
                Unopened::Unloaded
            } else {
                Unopened::Unheld(what)
            }
        };
        if let Some(missing) = self.unkeyed() {
            return Err(if missing {
                Unopened::Unheld("account key of this device")
            } else {
                wait("account key of this device")
            });
        }
        self.need_opened(&name);
        let row = self.audiences.hold(&name, Tended::kept);
        // docs/spec/sync/sealer.yaml, Asked
        let seated = under.generation >= row.succession().1;
        let Some((held, at)) = row.era(under.generation) else {
            return Err(Unopened::Forged);
        };
        // docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/keys.yaml, Split
        if (held.failed || held.ring.split()) && held.opened.is_empty() {
            return Err(Unopened::Unheld("keyring"));
        }
        // docs/spec/sync/keys.yaml, Anchored
        if held.unanchored.is_some() && held.opened.is_empty() {
            return Err(Unopened::Unheld("verified account log"));
        }
        if held.ring.log.is_none() {
            return Err(if matches!(held.found, Found::Unrooted | Found::Refused) {
                Unopened::Unheld("keyring")
            } else {
                wait("keyring")
            });
        }
        // docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/keys.yaml, Held
        let unwrapped = |held: &Audience| {
            let ended = match &held.wrap {
                Wrapped::Answered(Some(wrap)) => {
                    (held.ring.log.as_ref()).is_some_and(|log| log.ordinal(&wrap.key).is_some())
                }
                wrapped => wrapped.answered(),
            };
            if ended {
                Unopened::Unheld("wrap")
            } else {
                wait("wrap")
            }
        };
        if held.opened.is_empty() {
            return Err(unwrapped(held));
        }
        let root = held.ring.root().ok_or(Unopened::Forged)?;
        let (mut lower, mut upper) = ([0; KEY_ID], [u8::MAX; KEY_ID]);
        lower[..HANDLE].copy_from_slice(&handle);
        upper[..HANDLE].copy_from_slice(&handle);
        if (held.records.get(&at).into_iter())
            .flat_map(|records| records.range(lower..=upper))
            .filter_map(|(_, record)| record.opened())
            .any(|key| opens(&root, key))
        {
            return Ok(());
        }
        let Some(generation_key) = Self::generation(held, at).map(|(key, _)| key.clone()) else {
            let ordered = (held.ring.log.as_ref()).is_some_and(|log| log.generation(at).is_some());
            if ordered {
                return Err(if seated && !held.failed {
                    unwrapped(held)
                } else {
                    Unopened::Unheld("generation")
                });
            }
            // docs/spec/sync/keys.yaml, Succeeded
            if !seated {
                return Err(Unopened::Forged);
            }
            let named = Under {
                generation: at,
                ..under
            };
            let (failed, unanchored) = (held.failed, held.unanchored.is_some());
            // docs/spec/sync/keys.yaml, Split
            let Some(unordered) = held.ring.unordered() else {
                return Err(Unopened::Unheld("keyring"));
            };
            // docs/spec/sync/keys.yaml, Sender
            if unordered.forged(&named) {
                return Err(Unopened::Lacked(under));
            }
            // docs/spec/sync/keys.yaml, Anchored
            if unanchored {
                return Err(Unopened::Unheld("verified account log"));
            }
            if failed {
                return Err(Unopened::Unheld("keyring"));
            }
            if asking {
                unordered.meet(named);
            }
            return Err(wait("generation"));
        };
        let generation_holder = generation_key.holder().map_err(|_| Unopened::Forged)?;
        let log = held.ring.log.as_ref().ok_or(Unopened::Forged)?;
        let mut opened = false;
        let mut uncovered = None;
        // docs/spec/sync/keys.yaml, Sender
        for (id, held_record) in (held.records.get_mut(&at).into_iter())
            .flat_map(|records| records.range_mut(lower..=upper))
        {
            if held_record.tried() {
                continue;
            }
            let Some(record) = sender_of(&held_record.bytes) else {
                continue;
            };
            let key = match log.sender(
                &*self.holdings,
                (&generation_key, &generation_holder),
                id,
                &record,
            ) {
                Ok(key) => key,
                Err(seal::SealError::Behind(log)) => {
                    uncovered = Some(log);
                    continue;
                }
                Err(_) => {
                    held_record.state = Recorded::Unverified;
                    continue;
                }
            };
            // docs/spec/sync/keys.yaml, Held
            if held_record.keep() {
                self.unkept.senders.push(KeyringSender {
                    root,
                    key: *generation_key.id(),
                    sender: Hex::encode(id),
                    bytes: held_record.bytes.clone(),
                });
            }
            self.counted.unwrapped += 1;
            opened = opens(&root, &key);
            held_record.state = Recorded::Opened(key);
            if opened {
                break;
            }
        }
        if opened {
            held.settle(at, handle);
            return Ok(());
        }
        let hunt = *held
            .hunts
            .entry((at, handle))
            .or_insert(Hunt::Paged { after: None });
        // docs/spec/sync/sealer.yaml, Asked
        let ended = held.failed || matches!(hunt, Hunt::Exhausted { .. });
        if let Some(log) = uncovered {
            return Err(self.uncovered(audience, log, &root, asking));
        }
        // docs/spec/sync/keys.yaml, Sender
        Err(if ended {
            Unopened::Unheld("sender record")
        } else {
            wait("sender record")
        })
    }
}
