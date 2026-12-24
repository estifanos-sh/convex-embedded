//! docs/spec/sync/sealer.yaml, Counted

use super::{
    BTreeMap, Code, Digest, Entropy, Entry, Failure, Hex, KeyringEntry, KeyringsHeld, Keys, Log,
    Moved, Object, Op, Owed, Read, Share, Unopened, Value, Wanted, bytes_of, eras,
};
use storage::EmbeddedStore;

/// docs/spec/sync/keys.yaml, Generation
fn signer(seed: [u8; 32]) -> Result<(seal::Device, seal::layout::Public), seal::SealError> {
    let mut entropy = Entropy::new(seed);
    let device = seal::Device::new(&entropy.draw())?;
    let public = seal::Key::fresh(&mut entropy)?
        .holder()?
        .published()
        .clone();
    Ok((device, public))
}

/// docs/spec/sync/sealer.yaml, Counted
type Stated = (bool, Option<String>, Option<String>, String);

/// docs/spec/sync/keys.yaml, Held
pub struct Bench {
    keys: Keys,
    entropy: Entropy,
    /// docs/spec/sync/sealer.yaml, Counted
    pushed: u64,
    /// docs/spec/sync/keys.yaml, Borne
    queue: crate::sealer::queue::Queue,
    /// docs/spec/sync/sealer.yaml, Asked
    asked: BTreeMap<remote::KeyringSource, BTreeMap<String, remote::KeyringRead>>,
    /// docs/spec/sync/peers.yaml, Room
    seen: Option<crate::sealer::Seen>,
}

