//! The `seal` row: the acts of sealing at `n` and `10n` through `crates/seal`, each counted by the
//! work its calls do (bytes written, X25519 scalar multiplications, Ed25519 signatures and
//! verifies, AEAD calls), and the `gate` lines `run.ts --race scale` reads. A team of `n` members
//! of two devices each, `n / 2.5` writers and `100n` notes of 300 bytes; Relay's two organisations
//! of `n / 2` shared devices and `n` exchanges an organisation.
//!
//! Each primitive's work is fixed by its construction, so a call adds it: an X-Wing HPKE wrap is
//! two X25519 scalar multiplications (the ephemeral key and the shared secret) beside one ML-KEM-768
//! encapsulation, and one AEAD, an unwrap one and one beside one decapsulation, a generation's
//! public one more beside one ML-KEM key derivation (docs/spec/sync/keys.yaml, Recipient), a log
//! verified one verify an entry, a sender record one sign or one verify.

use std::collections::BTreeMap;

use seal::layout::{Anchor, Entry, Kind, Link, Member, Name, Op, Public, Sender, Wrap};
use seal::{
    Bound, Code, Device, Entropy, HANDLE, Held, Holder, KEY_ID, Key, Log, Place, Recipient,
    SealError,
};
use value::{Digest, Value};

const BODY: usize = 300;

#[derive(Clone, Copy, Default)]
struct Count {
    bytes: u64,
    appends: u64,
    scalar: u64,
    sign: u64,
    verify: u64,
    aead: u64,
    /// The host `empty`s an act asks of a device's slots (docs/spec/sync/keys.yaml, Recovery,
    /// Leave).
    empties: u64,
}

impl Count {
    fn bytes(&mut self, bytes: usize) {
        self.bytes += u64::try_from(bytes).unwrap_or(u64::MAX);
    }

    fn text(&self) -> String {
        format!(
            "bytes {} appends {} scalar {} sign {} verify {} aead {} empties {}",
            self.bytes, self.appends, self.scalar, self.sign, self.verify, self.aead, self.empties
        )
    }

    fn verifies(&mut self, entries: usize) {
        self.verify += u64::try_from(entries).unwrap_or(u64::MAX);
    }
}

/// A verifier's holdings: the account logs it verified and each key's recipients, the wrap rows'
/// columns; every account log is held as the deployment answered it, so none is read short.
#[derive(Default)]
struct Holdings {
    accounts: BTreeMap<Digest, Log>,
    recipients: BTreeMap<[u8; KEY_ID], Vec<Recipient>>,
}

