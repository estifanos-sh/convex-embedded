//! The removals this device owes ahead of everything after them (docs/spec/sync/keys.yaml, Added,
//! Slot): each `Remove` it owes of a membership delete it holds goes before any record it queued
//! after taking the delete; a restore's predecessor is removed before any other append; and a
//! direct pin of a user heals each audience where this account's own add used another root.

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
    /// or, after a restore, the queue the open found.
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
            .chain(self.predecessor.map(|(_, queued)| queued))
            .min()
    }

    /// docs/spec/sync/keys.yaml, Slot: the queue a restore's open found, `queued` its newest commit
    /// sequence, pushed ahead of the predecessor's `Remove`.
    pub(crate) fn restored(&mut self, queued: u64) {
        if !std::mem::take(&mut self.restoring) {
            return;
        }
        if let Some((device, at)) = self.predecessor.as_mut() {
            *at = queued;
            self.unkept.predecessor = Some(KeyringPredecessor {
                device: *device,
                queued,
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Slot: the predecessor's `Remove`, appended once this device
    /// unlocked: `None` while none is owed, else whether this turn appended it. Once its account's
    /// log no longer names the predecessor, the store keeps this device as the one its keys are
    /// held under.
    pub(super) fn unpredecessor(&mut self, entropy: &mut Entropy) -> Option<bool> {
        let (device, _) = self.predecessor?;
        if !self.unlocked() {
            return None;
        }
        let root = self.account.as_ref()?.root;
        let named = self.holdings.accounts.get(&root).is_some_and(|log| {
            log.members()
                .any(|member| member.kind == Kind::Device && member.key == device)
        });
        if !named {
            self.predecessor = None;
            self.unkept.device = Some(self.device.key());
            self.unkept.unpredecessor = true;
            return None;
        }
        Some(self.revoke(entropy, &device).unwrap_or(false))
    }

    /// What the store keeps beside the logs at an open: the link pins, the owed anchors, and the
    /// device its keys were held under, a predecessor where it is not this one.
    pub(super) fn beside(
        &mut self,
        links: Vec<KeyringLink>,
        anchors: Vec<KeyringAudience>,
        device: Option<[u8; 32]>,
        predecessor: Option<KeyringPredecessor>,
    ) {
        for link in links {
            self.links.insert((link.table, link.row), link.root);
        }
        for anchor in anchors {
            self.anchors.insert((anchor.table, anchor.row));
        }
        let own = self.device.key();
        match (device, predecessor) {
            (_, Some(kept)) if kept.device != own => {
                self.predecessor = Some((kept.device, kept.queued));
                self.restoring = false;
            }
            (Some(held), _) if held != own => {
                self.predecessor = Some((held, 0));
                self.restoring = true;
            }
            (Some(_), _) => {}
            (None, _) => self.unkept.device = Some(own),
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
        self.predecessor.map(|(_, queued)| queued)
    }

    /// The device a restore found the store's keys held under, while its `Remove` is owed.
    #[cfg(feature = "counters")]
    pub(crate) fn predecessor(&self) -> Option<&[u8; 32]> {
        self.predecessor.as_ref().map(|(device, _)| device)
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
                    .rekey(entropy, &name, &[old], Vec::new())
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
