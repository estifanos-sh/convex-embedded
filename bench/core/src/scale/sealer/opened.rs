//! The `sealer` row's cold open of one sealed name: a reader whose store holds only its own account
//! opens a value its audience's owner sealed, its keyring reads answered as the component pages
//! them (docs/spec/sync/sealer.yaml, Asked), counted at 1, 10 and 1,000 members, every member a
//! writer under the audience's `Key`.

use std::collections::BTreeMap;

use remote::link::wire::Records;
use seal::layout::{Entry, Kind, Member, Op, Sender};
use seal::{Device, Entropy, Key, Recipient};
use storage::{KeyringEntry, KeyringSender, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::{Account, FIELD, TABLE, audience, decoded, encoded, fail, number, unhex};
use kernel::Sealing;

/// The members an audience holds, the reader among them: at 1 the reader is its owner.
const MEMBERS: [usize; 3] = [1, 10, 1000];

/// A read answers at most this many entries, recipients or sender records (`Asked`).
const PAGE: usize = 256;

/// What the deployment does to the audience's entry at [`FAULTED`], past the ring's page.
#[derive(Clone, Copy, Debug)]
pub(super) enum Fault {
    /// Answers it with its bytes altered.
    Forged,
    /// Leaves it out of the page that holds it.
    Omitted,
    /// Leaves the second entry of another member's account log out of every page.
    Account,
    /// Answers another member's account log as a verified prefix, then as a continuation.
    Continued(Continuation),
    /// Answers as a continuation the account log of a device that signed the value's sender
    /// record, the device's approval past the prefix the audience verifies.
    Signed(Continuation),
    /// Answers each page ahead of the kept tip from an older version, [`STALE`] entries shorter
    /// than the standing read's, on an owner whose account log runs past two pages.
    Stale,
    /// Answers each recipient read as a peer does (`docs/spec/sync/keys.yaml`, Staged): the
    /// `Key`'s whole set, done, under the read's key without its cursor.
    Whole,
    /// Answers each page ahead of the kept tip of the audience's own log from an older version,
    /// [`STALE`] entries shorter than the standing read's.
    Behind,
    /// Answers the audience's log past the owner's removal of its last member and the `Key`
    /// after it, which nobody joined (`docs/spec/sync/keys.yaml`, Staged).
    Removed,
    /// The same removal and `Key`, the value sealed under that `Key`: the audience's log answered
    /// without the two entries, then with them (`docs/spec/sync/keys.yaml`, Sender).
    Rekeyed(Ordered),
}

/// Whether the deployment has ordered a [`Fault::Rekeyed`]'s `Key`.
#[derive(Clone, Copy, Debug)]
pub(super) enum Ordered {
    Before,
    After,
}

/// How many entries shorter a [`Fault::Stale`] page's version is.
const STALE: usize = 3;

/// How a [`Fault::Continued`] answers that account log, the deployment's answer changing between.
#[derive(Clone, Copy, Debug)]
pub(super) enum Continuation {
    /// Its first entry alone, the length the whole log's: a page that ends before its length.
    Short,
    /// Every entry but the second: a continuation that skips a place.
    Skipped,
    /// Every entry.
    Healed,
}

impl Fault {
    /// The device's `EMBEDDED_UNHELD` refusal of the open, as the bench renders it: a split
    /// audience log (docs/spec/fields/sealed.yaml, Unkeyed) or a split account log its
    /// verification waits on (docs/spec/sync/keys.yaml, Anchored).
    const fn refusal(self) -> &'static str {
        match self {
            Self::Forged | Self::Omitted => "pending keyring",
            Self::Account | Self::Continued(_) | Self::Stale => "pending verified account log",
            Self::Signed(_) => "pending signer's log",
            Self::Whole | Self::Behind | Self::Removed | Self::Rekeyed(_) => "opened",
        }
    }
}

/// The audience entry a [`Fault`] touches: on a log continued past the ring's page.
const FAULTED: usize = PAGE + 44;

/// The documents a cold open reads at 10 and 1,000 members, as `lean/Embedded/NameOpen.lean`
/// counts them (`gated`).
const COUNTED: [(usize, u64); 2] = [(10, 76), (1000, 6530)];

/// The keyring turns a cold open takes at 10 and 1,000 members once every entries page and every
/// recipient page is asked as soon as the ring has answered the log's length and newest `Key`:
/// the ring; the log's other pages; every member's account log and the `Key`'s recipient pages;
/// the sender record (docs/spec/sync/sealer.yaml, Asked).
const TURNS: [(usize, u64); 2] = [(10, 3), (1000, 4)];

/// The deployment's copy of every log, wrap and sender record, answering each read as
/// `packages/embedded/src/component/keyring.ts` does.
pub(super) struct Paged {
    pub(super) fault: Option<Fault>,
    /// The account log a [`Fault::Continued`] or [`Fault::Signed`] continues, and the place its
    /// verified prefix ends at.
    continued: Option<(Digest, usize)>,
    logs: BTreeMap<Digest, Vec<KeyringEntry>>,
    users: BTreeMap<String, Digest>,
    rows: BTreeMap<String, Digest>,
    wraps: BTreeMap<(Digest, Digest), Vec<KeyringWrap>>,
    senders: Vec<KeyringSender>,
}

/// What a cold open cost: keyring turns, reads asked and documents answered.
#[derive(Default)]
pub(super) struct Opened {
    turns: u64,
    reads: u64,
    documents: u64,
    /// Of `reads`, those of a `Key`'s recipients.
    recipients: u64,
}

/// How a cold open ended.
pub(super) enum Ended {
    Opened(Opened),
    /// The device refused the open, as the bench renders it.
    Refused(String),
    /// The open loads with nothing left to ask, or never opened.
    Stalled(String),
}

fn listed(root: Option<&Digest>) -> Value {
    Value::Array(
        root.into_iter()
            .map(|root| Value::String(Hex::encode(root)))
            .collect(),
    )
}

fn arg(read: &remote::KeyringRead, name: &str) -> Option<String> {
    read.args
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an entry ordinal or a page size Convex carries as a number, far below 2^53"
)]
fn count(read: &remote::KeyringRead, name: &str) -> usize {
    match read.args.get(name) {
        Some(Value::Float64(at)) => *at as usize,
        _ => 0,
    }
}