impl Held for Holdings {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.recipients.get(key).map(Vec::as_slice)
    }

    fn anchored(&self, tip: &Digest) -> Option<&Log> {
        self.accounts
            .values()
            .find(|log| log.digests().contains(tip))
    }

    fn holders(&self, device: &[u8; 32]) -> Vec<Digest> {
        self.accounts
            .values()
            .filter(|log| log.devices().any(|held| held == device))
            .map(|log| *log.root())
            .collect()
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

/// The signing side: the sealing stream every act draws from and what the acts counted.
struct Acts {
    entropy: Entropy,
    count: Count,
    /// Every public an entry published, by its name, which a wrap reaches it by
    /// (docs/spec/sync/seal.yaml, Published).
    published: BTreeMap<[u8; 32], Public>,
}

impl Acts {
    fn device(&mut self) -> Result<Device, SealError> {
        Device::new(&self.entropy.draw())
    }

    fn entry(&mut self, device: &Device, log: &mut Vec<Entry>, op: Op) -> Result<(), SealError> {
        self.signed(device, None, log, op)
    }

    /// An audience's entry, anchored to its signer's account log (docs/spec/sync/keys.yaml,
    /// Anchored).
    fn audience(
        &mut self,
        device: &Device,
        anchor: Anchor,
        log: &mut Vec<Entry>,
        op: Op,
    ) -> Result<(), SealError> {
        self.signed(device, Some(anchor), log, op)
    }

    fn signed(
        &mut self,
        device: &Device,
        anchor: Option<Anchor>,
        log: &mut Vec<Entry>,
        op: Op,
    ) -> Result<(), SealError> {
        let prev = match log.last() {
            Some(last) => last.digest()?,
            None => [0; 32],
        };
        let entry = Entry::signed(device, prev, anchor, op)?;
        self.count.sign += 1;
        self.count.bytes(entry.size());
        log.push(entry);
        Ok(())
    }

    /// The public `holder` publishes, known from here by its name.
    fn publish(&mut self, holder: &Holder) -> Public {
        self.published
            .insert(*holder.public(), holder.published().clone());
        holder.published().clone()
    }

    fn public(&self, name: &[u8; 32]) -> Result<Public, SealError> {
        self.published
            .get(name)
            .cloned()
            .ok_or_else(|| SealError::malformed("a recipient no entry published"))
    }

    fn wrap(&mut self, root: &Digest, recipient: &[u8; 32], key: &Key) -> Result<Wrap, SealError> {
        let public = self.public(recipient)?;
        let wrap = seal::wrap(&mut self.entropy, root, &public, key)?;
        self.count.scalar += 2;
        self.count.aead += 1;
        self.count.bytes(seal::WRAPPED);
        Ok(wrap)
    }

    /// A new generation: its key, its public half, and the link to the one it replaces.
    fn key(
        &mut self,
        root: &Digest,
        older: Option<&Key>,
        recipients: &[Recipient],
    ) -> Result<(Key, Op), SealError> {
        let key = Key::fresh(&mut self.entropy)?;
        let holder = key.holder()?;
        self.count.scalar += 1;
        let prev = match older {
            Some(older) => {
                self.count.aead += 1;
                Some(seal::link(&mut self.entropy, root, &key, older)?)
            }
            None => None,
        };
        let op = Op::Key {
            id: *key.id(),
            recipient: self.publish(&holder),
            members: seal::committed(recipients)?,
            prev,
        };
        Ok((key, op))
    }

    /// A fresh link code and its member, its `Linked` entry signed by `device` and sealed under
    /// `key`, the account's newest generation (docs/spec/sync/keys.yaml, Linked).
    fn code(
        &mut self,
        device: &Device,
        log: &mut Vec<Entry>,
        root: &Digest,
        key: &Key,
    ) -> Result<(Code, Device), SealError> {
        let code = Code::fresh(&mut self.entropy);
        let link = code.member(root, Kind::Link)?;
        let (nonce, sealed) = code.seal(&mut self.entropy, root, key, &link.key())?;
        self.count.aead += 1;
        let public = self.publish(link.holder());
        self.entry(
            device,
            log,
            Op::Linked {
                key: link.key(),
                nonce,
                sealed,
                public,
            },
        )?;
        Ok((code, link))
    }

    /// `device`'s `Labeled` entry of itself, sealed under `key` (docs/spec/sync/keys.yaml,
    /// Labeled).
    fn label(
        &mut self,
        device: &Device,
        log: &mut Vec<Entry>,
        root: &Digest,
        key: &Key,
    ) -> Result<(), SealError> {
        let (nonce, sealed) = seal::label(&mut self.entropy, root, key, &device.key(), LABEL)?;
        self.count.aead += 1;
        self.entry(device, log, Op::Labeled { nonce, sealed })
    }

    fn sender(
        &mut self,
        device: &Device,
        root: &Digest,
        generation: (&[u8; KEY_ID], &[u8; 32]),
    ) -> Result<(Key, Sender), SealError> {
        let key = Key::fresh(&mut self.entropy)?;
        let writer: [u8; 16] = self.entropy.bytes();
        let public = self.public(generation.1)?;
        let record = Sender::signed(
            device,
            &mut self.entropy,
            root,
            (generation.0, &public),
            &writer,
            &key,
        )?;
        self.count.sign += 1;
        self.count.scalar += 2;
        self.count.aead += 1;
        self.count.bytes(record.size());
        Ok((key, record))
    }
}

/// A host's label of a device, as long as the longest the four hosts give ("Chrome on macOS").
const LABEL: &str = "Chrome on macOS";

/// An account: its devices, its link and recovery members and their codes, its log, and its
/// newest key.
struct Account {
    devices: Vec<Device>,
    link: Device,
    code: Code,
    recovery: Device,
    recovering: Code,
    log: Vec<Entry>,
    key: Key,
    public: [u8; 32],
    /// The account key's wrap to each of its members, by member key.
    wraps: BTreeMap<[u8; 32], Wrap>,
}

impl Account {
    /// Its log's place as its devices sign an audience entry (docs/spec/sync/keys.yaml, Anchored).
    fn anchor(&self) -> Result<Anchor, SealError> {
        Ok(Anchor {
            length: u32::try_from(self.log.len())
                .map_err(|_| SealError::malformed("an account log's length"))?,
            tip: self
                .log
                .last()
                .ok_or_else(|| SealError::malformed("an account with no log"))?
                .digest()?,
        })
    }

    fn root(&self) -> Result<Digest, SealError> {
        self.log
            .first()
            .ok_or_else(|| SealError::malformed("an account with no log"))?
            .digest()
    }

    /// The members a `Key` commits to: its devices and its recovery member. Its link member joins
    /// after the `Key` it is sealed under, so no commitment covers it.
    fn members(&self) -> Vec<Recipient> {
        Self::recipients(&self.devices, &self.recovery)
    }

    fn recipients(devices: &[Device], recovery: &Device) -> Vec<Recipient> {
        let mut members: Vec<Recipient> = devices
            .iter()
            .map(|device| (Kind::Device, device))
            .chain([(Kind::Recovery, recovery)])
            .map(|(kind, device)| Recipient {
                member: Member {
                    kind,
                    key: device.key(),
                },
                recipient: *device.holder().public(),
            })
            .collect();
        members.sort_by_key(|each| each.member.key);
        members
    }

    /// Wraps the newest key to every member its `Key` committed to and to the link member.
    fn wrapped(&mut self, acts: &mut Acts) -> Result<(), SealError> {
        let root = self.root()?;
        self.wraps.clear();
        let link = *self.link.holder().public();
        for (key, recipient) in self
            .members()
            .into_iter()
            .map(|each| (each.member.key, each.recipient))
            .chain([(self.link.key(), link)])
        {
            let wrap = acts.wrap(&root, &recipient, &self.key)?;
            self.wraps.insert(key, wrap);
        }
        Ok(())
    }

    /// An account's first record, one append: its first device's root, its recovery member's
    /// `Add`, its first key, its link and the device's label, the key wrapped to the three
    /// members; every further device linked by the code.
    fn new(acts: &mut Acts, user: &str, devices: usize) -> Result<Self, SealError> {
        let first = acts.device()?;
        let mut log = Vec::new();
        let public1 = acts.publish(first.holder());
        acts.entry(
            &first,
            &mut log,
            Op::Root {
                name: Name::Account {
                    user: user.to_owned(),
                },
                member: Member {
                    kind: Kind::Device,
                    key: first.key(),
                },
                public: Some(public1),
            },
        )?;
        let root = log[0].digest()?;
        let recovering = Code::fresh(&mut acts.entropy);
        let recovery = recovering.member(&root, Kind::Recovery)?;
        let public2 = acts.publish(recovery.holder());
        acts.entry(
            &first,
            &mut log,
            Op::Add {
                member: Member {
                    kind: Kind::Recovery,
                    key: recovery.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(public2),
            },
        )?;
        let devices_held = vec![first];
        let (key, op) = acts.key(&root, None, &Self::recipients(&devices_held, &recovery))?;
        acts.entry(&devices_held[0], &mut log, op)?;
        let (code, link) = acts.code(&devices_held[0], &mut log, &root, &key)?;
        acts.label(&devices_held[0], &mut log, &root, &key)?;
        acts.count.appends += 1;
        let mut account = Self {
            public: *key.holder()?.public(),
            key,
            devices: devices_held,
            link,
            code,
            recovery,
            recovering,
            log,
            wraps: BTreeMap::new(),
        };
        account.wrapped(acts)?;
        for _ in 1..devices {
            account.linked(acts)?;
        }
        Ok(account)
    }

    /// A device linked by the code, one append: the link member signs its `Add`, and the new
    /// device removes the spent link, seals the next one under the newest key and labels itself;
    /// the key wrapped to it and to the next link.
    fn linked(&mut self, acts: &mut Acts) -> Result<(), SealError> {
        let root = self.root()?;
        let device = acts.device()?;
        let public3 = acts.publish(device.holder());
        acts.entry(
            &self.link,
            &mut self.log,
            Op::Add {
                member: Member {
                    kind: Kind::Device,
                    key: device.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(public3),
            },
        )?;
        acts.entry(
            &device,
            &mut self.log,
            Op::Remove {
                member: Member {
                    kind: Kind::Link,
                    key: self.link.key(),
                },
            },
        )?;
        let (code, next) = acts.code(&device, &mut self.log, &root, &self.key)?;
        acts.label(&device, &mut self.log, &root, &self.key)?;
        acts.count.appends += 1;
        for member in [&device, &next] {
            let wrap = acts.wrap(&root, member.holder().public(), &self.key)?;
            self.wraps.insert(member.key(), wrap);
        }
        self.wraps.remove(&self.link.key());
        self.link = next;
        self.code = code;
        self.devices.push(device);
        Ok(())
    }

    /// A new phone recovered by the code, one append: the recovery member resets the account to
    /// it and removes itself, and the phone adds the next recovery member, rotates the key,
    /// seals the next link and labels itself; the key wrapped to it and the two new members.
    fn recover(&mut self, acts: &mut Acts) -> Result<(), SealError> {
        let root = self.root()?;
        let phone = acts.device()?;
        let public4 = acts.publish(phone.holder());
        acts.entry(
            &self.recovery,
            &mut self.log,
            Op::Reset {
                keep: phone.key(),
                public: public4,
            },
        )?;
        acts.entry(
            &self.recovery,
            &mut self.log,
            Op::Remove {
                member: Member {
                    kind: Kind::Recovery,
                    key: self.recovery.key(),
                },
            },
        )?;
        let held = Log::verify(&self.log, &Holdings::default())?;
        acts.count.verifies(self.log.len());
        let (older, _) = held.unwrap(
            self.recovery.holder(),
            self.wraps
                .get(&self.recovery.key())
                .ok_or_else(|| SealError::malformed("the recovery member's wrap"))?,
        )?;
        acts.count.scalar += 2;
        acts.count.aead += 1;
        let recovering = Code::fresh(&mut acts.entropy);
        let recovery = recovering.member(&root, Kind::Recovery)?;
        let public5 = acts.publish(recovery.holder());
        acts.entry(
            &phone,
            &mut self.log,
            Op::Add {
                member: Member {
                    kind: Kind::Recovery,
                    key: recovery.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(public5),
            },
        )?;
        self.devices = vec![phone];
        self.recovery = recovery;
        self.recovering = recovering;
        let (key, op) = acts.key(&root, Some(&older), &self.members())?;
        acts.entry(&self.devices[0], &mut self.log, op)?;
        let (code, link) = acts.code(&self.devices[0], &mut self.log, &root, &key)?;
        acts.label(&self.devices[0], &mut self.log, &root, &key)?;
        acts.count.appends += 1;
        self.public = *key.holder()?.public();
        self.key = key;
        self.link = link;
        self.code = code;
        self.wrapped(acts)
    }

    /// Removes the account's last device and rotates its key, one append: the removal, the
    /// link it knew removed before the new key so no wrap of that key reaches it, then the next
    /// link sealed under the new key; answers the removed device (docs/spec/sync/keys.yaml,
    /// Linked).
    fn revoke(&mut self, acts: &mut Acts) -> Result<Device, SealError> {
        let root = self.root()?;
        let gone = self
            .devices
            .pop()
            .ok_or_else(|| SealError::malformed("an account with no device to remove"))?;
        for op in [
            Op::Remove {
                member: Member {
                    kind: Kind::Device,
                    key: gone.key(),
                },
            },
            Op::Remove {
                member: Member {
                    kind: Kind::Link,
                    key: self.link.key(),
                },
            },
        ] {
            acts.entry(&self.devices[0], &mut self.log, op)?;
        }
        let (key, op) = acts.key(&root, Some(&self.key), &self.members())?;
        acts.entry(&self.devices[0], &mut self.log, op)?;
        let (code, link) = acts.code(&self.devices[0], &mut self.log, &root, &key)?;
        acts.count.appends += 1;
        self.public = *key.holder()?.public();
        self.key = key;
        self.link = link;
        self.code = code;
        self.wrapped(acts)?;
        Ok(gone)
    }
}

/// An audience: its log, its newest key, and that key's wrap to each member account.
struct Audience {
    log: Vec<Entry>,
    key: Key,
    recipients: Vec<Recipient>,
    wraps: BTreeMap<Digest, Wrap>,
    /// Every wrap row any of its generations was given.
    retained: u64,
}

impl Audience {
    fn root(&self) -> Result<Digest, SealError> {
        self.log
            .first()
            .ok_or_else(|| SealError::malformed("an audience with no log"))?
            .digest()
    }

    fn recipients(members: &[&Account]) -> Result<Vec<Recipient>, SealError> {
        let mut recipients = Vec::new();
        for member in members {
            recipients.push(Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: member.root()?,
                },
                recipient: member.public,
            });
        }
        recipients.sort_by_key(|each| each.member.key);
        Ok(recipients)
    }

    /// Created by `members[0]`'s first device: the root, an `Add` a member, the first key wrapped
    /// to every member account.
    fn new(
        acts: &mut Acts,
        table: &str,
        row: &str,
        members: &[&Account],
    ) -> Result<Self, SealError> {
        let signer = &members[0].devices[0];
        let mut log = Vec::new();
        acts.audience(
            signer,
            members[0].anchor()?,
            &mut log,
            Op::Root {
                name: Name::Audience {
                    table: table.to_owned(),
                    row: row.to_owned(),
                },
                member: Member {
                    kind: Kind::Account,
                    key: members[0].root()?,
                },
                public: None,
            },
        )?;
        for member in &members[1..] {
            acts.audience(
                signer,
                members[0].anchor()?,
                &mut log,
                Op::Add {
                    member: Member {
                        kind: Kind::Account,
                        key: member.root()?,
                    },
                    recipient: None,
                    via: Vec::new(),
                    public: None,
                },
            )?;
        }
        let root = log[0].digest()?;
        let recipients = Self::recipients(members)?;
        let (key, op) = acts.key(&root, None, &recipients)?;
        acts.audience(signer, members[0].anchor()?, &mut log, op)?;
        let mut wraps = BTreeMap::new();
        for each in &recipients {
            wraps.insert(each.member.key, acts.wrap(&root, &each.recipient, &key)?);
        }
        Ok(Self {
            log,
            key,
            retained: u64::try_from(recipients.len()).unwrap_or(u64::MAX),
            recipients,
            wraps,
        })
    }

    /// A new key linking the old one, wrapped to every member account in `members`.
    fn rekey(
        &mut self,
        acts: &mut Acts,
        (signer, anchor): (&Device, Anchor),
        members: &[&Account],
    ) -> Result<(), SealError> {
        let root = self.root()?;
        let recipients = Self::recipients(members)?;
        let (key, op) = acts.key(&root, Some(&self.key), &recipients)?;
        acts.audience(signer, anchor, &mut self.log, op)?;
        acts.count.appends += 1;
        self.wraps.clear();
        for each in &recipients {
            self.wraps
                .insert(each.member.key, acts.wrap(&root, &each.recipient, &key)?);
        }
        self.key = key;
        self.retained += u64::try_from(recipients.len()).unwrap_or(u64::MAX);
        self.recipients = recipients;
        Ok(())
    }

    fn generation(&self) -> Result<([u8; KEY_ID], [u8; 32]), SealError> {
        Ok((*self.key.id(), *self.key.holder()?.public()))
    }
}

/// What one size's acts counted, by act.
struct Sized {
    acts: Vec<(&'static str, Count)>,
    /// Each refusal a rule makes, and whether it refused.
    refusals: Vec<(&'static str, bool)>,
    /// The wrap rows the deployment keeps for the team when every generation's are kept, as
    /// docs/spec/sync/keys.yaml, Generation needs them to admit the team's older entries.
    retained: u64,
}

/// A wrap row: its bytes, and the key id, member and recipient columns beside them.
const WRAP_ROW: u64 = (seal::WRAPPED + KEY_ID + 1 + 32 + 32) as u64;

/// A string value whose encoding in the codec is `bytes` long.
fn value(bytes: usize) -> Vec<u8> {
    let mut text = "n".repeat(bytes);
    while Value::String(text.clone()).encode().len() > bytes {
        text.pop();
    }
    Value::String(text).encode()
}

/// The team: `members` accounts of two devices, `writers` of them sealing `notes` notes, then a
/// fresh device of the last member reading them all, a member added, a device linked, a member
/// removed and a device removed.
#[expect(
    clippy::too_many_lines,
    reason = "one act after another, as the design counts them"
)]
fn team(seed: Digest, members: usize, writers: usize, notes: usize) -> Result<Sized, SealError> {
    let mut acts = Acts {
        entropy: Entropy::new(seed),
        count: Count::default(),
        published: BTreeMap::new(),
    };
    let mut out = Vec::new();
    let accounts = (0..members)
        .map(|index| Account::new(&mut acts, &format!("user{index:0>27}"), 2))
        .collect::<Result<Vec<_>, _>>()?;
    let everyone: Vec<&Account> = accounts.iter().collect();
    let team = Audience::new(
        &mut acts,
        "teams",
        "k57a2rxtq5ah8sx7cn1n6jd2hd7rprh0",
        &everyone,
    )?;
    let root = team.root()?;
    let generation = team.generation()?;
    let first = (generation, team.recipients.clone());
    let mut senders = Vec::new();
    for writer in &accounts[..writers] {
        senders.push(acts.sender(&writer.devices[0], &root, (&generation.0, &generation.1))?);
    }
    let body = value(BODY);
    let bound = Bound::new(&root, "notes", "body")?;
    acts.count = Count::default();
    let mut envelopes = Vec::with_capacity(notes);
    for note in 0..notes {
        let mut envelope = Vec::new();
        bound.seal(
            &mut acts.entropy,
            &Place::Value,
            0,
            &senders[note % writers].0,
            &body,
            &mut envelope,
        )?;
        acts.count.aead += 1;
        acts.count.bytes(envelope.len());
        envelopes.push(envelope);
    }
    let mut per = acts.count;
    let rows = u64::try_from(notes).unwrap_or(1);
    per.bytes /= rows;
    per.aead /= rows;
    out.push(("seal a value", per));

    let reader = &accounts[members - 1];
    let reader_root = reader.root()?;
    let device = &reader.devices[1];
    let mut read = Count::default();
    let mut held = Holdings::default();
    for account in &accounts {
        let log = Log::verify(&account.log, &held)?;
        read.verifies(account.log.len());
        held.accounts.insert(*log.root(), log);
    }
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    let team_log = Log::verify(&team.log, &held)?;
    read.verifies(team.log.len());
    let own = held
        .accounts
        .get(&reader.root()?)
        .ok_or_else(|| SealError::malformed("the reader's own log"))?;
    let (account_key, account_holder) = own.unwrap(
        device.holder(),
        reader
            .wraps
            .get(&device.key())
            .ok_or_else(|| SealError::malformed("the reader's wrap"))?,
    )?;
    read.scalar += 2;
    read.aead += 1;
    drop(account_key);
    let (team_key, team_holder) = team_log.unwrap(
        &account_holder,
        team.wraps
            .get(&reader.root()?)
            .ok_or_else(|| SealError::malformed("the reader's team wrap"))?,
    )?;
    read.scalar += 2;
    read.aead += 1;
    let mut opened = BTreeMap::new();
    for (key, record) in &senders {
        let sender = team_log.sender(&held, (&team_key, &team_holder), key.id(), record)?;
        read.verify += 1;
        read.scalar += 1;
        read.aead += 1;
        opened.insert(handle(&sender), sender);
    }
    let mut plain = Vec::with_capacity(BODY + seal::OVERHEAD);
    for envelope in &envelopes {
        let (generation, under) = seal::sealed_under(envelope)?;
        if team_log.generation(generation).map(|(id, _)| id) != Some(team_key.id()) {
            return Err(SealError::unadmitted("a value under no held generation"));
        }
        let sender = opened
            .get(&under)
            .ok_or_else(|| SealError::unadmitted("a value under no admitted sender"))?;
        plain.clear();
        let opened = bound.open(&Place::Value, sender, envelope, &mut plain)?;
        read.aead += 1;
        if opened.get(..body.len()) != Some(&body[..]) {
            return Err(SealError::forged("a note"));
        }
    }
    out.push(("fresh device reads every note", read));

    let mut kept = team_log;
    let creator = &accounts[0].devices[0];
    acts.count = Count::default();
    let mut apart = Acts {
        entropy: Entropy::new(acts.entropy.draw()),
        count: Count::default(),
        published: BTreeMap::new(),
    };
    let joiner = Account::new(&mut apart, &format!("user{:0>27}", "joiner"), 1)?;
    acts.published.append(&mut apart.published);
    let mut log = team.log.clone();
    acts.audience(
        creator,
        accounts[0].anchor()?,
        &mut log,
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: joiner.root()?,
            },
            recipient: Some(joiner.public),
            via: Vec::new(),
            public: None,
        },
    )?;
    acts.wrap(&root, &joiner.public, &team.key)?;
    acts.count.appends += 1;
    out.push(("add a member", acts.count));
    let verified = Log::verify(&joiner.log, &Holdings::default())?;
    held.accounts.insert(*verified.root(), verified);
    kept.extend(&log, &held)?;
    let early = acts.sender(&joiner.devices[0], &root, (&generation.0, &generation.1))?;
    let mut bare = team.log.clone();
    acts.audience(
        creator,
        accounts[0].anchor()?,
        &mut bare,
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: joiner.root()?,
            },
            recipient: None,
            via: Vec::new(),
            public: None,
        },
    )?;
    let bare = Log::verify(&bare, &held);

    acts.count = Count::default();
    let mut linking = Account::new(&mut acts, &format!("user{:0>27}", "linking"), 1)?;
    out.push(("first device", acts.count));
    acts.count = Count::default();
    linking.linked(&mut acts)?;
    out.push(("link a device", acts.count));
    Log::verify(&linking.log, &Holdings::default())?;
    let mut refusals = Vec::new();
    let mut account = Log::verify(&linking.log, &Holdings::default())?;
    let mut stripped = linking.log.clone();
    acts.entry(
        &linking.devices[0],
        &mut stripped,
        Op::Remove {
            member: Member {
                kind: Kind::Link,
                key: linking.recovery.key(),
            },
        },
    )?;
    let stripping = account.extend(&stripped, &Holdings::default());
    let mut reset = linking.log.clone();
    let keep = acts.device()?;
    let public6 = acts.publish(keep.holder());
    acts.entry(
        &linking.recovery,
        &mut reset,
        Op::Reset {
            keep: keep.key(),
            public: public6,
        },
    )?;
    refusals.push((
        "a device's removal of the recovery member refused, the recovery member kept",
        stripping.is_err() && account.extend(&reset, &Holdings::default()).is_ok(),
    ));
    let mut reused = linking.log.clone();
    for _ in 0..2 {
        let device = acts.device()?;
        let public7 = acts.publish(device.holder());
        acts.entry(
            &linking.link,
            &mut reused,
            Op::Add {
                member: Member {
                    kind: Kind::Device,
                    key: device.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(public7),
            },
        )?;
    }
    refusals.push((
        "an audience's add after its key naming no recipient",
        matches!(bare, Err(SealError::Malformed(_))),
    ));
    refusals.push((
        "a link member's second add",
        matches!(
            Log::verify(&reused, &Holdings::default()),
            Err(SealError::Unadmitted(_))
        ),
    ));

    let mut team = team;
    team.log = log;
    team.retained += 1;
    acts.count = Count::default();
    let remove = Member {
        kind: Kind::Account,
        key: joiner.root()?,
    };
    acts.audience(
        creator,
        accounts[0].anchor()?,
        &mut team.log,
        Op::Remove { member: remove },
    )?;
    team.rekey(&mut acts, (creator, accounts[0].anchor()?), &everyone)?;
    out.push(("remove a member", acts.count));
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    kept.extend(&team.log, &held)?;

    let mut accounts = accounts;
    acts.count = Count::default();
    let gone = accounts[0].revoke(&mut acts)?;
    let everyone: Vec<&Account> = accounts.iter().collect();
    let signer = &accounts[0].devices[0];
    team.rekey(&mut acts, (signer, accounts[0].anchor()?), &everyone)?;
    out.push(("remove a device", acts.count));
    let creator = held
        .accounts
        .get_mut(&accounts[0].root()?)
        .ok_or_else(|| SealError::malformed("the creator's log"))?;
    creator.extend(&accounts[0].log, &Holdings::default())?;
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    kept.extend(&team.log, &held)?;

    let retained = team.retained;
    refusals.push((
        "a removed member's earlier sender record still opening",
        kept.sender(&held, (&team_key, &team_holder), early.0.id(), &early.1)
            .is_ok(),
    ));
    let (team_key, team_holder) = kept.unwrap(
        &account_holder,
        team.wraps
            .get(&reader_root)
            .ok_or_else(|| SealError::malformed("the reader's team wrap"))?,
    )?;
    let generation = team.generation()?;
    for (name, device, admitted) in [
        (
            "a sender record of a device still its account's",
            &accounts[0].devices[0],
            true,
        ),
        (
            "a sender record of a device its account removed",
            &gone,
            false,
        ),
        (
            "a removed member's later sender record",
            &joiner.devices[0],
            false,
        ),
    ] {
        let (key, record) = acts.sender(device, &root, (&generation.0, &generation.1))?;
        let verdict = kept.sender(&held, (&team_key, &team_holder), key.id(), &record);
        refusals.push((
            name,
            if admitted {
                verdict.is_ok()
            } else {
                matches!(verdict, Err(SealError::Forged(_)))
            },
        ));
    }
    let mut tampered = envelopes[0].clone();
    if let Some(byte) = tampered.last_mut() {
        *byte ^= 1;
    }
    let sender = &senders[0].0;
    for (name, field, envelope) in [
        ("a value tampered with", "body", &tampered),
        ("a value moved to another field", "title", &envelopes[0]),
    ] {
        plain.clear();
        let verdict =
            Bound::new(&root, "notes", field)?.open(&Place::Value, sender, envelope, &mut plain);
        refusals.push((name, matches!(verdict, Err(SealError::Forged(_)))));
    }
    let signer = &accounts[0].devices[0];
    team.rekey(&mut acts, (signer, accounts[0].anchor()?), &everyone)?;
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    kept.extend(&team.log, &held)?;
    let (newest_key, newest_holder) = kept.unwrap(
        &account_holder,
        team.wraps
            .get(&reader_root)
            .ok_or_else(|| SealError::malformed("the reader's team wrap"))?,
    )?;
    let newest = team.generation()?;
    let kept_length = usize::try_from(kept.length()).unwrap_or(usize::MAX);
    refusals.push((
        "an answer short of the kept tip",
        matches!(
            kept.extend(&team.log[..kept_length - 1], &held),
            Err(SealError::Split)
        ),
    ));
    let mut forked = team.log[..kept_length - 1].to_vec();
    acts.audience(
        &accounts[0].devices[0],
        accounts[0].anchor()?,
        &mut forked,
        Op::Named {
            row: "k57a2rxtq5ah8sx7cn1n6jd2hd7rprh2".to_owned(),
        },
    )?;
    refusals.push((
        "an answer forking the kept tip",
        matches!(kept.extend(&forked, &held), Err(SealError::Split)),
    ));
    refusals.push((
        "a name past Convex's longest id",
        matches!(
            Entry::signed(
                &accounts[0].devices[0],
                [0; 32],
                Some(accounts[0].anchor()?),
                Op::Named {
                    row: "k".repeat(38)
                }
            ),
            Err(SealError::Limit(_))
        ),
    ));
    refusals.push((
        "a table past Convex's longest identifier",
        matches!(
            Bound::new(&root, &"t".repeat(65), "body"),
            Err(SealError::Limit(_))
        ),
    ));
    let mut envelope = Vec::new();
    let large = vec![0; value::Limits::DOCUMENT_BYTES - 8];
    refusals.push((
        "a value whose envelope passes a document's bound",
        matches!(
            bound.seal(
                &mut acts.entropy,
                &Place::Value,
                0,
                &senders[0].0,
                &large,
                &mut envelope
            ),
            Err(SealError::Limit(_))
        ) && envelope.is_empty(),
    ));

    let (reused_key, reused) = first;
    let mut again = team.log.clone();
    acts.audience(
        &accounts[0].devices[0],
        accounts[0].anchor()?,
        &mut again,
        Op::Key {
            id: reused_key.0,
            recipient: acts.public(&reused_key.1)?,
            members: seal::committed(&reused)?,
            prev: Some(Link {
                nonce: [0; 12],
                sealed: [0; 48],
            }),
        },
    )?;
    refusals.push((
        "a key naming an earlier generation's id",
        matches!(Log::verify(&again, &held), Err(SealError::Unadmitted(_))),
    ));

    let forger = acts.device()?;
    let row = "k57a2rxtq5ah8sx7cn1n6jd2hd7rprh3";
    let named = Name::Audience {
        table: "teams".to_owned(),
        row: row.to_owned(),
    };
    let mut puppet = Vec::new();
    acts.audience(
        &forger,
        Anchor {
            length: 1,
            tip: [0; 32],
        },
        &mut puppet,
        Op::Root {
            name: named.clone(),
            member: Member {
                kind: Kind::Account,
                key: reader_root,
            },
            public: None,
        },
    )?;
    let forged_root = puppet[0].digest()?;
    let mut forged_log = Log::verify(&puppet, &held)?;
    refusals.push((
        "a keyring with no key, signed by a non-member, sealed to",
        forged_log.rooted(&named, &reader_root).is_err(),
    ));
    let wrapped = vec![Recipient {
        member: Member {
            kind: Kind::Account,
            key: reader_root,
        },
        recipient: accounts[members - 1].public,
    }];
    let (forged_key, op) = acts.key(&forged_root, None, &wrapped)?;
    held.recipients.insert(*forged_key.id(), wrapped);
    acts.audience(
        &forger,
        Anchor {
            length: 1,
            tip: [0; 32],
        },
        &mut puppet,
        op,
    )?;
    let forging = forged_log.extend(&puppet, &held);
    refusals.push((
        "a non-member's first key refused, its keyring left with no key",
        forging.is_err() && forged_log.key().is_none(),
    ));

    accounts[1].linked(&mut acts)?;
    let linked = held
        .accounts
        .get_mut(&accounts[1].root()?)
        .ok_or_else(|| SealError::malformed("a writer's log"))?;
    linked.extend(&accounts[1].log, &Holdings::default())?;
    let device = accounts[1]
        .devices
        .last()
        .ok_or_else(|| SealError::malformed("a linked device"))?;
    let (key, record) = acts.sender(device, &root, (&newest.0, &newest.1))?;
    refusals.push((
        "a sender record of a device linked after the audience's key",
        kept.sender(&held, (&newest_key, &newest_holder), key.id(), &record)
            .is_ok(),
    ));
    let everyone: Vec<&Account> = accounts.iter().collect();
    team.rekey(&mut acts, (device, accounts[1].anchor()?), &everyone)?;
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    refusals.push((
        "an entry of a device linked after the audience's key, kept and afresh",
        kept.extend(&team.log, &held).is_ok() && Log::verify(&team.log, &held).is_ok(),
    ));

    acts.count = Count::default();
    accounts[2].recover(&mut acts)?;
    let everyone: Vec<&Account> = accounts.iter().collect();
    team.rekey(
        &mut acts,
        (&accounts[2].devices[0], accounts[2].anchor()?),
        &everyone,
    )?;
    out.push(("recover on a new phone", acts.count));
    held.accounts
        .get_mut(&accounts[2].root()?)
        .ok_or_else(|| SealError::malformed("a recovered account's log"))?
        .extend(&accounts[2].log, &Holdings::default())?;
    held.recipients
        .insert(*team.key.id(), team.recipients.clone());
    refusals.push((
        "a team re-keyed by a recovered phone, kept",
        kept.extend(&team.log, &held).is_ok(),
    ));
    acts.count = Count::default();
    let shown = &accounts[2].recovering;
    let confirmed = shown.bytes() == Code::new(*shown.bytes()).bytes();
    acts.count.empties += 1;
    out.push(("confirm recovery", acts.count));
    refusals.push((
        "a recovery code confirmed only as shown",
        confirmed && shown.bytes() != Code::fresh(&mut acts.entropy).bytes(),
    ));
    acts.count = Count::default();
    let leaving = &mut accounts[3];
    let current = leaving
        .devices
        .pop()
        .ok_or_else(|| SealError::malformed("an account with no device"))?;
    acts.entry(
        &current,
        &mut leaving.log,
        Op::Remove {
            member: Member {
                kind: Kind::Device,
                key: current.key(),
            },
        },
    )?;
    acts.count.appends += 1;
    acts.count.empties += 2;
    out.push(("remove the current device", acts.count));
    Log::verify(&leaving.log, &Holdings::default())?;
    refusals.extend(codes(&mut acts)?);
    Ok(Sized {
        acts: out,
        refusals,
        retained,
    })
}

