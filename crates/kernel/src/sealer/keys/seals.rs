//! Sealing a write under its audience's key, and the sender a file is sealed as.

use super::{
    Audience, Bound, Digest, Entropy, HANDLE, Hex, Holder, KEY_ID, Key, KeyringSender,
    KeyringUnsent, Keys, Name, Place, Resolve, Sender, Unopened, encoded,
};

impl Keys {
    /// The generation `at` of the audience, opened from the newest through each `Key`'s link.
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

    /// docs/spec/fields/sealed.yaml, Call: `plaintext` sealed to the audience row `audience` as
    /// `place`'s field, under this device's sender key of its newest generation.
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
            .seal(
                entropy,
                &Place::Value(None),
                newest,
                &sender,
                plaintext,
                &mut out,
            )
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        self.counted.sealed += 1;
        Ok(out)
    }

    /// What sealing to the audience row `audience` as `place`'s field binds and seals under: its
    /// Bound, its newest generation and this device's sender key of it; what it waits on loads
    /// while `asking` and the deployment has not answered it (docs/spec/fields/sealed.yaml,
    /// Pending).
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
        self.audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        if self.behind.contains(&name) {
            self.wanted.insert(name.clone());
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
            return Err(Unopened::Pending("verified keyring"));
        };
        let unwrapped = if held.wrapped || !asking {
            Unopened::Pending("wrap of the newest generation")
        } else {
            Unopened::Loading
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
            .map_err(Unopened::Pending)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err(Unopened::Pending("verified keyring"));
        };
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Pending("verified keyring"))?;
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Pending("generation within an ordinal"))?;
        Ok((bound, at, sender))
    }

    /// docs/spec/sync/keys.yaml, Sealer: what a sealer seals a record under: the audience's newest
    /// generation's public half alone, a sender key drawn for this record and signed, so the device
    /// holds no key of any record it sealed before; only while a member account its own account
    /// log pins added it, and no removal waits on a re-key.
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
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        let named = Name::Audience {
            table: name.0.clone(),
            row: name.1.clone(),
        };
        let held = self
            .audiences
            .get(name)
            .ok_or(Unopened::Pending("verified keyring"))?;
        let log = held
            .ring
            .log
            .as_ref()
            .ok_or(Unopened::Pending("verified keyring"))?;
        if held.failed || held.ring.split || !log.names(&named) {
            return Err(Unopened::Pending("verified keyring"));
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
            return Err(Unopened::Pending(
                "keyring a member this device pinned added it to",
            ));
        }
        let (Some(newest), Some((id, public))) = (log.newest(), log.key()) else {
            return Err(wait("verified keyring"));
        };
        let (id, public) = (*id, *public);
        let root = held
            .ring
            .root()
            .ok_or(Unopened::Pending("verified keyring"))?;
        let at = held
            .succession()
            .1
            .checked_add(newest)
            .ok_or(Unopened::Pending("generation within an ordinal"))?;
        let key = Key::fresh(entropy).map_err(|_| Unopened::Pending("sender key"))?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(&self.device, entropy, &root, (&id, &public), &writer, &key)
            .map_err(|_| Unopened::Pending("sender record"))?;
        self.counted.wrapped += 1;
        self.file_sender(name, newest, (root, id), &key, &record);
        let bound = Bound::new(&root, place.0, place.1)
            .map_err(|_| Unopened::Pending("sealed value within a document's bound"))?;
        Ok((bound, at, key))
    }

    /// Files this device's sender record `record` of `key` under the generation `at`, `generation`
    /// its keyring's root and id: held, kept and appended (docs/spec/sync/keys.yaml, Ordered).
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
                .insert(*key.id(), bytes.clone());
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
        self.send(&unsent, bytes);
        self.unkept.unsent.push(unsent);
        self.unbound = true;
    }
}
