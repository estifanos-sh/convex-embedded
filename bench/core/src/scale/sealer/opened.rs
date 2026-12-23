//! The `sealer` row's cold open of one sealed name: a reader whose store holds only its own account
//! opens a value its audience's owner sealed, its keyring reads answered as the component pages
//! them (docs/spec/sync/sealer.yaml, Asked), counted at 1, 10 and 1,000 members, every member a
//! writer under the audience's `Key`.

use std::collections::BTreeMap;

use seal::layout::{Op, Sender};
use seal::{Entropy, Key};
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
enum Fault {
    /// Answers it with its bytes altered.
    Forged,
    /// Leaves it out of the page that holds it.
    Omitted,
}

/// The audience entry a [`Fault`] touches: on a log continued past the ring's page.
const FAULTED: usize = PAGE + 44;

/// The documents a cold open reads at 10 and 1,000 members, as `lean/Embedded/NameOpen.lean`
/// counts them (`gated`).
const COUNTED: [(usize, u64); 2] = [(10, 76), (1000, 6530)];

/// The device's refusal of a value under a keyring whose log split, `EMBEDDED_UNHELD`.
const SPLIT: &str = "pending keyring";

/// The deployment's copy of every log, wrap and sender record, answering each read as
/// `packages/embedded/src/component/keyring.ts` does.
struct Paged {
    fault: Option<Fault>,
    logs: BTreeMap<Digest, Vec<KeyringEntry>>,
    users: BTreeMap<String, Digest>,
    rows: BTreeMap<String, Digest>,
    wraps: BTreeMap<(Digest, Digest), KeyringWrap>,
    senders: Vec<KeyringSender>,
}

/// What a cold open cost: keyring turns, reads asked and documents answered.
#[derive(Default)]
struct Opened {
    turns: u64,
    reads: u64,
    documents: u64,
}

/// How a cold open ended.
enum Ended {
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
    /// The newest `Key` of `root`'s log, or the one `named`, and the recipients it filed.
    fn key(
        &self,
        root: &Digest,
        named: Option<&str>,
    ) -> Option<([u8; seal::KEY_ID], &KeyringEntry)> {
        self.logs.get(root)?.iter().rev().find_map(|held| {
            match decoded(&held.bytes).ok()?.body.op {
                Op::Key { id, .. } if named.is_none_or(|named| Hex::encode(&id) == named) => {
                    Some((id, held))
                }
                _ => None,
            }
        })
    }