/// What an account's codes and labels refuse (docs/spec/sync/keys.yaml, Codes, Linked, Labeled):
/// each a log or an opening a rule must refuse, beside the controls it must admit.
#[expect(
    clippy::too_many_lines,
    reason = "one refusal after another, as the gates read them"
)]
fn codes(acts: &mut Acts) -> Result<Vec<(&'static str, bool)>, SealError> {
    let mut refusals = Vec::new();
    let mut account = Account::new(acts, &format!("user{:0>27}", "coded"), 1)?;
    let root = account.root()?;
    let spent = Code::new(*account.code.bytes());
    account.linked(acts)?;
    let log = Log::verify(&account.log, &Holdings::default())?;
    let first = &account.devices[0];
    let second = &account.devices[1];
    let unadmitted = |entries: &[Entry]| {
        matches!(
            Log::verify(entries, &Holdings::default()),
            Err(SealError::Unadmitted(_))
        )
    };

    let mut thief = account.log.clone();
    let stolen = acts.device()?;
    let public8 = acts.publish(stolen.holder());
    acts.entry(
        second,
        &mut thief,
        Op::Add {
            member: Member {
                kind: Kind::Recovery,
                key: stolen.key(),
            },
            recipient: None,
            via: Vec::new(),
            public: Some(public8),
        },
    )?;
    refusals.push(("a thief's second recovery member", unadmitted(&thief)));

    let mut used = account.log.clone();
    let joining = acts.device()?;
    let public9 = acts.publish(joining.holder());
    acts.entry(
        &spent.member(&root, Kind::Link)?,
        &mut used,
        Op::Add {
            member: Member {
                kind: Kind::Device,
                key: joining.key(),
            },
            recipient: None,
            via: Vec::new(),
            public: Some(public9),
        },
    )?;
    refusals.push(("a used link code's add of a device", unadmitted(&used)));

    let mut added = account.log.clone();
    let extra = acts.device()?;
    let public10 = acts.publish(extra.holder());
    let extra = extra.key();
    acts.entry(
        first,
        &mut added,
        Op::Add {
            member: Member {
                kind: Kind::Link,
                key: extra,
            },
            recipient: None,
            via: Vec::new(),
            public: Some(public10),
        },
    )?;
    refusals.push(("a link member added but by `Linked`", unadmitted(&added)));

    let mut second_link = account.log.clone();
    acts.code(first, &mut second_link, &root, &account.key)?;
    refusals.push(("a second link while one is held", unadmitted(&second_link)));

    let mut early = account.log[..2].to_vec();
    acts.code(first, &mut early, &root, &account.key)?;
    refusals.push(("a link before the account's first key", unadmitted(&early)));

    let mut relabeled = account.log.clone();
    acts.label(first, &mut relabeled, &root, &account.key)?;
    refusals.push(("a device's second label", unadmitted(&relabeled)));

    let label = log
        .label(&first.key())
        .ok_or_else(|| SealError::malformed("the first device's label"))?;
    refusals.push((
        "a device's label opened as its own, and as another device's refused",
        seal::unlabel(
            &root,
            &account.key,
            &first.key(),
            &label.nonce,
            &label.sealed,
        )
        .is_ok_and(|text| text == LABEL)
            && matches!(
                seal::unlabel(
                    &root,
                    &account.key,
                    &second.key(),
                    &label.nonce,
                    &label.sealed
                ),
                Err(SealError::Forged(_))
            ),
    ));

    let coded = log
        .coded()
        .ok_or_else(|| SealError::malformed("the account's link"))?;
    let shown = Code::open(&root, &account.key, &coded.key, &coded.nonce, &coded.sealed)?;
    refusals.push((
        "the account's link shown from its log, deriving its member",
        shown.bytes() == account.code.bytes() && coded.key == account.link.key(),
    ));
    let other = acts.device()?.key();
    let (nonce, sealed) = account
        .code
        .seal(&mut acts.entropy, &root, &account.key, &other)?;
    refusals.push((
        "a sealed code deriving another link member",
        matches!(
            Code::open(&root, &account.key, &other, &nonce, &sealed),
            Err(SealError::Forged(_))
        ),
    ));
    refusals.push((
        "a code deriving no member of another account",
        account.code.member(&acts.entropy.draw(), Kind::Link)?.key() != account.link.key(),
    ));

    let mut reset = account.log.clone();
    let kept = acts.device()?;
    let public10 = acts.publish(kept.holder());
    acts.entry(
        &account.recovery,
        &mut reset,
        Op::Reset {
            keep: kept.key(),
            public: public10,
        },
    )?;
    let mut labeled = reset.clone();
    acts.label(&kept, &mut labeled, &root, &account.key)?;
    refusals.push(("a label between a reset and its key", unadmitted(&labeled)));
    let mut held = Log::verify(&reset, &Holdings::default())?;
    let mut miskeyed = reset.clone();
    let (_, op) = acts.key(&root, Some(&account.key), &[])?;
    acts.entry(&kept, &mut miskeyed, op)?;
    let refused = held.extend(&miskeyed, &Holdings::default()).is_err();
    let mut relinked = reset;
    acts.code(&kept, &mut relinked, &root, &account.key)?;
    refusals.push((
        "a link after a reset whose key the log refused",
        refused && held.extend(&relinked, &Holdings::default()).is_err(),
    ));
    Ok(refusals)
}

