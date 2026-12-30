//! `bench-core standing oracle|staged <trace.json> [plain]`: the audience fold of `crates/seal` as a
//! port of `lake exe oracle standing` (`lean/Oracle/Standing.lean`, which names the trace's layout),
//! and its staging as a port of `lake exe oracle staged` (`lean/Oracle/Staged.lean`). Each abstract
//! account log and candidate audience entry is signed for real, folded, and printed as the model
//! prints it. `plain` is the control of `oracle`: it drops nobody, printing a dropped account as a
//! member; that of `staged` ends no staging on an entry. `--lent` judges through the component's
//! module (`lent.rs`), and `--asks` prints what each of its entries asked.

#![expect(
    clippy::too_many_lines,
    reason = "a harness: one arm per op a trace draws"
)]

mod lent;

use std::collections::BTreeMap;
use std::process::ExitCode;

use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Seen};
use seal::{
    Audience, Claim, Device, Entropy, Held, History, Invitation, Key, Log, Now, Prior as _,
    Replayed, Request, SealError, Stage,
};
use serde_json::{Value, json};
use value::Digest;

const ACCOUNTS: usize = 4;

type Refused = Box<dyn std::error::Error>;

fn device(account: usize, number: u64) -> Result<Device, SealError> {
    let mut seed = [7; 32];
    seed[..8].copy_from_slice(&u64::try_from(account).unwrap_or(u64::MAX).to_le_bytes());
    seed[8..16].copy_from_slice(&number.to_le_bytes());
    Device::new(&seed)
}

fn rescue(account: usize) -> Result<Device, SealError> {
    device(account, u64::MAX)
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
                    let op = Op::Key {
                        id: *key.id(),
                        recipient: holder.published().clone(),
                        prev: link,
                    };
                    older = Some(key);
                    (signer_of(&seated, None)?, op)
                }
                "seat" if at == 2 => {
                    let held = rescue(number)?;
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
}

impl Held for Read {
    fn account(&self, root: &Digest) -> Option<&dyn History> {
        self.accounts.get(root).map(|log| log as &dyn History)
    }
}

fn pair(value: &Value) -> Result<(usize, u64), Refused> {
    let account = value.get(0).and_then(Value::as_u64).ok_or("an account")?;
    let length = value.get(1).and_then(Value::as_u64).ok_or("a length")?;
    Ok((usize::try_from(account)?, length))
}

/// One sequence's account logs, and the audience log as it is drawn.
struct Room {
    entropy: Entropy,
    accounts: Vec<Account>,
    held: Read,
    entries: Vec<Entry>,
    audience: Option<Audience>,
    older: Option<Key>,
    /// The next `Key`'s generation, where its staging is named before it is drawn.
    ahead: Option<Key>,
}

impl Room {
    fn open(sequence: &Value) -> Result<Self, Refused> {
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
        let mut held = Read::default();
        for account in &accounts {
            held.accounts
                .insert(*account.log.root(), Log::verify(&account.entries)?);
        }
        Ok(Self {
            entropy,
            accounts,
            held,
            entries: Vec::new(),
            audience: None,
            older: None,
            ahead: None,
        })
    }

    fn account(&self, number: usize) -> Result<&Account, Refused> {
        Ok(self.accounts.get(number).ok_or("no such account")?)
    }

