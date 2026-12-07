//! The signed records this device writes and the deletes it holds.

use super::{
    Deleted, Digest, Found, HANDLE, KEY_ID, KeyringDeleted, Keys, Log, Name, Resolve, Ring,
    Unopened, sender_of,
};

impl Keys {
    /// docs/spec/sync/keys.yaml, Ordered: a commit queued its push at the sequence `push`: a
    /// sender record filed since is sealed under from it on, so that push waits on its append.
    pub(crate) fn bind(&mut self, push: u64) {
        if std::mem::take(&mut self.unbound) {
            let floor = push.saturating_sub(1);
            self.sealing = Some(self.sealing.map_or(floor, |held| held.min(floor)));
        }
    }

    /// The audience whose sender key of the generation `at` this device drew under `handle`: its
    /// own sender record held there.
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
                    .any(|(_, bytes)| {
                        sender_of(bytes).is_some_and(|record| record.signer == device)
                    })
            })
            .map(|(name, _)| name.clone());
        self.counted.scanned += scanned;
        found
    }

    /// Notes the audience of `root` under the handle of the sender record `id` when this device
    /// signed it.
    pub(super) fn signed_record(&mut self, root: &Digest, id: &[u8; KEY_ID], bytes: &[u8]) {
        let device = self.device.key();
        if sender_of(bytes).is_none_or(|record| record.signer != device) {
            return;
        }
        let (Some(name), Some(handle)) = (self.roots.get(root), id.first_chunk::<HANDLE>()) else {
            return;
        };
        self.handles
            .entry(*handle)
            .or_default()
            .insert(name.clone());
    }

    /// docs/spec/sync/keys.yaml, Rooted and Trusted: refuses sealing to the audience `name` unless
    /// its verified root names the row and admits this account, a member this device trusts
    /// admitted it, and no removal or fresh generation of its own is owed, unanswered or
    /// unverified, nor its account's newer generation not yet re-keyed to.
    pub(super) fn sealable(
        &self,
        name: &(String, String),
        account: Option<Digest>,
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<(), Unopened> {
        let wait = |what| {
            if asking {
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        let held = self
            .audiences
            .get(name)
            .ok_or_else(|| wait("verified keyring"))?;
        let named = Name::Audience {
            table: name.0.clone(),
            row: name.1.clone(),
        };
        let Some(account) = account else {
            return Err(match self.unkeyed() {
                Some(true) => Unopened::Pending("account key of this device"),
                _ => wait("account key of this device"),
            });
        };
        if held.failed {
            return Err(Unopened::Pending("verified keyring"));
        }
        let owes = || {
            self.owed.values().any(|owed| {
                !owed.removed
                    && owed.table == name.0
                    && resolve(&owed.table, &owed.row).is_some_and(|row| row == name.1)
            })
        };
        let Some(log) = held.ring.log.as_ref() else {
            let rooting = self
                .rootings
                .values()
                .any(|rooting| rooting.name.as_ref() == Some(name));
            return Err(if held.found == Found::Unrooted && !rooting && !owes() {
                Unopened::Pending("verified keyring")
            } else {
                wait("verified keyring")
            });
        };
        // docs/spec/sync/keys.yaml, Succeeded: a split log waits for the successor its own append
        // or the deployment's answer brings.
        if held.ring.split {
            return Err(if held.next.is_some() || !held.refused {
                wait("keyring the deployment's log agrees with")
            } else {
                Unopened::Pending("keyring the deployment's log agrees with")
            });
        }
        if log.rooted(&named, &account).is_err() {
            return Err(if held.ring.settled(log.length()) && !owes() {
                Unopened::Pending("verified keyring")
            } else {
                wait("verified keyring")
            });
        }
        if !self.trusted(name, log, &account, resolve) {
            let asked = log
                .admitted(&account)
                .and_then(|(by, _)| self.rings.get(by))
                .and_then(Ring::name)
                .is_some_and(|inviter| {
                    matches!(inviter, Name::Account { user } if self.users.get(user) == Some(&None))
                });
            return Err(if asked {
                wait("keyring a member this device trusts admitted it to")
            } else {
                Unopened::Pending("keyring a member this device trusts admitted it to")
            });
        }
        // docs/spec/fields/sealed.yaml, Pending: a `Key` held whose recipients are not yet read
        // whole seals nothing under the generation before it.
        if !held.ring.reading.is_empty() {
            return Err(wait(
                "keyring whose newest generation's recipients are read",
            ));
        }
        // docs/spec/sync/keys.yaml, Generation: a `Remove` the log holds past its newest `Key`
        // waits for the generation a member's device then keys past it. A removal this device
        // owes or holds unordered is no wait: it seals under the newest ordered generation until
        // the deployment orders it (Added).
        if log.removing()
            || held
                .ring
                .ordered
                .as_ref()
                .is_some_and(|ordered| ordered.rekeys)
        {
            return Err(wait("generation past its pending removal"));
        }
        let own = self.rings.get(&account);
        let rotated = self
            .holdings
            .accounts
            .get(&account)
            .and_then(Log::key)
            .is_some_and(|(_, public)| {
                log.key().and_then(|(id, _)| log.recipient(id, &account)) != Some(public)
            });
        if rotated || own.is_some_and(Ring::rekeying) {
            return Err(wait("generation past its account's removed device"));
        }
        if self.behind.contains(name) {
            return Err(wait("generation past a member's removed device"));
        }
        Ok(())
    }

    /// The pending deletes the store held, each user's directory row asked for again.
    pub(super) fn undeleted(&mut self, held: Vec<KeyringDeleted>) {
        for deleted in held {
            self.users.entry(deleted.user.clone()).or_insert(None);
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

    /// docs/spec/sync/keys.yaml, Added: the user of `table`'s audience row `row` whose membership
    /// row `member` was delivered deleted, its directory row asked for so its accounts are known,
    /// kept pending whether or not the log has read its `Add` yet.
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        row: &str,
        user: &str,
        member: &str,
        queued: u64,
    ) {
        self.unrow(table, row, user, member);
        self.pruning.insert((table.to_owned(), row.to_owned()));
        let at = self
            .audiences
            .get(&(table.to_owned(), row.to_owned()))
            .and_then(|held| held.ring.log.as_ref())
            .map(Log::length);
        self.pend(
            (table.to_owned(), row.to_owned(), user.to_owned()),
            member,
            at,
            queued,
        );
    }

    /// Keeps the delete of `key`'s user's membership row `member` pending from the log length `at`,
    /// none while no log was held; a user the directory answered no account for owes no wait.
    pub(super) fn pend(
        &mut self,
        key: (String, String, String),
        member: &str,
        at: Option<u64>,
        queued: u64,
    ) {
        let (table, row, user) = key;
        self.users.entry(user.clone()).or_insert(None);
        let accounts = self.accounts(&user);
        if accounts.as_ref().is_some_and(Vec::is_empty) {
            self.undelete((table, row, user));
            return;
        }
        if accounts.is_none() {
            self.unknown
                .insert((user.clone(), table.clone(), row.clone()));
        }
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

    /// docs/spec/sync/keys.yaml, Added: a membership row `member` of `user` in `table`'s audience
    /// row `row` was delivered live: a delete of another row of that user there is no longer
    /// pending, for the user is a member again.
    pub(crate) fn delivered(&mut self, table: &str, row: &str, user: &str, member: &str) {
        let key = (table.to_owned(), row.to_owned(), user.to_owned());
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
