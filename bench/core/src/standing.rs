//! `bench-core standing oracle <trace.json> [plain]`: the audience fold of `crates/seal` as a port of
//! `lake exe oracle standing` (`lean/Oracle/Standing.lean`, which names the trace's layout). Each
//! abstract account log and candidate audience entry is signed for real, folded, and printed as the
//! model prints it. `plain` is the control: it drops nobody, printing a dropped account as a member.

#![expect(
    clippy::too_many_lines,
    reason = "a harness: one arm per op a trace draws"
)]

use std::collections::BTreeMap;
use std::process::ExitCode;

use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Seen};
use seal::{
    Audience, Device, Entropy, Held, Invitation, KEY_ID, Key, Log, Now, Recipient, Request,
    SealError,
};
use serde_json::{Value, json};
use value::Digest;

const ACCOUNTS: usize = 4;

type Refused = Box<dyn std::error::Error>;

fn device(account: usize, number: u64) -> Result<Device, SealError> {
    let mut seed = [7; 32];
    seed[0] = u8::try_from(account).unwrap_or(u8::MAX);
    seed[1] = u8::try_from(number).unwrap_or(u8::MAX);
    Device::new(&seed)
}

fn rescue(account: usize) -> Result<Device, SealError> {
    device(account, u64::from(u8::MAX))
}

struct Account {
    entries: Vec<Entry>,
    digests: Vec<Digest>,
    log: Log,
}

impl Account {
    /// The log `ops` draws, each op one entry, so a length is the model's.
    fn drawn(number: usize, ops: &[Value], entropy: &mut Entropy) -> Result<Self, Refused> {
        let first = device(number, 0)?;
        let root_entry = Entry::signed(
            &first,
            [0; 32],
            None,
            Op::Root {
                name: Name::Account {
                    user: format!("u{number}"),
                },
                member: Member {
                    kind: Kind::Device,
                    key: first.key(),
                },
                public: Some(first.holder().published().clone()),
            },
        )?;
        let root = root_entry.digest()?;
        let mut account = Self {
            log: Log::open(&root_entry)?,
            digests: vec![root],
            entries: vec![root_entry],
        };
        let mut members: BTreeMap<[u8; 32], (Kind, [u8; 32])> =
            BTreeMap::from([(first.key(), (Kind::Device, *first.holder().public()))]);
        let mut seated = BTreeMap::from([(0, first)]);
        let mut older: Option<Key> = None;
        for (at, op) in ops.iter().enumerate().skip(1) {
            let kind = op.get(0).and_then(Value::as_str).ok_or("an account op")?;
            let number_of = || op.get(1).and_then(Value::as_u64).ok_or("a device");
            let signer_of = |seated: &BTreeMap<u64, Device>, but: Option<u64>| {
                seated
                    .iter()
                    .find(|(each, _)| Some(**each) != but)
                    .map(|(_, held)| held.key())
                    .ok_or("a seated device")
            };
            let (signer, signs) = match kind {
                "rotate" => {
                    let key = Key::fresh(entropy)?;
                    let holder = key.holder()?;
                    let link = older
                        .as_ref()
                        .map(|older| seal::link(entropy, &root, &key, older))
                        .transpose()?;
                    let enrolled: Vec<(Member, [u8; 32])> = members
                        .iter()
                        .map(|(key, (kind, recipient))| {
                            (
                                Member {
                                    kind: *kind,
                                    key: *key,
                                },
                                *recipient,
                            )
                        })
                        .collect();
                    let op = Op::Key {
                        id: *key.id(),
                        recipient: holder.published().clone(),
                        members: seal::enrolled(&enrolled)?,
                        prev: link,
                    };
                    older = Some(key);
                    (signer_of(&seated, None)?, op)
                }
                "seat" if at == 2 => {
                    let held = rescue(number)?;
                    members.insert(held.key(), (Kind::Recovery, *held.holder().public()));
                    let op = Op::Add {
                        member: Member {
                            kind: Kind::Recovery,
                            key: held.key(),
                        },
                        seen: None,
                        via: Vec::new(),
                        public: Some(held.holder().published().clone()),
                    };
                    (signer_of(&seated, None)?, op)
                }
                "seat" => {
                    let added = device(number, number_of()?)?;
                    let proof = Request::new(&added, &root)?.proof(&root)?;
                    let signer = signer_of(&seated, None)?;
                    members.insert(added.key(), (Kind::Device, *added.holder().public()));
                    let op = Op::Approved {
                        member: added.key(),
                        proof,
                        public: added.holder().published().clone(),
                    };
                    seated.insert(number_of()?, added);
                    (signer, op)
                }
                "dismiss" => {
                    let gone = number_of()?;
                    let signer = signer_of(&seated, Some(gone))?;
                    let held = seated.remove(&gone).ok_or("a device to dismiss")?;
                    members.remove(&held.key());
                    let op = Op::Remove {
                        member: Member {
                            kind: Kind::Device,
                            key: held.key(),
                        },
                    };
                    (signer, op)
                }
                "reset" => {
                    let kept = device(number, number_of()?)?;
                    let recovery = rescue(number)?;
                    members = BTreeMap::from([
                        (
                            recovery.key(),
                            (Kind::Recovery, *recovery.holder().public()),
                        ),
                        (kept.key(), (Kind::Device, *kept.holder().public())),
                    ]);
                    let op = Op::Reset {
                        keep: kept.key(),
                        public: kept.holder().published().clone(),
                    };
                    seated = BTreeMap::from([(number_of()?, kept)]);
                    (recovery.key(), op)
                }
                _ => return Err("an account op".into()),
            };
            let signer = Self::signer(number, signer)?;
            let prev = *account.digests.last().ok_or("a root")?;
            let entry = Entry::signed(&signer, prev, None, signs)?;
            account.digests.push(entry.digest()?);
            account.entries.push(entry);
            account.log.extend(&account.entries)?;
        }
        Ok(account)
    }

