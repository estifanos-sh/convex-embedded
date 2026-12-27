//! docs/spec/fields/sealed.yaml, Call

use std::collections::BTreeSet;

use super::{
    Audience, Bound, Digest, Entropy, Found, HANDLE, Hex, Holder, KEY_ID, Key, KeyringSender,
    KeyringUnsent, Keys, Name, Record, Resend, Resolve, Sender, Tended, Unopened, audience_name,
    encoded,
};

impl Keys {
    /// docs/spec/sync/sealer.yaml, Opened
    pub(super) fn generation(audience: &mut Audience, at: u32) -> Option<&(Key, Holder)> {
        let mut next = *audience.opened.range(at..).next()?.0;
        let root = audience.ring.root()?;
        while next > at {
            let log = audience.ring.log.as_ref()?;
            let link = log.link(next)?;
            let (older, _) = log.generation(next - 1)?;
            let (newer, _) = audience.opened.get(&next)?;
            let key = seal::unlink(&root, newer, link, older).ok()?;
            let holder = key.holder().ok()?;
            audience.opened.insert(next - 1, (key, holder));
            next -= 1;
        }
        audience.opened.get(&at)
    }

    /// docs/spec/fields/sealed.yaml, Audience, Unkeyed; docs/spec/sync/keys.yaml, Generation
    pub(crate) fn keyless(
        &mut self,
        audience: (&str, &str),
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<bool, Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let keyless = match self
            .audiences
            .get(&name)
            .filter(|held| held.ring.log.is_some())
            .and_then(|held| held.ring.name())
        {
            Some(Name::Row { keyed: false, .. }) => {
                self.need(&name);
                true
            }
            Some(_) => return Ok(false),
            None => {
                self.wanted_ring(&name)?;
                false
            }
        };
        // docs/spec/sync/sealer.yaml, Needed
        if asking && !self.current(&name) {
            return Err(Unopened::Unloaded);
        }
        let account = self.account.as_ref().map(|account| account.root);
        self.sealable(&name, account, resolve, asking)?;
        Ok(keyless)
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed, Suited
    fn wanted_ring(&mut self, name: &(String, String)) -> Result<(), Unopened> {
        self.need(name);
        let held = self.audiences.hold(name, Tended::kept);
        if let Some(suite) = held.ring.unsuited() {
            return Err(Unopened::Unsuited(suite));
        }
        // docs/spec/sync/keys.yaml, Anchored
        if held.unanchored.is_some() {
            return Err(Unopened::Unheld("verified account log"));
        }
        if self.behind.contains(name) {
            self.wanted.insert(name.clone());
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/sync/sealer.yaml, Asked
    pub(crate) fn seek(&mut self, rows: BTreeSet<(String, String)>) {
        self.sought = rows;
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn awaits_generation(&self, audience: (&str, &str), at: u32) -> bool {
        self.audiences
            .get(&(audience.0.to_owned(), audience.1.to_owned()))
            .is_none_or(|held| {
                if held.failed || held.ring.split() {
                    return false;
                }
                let Some(log) = &held.ring.log else {
                    return !matches!(held.found, Found::Unrooted | Found::Refused) || !held.read();
                };
                log.newest()
                    .and_then(|newest| held.succession().1.checked_add(newest))
                    .is_none_or(|newest| newest < at)
            })
    }

    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) fn seal(
        &mut self,
        entropy: &mut Entropy,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let (bound, newest, sender) = self.sealing(entropy, audience, place, resolve, asking)?;
        let mut out = Vec::new();
        bound
            .seal(entropy, newest, &sender, plaintext, &mut out)
            .map_err(|_| Unopened::Unheld("sealed value within a document's bound"))?;
        self.counted.sealed += 1;
        Ok(out)
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/keys.yaml, Waited
    pub(crate) fn sealing(
        &mut self,
        entropy: &mut Entropy,
        audience: (&str, &str),
        place: (&str, &str),
        resolve: Resolve<'_>,
        asking: bool,
    ) -> Result<(Bound, u32, Key), Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let account = self.account.as_ref().map(|account| account.root);
        self.wanted_ring(&name)?;
        // docs/spec/sync/sealer.yaml, Needed
        if asking && !self.current(&name) {
            return Err(Unopened::Unloaded);
        }
        if let Some(account) = account
            && self
                .audiences
                .get(&name)
                .and_then(|held| held.ring.log.as_ref())
                .and_then(|log| log.sealer(&account))
                .is_some()
        {
            return self.sealing_as_sealer(entropy, &name, account, place, asking);
        }
        self.sealable(&name, account, resolve, asking)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err(Unopened::Unheld("verified keyring"));
        };
        let unwrapped = if held.wrap.answered() || !asking {
            Unopened::Unheld("wrap of the newest generation")
        } else {
            Unopened::Unloaded
        };
        let Some(newest) = held.opened.keys().next_back().copied() else {
            return Err(unwrapped);
        };
        let current = held.ring.log.as_ref().is_some_and(|log| {
            log.newest() == Some(newest)
                && log.key().is_some_and(|(id, _)| {
                    held.opened
                        .get(&newest)
                        .is_some_and(|(key, _)| key.id() == id)
                })
        });
        if !current {
            return Err(unwrapped);
        }
        let sender = self
            .own_sender(entropy, &name, newest)
            .map_err(Unopened::Unheld)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err(Unopened::Unheld("verified keyring"));
        };
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Unheld("verified keyring"))?;
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Unheld("sealed value within a document's bound"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Unheld("generation within an ordinal"))?;
        Ok((bound, at, sender))
    }

