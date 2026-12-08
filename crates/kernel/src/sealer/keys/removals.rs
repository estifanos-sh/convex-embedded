//! The removals this device owes ahead of everything after them (docs/spec/sync/keys.yaml, Added,
//! Slot, Leave): each `Remove` it owes of a membership delete it holds goes before any record it
//! queued after taking the delete; a restore's predecessor, and a device of its account a room's
//! proof convicts, are removed before any other append; and a direct pin of a user heals each
//! audience where this account's own add used another root.

use std::collections::BTreeSet;

use seal::Entropy;
use seal::layout::{Kind, Name};
use storage::{KeyringAudience, KeyringHeal, KeyringLink, KeyringPin, KeyringPredecessor};
use value::Digest;

use super::Keys;

impl Keys {
    /// Whether this account is a current member of the audience `name`'s verified log.
    fn holds(&self, name: &(String, String), own: &Digest) -> bool {
        self.audiences.get(name).is_some_and(|audience| {
            matches!(
                (&audience.ring.log, audience.ring.name()),
                (Some(log), Some(named)) if log.rooted(named, own).is_ok()
            )
        })
    }

    /// docs/spec/sync/keys.yaml, Added: the newest commit sequence a record may hold and still be
    /// pushed while a `Remove` this device owes is unordered, none while it owes none it can
    /// append: its own delete's push, the queue as it stood when a delete it holds was delivered,
    /// or, after a restore, the queue the open found; and while a sender record of its own is
    /// unanswered, the queue before the first push that may seal under it (Ordered).
    pub(crate) fn withheld(&self) -> Option<u64> {
        let own = self.account.as_ref()?.root;
        let removals = self
            .owed
            .values()
            .filter(|owed| owed.removed)
            .filter(|owed| {
                let name = (owed.table.clone(), owed.row.clone());
                self.names(&name, &owed.user) == Some(true) && self.holds(&name, &own)
            });
        let holders = self.unadded.iter().filter_map(|key| {
            let name = (key.0.clone(), key.1.clone());
            self.holds(&name, &own)
                .then(|| self.deleted.get(key).map(|deleted| deleted.queued))
                .flatten()
        });
        removals
            .map(|owed| owed.push)
            .chain(holders)
            .chain(self.predecessors.values().copied())
            .chain(self.sealing)
            .min()
    }

    /// docs/spec/sync/keys.yaml, Slot: the queue a restore's open found, `queued` its newest commit
    /// sequence, pushed ahead of the predecessor's `Remove`.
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

    /// docs/spec/sync/keys.yaml, Slot: the predecessors' `Remove`s, appended one at a time once
    /// this device unlocked: `None` while none is owed, else whether this turn appended one. A
    /// predecessor its account's log no longer names is owed no more.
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

    /// docs/spec/sync/keys.yaml, Leave: the other devices of this account a proof a room of this
    /// device holds convicts, as the rooms hold them now; whether they moved. A room's proofs are
    /// kept with its frames, so a reopen hands them over again.
    pub(crate) fn convict(&mut self, devices: BTreeSet<[u8; 32]>) -> bool {
        if self.convicted == devices {
            return false;
        }
        self.convicted = devices;
        true
    }

    /// docs/spec/sync/keys.yaml, Leave: the `Remove` of a convicted device of this account its log
    /// still names, one at a time once this device unlocked, with no call; whether this turn
    /// appended one.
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

    /// What the store keeps beside the logs at an open: the link pins, the owed anchors, the
    /// device its keys were last held under, a predecessor where it is not this one, and the
    /// predecessors an earlier restore found whose `Remove`s are owed still. This device is kept
    /// as the one the keys are held under at once, beside its predecessors, so a restore of this
    /// store before their `Remove`s land finds every one of them, this device among them.
    pub(super) fn beside(
        &mut self,
        links: Vec<KeyringLink>,
        anchors: Vec<KeyringAudience>,
        device: Option<[u8; 32]>,
        predecessors: Vec<KeyringPredecessor>,
    ) {
        for link in links {
            self.links.insert((link.table, link.row), link.root);
        }
        for anchor in anchors {
            self.anchors.insert((anchor.table, anchor.row));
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

    /// The heals a direct pin owes that the store kept, taken back at an open.
    pub(super) fn heals(&mut self, heals: Vec<KeyringHeal>) {
        for heal in heals {
            self.healing
                .insert((heal.table, heal.row), (heal.old, heal.new));
        }
    }

    /// A heal of the audience `name` begun, kept in the store until it ends.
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

    /// The heal of the audience `name` ended, from the store too.
    fn end_heal(&mut self, name: &(String, String)) {
        if self.healing.remove(name).is_some() {
            self.unkept.healed.push(KeyringAudience {
                table: name.0.clone(),
                row: name.1.clone(),
            });
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn restored_at(&self) -> Option<u64> {
        self.predecessors.values().copied().min()
    }

    /// The devices restores found the store's keys held under, while their `Remove`s are owed.
    #[cfg(feature = "counters")]
    pub(crate) fn predecessors(&self) -> Vec<[u8; 32]> {
        self.predecessors.keys().copied().collect()
    }

    /// docs/spec/sync/keys.yaml, Added and Trusted: a direct pin of a user, a root this account's
    /// own log `Pin`s where the pin it adds that user under is no such act, replaces that pin, and
    /// heals each audience where this account's own add used the root it replaces: that root's
    /// `Remove` and a fresh generation, then the pinned root's `Add` and one wrap, each once the
    /// log settled the one before. No pin through a room removes a root.
    pub(super) fn heal(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some(own_log) = self.holdings.accounts.get(&own) else {
            return false;
        };
        let mut moved_pins = Vec::new();
        for (user, roots) in &self.logs {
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
            self.pins.insert(user.clone(), pinned);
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
                    (&id, Vec::new()),
                    None,
                )
                .unwrap_or(false);
        }
        moved
    }
}