impl Paged {
    /// `root`'s log as the deployment has ordered it.
    fn log(&self, root: &Digest) -> Option<&[KeyringEntry]> {
        let held = self.logs.get(root)?;
        let short = matches!(self.fault, Some(Fault::Rekeyed(Ordered::Before)))
            && self.rows.values().any(|each| each == root);
        held.get(..held.len() - if short { 2 } else { 0 })
    }

    /// The newest `Key` of `root`'s log, or the one `named`, and the recipients it filed.
    fn key(
        &self,
        root: &Digest,
        named: Option<&str>,
    ) -> Option<([u8; seal::KEY_ID], &KeyringEntry)> {
        self.log(root)?
            .iter()
            .rev()
            .find_map(|held| match decoded(&held.bytes).ok()?.body.op {
                Op::Key { id, .. } if named.is_none_or(|named| Hex::encode(&id) == named) => {
                    Some((id, held))
                }
                _ => None,
            })
    }

    fn entries(
        &self,
        root: &Digest,
        (from, take): (usize, usize),
        ahead: bool,
        spent: &mut u64,
    ) -> Option<Value> {
        let held = self.log(root)?;
        let audience = self.rows.values().any(|each| each == root);
        let held = match self.fault {
            Some(Fault::Stale) if ahead => held.get(..held.len().saturating_sub(STALE))?,
            Some(Fault::Behind) if ahead && audience => {
                held.get(..held.len().saturating_sub(STALE))?
            }
            _ => held,
        };
        let page: Vec<Value> = held
            .iter()
            .enumerate()
            .skip(from)
            .take(take)
            .filter(|(at, _)| {
                let cut = self
                    .continued
                    .filter(|(continued, _)| continued == root)
                    .map(|(_, cut)| cut);
                match self.fault {
                    Some(Fault::Omitted) => !(audience && *at == FAULTED),
                    Some(Fault::Account) => !(self.users.get("member2") == Some(root) && *at == 1),
                    Some(
                        Fault::Continued(Continuation::Skipped)
                        | Fault::Signed(Continuation::Skipped),
                    ) => cut != Some(*at),
                    Some(
                        Fault::Continued(Continuation::Short) | Fault::Signed(Continuation::Short),
                    ) => cut.is_none_or(|cut| *at < cut),
                    _ => true,
                }
            })
            .map(|(at, held)| {
                let mut bytes = held.bytes.clone();
                if audience
                    && at == FAULTED
                    && matches!(self.fault, Some(Fault::Forged))
                    && let Some(last) = bytes.last_mut()
                {
                    *last ^= 1;
                }
                let mut entry = value::Object::with_capacity(2);
                entry.insert("at", number(at));
                entry.insert("bytes", Value::Bytes(bytes));
                Value::Object(entry)
            })
            .collect();
        *spent += page.len() as u64;
        let mut answer = value::Object::with_capacity(2);
        answer.insert("length", number(held.len()));
        answer.insert("entries", Value::Array(page));
        Some(Value::Object(answer))
    }

    fn wrap(&self, root: &Digest, member: &str, spent: &mut u64) -> Value {
        let newest = self.key(root, None).map(|(id, _)| id);
        let Some(wrap) = unhex::<32>(member)
            .and_then(|member| self.wraps.get(&(*root, member)))
            .and_then(|wraps| {
                wraps
                    .iter()
                    .find(|wrap| Some(wrap.key) == newest)
                    .or_else(|| wraps.last())
            })
        else {
            return Value::Null;
        };
        *spent += 1;
        let mut answer = value::Object::with_capacity(3);
        answer.insert("key", Value::String(Hex::encode(&wrap.key)));
        answer.insert("recipient", Value::Bytes(wrap.recipient.to_vec()));
        answer.insert("bytes", Value::Bytes(wrap.bytes.clone()));
        Value::Object(answer)
    }

    /// As `#recipientsOf` reads them, seeking past `after` in the member order the `Key` files them
    /// in: the generation's entry, then a page and one row past it.
    fn recipients(
        &self,
        root: &Digest,
        key: Option<&str>,
        after: &str,
        spent: &mut u64,
    ) -> Option<Value> {
        let (_, held) = self.key(root, key)?;
        let from = unhex::<32>(after).map_or(0, |after| {
            held.recipients.partition_point(|each| each.member <= after)
        });
        let whole = matches!(self.fault, Some(Fault::Whole));
        let rows: Vec<Value> = held.recipients[if whole { 0 } else { from }..]
            .iter()
            .take(if whole { usize::MAX } else { PAGE + 1 })
            .map(|each| {
                let mut recipient = value::Object::with_capacity(3);
                let kind = if each.kind == 3 { "account" } else { "device" };
                recipient.insert("kind", Value::String(kind.to_owned()));
                recipient.insert("member", Value::String(Hex::encode(&each.member)));
                recipient.insert("recipient", Value::Bytes(each.recipient.to_vec()));
                Value::Object(recipient)
            })
            .collect();
        *spent += 1 + rows.len() as u64;
        let done = whole || rows.len() <= PAGE;
        let mut answer = value::Object::with_capacity(2);
        answer.insert(
            "recipients",
            Value::Array(
                rows.into_iter()
                    .take(if whole { usize::MAX } else { PAGE })
                    .collect(),
            ),
        );
        answer.insert("done", Value::Boolean(done));
        Some(Value::Object(answer))
    }

    /// The records under `key` whose id `after`'s handle prefixes, past `after`.
    fn senders(&self, root: &Digest, key: &str, after: &str, spent: &mut u64) -> Value {
        let handle = after.get(..16).unwrap_or(after);
        let rows: Vec<Value> = self
            .senders
            .iter()
            .filter(|each| {
                each.root == *root
                    && Hex::encode(&each.key) == key
                    && each.sender.as_str() > after
                    && each.sender.starts_with(handle)
            })
            .take(PAGE)
            .map(|each| {
                let mut record = value::Object::with_capacity(2);
                record.insert("sender", Value::String(each.sender.clone()));
                record.insert("bytes", Value::Bytes(each.bytes.clone()));
                Value::Object(record)
            })
            .collect();
        *spent += rows.len() as u64;
        Value::Array(rows)
    }