    /// The candidate `entry` draws, signed at the log's tip, and the generation a `Key` makes.
    fn draw(&mut self, entry: &Value) -> Result<(Entry, Option<Key>), Refused> {
        let at = self.entries.len();
        let field = |name: &str| entry.get(name).and_then(Value::as_u64).ok_or("an entry");
        let number = usize::try_from(field("account")?)?;
        let signer = device(number, field("device")?)?;
        let own = self.account(number)?;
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
                key: *self.account(number)?.log.root(),
            })
        };
        let invitation = |at: usize| Invitation::new([u8::try_from(at).unwrap_or(u8::MAX); 16]);
        let root = self.entries.first().map(Entry::digest).transpose()?;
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
                    seen: Some(self.account(added)?.seen(length)?),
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
                let invite = self.entries.get(minted).ok_or("an invite")?.digest()?;
                Op::Invited {
                    invite,
                    proof: invitation(minted).prove(&invite, self.account(number)?.log.root())?,
                }
            }
            "key" => {
                let root = root.ok_or("a key before the root")?;
                let key = match self.ahead.take() {
                    Some(key) => key,
                    None => Key::fresh(&mut self.entropy)?,
                };
                let link = self
                    .older
                    .as_ref()
                    .map(|older| seal::link(&mut self.entropy, &root, &key, older))
                    .transpose()?;
                let op = Op::Key {
                    id: *key.id(),
                    recipient: key.holder()?.published().clone(),
                    prev: link,
                };
                keyed = Some(key);
                op
            }
            "anchor" => {
                let names = drawn.get(1).and_then(Value::as_array).ok_or("lengths")?;
                let seen = names
                    .first()
                    .map(|each| {
                        let (number, length) = pair(each)?;
                        let account = self.account(number)?;
                        let at = account.seen(length)?;
                        Ok::<_, Refused>(Anchor {
                            account: *account.log.root(),
                            length: at.length,
                            tip: at.tip,
                        })
                    })
                    .transpose()?;
                Op::Anchor { seen }
            }
            _ => return Err("an op".into()),
        };
        let prev = self.entries.last().map(Entry::digest).transpose()?;
        let entry = Entry::signed(&signer, prev.unwrap_or_default(), Some(anchor), op)?;
        Ok((entry, keyed))
    }

    /// Orders `entry` when the fold takes it and `ordered` does, answering whether the fold took it.
    fn order(
        &mut self,
        (entry, keyed): (Entry, Option<Key>),
        ordered: &mut dyn FnMut(&Audience) -> bool,
    ) -> Result<bool, Refused> {
        let Some(audience) = &mut self.audience else {
            return Ok(match Audience::open(&entry, &self.held) {
                Ok(first) => {
                    self.audience = Some(first);
                    self.entries.push(entry);
                    true
                }
                Err(SealError::Unadmitted(_) | SealError::Forged(_) | SealError::Malformed(_)) => {
                    false
                }
                Err(error) => return Err(error.into()),
            });
        };
        match audience.judge(&entry, &self.held) {
            Ok(moves) => {
                if ordered(audience) {
                    audience.apply(moves);
                    self.older = keyed.or_else(|| self.older.take());
                    self.entries.push(entry);
                }
                Ok(true)
            }
            Err(refusal) => match SealError::from(refusal) {
                SealError::Unadmitted(_)
                | SealError::Forged(_)
                | SealError::Malformed(_)
                | SealError::Limit(_) => Ok(false),
                error => Err(error.into()),
            },
        }
    }

    /// The name of generation `generation`, the first 1, of account `number`'s log.
    fn recipient(&self, number: usize, generation: u64) -> Result<[u8; 32], Refused> {
        let root = self.account(number)?.log.root();
        let log = self.held.accounts.get(root).ok_or("an account log")?;
        Ok(generation
            .checked_sub(1)
            .and_then(|at| u32::try_from(at).ok())
            .and_then(|at| log.generation(at))
            .map_or([0; 32], |(_, recipient)| *recipient))
    }

    /// The generation of account `account`'s log whose public `recipient` names, the first 1.
    fn generation(&self, account: &Digest, recipient: &[u8; 32]) -> Option<u32> {
        let log = self.held.accounts.get(account)?;
        (0..=log.newest()?)
            .find(|at| {
                log.generation(*at)
                    .is_some_and(|(_, held)| held == recipient)
            })
            .map(|at| at + 1)
    }

    /// Each account's standing, place and the generation of its recipient there, then the count of
    /// admitted accounts, `shaken`, `killed` and the fallen accounts.
    fn state(&self, plain: bool) -> Result<Value, Refused> {
        let audience = self.audience.as_ref().ok_or("a fold")?;
        let mut state: Vec<Value> = self
            .accounts
            .iter()
            .map(|each| {
                let account = each.log.root();
                let now = audience.now(account).map(|now| match now {
                    Now::Dropped if !plain => "dropped",
                    Now::Member | Now::Dropped => "member",
                    Now::Gone => "gone",
                });
                let recipient = audience
                    .latest_recipient(account)
                    .and_then(|recipient| self.generation(account, recipient));
                json!([now, audience.place(account), recipient])
            })
            .collect();
        state.push(json!(audience.count()));
        state.push(json!(audience.shaken()));
        state.push(json!(audience.killed()));
        let fallen: Vec<usize> = (0..)
            .zip(&self.accounts)
            .filter(|(_, each)| audience.fallen(each.log.root()))
            .map(|(number, _)| number)
            .collect();
        state.push(json!(fallen));
        Ok(Value::Array(state))
    }
}

/// What judges a sequence's entries: the whole fold, or the module over the rows it asks.
#[derive(Clone, Copy)]
enum Port {
    Whole,
    Lent,
    /// The module, printing what each entry asked in place of what it answered.
    Asks,
}

