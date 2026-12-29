//! `--lent`: the module's port. The rows are kept here as the deployment keeps them, each call lends
//! only what the module asks, through its bytes, and the lines are the other ports'. `--asks` prints
//! what each entry asked instead.

use std::collections::{BTreeMap, BTreeSet};

use seal::component::{Answer, Call, Head, Put, Ref, Refused, Row, Tenure, served, staging};
use seal::layout::{Entry, Op};
use seal::{Key, Now, Stage};
use serde_json::{Value, json};
use value::{Digest, Writer};

use super::{Refused as Failed, Room, shown};

struct NodeRow {
    account: Digest,
    device: [u8; 32],
    rests: u32,
    alive: bool,
    row: Vec<u8>,
}

#[derive(Default)]
struct AccountRows {
    entries: Vec<Entry>,
    tenures: BTreeMap<([u8; 32], u64), Tenure>,
}

/// An account's standing, place and recipient there.
type Stood = (Option<Now>, u32, Option<[u8; 32]>);

#[derive(Default)]
struct Store {
    head: Option<Head>,
    standings: BTreeMap<Digest, Vec<u8>>,
    nodes: BTreeMap<u32, NodeRow>,
    invites: BTreeMap<Digest, Vec<u8>>,
    ids: BTreeSet<[u8; 16]>,
    names: BTreeSet<[u8; 32]>,
    stagings: BTreeMap<[u8; 16], Stage>,
    wrapped: BTreeMap<([u8; 16], Digest), [u8; 32]>,
    accounts: BTreeMap<Digest, AccountRows>,
    /// The last call's rounds, refs asked and rows lent.
    asked: (usize, usize, usize),
}

