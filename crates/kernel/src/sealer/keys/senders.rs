//! The senders: who may seal for whom, resolved and opened.

use super::{
    Audience, BTreeSet, Bound, Digest, Entropy, Found, HANDLE, KEY_ID, Key, KeyringDeleted, Keys,
    Log, Name, Place, Resolve, Sender, Unopened, audience_name, pending, removed_since, sender_of,
};

impl Keys {
    /// The account roots of `user`: those its directory row answered, its pin among them, else
    /// each account log held naming it; unknown while neither is held and the directory has not
    /// answered, none once it answered none.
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

    /// docs/spec/sync/keys.yaml, Added: the pending deletes whose audience log moved, or whose
    /// user's accounts were unknown and may be known now, looked at again: one whose log removed
    /// the user since and names none of its accounts a member, or whose user the directory
    /// answered no account for, dropped; one whose log added the user since owes its `Remove`; one
    /// whose user's accounts were not known takes them once they are, and one noted before its log
    /// was held takes the log's length then.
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
                // docs/spec/sync/keys.yaml, Added: a delete the deployment delivered is committed,
                // so every device holding it owes the user's `Remove` while the log names it a
                // member, and the first to append serves every holder.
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

    /// docs/spec/sync/keys.yaml, Trusted: whether the member that admitted this account to `log`
    /// is this account, or, for an audience this device's own commit did not join its account to,
    /// one it trusts: one its own log `Pin`s, one its own account admitted, or the root this device
    /// pins for the user it names.
    pub(super) fn trusted(
        &self,
        name: &(String, String),
        log: &Log,
        account: &Digest,
        resolve: Resolve<'_>,
    ) -> bool {
        let Some((by, _)) = log.admitted(account) else {
            return false;
        };
        if by == account || self.link_pins(name, by) {
            return true;
        }
        let joined = self.owed.values().any(|owed| {
            !owed.removed
                && owed.user == self.user
                && owed.table == name.0
                && resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1)
        });
        // docs/spec/sync/keys.yaml, Trusted: the directory's answer names where to read a user's
        // log and pins nothing, so a root first seen there trusts no audience.
        let named = audience_name(name);
        !joined
            && (self.direct(by)
                || self
                    .via(by)
                    .any(|basis| basis.iter().all(|each| log.rooted(&named, each).is_ok())))
    }

    /// docs/spec/sync/keys.yaml, Trusted: whether this device pins `root` direct: its own account,
    /// a root its own log `Pin`s, or one its own account admitted to an audience it verified.
    pub(super) fn direct(&self, root: &Digest) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        *root == own
            || self.vouched.contains(root)
            || self
                .holdings
                .accounts
                .get(&own)
                .is_some_and(|log| log.pinned(root))
    }

    /// docs/spec/sync/keys.yaml, Trusted: the bases of the via pins this device holds of `root`:
    /// each from an `Add` or `Invited` of it, in an audience this account is a member of, signed
    /// by a device of a root it pins direct, its basis that `Add`'s `via` with the signer's
    /// account and without this one. A log a successor succeeded still gives its pins, so a via
    /// pin carries over to the successor audience.
    pub(super) fn via<'v>(&'v self, root: &'v Digest) -> impl Iterator<Item = Vec<Digest>> + 'v {
        let own = self.account.as_ref().map(|account| account.root);
        let chains = self.audiences.values().flat_map(|audience| {
            std::iter::successors(Some(audience), |held| held.prior.as_deref())
        });
        chains.filter_map(move |audience| {
            let own = own?;
            let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
            if log.rooted(named, &own).is_err() || log.rooted(named, root).is_err() {
                return None;
            }
            let (by, _) = log.admitted(root)?;
            if by == root || !self.direct(by) {
                return None;
            }
            let basis = log.basis(root)?;
            Some(basis.iter().copied().filter(|each| *each != own).collect())
        })
    }

    /// docs/spec/sync/keys.yaml, Added: the `via` an `Add` of `root` to the audience `log` names,
    /// none for a direct pin, else the smallest basis of a via pin of it that fits there, every
    /// account of it a current member; `None` while no pin fits, a pending add.
    pub(super) fn fitting(&self, log: &Log, named: &Name, root: &Digest) -> Option<Vec<Digest>> {
        if self.direct(root) {
            return Some(Vec::new());
        }
        self.via(root)
            .filter(|basis| basis.iter().all(|each| log.rooted(named, each).is_ok()))
            .min_by_key(Vec::len)
    }

    /// This device's sender key of the generation `at`: its own record held, else a fresh key
    /// whose record it signs, keeps and appends.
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
            .map(|(id, bytes)| (*id, bytes.clone()))
            .collect();
        let (generation_key, generation_id, generation_public) = {
            let (key, holder) = Self::generation(audience, at).ok_or("newest generation")?;
            (key.clone(), *key.id(), *holder.public())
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
                &self.holdings,
                (&generation_key, &generation_holder),
                &id,
                &record,
            ) {
                audience.own = Some((at, key.clone()));
                return Ok(key);
            }
        }
        let key = Key::fresh(entropy).map_err(|_| "sender key")?;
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

    /// docs/spec/fields/sealed.yaml, Delivered: `envelope`, sealed to the audience row
    /// `audience` as `place`'s field, opened.
    pub(crate) fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let (at, handle) = seal::sealed_under(envelope).ok_or(Unopened::Forged)?;
        let mut out = Vec::new();
        self.sender(audience, at, handle, asking, &mut |root, key| {
            out.clear();
            Bound::new(root, place.0, place.1)
                .and_then(|bound| bound.open(&Place::Value(None), key, envelope, &mut out))
                .is_ok()
        })?;
        self.counted.opened += 1;
        Ok(out)
    }

    /// The admitted sender key of the audience row `audience`'s generation `at` that `handle`
    /// names and under which `opens` succeeds, given the row's root: its record verified once and
    /// kept; a key not yet answered loads while `asking`, the deployment then asked for it.
    #[expect(
        clippy::too_many_lines,
        reason = "one lookup, the held keys then each record under the handle, to the wait it ends in"
    )]
    pub(crate) fn sender(
        &mut self,
        audience: (&str, &str),
        at: u32,
        handle: [u8; HANDLE],
        asking: bool,
        opens: &mut dyn FnMut(&Digest, &Key) -> bool,
    ) -> Result<(), Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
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
        let row = self.audiences.entry(name).or_insert_with(Audience::new);
        let Some((held, at)) = row.era(at) else {
            return Err(Unopened::Forged);
        };
        if held.failed && held.opened.is_empty() {
            return Err(Unopened::Unheld("keyring"));
        }
        if held.ring.log.is_none() {
            return Err(if held.found == Found::Unrooted {
                Unopened::Unheld("keyring")
            } else {
                wait("keyring")
            });
        }
        if held.opened.is_empty() {
            return Err(if held.wrap.answered() {
                Unopened::Unheld("wrap")
            } else {
                wait("wrap")
            });
        }
        let root = held.ring.root().ok_or(Unopened::Forged)?;
        let (mut lower, mut upper) = ([0; KEY_ID], [u8::MAX; KEY_ID]);
        lower[..HANDLE].copy_from_slice(&handle);
        upper[..HANDLE].copy_from_slice(&handle);
        if held
            .senders
            .range((at, lower)..=(at, upper))
            .any(|(_, key)| opens(&root, key))
        {
            return Ok(());
        }
        let Some(generation_key) = Self::generation(held, at).map(|(key, _)| key.clone()) else {
            return Err(Unopened::Unheld("generation"));
        };
        let generation_holder = generation_key.holder().map_err(|_| Unopened::Forged)?;
        let log = held.ring.log.as_ref().ok_or(Unopened::Forged)?;
        let mut opened = false;
        let mut uncovered = None;
        // docs/spec/sync/keys.yaml, Sender: every record whose id the handle prefixes, in id
        // order, since two writers' keys can share the handle and any member may file one under
        // a chosen id; a verified key is kept by its whole id, so a value under another key of
        // the handle still reaches its own record.
        for (id, bytes) in held
            .records
            .get(&at)
            .into_iter()
            .flat_map(|records| records.range(lower..=upper))
        {
            if held.senders.contains_key(&(at, *id)) || held.unverified.contains(&(at, *id)) {
                continue;
            }
            let Some(record) = sender_of(bytes) else {
                continue;
            };
            let key = match log.sender(
                &self.holdings,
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
                    held.unverified.insert((at, *id));
                    continue;
                }
            };
            self.counted.unwrapped += 1;
            opened = opens(&root, &key);
            held.senders.insert((at, *id), key);
            if opened {
                break;
            }
        }
        if opened {
            held.settle(at, handle);
            return Ok(());
        }
        held.missing.entry(at).or_default().insert(handle);
        let exhausted = held.exhausted.contains(&(at, handle));
        if let Some(log) = uncovered {
            return Err(self.uncovered(audience, log, &root, asking));
        }
        // docs/spec/sync/keys.yaml, Sender: a handle no held record opens waits, its read held,
        // until a record arrives by the deployment or a link, since a record held under it says
        // nothing of another writer's not yet held; once the read answered without a new one it
        // is Unkeyed, not loading.
        Err(if exhausted {
            Unopened::Unheld("sender record")
        } else {
            wait("sender record")
        })
    }
}