/// Relay: two organisations of `devices` shared devices, `exchanges` exchanges between them, and
/// one of organisation A's devices revoked, which rotates A and re-keys every exchange of A.
fn relay(seed: Digest, devices: usize, exchanges: usize) -> Result<Sized, SealError> {
    let mut acts = Acts {
        entropy: Entropy::new(seed),
        count: Count::default(),
        published: BTreeMap::new(),
    };
    let mut a = Account::new(&mut acts, &format!("org{:0>28}", "a"), devices)?;
    let b = Account::new(&mut acts, &format!("org{:0>28}", "b"), devices)?;
    let mut held = Holdings::default();
    let mut all = Vec::with_capacity(exchanges);
    for index in 0..exchanges {
        let exchange = Audience::new(&mut acts, "exchanges", &format!("k{index:0>31}"), &[&a, &b])?;
        held.recipients
            .insert(*exchange.key.id(), exchange.recipients.clone());
        all.push(exchange);
    }
    for account in [&a, &b] {
        let log = Log::verify(&account.log, &Holdings::default())?;
        held.accounts.insert(*log.root(), log);
    }
    let mut kept = all
        .iter()
        .map(|exchange| Log::verify(&exchange.log, &held))
        .collect::<Result<Vec<_>, _>>()?;
    acts.count = Count::default();
    a.revoke(&mut acts)?;
    let signer = &a.devices[0];
    for exchange in &mut all {
        exchange.rekey(&mut acts, (signer, a.anchor()?), &[&a, &b])?;
    }
    let revoke = acts.count;
    let root = a.root()?;
    held.accounts
        .get_mut(&root)
        .ok_or_else(|| SealError::malformed("organisation A's log"))?
        .extend(&a.log, &Holdings::default())?;
    for (exchange, log) in all.iter().zip(&mut kept) {
        held.recipients
            .insert(*exchange.key.id(), exchange.recipients.clone());
        log.extend(&exchange.log, &held)?;
    }
    Ok(Sized {
        acts: vec![("revoke a shared device", revoke)],
        refusals: Vec::new(),
        retained: 0,
    })
}