/// Folds one sequence, `verdicts` gaining each candidate's and `states` each account's standing
/// after each admitted one.
fn fold(
    sequence: &Value,
    plain: bool,
    verdicts: &mut Vec<Value>,
    states: &mut Vec<Value>,
) -> Result<(), Refused> {
    let mut room = Room::open(sequence)?;
    for entry in sequence
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("entries")?
    {
        let drawn = room.draw(entry)?;
        if room.order(drawn, &mut |_| true)? {
            verdicts.push(json!("admitted"));
            states.push(room.state(plain)?);
        } else {
            verdicts.push(json!("refused"));
        }
    }
    Ok(())
}

/// A step of a staged trace that is no entry.
enum Step {
    Open,
    File(usize, u64),
    Mark(usize),
    Node(u32),
    Key,
    Heal(usize, [Vec<usize>; 3]),
}

impl Step {
    fn decode(step: &Value) -> Option<Result<Self, Refused>> {
        let step = step.as_array()?;
        let number = |at: usize| {
            step.get(at)
                .and_then(Value::as_u64)
                .ok_or("a step's number")
        };
        let account = |at: usize| Ok::<_, Refused>(usize::try_from(number(at)?)?);
        let accounts = |at: usize| {
            step.get(at)
                .and_then(Value::as_array)
                .ok_or("a step's accounts")?
                .iter()
                .map(|each| Ok(usize::try_from(each.as_u64().ok_or("an account")?)?))
                .collect::<Result<Vec<usize>, Refused>>()
        };
        Some((|| {
            Ok(match step.first().and_then(Value::as_str) {
                Some("open") => Self::Open,
                Some("file") => Self::File(account(1)?, number(2)?),
                Some("mark") => Self::Mark(account(1)?),
                Some("claim") => Self::Node(u32::try_from(number(1)?)?),
                Some("key") => Self::Key,
                Some("heal") => Self::Heal(account(1)?, [accounts(2)?, accounts(3)?, accounts(4)?]),
                _ => return Err("a step".into()),
            })
        })())
    }
}

fn shown(live: bool, claims: u32) -> Value {
    if live {
        json!(["live", claims])
    } else {
        json!(["ended"])
    }
}

impl Room {
    fn roots(&self, numbers: &[usize]) -> Result<Vec<Digest>, Refused> {
        numbers
            .iter()
            .map(|number| Ok(*self.account(*number)?.log.root()))
            .collect()
    }

    fn folded(&self) -> Result<&Audience, Refused> {
        Ok(self.audience.as_ref().ok_or("a fold")?)
    }

    /// Who stands as the marks alone answer it.
    fn marked(&self) -> Result<Value, Refused> {
        let audience = self.folded()?;
        let marked = self.accounts.iter().map(|each| {
            audience
                .marked(each.log.root())
                .map_or_else(|| json!("unsettled"), |stands| json!(stands))
        });
        Ok(Value::Array(marked.collect()))
    }
}