impl Bench {
    /// docs/spec/sync/sealer.yaml, Counted
    pub fn load(seed: &[u8; 32], user: &str, held: KeyringsHeld) -> Result<Self, String> {
        let seed = seal::Seed::take(seed.to_vec()).ok_or("a seed of 32 bytes")?;
        let pushed = held
            .owed
            .iter()
            .map(|owed| owed.push)
            .filter(|push| *push < u64::MAX)
            .max()
            .unwrap_or(0);
        let mut keys = Keys::load(
            "bench".to_owned(),
            user.to_owned(),
            &seed,
            held,
            &|_, row| Some(row.to_owned()),
        )
        .map_err(|error| error.to_string())?;
        keys.label("Bench");
        Ok(Self {
            keys,
            entropy: Entropy::new(*seed.bytes()),
            pushed,
            queue: crate::sealer::queue::Queue::default(),
            asked: BTreeMap::new(),
            seen: None,
        })
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn counted(&self) -> [u64; 5] {
        let counted = self.keys.counted;
        [
            counted.verified,
            counted.unwrapped,
            counted.opened,
            counted.sealed,
            counted.wrapped,
        ]
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn seal(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, false)
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    pub fn seal_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, true)
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    pub fn seal_stored(
        &mut self,
        store: &EmbeddedStore,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        let keys = &self.keys;
        let resolved = crate::broken::stepped(store, |step| {
            crate::sealer::resolved(step, keys, &[audience])
        })
        .map_err(|error| error.to_string())?;
        self.keys
            .seal(
                &mut self.entropy,
                audience,
                place,
                plaintext,
                &|_, row| resolved.get(row).cloned(),
                true,
            )
            .map_err(|unsealed| Self::unopened(&unsealed))
    }

    fn unopened(unsealed: &Unopened) -> String {
        match unsealed {
            Unopened::Unloaded => "loading".to_owned(),
            Unopened::Unheld(what) => (*what).to_owned(),
            Unopened::Forged | Unopened::Lacked(_) => "forged".to_owned(),
            Unopened::Unsuited(_) => "unsuited".to_owned(),
        }
    }

    fn sealed(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, String> {
        self.keys
            .seal(
                &mut self.entropy,
                audience,
                place,
                plaintext,
                &|_, row| Some(row.to_owned()),
                asking,
            )
            .map_err(|unsealed| Self::unopened(&unsealed))
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    pub fn keyless_online(&mut self, audience: (&str, &str)) -> Result<bool, String> {
        self.keys
            .keyless(audience, &|_, row| Some(row.to_owned()), true)
            .map_err(|unsealed| refusal(&unsealed))
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub fn restarted(&mut self) -> bool {
        self.answer(vec![remote::KeyringAnswer::Restarted])
    }

    /// docs/spec/fields/sealed.yaml, Audience
    pub fn reseal(
        &mut self,
        audiences: [(&str, &str); 2],
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        super::super::resealed(
            &mut self.keys,
            &mut self.entropy,
            audiences,
            place,
            envelope,
            &|_, row| Some(row.to_owned()),
            false,
        )
        .map_err(|unsealed| {
            let failure = *unsealed.failure;
            failure.refusal.or(failure.code).unwrap_or(failure.message)
        })
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn deleted(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.deleted(audience.0, audience.1, user, member, 0);
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn deleted_at(&mut self, audience: (&str, &str), user: &str, member: &str, queued: u64) {
        self.keys
            .deleted(audience.0, audience.1, user, member, queued);
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn own(&mut self, envelope: &[u8]) -> Option<(String, String)> {
        let under = seal::sealed_under(envelope).ok()?;
        self.keys.own(under.generation, under.handle)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub fn queue_under(&mut self, envelope: &[u8]) -> Result<(), String> {
        let under = seal::sealed_under(envelope).map_err(|error| error.to_string())?;
        self.keys.sealed_under([under.handle].into());
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn tipping(rings: u64) -> Result<KeyringsHeld, String> {
        use seal::layout::{Kind, Member, Name};
        let fail = |error: seal::SealError| error.to_string();
        let (device, public) = signer([71; 32]).map_err(fail)?;
        let mut held = KeyringsHeld::default();
        for at in 0..rings {
            let root = Op::Root {
                name: Name::Row {
                    table: "spaces".to_owned(),
                    row: at.to_string(),
                    keyed: true,
                },
                member: Member {
                    kind: Kind::Account,
                    key: [7; 32],
                },
                public: None,
            };
            let first = Entry::signed(&device, [0; 32], None, root).map_err(fail)?;
            let digest = first.digest().map_err(fail)?;
            let mut id = [0; 16];
            id[8..].copy_from_slice(&at.to_be_bytes());
            let keyed = Op::Key {
                id,
                recipient: public.clone(),
                members: [0; 32],
                prev: None,
            };
            let second = Entry::signed(&device, digest, None, keyed).map_err(fail)?;
            held.logs.push((
                digest,
                [first, second]
                    .iter()
                    .map(|entry| KeyringEntry {
                        bytes: super::encoded(entry, Entry::encode),
                        recipients: Vec::new(),
                    })
                    .collect(),
            ));
            held.wraps.push(storage::KeyringWrap {
                root: digest,
                key: id,
                member: [7; 32],
                recipient: [7; 32],
                bytes: vec![1],
            });
            held.senders.push(storage::KeyringSender {
                root: digest,
                key: id,
                sender: at.to_string(),
                bytes: at.to_be_bytes().to_vec(),
            });
        }
        Ok(held)
    }

    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/sealer.yaml, Counted
    pub fn tipped(store: &EmbeddedStore) -> Result<u64, String> {
        let keys = tipper()?;
        let before = super::tips::TIPPED.load(std::sync::atomic::Ordering::Relaxed);
        crate::broken::stepped(store, |step| {
            let mut far = Vec::new();
            for (root, _) in step.keyrings().held(&keys.partition)?.logs {
                far.extend(keys.tip(step, &root)?.map(|mut tip| {
                    tip.length -= 1;
                    tip
                }));
            }
            keys.lacks(step, &far).map(|_| ())
        })
        .map_err(|error| error.to_string())?;
        Ok(super::tips::TIPPED.load(std::sync::atomic::Ordering::Relaxed) - before)
    }

    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/principles.yaml, Cost
    pub fn ranged(store: &EmbeddedStore) -> Result<u64, String> {
        let keys = tipper()?;
        let roots: Vec<[u8; 32]> =
            crate::broken::stepped(store, |step| step.keyrings().held(&keys.partition))
                .map_err(|error| error.to_string())?
                .logs
                .into_iter()
                .map(|(root, _)| root)
                .collect();
        let far = [remote::link::senders::Range {
            depth: 0,
            prefix: [0; 16],
            count: 0,
            sum: [0; 16],
        }];
        let before = storage::RINGED.load(std::sync::atomic::Ordering::Relaxed);
        crate::broken::stepped(store, |step| {
            for root in &roots {
                keys.ranged(step, root, &far)?;
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
        Ok(storage::RINGED.load(std::sync::atomic::Ordering::Relaxed) - before)
    }

    /// docs/spec/sync/sealer.yaml, Asked, Counted
    #[must_use]
    pub fn paged(pages: u64) -> [u64; 2] {
        let (stride, mut held) = ahead(pages);
        for page in 1..=pages {
            held.hold(page * stride, Value::Null);
        }
        let mut kept = stride + 1;
        while held.take(kept).is_some() {
            kept += stride;
        }
        let members: Vec<[u8; 32]> = (1..=pages * 256)
            .map(|at| {
                let mut member = [0; 32];
                member[24..].copy_from_slice(&at.to_be_bytes());
                member
            })
            .collect();
        let mut unfiled = super::paged::Unfiled::new(0, members.iter(), 0);
        let last = members.len().div_ceil(256);
        for (at, chunk) in members.chunks(256).enumerate().rev() {
            let after = at
                .checked_sub(1)
                .and_then(|before| members.get(before * 256 + 255))
                .copied();
            let page = chunk
                .iter()
                .map(|member| storage::KeyringRecipient {
                    kind: 3,
                    member: *member,
                    recipient: *member,
                })
                .collect();
            unfiled.answered(super::paged::Cursor::After(after), page, at + 1 == last);
        }
        [held.visited, unfiled.visited]
    }

    /// docs/spec/sync/sealer.yaml, Asked, Counted
    #[must_use]
    pub fn asking(pages: u64) -> [u64; 2] {
        let (stride, mut held) = ahead(pages);
        let named = held.asked(stride + 1).count() as u64;
        let mut asked = 0;
        let mut kept = stride + 1;
        for page in 1..=pages {
            asked += held.asked(kept).count() as u64;
            held.hold(page * stride, Value::Null);
            while held.take(kept).is_some() {
                kept += stride;
            }
        }
        [named, asked]
    }

    /// docs/spec/sync/keys.yaml, Staged; docs/spec/sync/sealer.yaml, Counted
    pub fn rekeyed(names: u64, left: bool) -> Result<[u64; 2], String> {
        Ok(ringed(names, left)?
            .reading
            .values()
            .fold([0, 0], |[visited, asked], unfiled| {
                [
                    visited + unfiled.visited,
                    asked + unfiled.asks().count() as u64,
                ]
            }))
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub fn verified(keys: u64) -> Result<[u64; 2], String> {
        let mut ring = ringed(keys, false)?;
        let mut walked = 0;
        for at in 0..ring.entries.len() as u64 {
            walked += ring.verified((at, at + 1));
        }
        Ok([walked, ring.reading.len() as u64])
    }

    /// docs/spec/sync/sealer.yaml, Asked, Counted
    #[must_use]
    pub fn logged(audiences: u64) -> u64 {
        let stride = super::PAGE.unsigned_abs() - 1;
        let mut ring = super::Ring::default();
        if let super::Condition::Active(paged) = &mut ring.condition {
            paged.answered(audiences * stride + 2);
        }
        let member = [7; 32];
        let mut handed = super::reads::Handed::default();
        let mut moved = std::collections::BTreeSet::new();
        for audience in 0..audiences {
            let source = remote::KeyringSource::Audience(String::new(), audience.to_string());
            moved.extend(handed.names(&source, std::collections::BTreeSet::from([member])));
        }
        let mut visited = 0;
        handed.accounts(moved, &mut |root, _| {
            let mut reads = BTreeMap::new();
            super::reads::entries(Some(&ring), &Hex::encode(root), &Object::new(), &mut reads);
            visited += reads.len() as u64;
            reads
        });
        visited
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn visited(&self) -> [u64; 3] {
        let counted = self.keys.counted;
        [counted.walked, counted.scanned, counted.restaled]
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, false)
            .map_err(|unopened| refusal(&unopened))
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn open_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, true)
            .map_err(|unopened| refusal(&unopened))
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub fn under(&mut self, audience: (&str, &str), envelope: &[u8]) -> Result<(), String> {
        let under = seal::sealed_under(envelope).map_err(|_| "forged".to_owned())?;
        self.keys
            .sender(audience, under, false, &mut |_, _| false)
            .map_err(|unopened| refusal(&unopened))
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn extend(&mut self, audience: (&str, &str), entries: Vec<KeyringEntry>) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        if let Some(held) = self.keys.audiences.get_mut(&name) {
            for entry in entries {
                match held.ring.push(entry) {
                    Ok(()) => {}
                    Err(seal::SealError::Unsuited(suite)) => {
                        held.ring.stopped(suite, &mut self.keys.unkept);
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        self.keys.verify_audience(&name);
    }

    /// docs/spec/sync/keys.yaml, Entropy
    pub fn reopen(
        seed: &[u8; 32],
        user: &str,
        store: &EmbeddedStore,
        drawn: [u8; 32],
    ) -> Result<Self, String> {
        let held = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?;
        let mut keys = Self::load(seed, user, held)?;
        keys.entropy = Entropy::new(drawn);
        Ok(keys)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn seed(&self, store: &EmbeddedStore, held: &KeyringsHeld) -> Result<(), String> {
        crate::broken::stepped(store, |step| {
            step.keyrings().keep(&self.keys.partition, held)
        })
        .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn keep(&mut self, store: &EmbeddedStore) -> Result<(), String> {
        crate::broken::stepped(store, |step| self.keys.keep(step))
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Generation, Invited
    pub fn rekey_rows(&mut self, table: &str, rows: &[String]) -> Result<u64, String> {
        let before = self.keys.counted.rooting;
        for row in rows {
            self.rekey((table, row))?;
        }
        Ok(self.keys.counted.rooting - before)
    }

    /// docs/spec/sync/keys.yaml, Rooted
    pub fn root_rows(&mut self, table: &str, rows: &[String]) -> Result<u64, String> {
        let before = self.keys.counted.rooting;
        for row in rows {
            self.keys
                .root_row(
                    &mut self.entropy,
                    &(table.to_owned(), row.clone()),
                    (false, false),
                )
                .map_err(|error| error.to_string())?;
        }
        Ok(self.keys.counted.rooting - before)
    }

    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn leaned(&self) -> u64 {
        self.keys.counted.leaned
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn pruned(&self) -> u64 {
        self.keys.counted.pruned
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn owing(&self) -> u64 {
        self.keys.counted.owing
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn unminting(&self) -> u64 {
        self.keys.counted.unminting
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn pending(&self) -> usize {
        self.keys.deleted.len()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn unkept(&self) -> usize {
        self.keys
            .unkept
            .logs
            .iter()
            .map(|(_, entries)| entries.len())
            .sum()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn add(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
        verified: bool,
    ) -> Result<(), String> {
        self.joined(audience, user, root, (verified, false))
    }

    /// docs/spec/sync/keys.yaml, Sealer
    pub fn enrol(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
    ) -> Result<(), String> {
        self.joined(audience, user, root, (true, true))
    }

    /// docs/spec/sync/keys.yaml, Sealer
    fn joined(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
        (verified, sealer): (bool, bool),
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        self.keys.pin();
        let member = self.keys.member(user, verified).ok_or(if sealer {
            "a sealer account this account pinned"
        } else {
            "a member account held"
        })?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(
                &mut self.entropy,
                &name,
                (member, sealer),
                (Some(&id), Vec::new()),
                None,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn root(&mut self) -> Result<(), String> {
        *self.keys.found = Some(Vec::new());
        let code = Code::fresh(&mut self.entropy);
        self.keys
            .root_account(&mut self.entropy, &code, None)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn root_with(&mut self, code: [u8; seal::CODE]) -> Result<(), String> {
        *self.keys.found = Some(Vec::new());
        self.keys
            .root_account(&mut self.entropy, &Code::new(code), None)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn found(&mut self, roots: &[[u8; 32]]) -> bool {
        let value = Value::Array(
            roots
                .iter()
                .map(|root| Value::String(Hex::encode(root)))
                .collect(),
        );
        self.keys.took(
            vec![remote::KeyringAnswer::Read {
                key: "find".to_owned(),
                result: Ok(value),
            }],
            &std::collections::BTreeSet::new(),
        )
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn pinned(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn account(&self) -> bool {
        self.keys.account.is_some()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn owe(&mut self, audience: (&str, &str), user: &str, member: (&str, &str), removed: bool) {
        let at = self.keys.length(audience.0, Some(audience.1.to_owned()));
        self.pushed = self.pushed.saturating_add(1);
        self.keys.owe(Owed {
            table: audience.0.to_owned(),
            row: audience.1.to_owned(),
            user: user.to_owned(),
            verified: false,
            removed,
            members: member.0.to_owned(),
            member: member.1.to_owned(),
            push: self.pushed,
            at,
            settled: false,
        });
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn deliver(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.delivered(audience.0, audience.1, user, member);
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub fn removable(&self, audience: (&str, &str), user: &str) -> Result<(), String> {
        super::super::rekeyable(&self.keys, audience, user)
            .map_err(|failure| failure.refusal.or(failure.code).unwrap_or(failure.message))
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn remove(&mut self, audience: (&str, &str), user: &str) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let owed = Owed {
            table: name.0.clone(),
            row: name.1.clone(),
            user: user.to_owned(),
            verified: false,
            removed: true,
            members: String::new(),
            member: String::new(),
            push: u64::MAX,
            at: 0,
            settled: false,
        };
        self.keys
            .remove(&mut self.entropy, &name, owed, false)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn revoke(&mut self, device: &[u8; 32]) -> Result<bool, String> {
        self.keys
            .revoke(&mut self.entropy, device)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Linked
    pub fn relink(&mut self) -> Result<bool, String> {
        self.keys
            .relink(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Labeled, Approved
    pub fn relabel(&mut self) -> Result<bool, String> {
        self.keys
            .relabel(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn request(&self) -> Option<String> {
        match self.keys.status(true) {
            Read::Held(status) => status.request,
            Read::Unloaded | Read::Unheld | Read::Refused(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub fn held_out_of_reach(&mut self) -> (bool, bool) {
        (
            matches!(self.keys.status(false), Read::Held(_)),
            matches!(self.keys.devices(false), Read::Held(_)),
        )
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub fn pay(&mut self) -> Result<bool, String> {
        self.keys
            .joined(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn shown(&self) -> Option<[u8; seal::CODE]> {
        self.keys.shown().map(|code| *code.bytes())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn rotate(&mut self) -> Result<bool, String> {
        Ok(self.keys.rekey_stale(&mut self.entropy))
    }

    /// docs/spec/sync/keys.yaml, Rooted, Succeeded
    pub fn sign_root(
        &mut self,
        audience: (&str, &str),
        succeeds: Option<Op>,
    ) -> Result<[u8; 32], String> {
        let account = (self.keys.account.as_ref())
            .map(|account| account.root)
            .ok_or("no account")?;
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .root_audience(
                &mut self.entropy,
                (&name, true),
                account,
                &[],
                Vec::new(),
                succeeds,
            )
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "an account with no key".to_owned())
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub fn reroot(&mut self) -> Result<bool, String> {
        self.keys
            .reroot(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Reappended
    pub fn reappend(&mut self) -> Result<bool, String> {
        self.keys
            .reappend(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn reappended(&self) -> (u64, [u64; 6]) {
        (self.keys.counted.reappended, self.keys.counted.dropped)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn names(&self, audience: (&str, &str), account: &[u8; 32]) -> Option<(bool, bool)> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let audience = self.keys.audiences.get(&name)?;
        let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
        Some((log.rooted(named, account).is_ok(), log.removing()))
    }

    /// docs/spec/sync/sealer.yaml, Needed, Counted
    #[must_use]
    pub fn held_length(&self, audience: (&str, &str)) -> (bool, u64) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        (
            self.keys.current(&name),
            self.keys
                .audiences
                .get(&name)
                .map_or_default(|held| held.ring.length()),
        )
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn sealing_root(&self, audience: (&str, &str)) -> (Option<[u8; 32]>, u64) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        (
            self.keys.audiences.get(&name).and_then(|held| held.root()),
            self.keys.counted.succeeded,
        )
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn owed(&self) -> usize {
        self.keys.owed.len()
    }

    /// docs/spec/sync/sealer.yaml, Owes, Counted
    #[must_use]
    pub const fn imaged(&self) -> u64 {
        self.keys.counted.imaged
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        field: &str,
        audience: (&str, &str),
    ) {
        let readers = BTreeMap::from([(
            table.to_owned(),
            crate::sealer::Readers {
                field: field.to_owned(),
                audience: audience.0.to_owned(),
                table: audience.1.to_owned(),
                verified: false,
            },
        )]);
        let keys = &mut self.keys;
        let _queued = crate::broken::stepped(store, |step| {
            crate::sealer::queued((&readers, &BTreeMap::new()), step, keys)
        });
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub fn seat(&mut self, audience: (&str, &str)) {
        self.keys.seat(audience.0, audience.1);
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn advance(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        let (keys, entropy) = (&mut self.keys, &mut self.entropy);
        crate::broken::stepped(store, |step| keys.add(step, entropy))
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn turn(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        let (keys, entropy) = (&mut self.keys, &mut self.entropy);
        let moved = crate::broken::stepped(store, |step| keys.advance(step, entropy))
            .map_err(|error| error.to_string())?;
        let Some(root) = self.keys.recovering().copied() else {
            return Ok(moved);
        };
        let code = Code::fresh(&mut self.entropy);
        self.keys.recover(&root, &code);
        let (keys, entropy) = (&mut self.keys, &mut self.entropy);
        crate::broken::stepped(store, |step| keys.advance(step, entropy))
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn offered(
        &self,
        store: &EmbeddedStore,
        far: &[remote::link::wire::Tip],
    ) -> Result<u64, String> {
        crate::broken::stepped(store, |step| {
            let (records, _) = self.keys.lacks(step, far)?;
            Ok(records
                .iter()
                .filter(|records| records.wrap.is_some())
                .count() as u64)
        })
        .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn linked(
        &mut self,
        store: &EmbeddedStore,
        records: Vec<remote::link::wire::Records>,
    ) -> Result<bool, String> {
        crate::broken::stepped(store, |step| self.keys.linked(step, records))
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn tips(&self, store: &EmbeddedStore) -> Result<Vec<remote::link::wire::Tip>, String> {
        crate::broken::stepped(store, |step| {
            let mut far = Vec::new();
            for root in self.keys.audiences.values().filter_map(|held| held.root()) {
                far.extend(self.keys.tip(step, &root)?);
            }
            Ok(far)
        })
        .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn bring(&mut self, wrap: storage::KeyringWrap) -> bool {
        self.keys.brought(wrap)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn kept(&mut self) -> KeyringsHeld {
        std::mem::take(&mut self.keys.unkept)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        self.keys.appends()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn reads(&mut self) -> BTreeMap<String, remote::KeyringRead> {
        match self.keys.reads() {
            None => {}
            Some(remote::KeyringReads::Whole(whole)) => self.asked = whole,
            Some(remote::KeyringReads::Moved(moved)) => self.asked.extend(moved),
        }
        self.asked
            .values()
            .flatten()
            .map(|(key, read)| (key.clone(), read.clone()))
            .collect()
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub fn handed_whole(&mut self) -> bool {
        self.reads();
        let mut handed = self.asked.clone();
        handed.retain(|_, reads| !reads.is_empty());
        self.keys.unhanded();
        self.reads();
        self.asked.retain(|_, reads| !reads.is_empty());
        handed == self.asked
    }

    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Invited
    pub fn joining(&mut self, root: &Digest, token: &str) -> (usize, usize) {
        self.reads();
        let key = format!("entries:{}", Hex::encode(root));
        let token = Value::String(token.to_owned());
        let asked = self.asked.values().filter_map(|reads| reads.get(&key));
        let (named, bare): (Vec<_>, Vec<_>) =
            asked.partition(|read| read.args.get("token") == Some(&token));
        (named.len(), bare.len())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn answer(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut answered = Vec::with_capacity(answers.len());
        for answer in answers {
            let read = match &answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => match key.strip_prefix("entries:").or_else(|| {
                    key.strip_prefix("page:")
                        .and_then(|rest| rest.split_once(':'))
                        .map(|(root, _)| root)
                }) {
                    Some(root) => Some((root.to_owned(), value.clone())),
                    // docs/spec/sync/sealer.yaml, Asked
                    None if key.starts_with("ring:") => value
                        .get("roots")
                        .and_then(Value::as_array)
                        .and_then(<[Value]>::first)
                        .and_then(Value::as_str)
                        .zip(value.get("entries"))
                        .map(|(root, entries)| (root.to_owned(), entries.clone())),
                    None => None,
                },
                _ => None,
            };
            answered.push(answer);
            let Some((root, Some(Value::Array(entries)))) =
                read.map(|(root, value)| (root, value.get("entries").cloned()))
            else {
                continue;
            };
            for entry in &entries {
                let (Some(Value::Array(recipients)), Some(bytes)) = (
                    entry.get("recipients"),
                    entry.get("bytes").and_then(bytes_of),
                ) else {
                    continue;
                };
                let Ok(Entry {
                    body:
                        seal::layout::Body {
                            op: Op::Key { id, .. },
                            ..
                        },
                    ..
                }) = seal::read(bytes, Entry::decode)
                else {
                    continue;
                };
                let mut page = Object::with_capacity(2);
                page.insert("recipients", Value::Array(recipients.clone()));
                page.insert("done", Value::Boolean(true));
                answered.push(remote::KeyringAnswer::Read {
                    key: format!("recipients:{root}:{}", Hex::encode(&id)),
                    result: Ok(Value::Object(page)),
                });
            }
        }
        self.keys.took(answered, &std::collections::BTreeSet::new())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn unlock(&mut self, text: &str) -> Result<bool, String> {
        Self::ended(self.keys.unlock(&mut self.entropy, text, true))
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn leave(&mut self, device: &str) -> Result<bool, String> {
        Self::ended(self.keys.leave(&mut self.entropy, device, true))
    }

    fn halted(failure: &Failure) -> String {
        format!(
            "{} {}: {}",
            failure.code.as_deref().unwrap_or_default(),
            failure.refusal.as_deref().unwrap_or_default(),
            failure.message
        )
    }

    fn ended(moved: Moved) -> Result<bool, String> {
        match moved {
            Moved::Done | Moved::Linked(_) | Moved::Entered(_) => Ok(true),
            Moved::Waits => Ok(false),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
            Moved::Halted(failure) => Err(Self::halted(&failure)),
        }
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn invite(&mut self, audience: (&str, &str), url: &str) -> Result<Option<String>, String> {
        let name = Some((audience.0.to_owned(), audience.1.to_owned()));
        match self.keys.invite(&mut self.entropy, name, url, true) {
            Moved::Linked(linked) => Ok(Some(linked.token)),
            Moved::Done | Moved::Entered(_) | Moved::Waits => Ok(None),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
            Moved::Halted(failure) => Err(Self::halted(&failure)),
        }
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn present(&mut self, host: &mut dyn Share) {
        self.keys.present(host);
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub fn caught(&mut self, store: &EmbeddedStore, owes: &[&str]) -> Result<(), String> {
        let queue = &mut self.queue;
        let owes = |table: &str| owes.contains(&table);
        crate::broken::stepped(store, |step| queue.caught(step, (&|_| false, &owes)))
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/push.yaml, Settles
    pub fn settled(&mut self, seq: i64) {
        self.queue.settled(seq, Some(&mut self.keys));
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub fn borne(&mut self, store: &EmbeddedStore, owes: &[&str]) -> Result<bool, String> {
        self.caught(store, owes)?;
        let (keys, queue) = (&self.keys, &self.queue);
        crate::broken::stepped(store, |step| keys.borne(step, queue))
            .map(|barred| barred.is_some())
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn trusting(&self) -> u64 {
        self.keys.trusting.get()
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn carrying(&self) -> u64 {
        self.keys.carrying.get()
    }

    /// docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn resolving(&self) -> u64 {
        self.keys.resolving.get()
    }

    /// docs/spec/sync/keys.yaml, Removed
    #[must_use]
    pub fn withheld(&self) -> Option<u64> {
        self.keys.withheld()
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn rooms(&self, device: &[u8; 32]) -> Vec<(usize, usize)> {
        self.keys
            .seats_since(None)
            .iter()
            .filter_map(|name| self.keys.seated(device, name))
            .map(|seated| (seated.log.len(), seated.deleted.len()))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn reseated(&mut self, audience: (&str, &str)) -> bool {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let handed = self.keys.seats_since(self.seen.as_ref()).contains(&name);
        self.seen = Some(self.keys.seen(0));
        handed
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
    #[must_use]
    pub fn approval(&self, device: &[u8; 32]) -> Option<Result<usize, (Digest, usize)>> {
        let own = (
            remote::link::room::Tables::new(),
            std::rc::Rc::new(
                |_: &remote::link::room::Resolve<'_>, _: &str, _: &str, _: Option<&Value>| {
                    Ok(false)
                },
            ) as remote::link::room::Rule,
        );
        match self.keys.account(device, own)? {
            crate::rooms::Approval::Approved(seated) => Some(Ok(seated.members.len())),
            crate::rooms::Approval::Awaited { root, length } => Some(Err((root, length))),
        }
    }

    /// docs/spec/sync/peers.yaml, Eras
    #[must_use]
    pub fn era(&self, (table, row): (&str, &str)) -> Option<(u32, u32)> {
        let held = self
            .keys
            .audiences
            .get(&(table.to_owned(), row.to_owned()))?;
        let (chain, _) = eras(held, held.ring.log.as_ref()?);
        chain.last().map(|(_, era)| (era.successions, era.removals))
    }

    /// docs/spec/sync/keys.yaml, Slot
    #[must_use]
    pub fn predecessors(&self) -> Vec<[u8; 32]> {
        self.keys.predecessors()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn restored_at(&self) -> Option<u64> {
        self.keys.restored_at()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn restored(&mut self, queued: u64) {
        self.keys.restored(queued);
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub fn convicted(&mut self, devices: &[[u8; 32]]) -> bool {
        self.keys.convict(devices.iter().copied().collect())
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub fn anchors(&self) -> usize {
        self.keys.anchors.len()
    }

    /// docs/spec/sync/keys.yaml, Healed
    pub fn heal(&mut self) -> bool {
        self.keys.heal(&mut self.entropy)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn account_of(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn directory(&mut self, user: &str, roots: &[[u8; 32]]) {
        self.keys
            .users
            .insert(user.to_owned(), Some(roots.to_vec()));
        self.keys.named.insert(user.to_owned());
        self.keys.pin();
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn settle_owed(&mut self) -> bool {
        self.keys.prune();
        let unadded = self.keys.unadd(&mut self.entropy);
        let completed = self.keys.complete(&mut self.entropy);
        let registered = self.keys.register(&mut self.entropy);
        unadded | completed | registered | self.keys.reanchor()
    }

    /// docs/spec/sync/keys.yaml, Trusted, Added
    #[must_use]
    pub fn fits(&self, audience: (&str, &str), root: &Digest) -> Option<Vec<Digest>> {
        let held = self
            .keys
            .audiences
            .get(&(audience.0.to_owned(), audience.1.to_owned()))?;
        let (log, named) = (held.ring.log.as_ref()?, held.ring.name()?);
        self.keys.fitting(log, named, root)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn trusts(&self, audience: (&str, &str)) -> bool {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let (Some(held), Some(own)) = (
            self.keys.audiences.get(&name),
            self.keys.account.as_ref().map(|account| account.root),
        ) else {
            return false;
        };
        held.ring.log.as_ref().is_some_and(|log| {
            self.keys
                .trusted(&name, log, &own, &|_, row| Some(row.to_owned()))
        })
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn vouches(&self) -> u64 {
        self.keys.vouches.get()
    }

    /// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/sealer.yaml, Counted
    pub fn move_holdings(&mut self) {
        let _ = &mut *self.keys.holdings;
    }

    /// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn opens(&self) -> u64 {
        self.keys.opens.get()
    }

    /// docs/spec/sync/keys.yaml, Anchored; docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn anchored(&self) -> u64 {
        self.keys.counted.anchored
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn scanned(&self) -> u64 {
        self.keys.scanned.get()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn rekey(&mut self, audience: (&str, &str)) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .rekey(&mut self.entropy, &name, &[], Vec::new(), None)
            .map_err(|error| error.to_string())
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn unverified(&self) -> Vec<String> {
        match self.keys.status(true) {
            Read::Held(status) => status
                .unverified
                .into_iter()
                .map(|(user, _)| user)
                .collect(),
            Read::Unloaded | Read::Unheld | Read::Refused(_) => Vec::new(),
        }
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub fn state(&self) -> Option<Stated> {
        self.state_when(true).ok().flatten()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn state_when(&self, answerable: bool) -> Result<Option<Stated>, Failure> {
        match self.keys.status(answerable) {
            Read::Held(status) => Ok(Some((
                status.unlocked,
                status.link,
                status.recovery,
                status.fingerprint,
            ))),
            Read::Unloaded => Ok(None),
            Read::Unheld => Err(Failure::coded(
                "EMBEDDED_UNHELD",
                "the device's keys, which only the deployment answers",
            )),
            Read::Refused(failure) => Err(failure),
        }
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn adopted(&self) -> u64 {
        self.keys.counted.adopted
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[must_use]
    pub const fn restatements(&self) -> u64 {
        self.keys.restatements()
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn slot(&mut self) -> Option<&'static str> {
        self.keys.recovery_wanted().map(|wanted| match wanted {
            Wanted::Mint(_) => "mint",
            Wanted::Show(_) => "show",
            Wanted::Renew(_) => "renew",
            Wanted::Leave => "leave",
        })
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn slotted(&mut self, root: &Digest, code: Option<[u8; seal::CODE]>) {
        let code = code.map(Code::new);
        if let Some(code) = &code {
            self.keys.recover(root, code);
        }
        self.keys.slotted(root, code.as_ref());
    }

    /// docs/spec/sync/sealer.yaml, Counted
    pub fn left(&mut self) {
        self.keys.left(Ok(()));
    }

    /// docs/spec/sync/keys.yaml, Held, Split
    #[must_use]
    pub fn log(&self, audience: (&str, &str)) -> Vec<Vec<u8>> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .audiences
            .get(&name)
            .map_or_else(Vec::new, |held| {
                let verified = held.ring.log.as_ref().map_or_default(Log::length);
                held.ring
                    .stored
                    .iter()
                    .take(usize::try_from(verified).unwrap_or(usize::MAX))
                    .map(|entry| entry.bytes.clone())
                    .collect()
            })
    }
}

/// docs/spec/sync/sealer.yaml, Counted
/// docs/spec/sync/sealer.yaml, Asked
fn tipper() -> Result<Keys, String> {
    Ok(Keys::new(
        "bench".to_owned(),
        "bench".to_owned(),
        seal::Device::new(&[72; 32]).map_err(|error| error.to_string())?,
    ))
}

fn ahead(pages: u64) -> (u64, super::paged::Paged) {
    let stride = super::PAGE.unsigned_abs() - 1;
    let mut held = super::paged::Paged::default();
    held.answered(pages * stride + 2);
    (stride, held)
}

fn refusal(unopened: &Unopened) -> String {
    match unopened {
        Unopened::Unloaded => "loading".to_owned(),
        Unopened::Unheld(what) => format!("pending {what}"),
        Unopened::Forged | Unopened::Lacked(_) => "forged".to_owned(),
        Unopened::Unsuited(_) => "unsuited".to_owned(),
    }
}

/// docs/spec/sync/keys.yaml, Staged
fn ringed(names: u64, left: bool) -> Result<super::Ring, String> {
    use seal::layout::{Kind, Member, Name};
    let fail = |error: seal::SealError| error.to_string();
    let (device, public) = signer([67; 32]).map_err(fail)?;
    let member = |at: u64| {
        let mut key = [0; 32];
        key[24..].copy_from_slice(&at.to_be_bytes());
        Member {
            kind: Kind::Account,
            key,
        }
    };
    let root = Op::Root {
        name: Name::Row {
            table: "spaces".to_owned(),
            row: "rekeyed".to_owned(),
            keyed: true,
        },
        member: member(0),
        public: None,
    };
    let added = (1..=names).map(|at| Op::Add {
        member: member(at),
        recipient: None,
        via: Vec::new(),
        public: None,
    });
    let removed = (1..=names)
        .filter(|_| left)
        .map(|at| Op::Remove { member: member(at) });
    let keyed = (0..names).map(|at| {
        let mut id = [0; 16];
        id[8..].copy_from_slice(&at.to_be_bytes());
        Op::Key {
            id,
            recipient: public.clone(),
            members: [0; 32],
            prev: None,
        }
    });
    let mut ring = super::Ring::default();
    let mut prev = [0; 32];
    for op in std::iter::once(root)
        .chain(added)
        .chain(removed)
        .chain(keyed)
    {
        let entry = Entry::signed(&device, prev, None, op).map_err(fail)?;
        prev = entry.digest().map_err(fail)?;
        ring.pushed(
            KeyringEntry {
                bytes: super::encoded(&entry, Entry::encode),
                recipients: Vec::new(),
            },
            false,
        )
        .map_err(fail)?;
    }
    Ok(ring)
}
