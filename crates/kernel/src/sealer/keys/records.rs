//! docs/spec/sync/keys.yaml, Sender, Added

use std::collections::btree_map::Entry;

use super::{
    BTreeSet, Deleted, Digest, Fold, Found, HANDLE, KEY_ID, KeyringDeleted, KeyringSender, Keys,
    Name, Record, Resolve, Ring, Successor, Unopened, audience_name, fixed, sender_of, walk,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn admitter_asked(&self, log: &Fold, account: &Digest) -> bool {
        log.admitted(account)
            .and_then(|(by, _)| self.rings.get(by))
            .and_then(Ring::name)
            .is_some_and(|inviter| {
                matches!(inviter, Name::Account { user } if self.users.get(user) == Some(&None))
            })
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) fn own(&mut self, at: u32, handle: [u8; HANDLE]) -> Option<(String, String)> {
        let device = self.device.key();
        let mut lower = [0; KEY_ID];
        lower[..HANDLE].copy_from_slice(&handle);
        let mut scanned = 0;
        let found = self
            .handles
            .get(&handle)
            .into_iter()
            .flatten()
            .filter_map(|name| Some((name, self.audiences.get(name)?)))
            .find(|(_, audience)| {
                scanned += 1;
                let Some((audience, at)) = audience.era_of(at) else {
                    return false;
                };
                audience
                    .records
                    .get(&at)
                    .into_iter()
                    .flat_map(|records| records.range(lower..))
                    .take_while(|(id, _)| id[..HANDLE] == handle)
                    .any(|(_, record)| {
                        sender_of(&record.bytes).is_some_and(|record| record.signer == device)
                    })
            })
            .map(|(name, _)| name.clone());
        self.counted.scanned += scanned;
        found
    }

    /// docs/spec/sync/keys.yaml, Held, Borne
    pub(super) fn sender_held(&mut self, sender: KeyringSender) {
        let Some(id) = fixed::<KEY_ID>(&sender.sender) else {
            return;
        };
        self.signed_record(&sender.root, &id, &sender.bytes);
        let Some(audience) = self.audience(&sender.root) else {
            // docs/spec/sync/keys.yaml, Borne
            if self.replayed.roots.contains_key(&sender.root) {
                self.unplaced(sender);
            }
            return;
        };
        let log = audience.ring.log.as_ref();
        let Some(log) = log.filter(|log| log.newest().is_some()) else {
            self.unplaced(sender);
            return;
        };
        let mut walked = 0;
        if let Some(at) = walk(log, &sender.key, &mut walked) {
            match audience.records.entry(at).or_default().entry(id) {
                Entry::Occupied(mut held) => held.get_mut().bytes = sender.bytes,
                Entry::Vacant(place) => {
                    place.insert(Record::held(sender.bytes));
                }
            }
        }
        self.counted.walked += walked;
    }

    /// docs/spec/sync/keys.yaml, Held, Borne
    fn unplaced(&mut self, sender: KeyringSender) {
        let records = self.replayed.records.entry(sender.root).or_default();
        records.push(sender);
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub(super) fn signed_record(&mut self, root: &Digest, id: &[u8; KEY_ID], bytes: &[u8]) {
        let device = self.device.key();
        if sender_of(bytes).is_none_or(|record| record.signer != device) {
            return;
        }
        let Some(handle) = id.first_chunk::<HANDLE>() else {
            return;
        };
        let named = self.handles.entry(*handle).or_default();
        named.extend(self.roots.get(root).cloned());
    }

    /// docs/spec/sync/keys.yaml, Drawn
    pub(crate) fn sealed_under(&mut self, handles: BTreeSet<[u8; HANDLE]>) {
        for handle in handles {
            self.handles.entry(handle).or_default();
        }
    }

    /// docs/spec/sync/keys.yaml, Rooted, Trusted
    pub(super) fn sealable(
        &self,
        name: &(String, String),
        account: Option<Digest>,
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<(), Unopened> {
        let wait = |what| {
            if asking {
                Unopened::Unloaded
            } else {
                Unopened::Unheld(what)
            }
        };
        let held = self
            .audiences
            .get(name)
            .ok_or_else(|| wait("verified keyring"))?;
        let named = audience_name(name);
        let Some(account) = account else {
            return Err(match self.unkeyed() {
                Some(true) => Unopened::Unheld("account key of this device"),
                _ => wait("account key of this device"),
            });
        };
        if held.failed {
            return Err(Unopened::Unheld("verified keyring"));
        }
        let owes = || {
            self.owed.values().any(|owed| {
                !owed.removed
                    && owed.table == name.0
                    && resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1)
            })
        };
        let Some(log) = held.ring.log.as_ref() else {
            return Err(
                if held.found == Found::Refused
                    || (held.found == Found::Unrooted
                        && !self.rooting(name)
                        && !self.carries(name, resolve))
                {
                    Unopened::Unheld("verified keyring")
                } else {
                    wait("verified keyring")
                },
            );
        };
        // docs/spec/sync/keys.yaml, Succeeded
        if held.ring.split() {
            return Err(if matches!(held.next, Successor::Refused { .. }) {
                Unopened::Unheld("keyring the deployment's log agrees with")
            } else {
                wait("keyring the deployment's log agrees with")
            });
        }
        if log.rooted(&named, &account).is_err() {
            return Err(if held.ring.settled(log.length()) && !owes() {
                Unopened::Unheld("verified keyring")
            } else {
                wait("verified keyring")
            });
        }
        if !self.trusted(name, log, &account, resolve) {
            return Err(if self.admitter_asked(log, &account) {
                wait("keyring a member this device trusts admitted it to")
            } else {
                Unopened::Unheld("keyring a member this device trusts admitted it to")
            });
        }
        // docs/spec/fields/sealed.yaml, Unkeyed
        if !held.ring.reading.is_empty() {
            return Err(wait(
                "keyring whose newest generation's recipients are read",
            ));
        }
        // docs/spec/sync/keys.yaml, Generation
        if log.removing()
            || held
                .ring
                .ordered
                .as_ref()
                .is_some_and(|ordered| ordered.generation.rekeys())
        {
            return Err(wait("generation past its pending removal"));
        }
        let own = self.rings.get(&account);
        // docs/spec/sync/keys.yaml, Generation
        let rotated = self
            .holdings
            .accounts
            .get(&account)
            .and_then(|log| log.key())
            .zip(log.key())
            .is_some_and(|((_, public), (id, _))| log.recipient(id, &account) != Some(public));
        if rotated || own.is_some_and(Ring::rekeying) {
            return Err(wait("generation past its account's removed device"));
        }
        if self.behind.contains(name) {
            return Err(wait("generation past a member's removed device"));
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(super) fn undeleted(&mut self, held: Vec<KeyringDeleted>) {
        for deleted in held {
            self.named_user(&deleted.user);
            self.pruning
                .insert((deleted.table.clone(), deleted.row.clone()));
            self.deleted.insert(
                (deleted.table, deleted.row, deleted.user),
                Deleted {
                    member: deleted.member,
                    at: deleted.at,
                    accounts: None,
                    queued: deleted.queued,
                },
            );
        }
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        row: &str,
        user: &str,
        member: &str,
        queued: u64,
    ) {
        self.unrow(table, row, user, member);
        self.wake_row(table, row);
        self.pruning.insert((table.to_owned(), row.to_owned()));
        // docs/spec/sync/keys.yaml, Deleted
        let at = self
            .settled
            .range(
                (true, member.to_owned(), user.to_owned(), 0)
                    ..=(true, member.to_owned(), user.to_owned(), u64::MAX),
            )
            .rev()
            .find(|(_, owed)| owed.table == table && owed.row == row)
            .map(|(_, owed)| owed.at)
            .or_else(|| {
                self.audiences
                    .get(&(table.to_owned(), row.to_owned()))
                    .and_then(|held| held.ring.log.as_ref())
                    .map(|log| log.length())
            });
        self.pend(
            (table.to_owned(), row.to_owned(), user.to_owned()),
            member,
            at,
            queued,
        );
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(super) fn pend(
        &mut self,
        key: (String, String, String),
        member: &str,
        at: Option<u64>,
        queued: u64,
    ) {
        let (table, row, user) = key;
        self.named_user(&user);
        let accounts = self.accounts(&user);
        if accounts.as_ref().is_some_and(Vec::is_empty) {
            self.undelete((table, row, user));
            return;
        }
        if accounts.is_none() {
            self.unknown
                .insert((user.clone(), table.clone(), row.clone()));
        }
        self.seats.touch(&(table.clone(), row.clone()));
        self.deleted.insert(
            (table.clone(), row.clone(), user.clone()),
            Deleted {
                member: member.to_owned(),
                at,
                accounts,
                queued,
            },
        );
        self.unkept.deleted.push(KeyringDeleted {
            table,
            row,
            user,
            member: member.to_owned(),
            at,
            queued,
        });
    }

    /// docs/spec/sync/keys.yaml, Deleted
    pub(crate) fn delivered(&mut self, table: &str, row: &str, user: &str, member: &str) {
        self.wake_row(table, row);
        let key = (table.to_owned(), row.to_owned(), user.to_owned());
        // docs/spec/sync/keys.yaml, Unverified
        if !self.rows.contains_key(&key) {
            self.restate();
        }
        self.rows
            .entry(key.clone())
            .or_default()
            .insert(member.to_owned());
        if self
            .deleted
            .get(&key)
            .is_some_and(|deleted| deleted.member != member)
        {
            self.undelete(key);
        }
    }

    pub(super) fn unrow(&mut self, table: &str, row: &str, user: &str, member: &str) {
        let key = (table.to_owned(), row.to_owned(), user.to_owned());
        if let Some(rows) = self.rows.get_mut(&key) {
            rows.remove(member);
            if rows.is_empty() {
                self.rows.remove(&key);
                self.restate();
            }
        }
    }

    pub(super) fn undelete(&mut self, key: (String, String, String)) {
        self.unadded.remove(&key);
        if let Some(Deleted {
            member, at, queued, ..
        }) = self.deleted.remove(&key)
        {
            let (table, row, user) = key;
            self.seats.touch(&(table.clone(), row.clone()));
            self.unknown
                .remove(&(user.clone(), table.clone(), row.clone()));
            self.unkept.undeleted.push(KeyringDeleted {
                table,
                row,
                user,
                member,
                at,
                queued,
            });
        }
    }
}