    fn entries(&self, root: &Digest, from: usize, take: usize, spent: &mut u64) -> Option<Value> {
        let held = self.logs.get(root)?;
        let audience = self.rows.values().any(|each| each == root);
        let page: Vec<Value> = held
            .iter()
            .enumerate()
            .skip(from)
            .take(take)
            .filter(|(at, _)| {
                !(audience && *at == FAULTED && matches!(self.fault, Some(Fault::Omitted)))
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
        let Some(wrap) = unhex::<32>(member).and_then(|member| self.wraps.get(&(*root, member)))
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
        let rows: Vec<Value> = held.recipients[from..]
            .iter()
            .take(PAGE + 1)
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
        let done = rows.len() <= PAGE;
        let mut answer = value::Object::with_capacity(2);
        answer.insert(
            "recipients",
            Value::Array(rows.into_iter().take(PAGE).collect()),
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
            self.entries(root, count(read, "from"), PAGE, spent)?,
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
            "entries" => self.entries(&root?, count(read, "from"), count(read, "count"), spent),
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
    writer: &Account,
) -> Result<KeyringSender, String> {
    let holder = key.holder().map_err(fail)?;
    let sender = Key::fresh(entropy).map_err(fail)?;
    let name: [u8; 16] = entropy.bytes();
    let signed = Sender::signed(
        &writer.device,
        entropy,
        root,
        (key.id(), holder.published()),
        &name,
        &sender,
    )
    .map_err(fail)?;
    Ok(KeyringSender {
        root: *root,
        key: *key.id(),
        sender: Hex::encode(sender.id()),
        bytes: encoded(&signed, Sender::encode),
    })
}

/// A reader's cold open of one value the owner sealed in an audience of `members`.
fn opened(members: usize, fault: Option<Fault>) -> Result<Ended, String> {
    let row = "named";
    let mut entropy = Entropy::new([61; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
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
    let envelope = owning.seal((TABLE, row), FIELD, &Value::Null.encode())?;
    let mut senders = held.senders.clone();
    senders.extend(owning.kept().senders);
    for other in &others {
        senders.push(record(&mut entropy, &root, &key, other)?);
    }
    senders.sort_by(|a, b| a.sender.cmp(&b.sender));
    senders.dedup_by(|a, b| a.sender == b.sender);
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
    let paged = Paged {
        fault,
        logs: held.logs.iter().cloned().collect(),
        users,
        rows,
        wraps: held
            .wraps
            .iter()
            .chain(&own.wraps)
            .map(|wrap| ((wrap.root, wrap.member), wrap.clone()))
            .collect(),
        senders,
    };
    let mut device = Sealing::load(&reader.seed, user, own)?;
    Ok(driven(&mut device, &paged, user, members, (row, &envelope)))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let counted = MEMBERS
        .iter()
        .map(|members| match opened(*members, None)? {
            Ended::Opened(each) => Ok(each),
            Ended::Refused(error) => {
                Err(format!("sealer: a cold open at {members} members: {error}"))
            }
            Ended::Stalled(error) => Err(error),
        })
        .collect::<Result<Vec<_>, _>>()?;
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
    // docs/spec/sync/keys.yaml, Split; docs/spec/fields/sealed.yaml, Unkeyed: a page continuing
    // the log past the ring that forges or leaves out an entry splits the log, and the open is
    // refused unheld, never a wait no event ends.
    let mut refused = 0_u64;
    for fault in [Fault::Forged, Fault::Omitted] {
        let ended = match opened(1000, Some(fault))? {
            Ended::Opened(_) => "opened".to_owned(),
            Ended::Refused(error) if error == SPLIT => {
                refused += 1;
                error
            }
            Ended::Refused(error) | Ended::Stalled(error) => error,
        };
        lines.push(format!(
            "sealer: a cold open over a {fault:?} entry: {ended}"
        ));
    }
    lines.push(super::super::gate(
        "sealer: a cold open of a log continued past the ring, an entry forged or missing",
        "refused",
        "faults refused unheld",
        (1, 1),
        (refused, refused),
        "= 2",
        refused == 2,
    ));
    let held = many.turns <= few.turns;
    lines.push(super::super::gate(
        "sealer: a cold open of one sealed name at n members",
        "read",
        "keyring turns",
        (10, 1000),
        (few.turns, many.turns),
        "<= at n",
        held,
    ));
    Ok(held && counted && refused == 2)
}

/// Drives `device`'s cold open of `row` until it opens, answering each keyring subscription only
/// when it is new or changed, as the driver hands them.
fn driven(
    device: &mut Sealing,
    paged: &Paged,
    user: &str,
    members: usize,
    (row, envelope): (&str, &[u8]),
) -> Ended {
    let mut counted = Opened::default();
    let mut standing = BTreeMap::new();
    loop {
        match device.open_online((TABLE, row), FIELD, envelope) {
            Ok(_) => return Ended::Opened(counted),
            Err(error) if error == "loading" => {}
            Err(error) => return Ended::Refused(error),
        }
        if counted.turns >= 64 {
            return Ended::Stalled(format!(
                "sealer: a cold open at {members} members never opened"
            ));
        }
        // docs/spec/sync/remote.yaml, Keyrings: an unchanged subscription keeps its answer.
        let asked = device.reads();
        let fresh: Vec<_> = asked
            .iter()
            .filter(|(key, read)| standing.get(*key) != Some(*read))
            .collect();
        if fresh.is_empty() {
            return Ended::Stalled(format!(
                "sealer: a cold open at {members} members loads with no read to answer"
            ));
        }
        counted.turns += 1;
        counted.reads += fresh.len() as u64;
        let answers = fresh
            .into_iter()
            .filter_map(|(key, read)| {
                Some(remote::KeyringAnswer::Read {
                    key: key.clone(),
                    result: Ok(paged.answer(key, read, user, &mut counted.documents)?),
                })
            })
            .collect();
        device.answer(answers);
        standing = asked;
    }
}