fn bytes(write: &dyn Fn(&mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    write(&mut out);
    out.finish()
}

fn encoded(entry: &Entry) -> Vec<u8> {
    bytes(&|out| entry.encode(out))
}

impl Store {
    fn open(room: &Room) -> Result<Self, Failed> {
        let mut store = Self::default();
        for account in &room.accounts {
            let of = *account.log.root();
            store.accounts.entry(of).or_default();
            for (at, entry) in (0..).zip(&account.entries) {
                let held = store.accounts.entry(of).or_default();
                let open = held
                    .tenures
                    .values()
                    .filter(|held| held.until == u64::MAX)
                    .copied()
                    .collect();
                held.entries.push(entry.clone());
                let call = Call::Account {
                    entry: encoded(entry),
                    at,
                    open,
                };
                let Answer::Tenures(written) = store.call(&call)? else {
                    return Err("an account entry's tenures".into());
                };
                let held = store.accounts.entry(of).or_default();
                held.tenures
                    .extend(written.into_iter().map(|row| ((row.device, row.from), row)));
            }
        }
        Ok(store)
    }

    fn nodes(&self, of: &dyn Fn(&NodeRow) -> bool) -> Vec<Vec<u8>> {
        self.nodes
            .values()
            .filter(|node| node.alive && of(node))
            .map(|node| node.row.clone())
            .collect()
    }

    fn rows(&self, of: Ref) -> Vec<Vec<u8>> {
        let one = |row: Option<Vec<u8>>| row.into_iter().collect::<Vec<_>>();
        let account = |root: Digest| self.accounts.get(&root);
        let tenures = |root: Digest, of: &dyn Fn(&Tenure) -> bool| {
            account(root)
                .into_iter()
                .flat_map(|held| held.tenures.values())
                .filter(|held| of(held))
                .map(|held| bytes(&|out| held.encode(out)))
                .collect::<Vec<_>>()
        };
        match of {
            Ref::Fold(Row::Member(account)) => one(self.standings.get(&account).cloned()),
            Ref::Fold(Row::Node(at)) => one(self.nodes.get(&at).map(|node| node.row.clone())),
            Ref::Fold(Row::Signed(account, device, rests)) => self
                .nodes(&|node| (node.account, node.device, node.rests) == (account, device, rests)),
            Ref::Fold(Row::SignedBy(account, device)) => {
                self.nodes(&|node| (node.account, node.device) == (account, device))
            }
            Ref::Fold(Row::Under(under)) => self.nodes(&|node| node.rests == under),
            Ref::Fold(Row::Invite(invite)) => one(self.invites.get(&invite).cloned()),
            Ref::Fold(Row::Id(id)) => one(self.ids.contains(&id).then(|| vec![1])),
            Ref::Fold(Row::Name(name)) => one(self.names.contains(&name).then(|| vec![1])),
            Ref::Entry(root, length) => one(account(root)
                .and_then(|held| held.entries.get((length as usize).checked_sub(1)?))
                .map(encoded)),
            Ref::Tenure(root, device, length) => tenures(root, &|held| {
                held.device == device && held.from < u64::from(length)
            })
            .pop()
            .into_iter()
            .collect(),
            Ref::Dismissed(root, after, before) => tenures(root, &|held| {
                (u64::from(after)..u64::from(before)).contains(&held.until)
            }),
            Ref::Recipient(root, length) => one(account(root).and_then(|held| {
                held.entries
                    .iter()
                    .take(length as usize)
                    .rev()
                    .find_map(|entry| match &entry.body.op {
                        Op::Key { recipient, .. } => Some(seal::named(recipient).to_vec()),
                        _ => None,
                    })
            })),
            Ref::Succeeded(_) | Ref::Removes(..) => Vec::new(),
            Ref::Stagings => self
                .stagings
                .iter()
                .filter(|(_, stage)| matches!(stage, Stage::Live(_)))
                .map(|(id, stage)| staging(id, *stage))
                .collect(),
            Ref::Stage(id) => one(self.stagings.get(&id).map(|stage| staging(&id, *stage))),
            Ref::Wrapped(id, account) => {
                one(self.wrapped.get(&(id, account)).map(|to| to.to_vec()))
            }
        }
    }

    /// Makes `call` until the module asks no more, each time with every row it asked so far.
    fn call(&mut self, call: &Call) -> Result<Answer, Failed> {
        let mut lent: Vec<(Ref, Vec<Vec<u8>>)> = Vec::new();
        let mut rounds = 1;
        loop {
            match Answer::decode(&served(&call.encode(&lent)))? {
                Answer::Asks(asks) => {
                    if asks.iter().any(|of| lent.iter().any(|(had, _)| had == of)) {
                        return Err("a row asked twice".into());
                    }
                    lent.extend(asks.into_iter().map(|of| (of, self.rows(of))));
                    rounds += 1;
                }
                answer => {
                    let rows = lent.iter().map(|(_, rows)| rows.len()).sum();
                    self.asked = (rounds, lent.len(), rows);
                    return Ok(answer);
                }
            }
        }
    }

    fn write(&mut self, put: Vec<Put>, out: &[u32], ends: bool) {
        for row in put {
            match row {
                Put::Member { account, row } => {
                    self.standings.insert(account, row);
                }
                Put::Node {
                    at,
                    account,
                    device,
                    rests,
                    alive,
                    row,
                } => {
                    let node = NodeRow {
                        account,
                        device,
                        rests,
                        alive,
                        row,
                    };
                    self.nodes.insert(at, node);
                }
                Put::Invite { entry, row } => {
                    self.invites.insert(entry, row);
                }
                Put::Stage { id, stage } => {
                    if ends || stage != Stage::Tainted {
                        self.stagings.insert(id, stage);
                    }
                }
            }
        }
        for at in out {
            self.nodes.remove(at);
        }
    }

    /// Judges `entry`; writes what an ordered one changes.
    fn judge(
        &mut self,
        entry: &Entry,
        wraps: Vec<(Digest, [u8; 32])>,
        ends: bool,
    ) -> Result<Option<Refused>, Failed> {
        let call = Call::Judge {
            head: self.head.clone(),
            entry: encoded(entry),
            wraps,
        };
        match self.call(&call)? {
            Answer::Ordered { head, put, out } => {
                self.head = Some(*head);
                self.write(put, &out, ends);
                if let Op::Key { id, recipient, .. } = &entry.body.op {
                    self.ids.insert(*id);
                    self.names.insert(seal::named(recipient));
                }
                Ok(None)
            }
            Answer::Refused(refused @ (Refused::Invalid(_) | Refused::Unstaged)) => {
                Ok(Some(refused))
            }
            Answer::Refused(refused) => Err(format!("refused {refused:?}").into()),
            _ => Err("a judgement's answer".into()),
        }
    }

    fn standing(&mut self, account: Digest) -> Result<Stood, Failed> {
        let head = self.head.clone().ok_or("a head")?;
        let asked = self.asked;
        let answer = self.call(&Call::Stands { head, account })?;
        self.asked = asked;
        match answer {
            Answer::Stands {
                now,
                place,
                recipient,
                ..
            } => Ok((now, place, recipient)),
            _ => Err("a standing's answer".into()),
        }
    }

    /// The nodes of the longest chain of nodes.
    fn depth(&self) -> usize {
        let above = |mut at: u32| {
            std::iter::from_fn(|| {
                let node = self.nodes.get(&at)?;
                at = node.rests;
                Some(())
            })
            .count()
        };
        self.nodes.keys().map(|at| above(*at)).max().unwrap_or(0)
    }
}

fn counted(store: &Store, entry: &Entry, at: usize) -> Value {
    let (rounds, refs, rows) = store.asked;
    let kind = format!("{:?}", entry.body.op);
    let kind = kind.split([' ', '(', '{']).next().unwrap_or_default();
    json!({ "at": at, "op": kind, "rounds": rounds, "refs": refs, "rows": rows, "depth": store.depth() })
}

fn state(room: &Room, store: &mut Store, plain: bool) -> Result<Value, Failed> {
    let mut state = Vec::new();
    for account in &room.accounts {
        let of = *account.log.root();
        let (now, place, recipient) = store.standing(of)?;
        let now = now.map(|now| match now {
            Now::Dropped if !plain => "dropped",
            Now::Member | Now::Dropped => "member",
            Now::Gone => "gone",
        });
        let recipient = recipient.and_then(|recipient| room.generation(&of, &recipient));
        state.push(json!([now, place, recipient]));
    }
    state.push(json!(store.head.as_ref().map(|head| head.count)));
    Ok(Value::Array(state))
}

/// As `fold`, through the module: a `Key`'s call carries a wrap for every member.
pub(super) fn fold(
    sequence: &Value,
    plain: bool,
    verdicts: &mut Vec<Value>,
    states: &mut Vec<Value>,
    asks: Option<&mut Vec<Value>>,
) -> Result<(), Failed> {
    let mut room = Room::open(sequence)?;
    let mut store = Store::open(&room)?;
    let mut counts = asks;
    for drawn in sequence
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("entries")?
    {
        let (entry, keyed) = room.draw(drawn)?;
        let mut wraps = Vec::new();
        if matches!(entry.body.op, Op::Key { .. }) && store.head.is_some() {
            for account in &room.accounts {
                let of = *account.log.root();
                if let (Some(Now::Member), _, Some(recipient)) = store.standing(of)? {
                    wraps.push((of, recipient));
                }
            }
        }
        let refused = store.judge(&entry, wraps, true)?;
        if let Some(counts) = counts.as_deref_mut() {
            counts.push(counted(&store, &entry, room.entries.len()));
        }
        match refused {
            None => {
                room.older = keyed.or_else(|| room.older.take());
                room.entries.push(entry);
                verdicts.push(json!("admitted"));
                if counts.is_none() {
                    states.push(state(&room, &mut store, plain)?);
                }
            }
            Some(Refused::Unstaged) => return Err("a key its wraps did not complete".into()),
            Some(_) => verdicts.push(json!("refused")),
        }
    }
    Ok(())
}

/// As `stage`, through the module: the staging is the next `Key`'s.
pub(super) fn stage(
    sequence: &Value,
    plain: bool,
    lines: &mut Vec<Value>,
    mut counts: Option<&mut Vec<Value>>,
) -> Result<(), Failed> {
    let mut room = Room::open(sequence)?;
    let mut store = Store::open(&room)?;
    let mut id = room.ahead()?;
    store.stagings.insert(id, Stage::Live(0));
    let held = |store: &Store, id: &[u8; 16]| {
        let stage = store.stagings.get(id).copied().unwrap_or(Stage::Tainted);
        let wraps = match stage {
            Stage::Live(wraps) => wraps as usize,
            _ => 0,
        };
        shown(stage, wraps)
    };
    for step in sequence
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("steps")?
    {
        if step.is_array() {
            let number = step.get(1).and_then(Value::as_u64).ok_or("an account")?;
            let number = usize::try_from(number)?;
            let generation = step.get(2).and_then(Value::as_u64).ok_or("a generation")?;
            let account = *room.account(number)?.log.root();
            let recipient = room.recipient(number, generation)?;
            let call = Call::File {
                head: store.head.clone().ok_or("a head")?,
                id,
                wraps: vec![(account, recipient)],
            };
            let moved = match store.call(&call)? {
                Answer::Filed { stage, .. } => {
                    store.wrapped.insert((id, account), recipient);
                    store.stagings.insert(id, stage) != Some(stage)
                }
                Answer::Refused(Refused::Invalid(_)) => false,
                _ => return Err("a page's answer".into()),
            };
            lines.push(json!({ "filed": moved, "stage": held(&store, &id) }));
            continue;
        }
        let (entry, keyed) = room.draw(step)?;
        let key = matches!(entry.body.op, Op::Key { .. });
        let refused = store.judge(&entry, Vec::new(), !plain)?;
        if let Some(counts) = counts.as_deref_mut() {
            counts.push(counted(&store, &entry, room.entries.len()));
        }
        let ordered = refused.is_none();
        let admitted = matches!(refused, None | Some(Refused::Unstaged));
        if ordered {
            room.older = keyed.or_else(|| room.older.take());
            room.entries.push(entry);
        } else {
            room.ahead = keyed.or_else(|| room.ahead.take());
        }
        if key && ordered {
            id = room.ahead()?;
            store.stagings.insert(id, Stage::Live(0));
        }
        let verdict = if admitted { "admitted" } else { "refused" };
        let mut line = json!({ "verdict": verdict, "stage": held(&store, &id) });
        if key && let Some(line) = line.as_object_mut() {
            line.insert("ordered".to_owned(), json!(ordered));
        }
        lines.push(line);
    }
    Ok(())
}

impl Room {
    /// Draws the next `Key`'s generation ahead of it, answering its id.
    fn ahead(&mut self) -> Result<[u8; 16], Failed> {
        let key = Key::fresh(&mut self.entropy)?;
        let id = *key.id();
        self.ahead = Some(key);
        Ok(id)
    }
}