    /// docs/spec/sync/keys.yaml, Sealer
    pub(super) fn sealing_as_sealer(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        account: Digest,
        place: (&str, &str),
        asking: bool,
    ) -> Result<(Bound, u32, Key), Unopened> {
        let wait = |what| {
            if asking {
                Unopened::Unloaded
            } else {
                Unopened::Unheld(what)
            }
        };
        let named = audience_name(name);
        let held = self
            .audiences
            .get(name)
            .ok_or(Unopened::Unheld("verified keyring"))?;
        let log = held
            .ring
            .log
            .as_ref()
            .ok_or(Unopened::Unheld("verified keyring"))?;
        if held.failed || held.ring.split() || !log.names(&named) {
            return Err(Unopened::Unheld("verified keyring"));
        }
        if !held.ring.reading.is_empty() || log.removing() {
            return Err(wait("generation past its pending removal"));
        }
        let pinned = log.sealer(&account).is_some_and(|by| {
            self.holdings
                .accounts
                .get(&account)
                .is_some_and(|own| own.pinned(by))
        });
        if !pinned {
            return Err(Unopened::Unheld(
                "keyring a member this device pinned added it to",
            ));
        }
        let (Some(newest), Some((id, public))) = (log.newest(), log.key()) else {
            return Err(wait("verified keyring"));
        };
        let (id, public) = (
            *id,
            log.public(public)
                .cloned()
                .ok_or(Unopened::Unheld("verified keyring"))?,
        );
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Unheld("verified keyring"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Unheld("generation within an ordinal"))?;
        let key =
            Self::apart(&self.handles, entropy).map_err(|_| Unopened::Unheld("sender key"))?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(&self.device, entropy, &root, (&id, &public), &writer, &key)
            .map_err(|_| Unopened::Unheld("sender record"))?;
        self.counted.wrapped += 1;
        self.file_sender(name, newest, (root, id), &key, &record);
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Unheld("sealed value within a document's bound"))?;
        Ok((bound, at, key))
    }

    /// docs/spec/sync/keys.yaml, Unfiled
    pub(super) fn file_sender(
        &mut self,
        name: &(String, String),
        at: u32,
        generation: (Digest, [u8; KEY_ID]),
        key: &Key,
        record: &Sender,
    ) {
        let (root, generation_id) = generation;
        let bytes = encoded(record, Sender::encode);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience
                .records
                .entry(at)
                .or_default()
                .entry(*key.id())
                .and_modify(|held| held.bytes.clone_from(&bytes))
                .or_insert_with(|| Record::held(bytes.clone()));
        }
        if let Some(handle) = key.id().first_chunk::<HANDLE>() {
            self.handles
                .entry(*handle)
                .or_default()
                .insert(name.clone());
        }
        let unsent = KeyringUnsent {
            root,
            key: generation_id,
            sender: Hex::encode(key.id()),
        };
        self.unkept.senders.push(KeyringSender {
            root,
            key: generation_id,
            sender: unsent.sender.clone(),
            bytes: bytes.clone(),
        });
        // docs/spec/sync/keys.yaml, Borne
        if self.signing.contains_key(&root) {
            self.resending.push((unsent.clone(), bytes, Resend::Root));
        } else {
            self.send(&unsent, bytes);
        }
        self.unkept.unsent.push(unsent);
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub(crate) fn drawn(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        if self.unkept.unsent.is_empty() {
            return Ok(());
        }
        self.keep(store)
    }
}