/// The handle a value's envelope names `sender` by.
fn handle(sender: &Key) -> [u8; HANDLE] {
    let mut handle = [0; HANDLE];
    handle.copy_from_slice(&sender.id()[..HANDLE]);
    handle
}

/// Version 1's envelope before AES-256-GCM-SIV: a 16-byte key id, a 24-byte nonce, the version
/// byte and the tag over the same padded plaintext.
const XCHACHA_OVERHEAD: u64 = 1 + 16 + 24 + 16;

/// The envelope's own gates: a sealed string, number and object and a log row, each opened and
/// each refused under every single-byte flip; the bytes each value takes over its codec value; and
/// a restored device's two rows at one dot.
struct Envelopes {
    /// Each value: its name, its codec bytes, its envelope's bytes and its padded length.
    sizes: Vec<(&'static str, u64, u64, u64)>,
    /// Each envelope: its name, its bytes, the flips that opened and whether it opened untouched.
    flips: Vec<(&'static str, u64, u64, bool)>,
    refusals: Vec<(&'static str, bool)>,
}

#[expect(
    clippy::too_many_lines,
    reason = "one envelope after another, as the gates read them"
)]
fn envelopes(seed: Digest) -> Result<Envelopes, SealError> {
    let mut entropy = Entropy::new(seed);
    let key = Key::fresh(&mut entropy)?;
    let other = Key::fresh(&mut entropy)?;
    let bound = Bound::new(&[7; 32], "notes", "body")?;
    let mut object = value::Object::with_capacity(3);
    object.insert("title", Value::String("Groceries".to_owned()));
    object.insert("done", Value::Boolean(false));
    object.insert("count", Value::Float64(12.0));
    let writer = [3; 16];
    let frontier = [9; 40];
    let row = "k57a2rxtq5ah8sx7cn1n6jd2hd7rprh0";
    let dot = |counter, frontier| Place::Row {
        row,
        writer: &writer,
        counter,
        frontier,
    };
    let mut sizes = Vec::new();
    let mut flips = Vec::new();
    let mut plain = Vec::new();
    let ops = Value::String("a typed character".to_owned()).encode();
    for (name, value, place) in [
        (
            "a string",
            Value::String("hello world".to_owned()).encode(),
            Place::Value,
        ),
        ("a number", Value::Float64(1.5).encode(), Place::Value),
        ("an object", Value::Object(object).encode(), Place::Value),
        ("a log row", ops, dot(7, &frontier)),
    ] {
        let mut envelope = Vec::new();
        bound.seal(&mut entropy, &place, 0, &key, &value, &mut envelope)?;
        plain.clear();
        let whole = bound
            .open(&place, &key, &envelope, &mut plain)
            .is_ok_and(|opened| opened.get(..value.len()) == Some(&value[..]));
        let mut opened = 0;
        for at in 0..envelope.len() {
            let mut flipped = envelope.clone();
            flipped[at] ^= 1;
            plain.clear();
            if bound.open(&place, &key, &flipped, &mut plain).is_ok() {
                opened += 1;
            }
        }
        let bytes = u64::try_from(envelope.len()).unwrap_or(u64::MAX);
        flips.push((name, bytes, opened, whole));
        if matches!(place, Place::Value) {
            let codec = u64::try_from(value.len()).unwrap_or(u64::MAX);
            let padded = bytes - u64::try_from(seal::OVERHEAD).unwrap_or(0);
            sizes.push((name, codec, bytes, padded));
        }
    }

    let first = Value::String("typed: a".to_owned()).encode();
    let second = Value::String("typed: b".to_owned()).encode();
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut again = Vec::new();
    bound.seal(
        &mut entropy,
        &dot(8, &frontier),
        0,
        &key,
        &first,
        &mut before,
    )?;
    bound.seal(
        &mut entropy,
        &dot(8, &frontier),
        0,
        &key,
        &second,
        &mut after,
    )?;
    bound.seal(
        &mut entropy,
        &dot(8, &frontier),
        0,
        &key,
        &first,
        &mut again,
    )?;
    let mut opens = |envelope: &[u8], expected: &[u8]| {
        plain.clear();
        bound
            .open(&dot(8, &frontier), &key, envelope, &mut plain)
            .is_ok_and(|opened| opened.get(..expected.len()) == Some(expected))
    };
    let both = opens(&before, &first) && opens(&after, &second);
    let header = 2;
    let body = |envelope: &[u8]| {
        envelope
            .get(header..envelope.len() - seal::TAG)
            .unwrap_or(&[])
            .to_vec()
    };
    let streams = body(&before)
        .iter()
        .zip(body(&after))
        .map(|(a, b)| a ^ b)
        .ne(first.iter().zip(&second).map(|(a, b)| a ^ b));
    let mut refusals = vec![
        ("a restored row and the row it repeats both opening", both),
        (
            "a restored row's keystream independent of the row it repeats",
            before != after && streams,
        ),
        (
            "a row resent at its dot leaking only that it is the same",
            before == again,
        ),
    ];
    for (name, place) in [
        ("a row replayed at another counter", dot(9, &frontier)),
        ("a row replayed at another frontier", dot(8, &[8; 40])),
        ("a row moved into a value's place", Place::Value),
    ] {
        plain.clear();
        let verdict = bound.open(&place, &key, &before, &mut plain);
        refusals.push((name, verdict.is_err() && plain.is_empty()));
    }
    let mut value = Vec::new();
    bound.seal(&mut entropy, &Place::Value, 0, &key, &first, &mut value)?;
    plain.clear();
    refusals.push((
        "a value under another sender key",
        bound
            .open(&Place::Value, &other, &value, &mut plain)
            .is_err(),
    ));
    let mut repeat = Vec::new();
    bound.seal(&mut entropy, &Place::Value, 0, &key, &first, &mut repeat)?;
    refusals.push((
        "a value sealed twice under fresh nonces sealing apart",
        value != repeat,
    ));
    let mut later = Vec::new();
    bound.seal(&mut entropy, &Place::Value, 200, &key, &first, &mut later)?;
    refusals.push((
        "a value's generation named in its envelope",
        seal::sealed_under(&later).ok() == Some((200, handle(&key)))
            && seal::generation(&before) == Some(0),
    ));
    // docs/spec/fields/sealed.yaml, Suited: the retired suite and one a later version declares
    // are each refused as a suite this version does not read, never as malformed or forged.
    let mut out = Vec::new();
    let unsuited = [1u8, 3].iter().all(|suite| {
        let mut other = later.clone();
        other[0] = *suite;
        matches!(seal::sealed_under(&other), Err(SealError::Unsuited(read)) if read == u32::from(*suite))
            && matches!(
                bound.open(&Place::Value, &key, &other, &mut out),
                Err(SealError::Unsuited(_))
            )
    });
    refusals.push((
        "an envelope of a suite this version does not read",
        unsuited,
    ));
    Ok(Envelopes {
        sizes,
        flips,
        refusals,
    })
}

/// The envelope's gate lines, and whether every one holds.
fn envelope_lines(envelopes: &Envelopes, lines: &mut Vec<String>) -> bool {
    let mut pass = true;
    for (name, codec, sealed, padded) in &envelopes.sizes {
        let overhead = sealed - codec;
        let held = sealed - padded == seal::OVERHEAD as u64;
        pass &= held;
        lines.push(super::gate(
            format!("seal: envelope overhead, {name}"),
            "bytes",
            "bytes",
            (10, 100),
            (*sealed, *sealed),
            "= padded + 38",
            held,
        ));
        lines.push(format!(
            "seal: envelope overhead, {name}: codec {codec} B, padded {padded} B, sealed {sealed} B ({overhead} B over the codec); version 1 {} B",
            padded + XCHACHA_OVERHEAD
        ));
    }
    for (name, bytes, opened, whole) in &envelopes.flips {
        let held = *whole && *opened == 0;
        pass &= held;
        lines.push(super::gate(
            format!("seal: envelope round trip and tamper, {name}"),
            "opened",
            "flips",
            (10, 100),
            (*opened, *opened),
            "= 0",
            held,
        ));
        lines.push(format!(
            "seal: envelope round trip and tamper, {name}: {bytes} B, opened untouched {whole}, {bytes} single-byte flips, {opened} opened"
        ));
    }
    for (name, refused) in &envelopes.refusals {
        pass &= refused;
        lines.push(super::gate(
            format!("seal: envelope: {name}"),
            "refused",
            "check",
            (10, 100),
            (u64::from(*refused), u64::from(*refused)),
            "= 1",
            *refused,
        ));
    }
    pass
}

/// The acts the design holds fixed at any team size.
const FLAT: [&str; 6] = [
    "seal a value",
    "add a member",
    "link a device",
    "first device",
    "confirm recovery",
    "remove the current device",
];

/// Every act's counters at `n` and `10n` as gate lines, then each act's absolute counts: an act the
/// design holds fixed (sealing, linking, adding) is held flat, the rest linear.
/// What a verifier holds of one audience of `members` accounts re-keyed until it has `generations`
/// generations, no member's recipient changed, so each later `Key` files none
/// (docs/spec/sync/keys.yaml, Staged): the bytes `Log::verify` leaves live and what it allocated.
fn resident(seed: Digest, members: usize, generations: usize) -> Result<heap::Usage, SealError> {
    let mut acts = Acts {
        entropy: Entropy::new(seed),
        count: Count::default(),
        published: BTreeMap::new(),
    };
    let accounts = (0..members)
        .map(|index| Account::new(&mut acts, &format!("user{index:0>27}"), 1))
        .collect::<Result<Vec<_>, _>>()?;
    let everyone: Vec<&Account> = accounts.iter().collect();
    let mut audience = Audience::new(
        &mut acts,
        "teams",
        "k57a2rxtq5ah8sx7cn1n6jd2hd7rprh0",
        &everyone,
    )?;
    let mut held = Holdings::default();
    held.recipients
        .insert(*audience.key.id(), audience.recipients.clone());
    let root = audience.root()?;
    let signer = &accounts[0].devices[0];
    for _ in 1..generations {
        let (key, op) = acts.key(&root, Some(&audience.key), &audience.recipients)?;
        held.recipients.insert(*key.id(), Vec::new());
        acts.audience(signer, accounts[0].anchor()?, &mut audience.log, op)?;
        audience.key = key;
    }
    for account in &accounts {
        let log = Log::verify(&account.log, &held)?;
        held.accounts.insert(*log.root(), log);
    }
    let (usage, log) = bench_trace::HEAP.measure(|| Log::verify(&audience.log, &held));
    log?;
    Ok(usage)
}

/// The verifier's resident audience at one generation and at ten, at `n` and `10n` members: ten
/// generations hold N + the changes, here none, so no more than 1.6x what one does
/// (docs/spec/sync/keys.yaml, Generation).
fn resident_lines(lines: &mut Vec<String>) -> Result<bool, SealError> {
    let mut pass = true;
    for (members, seed) in [(10, [6; 32]), (100, [7; 32])] {
        let one = resident(seed, members, 1)?;
        let ten = resident(seed, members, 10)?;
        let live = |usage: &heap::Usage| u64::try_from(usage.live).unwrap_or_default();
        let held = live(&ten) * 10 <= live(&one) * 16;
        pass &= held;
        lines.push(super::gate(
            format!("seal: a verifier's audience of {members} members"),
            "resident",
            "bytes",
            (1, 10),
            (live(&one), live(&ten)),
            "<= 1.6x one generation's",
            held,
        ));
        for (generations, usage) in [(1, one), (10, ten)] {
            lines.push(format!(
                "seal: a verifier's audience of {members} members, {generations} generations: live {} bytes ({} a member), allocated {} bytes in {} blocks, peak {}",
                usage.live,
                usage.live / i64::try_from(members).unwrap_or(1),
                usage.allocated,
                usage.blocks,
                usage.peak
            ));
        }
    }
    Ok(pass)
}

/// The team and Relay at `n` and `10n`.
fn sizes() -> Result<(Sized, Sized, Sized, Sized), SealError> {
    Ok((
        team([1; 32], 10, 4, 1_000)?,
        team([2; 32], 100, 40, 10_000)?,
        relay([3; 32], 5, 10)?,
        relay([4; 32], 50, 100)?,
    ))
}

/// Relay's revoke with devices and audiences apart: the audiences it rotates and what each
/// costs, against the devices the rotated account wraps its key to.
fn revokes(lines: &mut Vec<String>) -> Result<(), SealError> {
    for (devices, exchanges, seed) in [(5, 100, [8; 32]), (50, 10, [9; 32])] {
        for (name, at) in &relay(seed, devices, exchanges)?.acts {
            lines.push(format!(
                "seal: {name}, {devices} devices and {exchanges} audiences: audiences rotated {}, aead {}; {}",
                at.appends.saturating_sub(1),
                at.aead,
                at.text()
            ));
        }
    }
    Ok(())
}

pub fn run() -> Result<Vec<String>, String> {
    let fail = |error: SealError| error.to_string();
    let mut lines = Vec::new();
    let mut pass = resident_lines(&mut lines).map_err(fail)?;
    let (small, large, small_relay, large_relay) = match sizes() {
        Ok(sized) => sized,
        Err(error) => {
            for line in &lines {
                println!("{line}");
            }
            return Err(fail(error));
        }
    };
    for ((name, at), (_, at_m)) in small
        .acts
        .iter()
        .chain(&small_relay.acts)
        .zip(large.acts.iter().chain(&large_relay.acts))
    {
        let flat = FLAT.contains(name);
        for (unit, n, m) in [
            ("bytes", at.bytes, at_m.bytes),
            ("appends", at.appends, at_m.appends),
            ("scalar", at.scalar, at_m.scalar),
            ("sign", at.sign, at_m.sign),
            ("verify", at.verify, at_m.verify),
            ("aead", at.aead, at_m.aead),
            ("empties", at.empties, at_m.empties),
        ] {
            let held = if flat { n == m } else { m <= 20 * n.max(1) };
            pass &= held;
            lines.push(super::gate(
                format!("seal: {name}"),
                unit,
                unit,
                (10, 100),
                (n, m),
                if flat { "= n" } else { "<= 20x" },
                held,
            ));
        }
        lines.push(format!(
            "seal: {name}: n {}; 10n {}",
            at.text(),
            at_m.text()
        ));
    }
    revokes(&mut lines).map_err(fail)?;
    for (unit, n, m) in [
        ("rows", small.retained, large.retained),
        (
            "bytes",
            small.retained * WRAP_ROW,
            large.retained * WRAP_ROW,
        ),
    ] {
        let held = m <= 20 * n.max(1);
        pass &= held;
        lines.push(super::gate(
            "seal: retain every wrap of the team".to_owned(),
            unit,
            unit,
            (10, 100),
            (n, m),
            "<= 20x",
            held,
        ));
    }
    lines.push(format!(
        "seal: retain every wrap of the team: n rows {} bytes {}; 10n rows {} bytes {}",
        small.retained,
        small.retained * WRAP_ROW,
        large.retained,
        large.retained * WRAP_ROW
    ));
    for (name, refused) in small.refusals.iter().chain(&large.refusals) {
        pass &= refused;
        lines.push(super::gate(
            format!("seal: {name}"),
            "refused",
            "check",
            (10, 100),
            (u64::from(*refused), u64::from(*refused)),
            "= 1",
            *refused,
        ));
    }
    pass &= envelope_lines(&envelopes([5; 32]).map_err(fail)?, &mut lines);
    if pass {
        Ok(lines)
    } else {
        for line in &lines {
            println!("{line}");
        }
        Err("seal: a gate is not held".to_owned())
    }
}