    fn ring(&self, row: &str, read: &remote::KeyringRead, spent: &mut u64) -> Option<Value> {
        let mut ring = value::Object::with_capacity(6);
        *spent += 1;
        let Some(root) = self.rows.get(row) else {
            ring.insert("roots", listed(None));
            return Some(Value::Object(ring));
        };
        ring.insert("roots", listed(Some(root)));
        ring.insert("from", read.args.get("from")?.clone());
        ring.insert(
            "entries",
            self.entries(root, (count(read, "from"), PAGE), false, spent)?,
        );
        if let Some(member) = arg(read, "member") {
            ring.insert("wrap", self.wrap(root, &member, spent));
        }
        if let Some((id, _)) = self.key(root, None) {
            let key = Hex::encode(&id);
            let Value::Object(mut recipients) = self.recipients(root, Some(&key), "", spent)?
            else {
                return None;
            };
            recipients.insert("key", Value::String(key.clone()));
            ring.insert("recipients", Value::Object(recipients));
            let mut senders = value::Object::with_capacity(2);
            senders.insert("key", Value::String(key.clone()));
            senders.insert("records", self.senders(root, &key, "", spent));
            ring.insert("senders", Value::Object(senders));
        }
        Some(Value::Object(ring))
    }

    /// The key an answer to the read under `key` comes back under: a peer's whole recipient set
    /// names no cursor.
    fn keyed(&self, key: &str) -> String {
        match self.fault {
            Some(Fault::Whole) if key.starts_with("recipients:") => key
                .rsplit_once(':')
                .map_or(key, |(whole, _)| whole)
                .to_owned(),
            _ => key.to_owned(),
        }
    }

    fn answer(
        &self,
        key: &str,
        read: &remote::KeyringRead,
        user: &str,
        spent: &mut u64,
    ) -> Option<Value> {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let root = unhex::<32>(rest.split(':').next().unwrap_or(""));
        match kind {
            "find" if rest.is_empty() => {
                *spent += 1;
                Some(listed(self.users.get(user)))
            }
            "user" => {
                *spent += 1;
                Some(listed(self.users.get(rest)))
            }
            "ring" => self.ring(rest.split_once(':')?.1, read, spent),
            "entries" | "page" | "past" => self.entries(
                &root?,
                (count(read, "from"), count(read, "count")),
                kind == "page",
                spent,
            ),
            "wrap" => Some(self.wrap(&root?, &arg(read, "member")?, spent)),
            "recipients" => self.recipients(
                &root?,
                Some(rest.split(':').nth(1)?),
                &arg(read, "after")?,
                spent,
            ),
            "senders" => {
                let key = rest.split(':').nth(1)?;
                Some(self.senders(&root?, key, &arg(read, "after")?, spent))
            }
            _ => None,
        }
    }
}

/// A sender record of `writer` under the audience's `key`, as its device files it.
fn record(
    entropy: &mut Entropy,
    root: &Digest,
    key: &Key,
    writer: &Device,
) -> Result<KeyringSender, String> {
    Ok(signed(entropy, root, key, writer)?.0)
}

/// A sender record `writer` signs under `key`, and the sender key it wraps.
fn signed(
    entropy: &mut Entropy,
    root: &Digest,
    key: &Key,
    writer: &Device,
) -> Result<(KeyringSender, Key), String> {
    let holder = key.holder().map_err(fail)?;
    let sender = Key::fresh(entropy).map_err(fail)?;
    let name: [u8; 16] = entropy.bytes();
    let signed = Sender::signed(
        writer,
        entropy,
        root,
        (key.id(), holder.published()),
        &name,
        &sender,
    )
    .map_err(fail)?;
    Ok((
        KeyringSender {
            root: *root,
            key: *key.id(),
            sender: Hex::encode(sender.id()),
            bytes: encoded(&signed, Sender::encode),
        },
        sender,
    ))
}

/// docs/spec/sync/keys.yaml, Sender: a device the signer's account approved past the prefix the
/// audience verifies seals the value, so its record waits on the log whose later entry admits it,
/// the first account the generation wraps; returns that log and where its verified prefix ends.
fn approved(
    entropy: &mut Entropy,
    (owner, others): (&Account, &[Account]),
    held: &mut KeyringsHeld,
    (root, key): (&Digest, &Key),
    senders: &mut Vec<KeyringSender>,
    envelope: &mut Vec<u8>,
) -> Result<(Digest, usize), String> {
    let mut accounts = std::iter::once(owner)
        .chain(others)
        .map(|account| Ok((account.root().map_err(fail)?, account)))
        .collect::<Result<Vec<_>, String>>()?;
    accounts.sort_by_key(|(root, _)| *root);
    let &(account, signer) = accounts.first().ok_or("an audience with no account")?;
    if others
        .first()
        .is_some_and(|reader| std::ptr::eq(reader, signer))
    {
        return Err("sealer: the signer's account is the reader's own".to_owned());
    }
    let mut prev = signer
        .log
        .last()
        .ok_or("an account with no root")?
        .digest()
        .map_err(fail)?;
    let mut approved = Vec::with_capacity(2);
    for _ in 0..2 {
        let device = Device::new(&entropy.draw()).map_err(fail)?;
        let entry = seal::layout::Entry::signed(
            &signer.device,
            prev,
            None,
            Op::Approved {
                member: device.key(),
                proof: seal::Request::new(&device, &account)
                    .and_then(|request| request.proof(&account))
                    .map_err(fail)?,
                public: device.holder().published().clone(),
            },
        )
        .map_err(fail)?;
        prev = entry.digest().map_err(fail)?;
        approved.push((device, entry));
    }
    let (_, log) = held
        .logs
        .iter_mut()
        .find(|(root, _)| *root == account)
        .ok_or("the signer's account log is not held")?;
    let cut = log.len();
    log.extend(approved.iter().map(|(_, entry)| KeyringEntry {
        bytes: encoded(entry, seal::layout::Entry::encode),
        recipients: Vec::new(),
    }));
    let (device, _) = approved.first().ok_or("no device approved")?;
    let (record, sender) = signed(entropy, root, key, device)?;
    senders.push(record);
    let at = seal::sealed_under(envelope).map_err(fail)?.generation;
    envelope.clear();
    seal::Bound::new(root, FIELD.0, FIELD.1)
        .and_then(|bound| {
            bound.seal(
                entropy,
                &seal::Place::Value,
                at,
                &sender,
                &Value::Null.encode(),
                envelope,
            )
        })
        .map_err(fail)?;
    Ok((account, cut))
}