    /// The device of this account holding `key`, dismissed or not.
    fn signer(number: usize, key: [u8; 32]) -> Result<Device, Refused> {
        let held = (0..3)
            .map(|each| device(number, each))
            .chain([rescue(number)])
            .find(|held| held.as_ref().is_ok_and(|held| held.key() == key));
        Ok(held.ok_or("a signer")??)
    }

    fn seen(&self, length: u64) -> Result<Seen, Refused> {
        let at = usize::try_from(length)?.checked_sub(1).ok_or("a length")?;
        Ok(Seen {
            length: u32::try_from(length)?,
            tip: *self.digests.get(at).ok_or("a length past the log")?,
        })
    }
}

#[derive(Default)]
struct Read {
    accounts: BTreeMap<Digest, Log>,
    rows: BTreeMap<[u8; KEY_ID], Vec<Recipient>>,
}

impl Held for Read {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.rows.get(key).map(Vec::as_slice)
    }

    fn holders(&self, _device: &[u8; 32]) -> Vec<Digest> {
        Vec::new()
    }
}

fn pair(value: &Value) -> Result<(usize, u64), Refused> {
    let account = value.get(0).and_then(Value::as_u64).ok_or("an account")?;
    let length = value.get(1).and_then(Value::as_u64).ok_or("a length")?;
    Ok((usize::try_from(account)?, length))
}

