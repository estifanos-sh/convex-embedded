//! docs/spec/sync/peers.yaml, Homes

use std::collections::{BTreeMap, BTreeSet};

use remote::Home;
use storage::StorageError;
use value::{Digest, Hex};

use super::{Rooms, Scope};

impl Rooms {
    pub(super) fn ask(&mut self, scopes: &BTreeSet<Scope>) {
        let me = self.signer.as_ref().map(|signer| *signer.me());
        for scope in scopes {
            let (Scope::Audience { .. }, Some(room)) = (scope, self.held.quiet(scope)) else {
                continue;
            };
            let own = me.and_then(|me| room.holder(&me)).map(|member| member.root);
            let mut keys: Vec<[u8; 32]> = room
                .members
                .iter()
                .filter(|member| Some(member.root) != own)
                .flat_map(|member| member.devices.iter().map(|device| device.key))
                .collect();
            keys.sort_unstable();
            keys.dedup();
            let asked = (!keys.is_empty()).then_some(keys);
            if room.asked != asked {
                room.asked = asked;
                self.unhanded.insert(room.root);
            }
        }
        self.devices.unask_unseated();
    }

    pub(crate) fn asks(&mut self) -> Vec<Home> {
        std::mem::take(&mut self.unhanded)
            .into_iter()
            .map(|root| Home {
                keys: self
                    .held
                    .ringed(&root)
                    .and_then(|scope| self.held.get(scope)?.asked.clone())
                    .unwrap_or_default(),
                root: Hex::encode(&root),
            })
            .collect()
    }

    pub(crate) fn unhanded(&mut self) {
        self.unhanded.extend(
            self.held
                .iter()
                .filter(|(_, room)| room.asked.is_some())
                .map(|(_, room)| room.root),
        );
    }

    pub(crate) fn rehome(
        &mut self,
        store: &storage::Step<'_>,
        principal: Option<&str>,
    ) -> Result<(), StorageError> {
        let roots = self
            .held
            .iter()
            .filter(|(_, room)| room.asked.is_some())
            .map(|(_, room)| room.root)
            .collect();
        let homes = self.housed(store, &roots, principal)?;
        self.redial |= self.devices.rehouse(homes);
        Ok(())
    }

    pub(super) fn house(
        &mut self,
        store: &storage::Step<'_>,
        scopes: &BTreeSet<Scope>,
        principal: Option<&str>,
    ) -> Result<(), StorageError> {
        let roots = scopes
            .iter()
            .filter_map(|scope| self.held.get(scope))
            .filter(|room| room.asked.is_some())
            .map(|room| room.root)
            .collect();
        for (key, home) in self.housed(store, &roots, principal)? {
            self.redial |= self.devices.house(key, home);
        }
        Ok(())
    }

    /// docs/spec/principles.yaml, Cost
    fn housed(
        &self,
        store: &storage::Step<'_>,
        roots: &BTreeSet<Digest>,
        principal: Option<&str>,
    ) -> Result<BTreeMap<[u8; 32], Option<String>>, StorageError> {
        let mut homes = BTreeMap::new();
        for root in roots {
            homes.extend(store.rooms().homes(&Hex::encode(root))?);
        }
        if let Some(principal) = principal
            && self.held.accounts().next().is_some()
        {
            homes.extend(
                store
                    .rooms()
                    .wanted(principal)?
                    .into_iter()
                    .map(|(key, member)| (key, member.relay)),
            );
        }
        Ok(homes)
    }

    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        self.devices
            .seated()
            .copied()
            .filter(|device| self.signer.as_ref().is_none_or(|own| own.me() != device))
    }
}