/// A reader's device before its cold open of one sealed name, and the deployment answering it.
pub(super) struct Prepared {
    pub(super) device: Sealing,
    pub(super) paged: Paged,
    user: &'static str,
    members: usize,
    pub(super) envelope: Vec<u8>,
    /// Each standing subscription, by key: the read it holds and the answer it last took.
    held: BTreeMap<String, (remote::KeyringRead, Option<Value>)>,
    /// The turns after which the audience counted as read whole while the device held fewer of
    /// its entries than the deployment's log has.
    early: u64,
}

impl Prepared {
    /// Hands each standing subscription whose answer the deployment changed its new answer, and
    /// no other, as the driver does; returns how many changed.
    pub(super) fn changed(&mut self) -> usize {
        let mut answers = Vec::new();
        for (key, (read, answer)) in &mut self.held {
            let now = self.paged.answer(key, read, self.user, &mut 0);
            if now != *answer {
                answers.extend(now.clone().map(|value| remote::KeyringAnswer::Read {
                    key: self.paged.keyed(key),
                    result: Ok(value),
                }));
                *answer = now;
            }
        }
        let changed = answers.len();
        self.device.answer(answers);
        changed
    }

    /// The answers of each read `asked` that is new or changed, and how many are.
    pub(super) fn asked(
        &mut self,
        asked: BTreeMap<String, remote::KeyringRead>,
        counted: &mut Opened,
    ) -> (u64, Vec<remote::KeyringAnswer>) {
        // docs/spec/sync/remote.yaml, Keyrings: an unchanged subscription keeps its answer.
        let mut held = BTreeMap::new();
        let mut answers = Vec::new();
        let mut fresh = 0_u64;
        for (key, read) in asked {
            let answer = match self.held.remove(&key) {
                Some((before, answer)) if before == read => answer,
                _ => {
                    fresh += 1;
                    counted.recipients += u64::from(key.starts_with("recipients:"));
                    let answer = self
                        .paged
                        .answer(&key, &read, self.user, &mut counted.documents);
                    answers.extend(answer.clone().map(|value| remote::KeyringAnswer::Read {
                        key: self.paged.keyed(&key),
                        result: Ok(value),
                    }));
                    answer
                }
            };
            held.insert(key, (read, answer));
        }
        self.held = held;
        (fresh, answers)
    }

    /// Every new read of the device answered once, save its wrap of the audience, which stays
    /// unanswered; returns how many were new.
    pub(super) fn unwrapped(&mut self) -> Result<u64, String> {
        let root = *self.paged.rows.get("named").ok_or("no audience")?;
        let wrap = format!("wrap:{}", Hex::encode(&root));
        let asked = self.device.reads();
        let (fresh, mut answers) = self.asked(asked, &mut Opened::default());
        answers.retain_mut(|answer| {
            let remote::KeyringAnswer::Read {
                key,
                result: Ok(value),
            } = answer
            else {
                return true;
            };
            if key.starts_with("ring:")
                && let Value::Object(ring) = value
            {
                ring.remove("wrap");
            }
            *key != wrap
        });
        if let Some((_, answer)) = self.held.get_mut(&wrap) {
            *answer = None;
        }
        self.device.answer(answers);
        Ok(fresh)
    }

    /// Hands the device again the answer of every standing read but a value's own of the log, as a
    /// new socket does.
    pub(super) fn again(&mut self) {
        let answers = self
            .held
            .iter()
            .filter(|(key, _)| !key.starts_with("past:"))
            .filter_map(|(key, (_, answer))| {
                Some(remote::KeyringAnswer::Read {
                    key: self.paged.keyed(key),
                    result: Ok(answer.clone()?),
                })
            })
            .collect();
        self.device.answer(answers);
    }

    /// The audience's log.
    pub(super) fn root(&self) -> Result<Digest, String> {
        Ok(*self.paged.rows.get("named").ok_or("no audience")?)
    }

    /// What a link carries of the two entries that order the value's `Key`: the entries alone, or
    /// beside the reader's wrap of it and the value's sender record.
    pub(super) fn records(&self, whole: bool) -> Result<Records, String> {
        let root = self.root()?;
        let log = self.paged.logs.get(&root).ok_or("no log")?;
        let from = log.len() - 2;
        let handle = Hex::encode(&seal::sealed_under(&self.envelope).map_err(fail)?.handle);
        let member = self.paged.users.get(self.user).ok_or("no reader")?;
        let wrap = self
            .paged
            .wraps
            .get(&(root, *member))
            .and_then(|wraps| wraps.last());
        let senders = self
            .paged
            .senders
            .iter()
            .filter(|each| each.sender.starts_with(&handle));
        Ok(Records {
            root,
            from: from as u64,
            entries: log.get(from..).unwrap_or_default().to_vec(),
            wrap: wrap.filter(|_| whole).cloned(),
            senders: senders.filter(|_| whole).cloned().collect(),
            ranges: Vec::new(),
        })
    }

    /// Leaves every member the wraps of the audience's first generation alone, as a member the
    /// `Key` after it removed holds.
    pub(super) fn unshared(&mut self) {
        for wraps in self.paged.wraps.values_mut() {
            wraps.truncate(1);
        }
    }