/// Stages one sequence, `lines` gaining each step's answer and the staging after it.
fn stage(sequence: &Value, plain: bool, lines: &mut Vec<Value>) -> Result<(), Refused> {
    let mut room = Room::open(sequence)?;
    let opened = |length: usize| {
        let base = if plain {
            u32::MAX
        } else {
            u32::try_from(length)?
        };
        Ok::<_, Refused>(Stage::opened(base))
    };
    let mut stage = opened(0)?;
    let mut claims: BTreeMap<Digest, Claim> = BTreeMap::new();
    for step in sequence
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("steps")?
    {
        let mut answer = serde_json::Map::new();
        match Step::decode(step).transpose()? {
            Some(Step::Open) => {
                stage = opened(room.entries.len())?;
                claims.clear();
            }
            Some(named @ (Step::File(..) | Step::Mark(_))) => {
                let claim = match named {
                    Step::File(number, generation) => Claim::Wrap(
                        *room.account(number)?.log.root(),
                        room.recipient(number, generation)?,
                    ),
                    Step::Mark(number) => Claim::Mark(*room.account(number)?.log.root()),
                    _ => return Err("a claim".into()),
                };
                let account = *claim.account().ok_or("a claim of an account")?;
                let filed = stage
                    .claim(room.folded()?, None, &claim, claims.get(&account))
                    .map_err(SealError::from)?;
                answer.insert(
                    "filed".to_owned(),
                    json!(filed.is_some_and(|next| next != stage)),
                );
                if let Some(next) = filed {
                    stage = next;
                    claims.insert(account, claim);
                }
            }
            Some(Step::Node(node)) => {
                let audience = room.audience.as_mut().ok_or("a fold")?;
                let claimed = match audience.claim_node(node, &room.held) {
                    Ok(moved) => moved,
                    Err(refusal) => match SealError::from(refusal) {
                        SealError::Unadmitted(_) => false,
                        error => return Err(error.into()),
                    },
                };
                answer.insert("claimed".to_owned(), json!(claimed));
            }
            Some(Step::Key) => {
                answer.insert(
                    "ordered".to_owned(),
                    json!(stage.keys(room.folded()?, None)),
                );
            }
            Some(Step::Heal(length, [carried, left, fell])) => {
                let at =
                    Audience::verify(room.entries.get(..length).ok_or("a prefix")?, &room.held)?;
                let past = room.entries.get(length..).ok_or("a tail")?;
                let ordered = Replayed { at: &at, past }
                    .ordered(
                        &room.roots(&carried)?,
                        &room.roots(&left)?,
                        &room.roots(&fell)?,
                    )
                    .map_err(SealError::from)?;
                answer.insert("ordered".to_owned(), json!(ordered));
            }
            None => {
                let drawn = room.draw(step)?;
                let key = matches!(drawn.0.body.op, Op::Key { .. });
                let before = room.entries.len();
                let admitted =
                    room.order(drawn, &mut |audience| !key || stage.keys(audience, None))?;
                let verdict = if admitted { "admitted" } else { "refused" };
                answer.insert("verdict".to_owned(), json!(verdict));
                if key {
                    answer.insert("ordered".to_owned(), json!(room.entries.len() != before));
                }
            }
        }
        let live = room
            .audience
            .as_ref()
            .is_some_and(|audience| stage.live(audience));
        answer.insert("stage".to_owned(), shown(live, stage.claims));
        answer.insert("stood".to_owned(), room.marked()?);
        lines.push(Value::Object(answer));
    }
    Ok(())
}

fn read(path: &str) -> Result<Vec<Value>, Refused> {
    let trace: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(trace.as_array().ok_or("a trace")?.clone())
}

fn folded(path: &str, plain: bool, port: Port) -> Result<(), Refused> {
    for sequence in &read(path)? {
        let name = sequence.get("name").cloned().unwrap_or_default();
        let (mut verdicts, mut states) = (Vec::new(), Vec::new());
        let mut asks = Vec::new();
        let folded = match port {
            Port::Whole => fold(sequence, plain, &mut verdicts, &mut states),
            Port::Lent => lent::fold(sequence, plain, &mut verdicts, &mut states, None),
            Port::Asks => lent::fold(sequence, plain, &mut verdicts, &mut states, Some(&mut asks)),
        };
        let line = match folded {
            Ok(()) if matches!(port, Port::Asks) => {
                json!({ "name": name, "asks": asks, "verdicts": verdicts })
            }
            Ok(()) => json!({ "name": name, "states": states, "verdicts": verdicts }),
            Err(error) => {
                json!({ "name": name, "error": error.to_string(), "states": states, "verdicts": verdicts })
            }
        };
        println!("{line}");
    }
    Ok(())
}

fn staged(path: &str, plain: bool, port: Port) -> Result<(), Refused> {
    for sequence in &read(path)? {
        let name = sequence.get("name").cloned().unwrap_or_default();
        let mut steps = Vec::new();
        let mut asks = Vec::new();
        let staged = match port {
            Port::Whole => stage(sequence, plain, &mut steps),
            Port::Lent => lent::stage(sequence, plain, &mut steps, None),
            Port::Asks => lent::stage(sequence, plain, &mut steps, Some(&mut asks)),
        };
        let line = match staged {
            Ok(()) if matches!(port, Port::Asks) => json!({ "name": name, "asks": asks }),
            Ok(()) => json!({ "name": name, "steps": steps }),
            Err(error) => json!({ "name": name, "error": error.to_string(), "steps": steps }),
        };
        println!("{line}");
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (mut port, mut plain, mut named) = (Port::Whole, false, Vec::new());
    for arg in args {
        match arg.as_str() {
            "--lent" => port = Port::Lent,
            "--asks" => port = Port::Asks,
            "plain" => plain = true,
            other => named.push(other),
        }
    }
    let outcome = match named[..] {
        ["oracle", path] => folded(path, plain, port),
        ["staged", path] => staged(path, plain, port),
        _ => Err("usage: bench-core standing oracle|staged <trace.json> [plain] [--lent]".into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