/// Folds one sequence, `verdicts` gaining each candidate's and `states` each account's standing
/// after each admitted one.
fn fold(
    sequence: &Value,
    plain: bool,
    verdicts: &mut Vec<Value>,
    states: &mut Vec<Value>,
) -> Result<(), Refused> {
    let mut entropy = Entropy::new([3; 32]);
    let logs = sequence
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or("account logs")?;
    let mut accounts = Vec::with_capacity(ACCOUNTS);
    for (number, ops) in logs.iter().enumerate() {
        let ops = ops.as_array().ok_or("an account log")?;
        accounts.push(Account::drawn(number, ops, &mut entropy)?);
    }
    let roots: Vec<Digest> = accounts.iter().map(|each| *each.log.root()).collect();
    let mut held = Read::default();
    for account in &accounts {
        held.accounts
            .insert(*account.log.root(), Log::verify(&account.entries)?);
    }
    let account_of = |number: usize| accounts.get(number).ok_or("no such account");
    let mut entries: Vec<Entry> = Vec::new();
    let mut audience: Option<Audience> = None;
    let mut older: Option<Key> = None;
    for entry in sequence
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("entries")?
    {
        let at = entries.len();
        let field = |name: &str| entry.get(name).and_then(Value::as_u64).ok_or("an entry");
        let number = usize::try_from(field("account")?)?;
        let signer = device(number, field("device")?)?;
        let own = account_of(number)?;
        let seen = own.seen(field("len")?)?;
        let anchor = Anchor {
            account: *own.log.root(),
            length: seen.length,
            tip: seen.tip,
        };
        let drawn = entry.get("op").ok_or("an op")?;
        let kind = drawn.get(0).and_then(Value::as_str).ok_or("an op")?;
        let target = || {
            let number = drawn.get(1).and_then(Value::as_u64).ok_or("a target")?;
            Ok::<_, Refused>(usize::try_from(number)?)
        };
        let member = |number: usize| {
            Ok::<_, Refused>(Member {
                kind: Kind::Account,
                key: *account_of(number)?.log.root(),
            })
        };
        let invitation = |at: usize| Invitation::new([u8::try_from(at).unwrap_or(u8::MAX); 16]);
        let root = entries.first().map(Entry::digest).transpose()?;
        let mut keyed = None;
        let op = match kind {
            "root" => Op::Root {
                name: Name::Row {
                    table: "spaces".to_owned(),
                    row: "one".to_owned(),
                    keyed: true,
                },
                member: member(number)?,
                public: None,
            },
            "add" => {
                let added = target()?;
                let length = drawn.get(2).and_then(Value::as_u64).ok_or("a length")?;
                Op::Add {
                    member: member(added)?,
                    seen: Some(account_of(added)?.seen(length)?),
                    via: Vec::new(),
                    public: None,
                }
            }
            "remove" => Op::Remove {
                member: member(target()?)?,
            },
            "invite" => {
                let invitation = invitation(at);
                Op::Invite {
                    key: invitation.key()?,
                    recipient: invitation.holder()?.published().clone(),
                }
            }
            "invited" => {
                let minted = target()?;
                let invite = entries.get(minted).ok_or("an invite")?.digest()?;
                Op::Invited {
                    invite,
                    proof: invitation(minted).prove(&invite, account_of(number)?.log.root())?,
                }
            }
            "key" => {
                let root = root.ok_or("a key before the root")?;
                let key = Key::fresh(&mut entropy)?;
                let link = older
                    .as_ref()
                    .map(|older| seal::link(&mut entropy, &root, &key, older))
                    .transpose()?;
                let mut rows = Vec::new();
                for each in drawn.get(1).and_then(Value::as_array).ok_or("wraps")? {
                    let (number, length) = pair(each)?;
                    rows.push(Recipient {
                        member: member(number)?,
                        seen: account_of(number)?.seen(length)?,
                    });
                }
                rows.sort_by_key(|row| row.member.key);
                let op = Op::Key {
                    id: *key.id(),
                    recipient: key.holder()?.published().clone(),
                    members: seal::committed(&rows)?,
                    prev: link,
                };
                held.rows.insert(*key.id(), rows);
                keyed = Some(key);
                op
            }
            "anchor" => Op::Anchor,
            _ => return Err("an op".into()),
        };
        let prev = entries.last().map(Entry::digest).transpose()?;
        entries.push(Entry::signed(
            &signer,
            prev.unwrap_or_default(),
            Some(anchor),
            op,
        )?);
        let taken = match &mut audience {
            Some(audience) => audience.extend(&entries, &held),
            None => Audience::verify(&entries, &held).map(|first| audience = Some(first)),
        };
        match taken {
            Ok(()) => {}
            Err(SealError::Unadmitted(_) | SealError::Forged(_)) => {
                entries.pop();
                verdicts.push(json!("refused"));
                continue;
            }
            Err(error) => return Err(error.into()),
        }
        verdicts.push(json!("admitted"));
        older = keyed.or(older);
        let audience = audience.as_ref().ok_or("a fold")?;
        let state: Vec<Value> = roots
            .iter()
            .map(|account| {
                let now = audience.now(account).map(|now| match now {
                    Now::Dropped if !plain => "dropped",
                    Now::Member | Now::Dropped => "member",
                    Now::Gone => "gone",
                });
                let recipient = audience.latest_recipient(account).and_then(|recipient| {
                    let log = held.accounts.get(account)?;
                    let newest = log.newest()?;
                    (0..=newest)
                        .find(|at| {
                            log.generation(*at)
                                .is_some_and(|(_, held)| held == recipient)
                        })
                        .map(|at| at + 1)
                });
                json!([now, audience.place(account), recipient])
            })
            .collect();
        states.push(Value::Array(state));
    }
    Ok(())
}

fn folded(path: &str, plain: bool) -> Result<(), Refused> {
    let trace: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    for sequence in trace.as_array().ok_or("a trace")? {
        let name = sequence.get("name").cloned().unwrap_or_default();
        let (mut verdicts, mut states) = (Vec::new(), Vec::new());
        let line = match fold(sequence, plain, &mut verdicts, &mut states) {
            Ok(()) => json!({ "name": name, "states": states, "verdicts": verdicts }),
            Err(error) => {
                json!({ "name": name, "error": error.to_string(), "states": states, "verdicts": verdicts })
            }
        };
        println!("{line}");
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let outcome = match args {
        [verb, path] if verb == "oracle" => folded(path, false),
        [verb, path, control] if verb == "oracle" && control == "plain" => folded(path, true),
        _ => Err("usage: bench-core standing oracle <trace.json> [plain]".into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