    /// Hands the device the sender record its value names, as a link that carries it does.
    pub(super) fn recorded(&mut self) -> Result<(), String> {
        let under = seal::sealed_under(&self.envelope).map_err(fail)?;
        let root = *self.paged.rows.get("named").ok_or("no audience")?;
        let (id, _) = self.paged.key(&root, None).ok_or("no `Key`")?;
        let handle = Hex::encode(&under.handle);
        let key = Hex::encode(&id);
        let records = self.paged.senders(&root, &key, &handle, &mut 0);
        self.device.answer(vec![remote::KeyringAnswer::Read {
            key: format!("senders:{}:{key}:{handle}", Hex::encode(&root)),
            result: Ok(records),
        }]);
        Ok(())
    }

    /// Drives the open until it opens, is refused or loads with nothing new to ask, answering each
    /// subscription only when it is new or its read changed.
    pub(super) fn drive(&mut self) -> Ended {
        let mut counted = Opened::default();
        let members = self.members;
        loop {
            match self
                .device
                .open_online((TABLE, "named"), FIELD, &self.envelope)
            {
                Ok(_) => return Ended::Opened(counted),
                Err(error) if error == "loading" => {}
                Err(error) => return Ended::Refused(error),
            }
            if counted.turns >= 64 {
                return Ended::Stalled(format!(
                    "sealer: a cold open at {members} members never opened"
                ));
            }
            let asked = self.device.reads();
            let (fresh, answers) = self.asked(asked, &mut counted);
            if fresh == 0 {
                return Ended::Stalled(format!(
                    "sealer: a cold open at {members} members loads with no read to answer"
                ));
            }
            counted.turns += 1;
            counted.reads += fresh;
            self.device.answer(answers);
            let named = self
                .paged
                .rows
                .get("named")
                .and_then(|root| self.paged.logs.get(root))
                .map_or(0, Vec::len) as u64;
            let (current, held) = self.device.held_length((TABLE, "named"));
            self.early += u64::from(current && held < named);
        }
    }
}

fn opened(members: usize, fault: Option<Fault>) -> Result<(Ended, Sealing, Vec<u8>), String> {
    let mut prepared = prepared(members, fault)?;
    let ended = prepared.drive();
    Ok((ended, prepared.device, prepared.envelope))
}

