//! docs/spec/sync/keys.yaml, Removed, Slot, Leave

use std::collections::BTreeSet;

use seal::Entropy;
use seal::layout::{Kind, Name};
use storage::{
    KeyringAnchor, KeyringAudience, KeyringHeal, KeyringLink, KeyringPin, KeyringPredecessor,
};
use value::Digest;

use super::{Debt, Found, Keys, Owed, Unopened, owing};

impl Keys {
    /// docs/spec/sync/keys.yaml, Deleted
    fn holds(&self, name: &(String, String), own: &Digest) -> bool {
        self.audiences.get(name).is_some_and(|audience| {
            matches!(
                (&audience.ring.log, audience.ring.name()),
                (Some(log), Some(named)) if log.rooted(named, own).is_ok()
            )
        })
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(crate) fn signs_removal(
        &self,
        name: &(String, String),
        user: &str,
        asking: bool,
        unfiled: bool,
    ) -> Result<(), Unopened> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(());
        };
        let held = self.audiences.get(name);
        let read = held.and_then(|held| Some((held.ring.log.as_ref()?, held.ring.name()?)));
        let Some((log, named)) = read else {
            // docs/spec/sync/keys.yaml, Trusted, Rooted
            let keyless = !self.rooting(name)
                && (unfiled && held.is_none_or(|held| !matches!(held.found, Found::Rooted(_)))
                    || held.is_some_and(|held| {
                        matches!(held.found, Found::Unrooted | Found::Refused) && held.read()
                    }));
            return if user == self.user || keyless || held.is_some_and(|held| held.failed) {
                Ok(())
            } else if asking {
                Err(Unopened::Unloaded)
            } else {
                Err(Unopened::Unheld("this device to have read its keyring"))
            };
        };
        if user == self.user
            || matches!(named, Name::Row { keyed: false, .. })
            || log.rooted(named, &own).is_err()
            || self.names(name, user) == Some(false)
            || self.vouched(name, log, &own, &|_, row| Some(row.to_owned()))
        {
            return Ok(());
        }
        Err(if asking && self.admitter_asked(log, &own) {
            Unopened::Unloaded
        } else {
            Unopened::Unheld(
                "this device to have verified who admitted it: an invite link alone removes no member",
            )
        })
    }

    /// docs/spec/sync/keys.yaml, Preceded
    pub(crate) fn withheld(&self) -> Option<u64> {
        let own = self.account.as_ref().map(|account| account.root);
        let removal = self
            .owed
            .removing()
            .find(|(_, debt)| self.removes(debt, own))
            .map(|(push, _)| *push);
        let Some(own) = own else {
            return removal;
        };
        let holders = self.unadded.iter().filter_map(|key| {
            let name = (key.0.clone(), key.1.clone());
            self.holds(&name, &own)
                .then(|| self.deleted.get(key).map(|deleted| deleted.queued))
                .flatten()
        });
        holders
            .chain(self.predecessors.values().copied())
            .map(|queued| queued.saturating_add(1))
            .chain(removal)
            .min()
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn orders(&mut self, owed: &Owed) -> Option<bool> {
        let name = (owed.table.clone(), owed.row.clone());
        self.need(&name);
        // docs/spec/sync/keys.yaml, Preceded
        if self
            .audiences
            .get(&name)
            .is_some_and(|held| held.ring.split() || held.ring.unsuited().is_some())
        {
            return Some(false);
        }
        // docs/spec/sync/sealer.yaml, Needed
        if !self.current(&name) {
            return None;
        }
        match self.signs_removal(&name, &owed.user, true, false) {
            Err(Unopened::Unloaded) => None,
            Err(_) => Some(false),
            Ok(()) => {
                let own = self.account.as_ref().map(|account| account.root);
                Some(self.removes(&owing(owed), own))
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Preceded
    fn removes(&self, debt: &Debt, own: Option<Digest>) -> bool {
        let Some(own) = own else {
            return self.unkeyed() != Some(true);
        };
        let (name, user) = ((debt.1.clone(), debt.2.clone()), &debt.3);
        self.audiences.get(&name).is_none_or(|held| {
            if held.failed || held.ring.split() {
                return false;
            }
            let (Some(log), Some(named)) = (&held.ring.log, held.ring.name()) else {
                return self.rooting(&name)
                    || !matches!(held.found, Found::Unrooted | Found::Refused)
                    || !held.read();
            };
            if held.ring.settled(log.length()) && log.rooted(named, &own).is_err() {
                return false;
            }
            // docs/spec/sync/keys.yaml, Trusted
            if *user != self.user
                && !matches!(named, Name::Row { keyed: false, .. })
                && self.owed.barred(&name)
            {
                return false;
            }
            self.names(&name, user) != Some(false)
                || held
                    .flying()
                    .chain(self.owed.about(&name))
                    .any(|owed| !owed.removed && owed.user == *user)
        })
    }

    /// docs/spec/sync/keys.yaml, Slot
    pub(crate) fn restored(&mut self, queued: u64) {
        for (device, at) in &mut self.predecessors {
            if *at == 0 {
                *at = queued;
                self.unkept.predecessors.push(KeyringPredecessor {
                    device: *device,
                    queued,
                });
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Slot
    pub(super) fn unpredecessor(&mut self, entropy: &mut Entropy) -> Option<bool> {
        if self.predecessors.is_empty() || !self.unlocked() {
            return None;
        }
        let root = self.account.as_ref()?.root;
        let named = |device: &[u8; 32]| {
            self.holdings.accounts.get(&root).is_some_and(|log| {
                log.members()
                    .any(|member| member.kind == Kind::Device && member.key == *device)
            })
        };
        let (owed, gone): (Vec<[u8; 32]>, Vec<[u8; 32]>) =
            self.predecessors.keys().partition(|device| named(device));
        for device in gone {
            self.predecessors.remove(&device);
            self.unkept.unpredecessors.push(device);
        }
        let device = owed.first()?;
        Some(self.revoke(entropy, device).unwrap_or(false))
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(crate) fn convict(&mut self, devices: BTreeSet<[u8; 32]>) -> bool {
        if self.convicted == devices {
            return false;
        }
        self.convicted = devices;
        true
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(super) fn unconvict(&mut self, entropy: &mut Entropy) -> bool {
        if self.convicted.is_empty() || !self.unlocked() {
            return false;
        }
        let Some(root) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let owed = self.convicted.iter().copied().find(|device| {
            self.holdings.accounts.get(&root).is_some_and(|log| {
                log.members()
                    .any(|member| member.kind == Kind::Device && member.key == *device)
            })
        });
        owed.is_some_and(|device| self.revoke(entropy, &device).unwrap_or(false))
    }

    /// docs/spec/sync/keys.yaml, Slot, Trusted, Anchored
    pub(super) fn beside(
        &mut self,
        links: Vec<KeyringLink>,
        anchors: Vec<KeyringAnchor>,
        device: Option<[u8; 32]>,
        predecessors: Vec<KeyringPredecessor>,
    ) {
        for link in links {
            let name = (link.table, link.row);
            self.need(&name);
            self.links.insert(
                (name, link.invite),
                super::invites::LinkPin {
                    root: link.root,
                    token: link.token,
                    owe: super::invites::Owe::Owed,
                },
            );
        }
        for anchor in anchors {
            let name = (anchor.table, anchor.row);
            self.need(&name);
            self.anchors.insert(name, anchor.past);
        }
        let own = self.device.key();
        for kept in predecessors {
            if kept.device != own {
                self.predecessors.insert(kept.device, kept.queued);
            }
        }
        match device {
            Some(held) if held == own => {}
            Some(held) => {
                if let std::collections::btree_map::Entry::Vacant(found) =
                    self.predecessors.entry(held)
                {
                    found.insert(0);
                    self.unkept.predecessors.push(KeyringPredecessor {
                        device: held,
                        queued: 0,
                    });
                }
                self.unkept.device = Some(own);
            }
            None => self.unkept.device = Some(own),
        }
    }

    /// docs/spec/sync/keys.yaml, Healed
    pub(super) fn heals(&mut self, heals: Vec<KeyringHeal>) {
        for heal in heals {
            self.healing
                .insert((heal.table, heal.row), (heal.old, heal.new));
        }
    }

    /// docs/spec/sync/keys.yaml, Healed
    fn begin_heal(&mut self, name: (String, String), roots: (Digest, Digest)) {
        if self.healing.insert(name.clone(), roots) != Some(roots) {
            self.unkept.heals.push(KeyringHeal {
                table: name.0,
                row: name.1,
                old: roots.0,
                new: roots.1,
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Healed
    fn end_heal(&mut self, name: &(String, String)) {
        if self.healing.remove(name).is_some() {
            self.unkept.healed.push(KeyringAudience {
                table: name.0.clone(),
                row: name.1.clone(),
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Healed, Trusted
    pub(super) fn heal(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some(own_log) = self.holdings.accounts.get(&own) else {
            return false;
        };
        let mut moved_pins = Vec::new();
        for (user, roots) in &*self.logs {
            if *user == self.user {
                continue;
            }
            let held = self.pins.get(user).copied();
            if held.is_some_and(|held| own_log.pinned(&held)) {
                continue;
            }
            let named = Name::Account { user: user.clone() };
            let pinned = roots.iter().find(|root| {
                Some(**root) != held
                    && own_log.pinned(root)
                    && self
                        .holdings
                        .accounts
                        .get(*root)
                        .is_some_and(|log| log.names(&named))
            });
            if let Some(pinned) = pinned {
                moved_pins.push((user.clone(), *pinned, held));
            }
        }
        for (user, pinned, held) in moved_pins {
            self.pin_user(&user, pinned);
            self.unkept.pins.push(KeyringPin { user, root: pinned });
            let Some(old) = held else {
                continue;
            };
            let healing: Vec<(String, String)> = self
                .audiences
                .iter()
                .filter(|(_, audience)| {
                    matches!(
                        (&audience.ring.log, audience.ring.name()),
                        (Some(log), Some(named)) if log.rooted(named, &old).is_ok()
                            && log.admitted(&old).is_some_and(|(by, _)| *by == own)
                    )
                })
                .map(|(name, _)| name.clone())
                .collect();
            for name in healing {
                self.begin_heal(name, (old, pinned));
            }
        }
        let healing: Vec<((String, String), (Digest, Digest))> = self
            .healing
            .iter()
            .map(|(name, roots)| (name.clone(), *roots))
            .collect();
        let mut moved = false;
        for (name, (old, pinned)) in healing {
            let Some(audience) = self.audiences.get(&name) else {
                self.end_heal(&name);
                continue;
            };
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            if log.rooted(named, &pinned).is_ok() || log.rooted(named, &own).is_err() {
                self.end_heal(&name);
                continue;
            }
            if !audience.ring.settled(log.length()) {
                continue;
            }
            if log.rooted(named, &old).is_ok() {
                moved |= self
                    .rekey(entropy, &name, &[old], Vec::new(), None)
                    .unwrap_or(false);
                continue;
            }
            let (Some((id, _)), Some((_, public))) = (
                log.key(),
                self.holdings.accounts.get(&pinned).and_then(seal::Log::key),
            ) else {
                continue;
            };
            let (id, public) = (*id, *public);
            moved |= self
                .join(
                    entropy,
                    &name,
                    ((pinned, public), false),
                    (Some(&id), Vec::new()),
                    None,
                )
                .unwrap_or(false);
        }
        moved
    }
}