#[expect(
    clippy::too_many_lines,
    reason = "one reader's device and the deployment's copy, each fault's change beside it"
)]
pub(super) fn prepared(members: usize, fault: Option<Fault>) -> Result<Prepared, String> {
    let row = "named";
    let mut entropy = Entropy::new([61; 32]);
    let devices = if matches!(fault, Some(Fault::Stale)) {
        2 * PAGE + 10
    } else {
        0
    };
    let owner = Account::with(&mut entropy, "owner", devices).map_err(fail)?;
    let others: Vec<Account> = (1..members)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let listed: Vec<&Account> = others.iter().collect();
    let (log, key) = audience(&mut entropy, row, &owner, &listed, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    for other in &others {
        let wrap = seal::wrap(&mut entropy, &root, &other.published, &key).map_err(fail)?;
        held.wraps.push(KeyringWrap {
            root,
            key: *key.id(),
            member: other.root().map_err(fail)?,
            recipient: other.public,
            bytes: encoded(&wrap, seal::layout::Wrap::encode),
        });
    }
    let mut owning = Sealing::load(&owner.seed, "owner", super::copied(&held))?;
    let mut envelope = owning.seal((TABLE, row), FIELD, &Value::Null.encode())?;
    let mut senders = held.senders.clone();
    senders.extend(owning.kept().senders);
    for other in &others {
        senders.push(record(&mut entropy, &root, &key, &other.device)?);
    }
    let mut continued = None;
    if matches!(fault, Some(Fault::Continued(_))) {
        let other = others
            .get(1)
            .ok_or("a continued account log with no second member")?;
        continued = Some((other.root().map_err(fail)?, 1));
    }
    if matches!(fault, Some(Fault::Signed(_))) {
        let signer = (&owner, others.as_slice());
        continued = Some(approved(
            &mut entropy,
            signer,
            &mut held,
            (&root, &key),
            &mut senders,
            &mut envelope,
        )?);
    }
    if matches!(fault, Some(Fault::Rekeyed(_))) {
        let rekey = removed(&mut entropy, (&owner, &others), (&root, &key), &mut held)?;
        let (record, sender) = signed(&mut entropy, &root, &rekey, &owner.device)?;
        senders.push(record);
        envelope.clear();
        seal::Bound::new(&root, FIELD.0, FIELD.1)
            .and_then(|bound| {
                bound.seal(
                    &mut entropy,
                    &seal::Place::Value,
                    1,
                    &sender,
                    &Value::Null.encode(),
                    &mut envelope,
                )
            })
            .map_err(fail)?;
    }
    senders.sort_by(|a, b| a.sender.cmp(&b.sender));
    senders.dedup_by(|a, b| a.sender == b.sender);
    if matches!(fault, Some(Fault::Removed)) {
        removed(&mut entropy, (&owner, &others), (&root, &key), &mut held)?;
    }
    let reader = others.first().unwrap_or(&owner);
    let user = if others.is_empty() {
        "owner"
    } else {
        "member1"
    };
    let mut own = KeyringsHeld::default();
    reader.held(&mut entropy, true, &mut own).map_err(fail)?;
    let mut users = BTreeMap::new();
    users.insert("owner".to_owned(), owner.root().map_err(fail)?);
    for (at, other) in others.iter().enumerate() {
        users.insert(format!("member{}", at + 1), other.root().map_err(fail)?);
    }
    let mut rows = BTreeMap::new();
    rows.insert(row.to_owned(), root);
    let mut wraps: BTreeMap<(Digest, Digest), Vec<KeyringWrap>> = BTreeMap::new();
    for wrap in held.wraps.iter().chain(&own.wraps) {
        wraps
            .entry((wrap.root, wrap.member))
            .or_default()
            .push(wrap.clone());
    }
    let paged = Paged {
        fault,
        continued,
        logs: held.logs.iter().cloned().collect(),
        users,
        rows,
        wraps,
        senders,
    };
    let device = Sealing::load(&reader.seed, user, own)?;
    Ok(Prepared {
        device,
        paged,
        user,
        members,
        envelope,
        held: BTreeMap::new(),
        early: 0,
    })
}

/// [`Fault::Removed`]: the owner removes its last member and keys again, nobody joining, the `Key`
/// filing each remaining member's recipient unchanged: the `Key`.
fn removed(
    entropy: &mut Entropy,
    (owner, others): (&Account, &[Account]),
    (root, key): (&Digest, &Key),
    held: &mut KeyringsHeld,
) -> Result<Key, String> {
    let leaver = others.last().ok_or("a removal of no member")?;
    let mut recipients = Vec::with_capacity(others.len());
    let kept = others.split_last().map_or(&[][..], |(_, kept)| kept);
    for account in std::iter::once(owner).chain(kept) {
        recipients.push(Recipient {
            member: Member {
                kind: Kind::Account,
                key: account.root().map_err(fail)?,
            },
            recipient: account.public,
        });
    }
    recipients.sort_by_key(|each| each.member.key);
    let rekey = Key::fresh(entropy).map_err(fail)?;
    let link = seal::link(entropy, root, &rekey, key).map_err(fail)?;
    for account in kept {
        let wrap = seal::wrap(entropy, root, &account.published, &rekey).map_err(fail)?;
        held.wraps.push(KeyringWrap {
            root: *root,
            key: *rekey.id(),
            member: account.root().map_err(fail)?,
            recipient: account.public,
            bytes: encoded(&wrap, seal::layout::Wrap::encode),
        });
    }
    let (_, log) = held
        .logs
        .iter_mut()
        .find(|(held, _)| held == root)
        .ok_or("the audience's log")?;
    let last = log.last().ok_or("an audience with no entries")?;
    let remove = Entry::signed(
        &owner.device,
        decoded(&last.bytes)?.digest().map_err(fail)?,
        Some(owner.anchor().map_err(fail)?),
        Op::Remove {
            member: Member {
                kind: Kind::Account,
                key: leaver.root().map_err(fail)?,
            },
        },
    )
    .map_err(fail)?;
    let keyed = Entry::signed(
        &owner.device,
        remove.digest().map_err(fail)?,
        Some(owner.anchor().map_err(fail)?),
        Op::Key {
            id: *rekey.id(),
            recipient: rekey.holder().map_err(fail)?.published().clone(),
            members: seal::committed(&recipients).map_err(fail)?,
            prev: Some(link),
        },
    )
    .map_err(fail)?;
    log.push(KeyringEntry {
        bytes: encoded(&remove, Entry::encode),
        recipients: Vec::new(),
    });
    log.push(KeyringEntry {
        bytes: encoded(&keyed, Entry::encode),
        recipients: recipients
            .iter()
            .map(|each| storage::KeyringRecipient {
                kind: 3,
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect(),
    });
    Ok(rekey)
}

/// docs/spec/sync/keys.yaml, Staged: online, a `Key` after a removal nobody joined is whole by its
/// members commitment, so it asks at most the first page of its recipients, read in the turn its
/// entry arrives, beyond what the open asks without it, at 10 and 1,000 members.
fn unjoined(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut extra = Vec::new();
    for members in [10, 1000] {
        let (Ended::Opened(base), _, _) = opened(members, None)? else {
            return Err(format!(
                "sealer: a cold open at {members} members never opened"
            ));
        };
        let recipients = match opened(members, Some(Fault::Removed))?.0 {
            Ended::Opened(counted) => counted.recipients,
            Ended::Refused(error) | Ended::Stalled(error) => {
                return Err(format!(
                    "sealer: a cold open over {:?}: {error}",
                    Fault::Removed
                ));
            }
        };
        extra.push(recipients.saturating_sub(base.recipients));
    }
    let [few, many] = extra[..] else {
        return Err("sealer: an unjoined re-key counted at other than two sizes".to_owned());
    };
    let held = few <= 1 && many <= 1;
    lines.push(super::super::gate(
        "sealer: a cold open past a re-key nobody joined",
        "read",
        "recipient reads a re-key",
        (10, 1000),
        (few, many),
        "<= 1",
        held,
    ));
    Ok(held)
}

/// A cold open at `members` members, and how many page subscriptions stand once it opened.
fn cold(lines: &mut Vec<String>, members: usize) -> Result<(Opened, u64), String> {
    match opened(members, None)? {
        (Ended::Opened(each), mut device, _) => {
            let reads = device.reads();
            let pages = reads
                .keys()
                .filter(|key| key.starts_with("page:") || key.starts_with("recipients:"))
                .count();
            lines.push(format!(
                "sealer: subscriptions standing after a cold open at {members} members: {}, {pages} of them pages",
                reads.len()
            ));
            Ok((each, pages as u64))
        }
        (Ended::Refused(error), _, _) => {
            Err(format!("sealer: a cold open at {members} members: {error}"))
        }
        (Ended::Stalled(error), _, _) => Err(error),
    }
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let (counted, paging): (Vec<Opened>, Vec<u64>) = MEMBERS
        .iter()
        .map(|members| cold(lines, *members))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    let paged = standing(lines, &paging)
        && drained(lines)
        && whole(lines)?
        && behind(lines)?
        && rekeyed(lines)?
        && unjoined(lines)?;
    let unlowered = stale(lines)?;
    for (members, each) in MEMBERS.iter().zip(&counted) {
        lines.push(format!(
            "sealer: a cold open of one sealed name at {members} members: {} turns, {} reads, {} documents",
            each.turns, each.reads, each.documents
        ));
    }
    let (Some(few), Some(many)) = (counted.get(1), counted.get(2)) else {
        return Ok(false);
    };
    let counted = COUNTED.iter().all(|(members, bound)| {
        MEMBERS
            .iter()
            .zip(&counted)
            .any(|(at, each)| at == members && each.documents <= *bound)
    });
    lines.push(super::super::gate(
        "sealer: a cold open of one sealed name at n members",
        "documents",
        "documents",
        (10, 1000),
        (few.documents, many.documents),
        "<= NameOpen.lean's 76 and 6,530",
        counted,
    ));
    // docs/spec/sync/keys.yaml, Judged, Split, Anchored: a page continuing the log past the ring
    // that forges or leaves out an entry, or a member's account log that leaves one out, splits
    // that log, and the open is refused unheld, never a wait no event ends.
    let mut refused = 0_u64;
    let mut sealed = None;
    for fault in [Fault::Forged, Fault::Omitted, Fault::Account] {
        let (ended, mut device, _) = opened(1000, Some(fault))?;
        let ended = match ended {
            Ended::Opened(_) => "opened".to_owned(),
            Ended::Refused(error) if error == fault.refusal() => {
                refused += 1;
                error
            }
            Ended::Refused(error) | Ended::Stalled(error) => error,
        };
        lines.push(format!(
            "sealer: a cold open over a {fault:?} entry: {ended}"
        ));
        if matches!(fault, Fault::Account) {
            sealed = Some(device.seal_online((TABLE, "named"), FIELD, &Value::Null.encode()));
        }
    }
    lines.push(super::super::gate(
        "sealer: a cold open of a log continued past the ring, an entry forged or missing",
        "refused",
        "faults refused unheld",
        (1, 1),
        (refused, refused),
        "= 3",
        refused == 3,
    ));
    let seal = match sealed {
        Some(Err(error)) => error,
        Some(Ok(_)) => "sealed".to_owned(),
        None => "not sealed".to_owned(),
    };
    lines.push(format!(
        "sealer: a seal into an audience whose member's account log leaves an entry out: {seal}"
    ));
    // A seal renders its `EMBEDDED_UNHELD` refusal as what it does not hold.
    let unsealed = u64::from(seal == "verified account log");
    lines.push(super::super::gate(
        "sealer: a seal into an audience whose member's account log leaves an entry out",
        "refused",
        "seals refused unheld",
        (1, 1),
        (unsealed, unsealed),
        "= 1",
        unsealed == 1,
    ));
    let warm = warm(lines)?;
    let continued = continued(lines)?;
    let held = matches!(TURNS, [(10, at_few), (1000, at_many)]
        if few.turns <= at_few && many.turns <= at_many);
    lines.push(super::super::gate(
        "sealer: a cold open of one sealed name at n members",
        "read",
        "keyring turns",
        (10, 1000),
        (few.turns, many.turns),
        "<= 3 and 4",
        held,
    ));
    Ok(held && counted && refused == 3 && unsealed == 1 && warm && continued && paged && unlowered)
}

/// docs/spec/sync/sealer.yaml, Asked: once a cold open holds the log, only its tail stands, no page
/// ahead of it and no recipient page.
fn standing(lines: &mut Vec<String>, paging: &[u64]) -> bool {
    let paged = paging.iter().all(|pages| *pages == 0);
    lines.push(super::super::gate(
        "sealer: subscriptions standing after a cold open of one sealed name at n members",
        "read",
        "page subscriptions",
        (10, 1000),
        (
            paging.get(1).copied().unwrap_or_default(),
            paging.get(2).copied().unwrap_or_default(),
        ),
        "= 0",
        paged,
    ));
    paged
}

/// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Staged: a drain of n entries
/// pages held ahead of the tip, the filing of a `Key`'s n recipient pages, and the reads of n
/// audiences naming one account n pages ahead, cost what a page or an audience must, never a walk
/// of the pages before it or of the account's pages again; a log length an answer names, true or
/// false, asks no more pages ahead than one subscription answers, however many it names and
/// however few each answer carries (principles.Cost).
fn drained(lines: &mut Vec<String>) -> bool {
    const ITEM: &str =
        "sealer: n pages ahead drained, n recipient pages filed, n audiences naming one account";
    let [few_held, few_filed] = Sealing::paged(100);
    let [many_held, many_filed] = Sealing::paged(1000);
    let mut held = true;
    for (item, unit, sizes, few, many) in [
        (
            ITEM,
            "held pages visited a page",
            (100, 1000),
            few_held / 100,
            many_held / 1000,
        ),
        (
            ITEM,
            "rows and waits visited a page",
            (100, 1000),
            few_filed / 100,
            many_filed / 1000,
        ),
        (
            ITEM,
            "pages expanded an audience",
            (100, 1000),
            Sealing::logged(100) / 100,
            Sealing::logged(1000) / 1000,
        ),
        (
            ITEM,
            "pages asked for a log length one answer names",
            (100, 1000),
            Sealing::asking(100)[0],
            Sealing::asking(1000)[0],
        ),
        // Past the pages one subscription answers, so the step across that bound is no red.
        (
            "sealer: n pages answered one at a time",
            "pages asked a page",
            (1000, 10_000),
            Sealing::asking(1000)[1] / 1000,
            Sealing::asking(10_000)[1] / 10_000,
        ),
    ] {
        let within = many <= 2 * few.max(1);
        held &= within;
        lines.push(super::super::gate(
            item,
            "read",
            unit,
            sizes,
            (few, many),
            "<= 2x",
            within,
        ));
    }
    held
}

/// docs/spec/sync/keys.yaml, Staged: n re-keys read cold, after the n members its root added
/// left or with all of them still in it, ask the pages their own recipients fill, cut from the
/// members each adds, never a page for every member the log named once or still names
/// (principles.Cost).
fn rekeyed(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut held = true;
    for (left, item) in [
        (true, "sealer: n re-keys read cold after n members left"),
        (
            false,
            "sealer: n re-keys read cold over n members, none added since the first",
        ),
    ] {
        let few = Sealing::rekeyed(1000, left)?;
        let many = Sealing::rekeyed(10_000, left)?;
        for (unit, at) in [
            ("members visited a re-key", 0),
            ("recipient reads asked a re-key", 1),
        ] {
            let (few, many) = (few[at] / 1000, many[at] / 10_000);
            let within = many <= 2 * few.max(1);
            held &= within;
            lines.push(super::super::gate(
                item,
                "read",
                unit,
                (1000, 10_000),
                (few, many),
                "<= 2x",
                within,
            ));
        }
    }
    Ok(held)
}

/// docs/spec/sync/sealer.yaml, Needed: an audience whose pages ahead answer an older, shorter
/// version than its standing read's opens only once the device holds every entry the standing
/// read's answer named, never on a page's own shorter length.
fn behind(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut prepared = prepared(1000, Some(Fault::Behind))?;
    let ended = match prepared.drive() {
        Ended::Opened(_) => "opened".to_owned(),
        Ended::Refused(error) | Ended::Stalled(error) => error,
    };
    let early = prepared.early;
    lines.push(format!(
        "sealer: a cold open at 1000 members, pages ahead behind the standing read: {ended}, read whole short of the log after {early} turns"
    ));
    let held = early == 0 && ended == "opened";
    lines.push(super::super::gate(
        "sealer: a cold open whose pages ahead answer a shorter version than its standing read",
        "read",
        "turns read whole short of the log",
        (1, 1),
        (early, early),
        "= 0, opened",
        held,
    ));
    Ok(held)
}

/// docs/spec/sync/keys.yaml, Staged: a `Key`'s recipients a peer answers whole file at once at
/// every member count, a cut past every 256th member or none, leaving no recipient wait.
fn whole(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut held = true;
    for members in [256, 257, 1000] {
        let (ended, mut device, _) = opened(members, Some(Fault::Whole))?;
        let ended = match ended {
            Ended::Opened(_) => "opened".to_owned(),
            Ended::Refused(error) | Ended::Stalled(error) => error,
        };
        let waits = device
            .reads()
            .keys()
            .filter(|key| key.starts_with("recipients:"))
            .count() as u64;
        lines.push(format!(
            "sealer: a cold open at {members} members, recipients answered whole: {ended}"
        ));
        let within = ended == "opened" && waits == 0;
        held &= within;
        lines.push(super::super::gate(
            "sealer: a cold open at n members, recipients answered whole as a peer does",
            "read",
            "recipient waits",
            (members as u64, members as u64),
            (waits, waits),
            "= 0, opened",
            within,
        ));
    }
    Ok(held)
}

/// docs/spec/sync/keys.yaml, Anchored: a page ahead answered at an older, shorter length and taken
/// after the standing read's longer one leaves the length answered as it was, and the open opens.
fn stale(lines: &mut Vec<String>) -> Result<bool, String> {
    let stale = match opened(10, Some(Fault::Stale))?.0 {
        Ended::Opened(_) => "opened".to_owned(),
        Ended::Refused(error) | Ended::Stalled(error) => error,
    };
    lines.push(format!(
        "sealer: a cold open over pages ahead answered at a shorter length: {stale}"
    ));
    let unlowered = u64::from(stale == "opened");
    lines.push(super::super::gate(
        "sealer: a cold open over pages ahead answered at a shorter length than the standing read",
        "read",
        "opened",
        (1, 1),
        (unlowered, unlowered),
        "= 1",
        unlowered == 1,
    ));
    Ok(unlowered == 1)
}

/// docs/spec/sync/keys.yaml, Anchored: a warm open reads the anchor wait its audience's last
/// verification left, never the audience's accounts again.
fn warm(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut checks = [0_u64; 2];
    for (members, checked) in [10, 100].into_iter().zip(&mut checks) {
        let (Ended::Opened(_), mut device, envelope) = opened(members, None)? else {
            return Err(format!(
                "sealer: a cold open at {members} members did not open"
            ));
        };
        let before = device.anchored();
        for _ in 0..members {
            device.open_online((TABLE, "named"), FIELD, &envelope)?;
        }
        *checked = device.anchored() - before;
    }
    let [few_checks, many_checks] = checks;
    let warm = few_checks <= 10 && many_checks <= 100;
    lines.push(super::super::gate(
        "sealer: n warm opens of one sealed name in an audience of n members",
        "read",
        "account checks",
        (10, 100),
        (few_checks, many_checks),
        "<= n",
        warm,
    ));
    Ok(warm)
}

/// docs/spec/sync/keys.yaml, Judged, Anchored, Sender: an account log verified as a prefix and then
/// continued past a skipped place splits, and an open waiting on it past that prefix, an audience's
/// anchor or a sender record's signer, is refused unheld, never a wait no event ends; the answer
/// that holds the kept tip and skips no place heals it and the value opens.
fn continued(lines: &mut Vec<String>) -> Result<bool, String> {
    let account = phased(lines, Fault::Continued, "pending verified account log")?;
    let signer = phased(lines, Fault::Signed, "pending signer's log")?;
    lines.push(super::super::gate(
        "sealer: a cold open over a member's account log verified short, then continued past a skipped place, then whole",
        "refused",
        "skip refused unheld and heal opened",
        (1, 1),
        (u64::from(account), u64::from(account)),
        "= 1",
        account,
    ));
    lines.push(super::super::gate(
        "sealer: a cold open over a sender record its signer's account log covers only past a skipped place",
        "refused",
        "skip refused unheld and heal opened",
        (1, 1),
        (u64::from(signer), u64::from(signer)),
        "= 1",
        signer,
    ));
    Ok(account && signer)
}

/// One continuous subscription history over `fault`'s account log, answered short, then past a
/// skipped place, then whole, only that log's answer changing between: the open waits, is refused
/// `refusal`, then opens.
fn phased(
    lines: &mut Vec<String>,
    fault: fn(Continuation) -> Fault,
    refusal: &str,
) -> Result<bool, String> {
    let mut prepared = prepared(10, Some(fault(Continuation::Short)))?;
    let mut ended = Vec::new();
    let mut changed = Vec::new();
    for phase in [
        Continuation::Short,
        Continuation::Skipped,
        Continuation::Healed,
    ] {
        prepared.paged.fault = Some(fault(phase));
        if !matches!(phase, Continuation::Short) {
            changed.push(prepared.changed());
        }
        let each = prepared.drive();
        let shown = match &each {
            Ended::Opened(_) => "opened",
            Ended::Refused(error) | Ended::Stalled(error) => error,
        };
        lines.push(format!(
            "sealer: a cold open over {:?}: {shown}",
            fault(phase)
        ));
        ended.push(each);
    }
    lines.push(format!(
        "sealer: subscriptions whose answer changed at the continuation and the heal over {:?}: {changed:?}",
        fault(Continuation::Healed)
    ));
    Ok(changed == [1, 1]
        && matches!(
            ended.as_slice(),
            [Ended::Stalled(short), Ended::Refused(skipped), Ended::Opened(_)]
                if short.ends_with("loads with no read to answer") && skipped == refusal
        ))
}
