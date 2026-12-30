//! `--lent`: the module's port. The rows are kept here as the deployment keeps them, each call lends
//! only what the module asks, through its bytes, and the lines are the other ports'. `--asks` prints
//! what each entry asked instead.

use std::collections::{BTreeMap, BTreeSet};

use seal::component::{
    Answer, Call, Head, Put, Ref, Refused, Row, Rows, Tenure, healed, request, served, staging,
};
use seal::layout::{Entry, Op};
use seal::{Audience, Claim, History, Key, Now, Stage};
use serde_json::{Value, json};
use value::{Digest, Reader, Writer};

use super::{Refused as Failed, Room, Step, shown};

#[derive(Clone)]
struct NodeRow {
    account: Digest,
    device: [u8; 32],
    rests: u32,
    row: Vec<u8>,
}

#[derive(Clone)]
struct Logged {
    account: Digest,
    member: Option<Digest>,
    row: Vec<u8>,
    bytes: Vec<u8>,
}

#[derive(Clone, Default)]
struct AccountRows {
    entries: Vec<Entry>,
    tenures: BTreeMap<([u8; 32], u64), Tenure>,
}

/// An account's standing, place and recipient there.
type Stood = (Option<Now>, u32, Option<[u8; 32]>);

#[derive(Clone, Default)]
struct Store {
    head: Option<Head>,
    standings: BTreeMap<Digest, Vec<u8>>,
    nodes: BTreeMap<u32, NodeRow>,
    invites: BTreeMap<Digest, Vec<u8>>,
    ids: BTreeSet<[u8; 16]>,
    names: BTreeSet<[u8; 32]>,
    stagings: BTreeMap<[u8; 16], Vec<u8>>,
    claims: BTreeMap<([u8; 16], Digest), Claim>,
    falls: BTreeMap<(Digest, u32), Vec<u8>>,
    entries: Vec<Logged>,
    accounts: BTreeMap<Digest, AccountRows>,
    /// The last call's rounds, refs asked and rows lent.
    asked: (usize, usize, usize),
    /// The rows the last ordered call put.
    put: usize,
    /// The nodes the last ordered call of an entry put.
    wrote: BTreeSet<u32>,
    /// The nodes this port's own claims settled.
    claimed: BTreeSet<u32>,
    /// The accounts whose last word admits them.
    admitted: BTreeSet<Digest>,
}

fn bytes(write: &dyn Fn(&mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    write(&mut out);
    out.finish()
}

fn encoded(entry: &Entry) -> Vec<u8> {
    bytes(&|out| entry.encode(out))
}

/// Whether an entry row's word admits.
fn admits(row: &[u8]) -> Result<bool, Failed> {
    let mut input = Reader::new(row);
    input.u32().map_err(|_| "an entry row")?;
    let word = input
        .option(&mut |input| Ok((input.bool()?, input.u32()?)))
        .map_err(|_| "an entry row")?;
    Ok(word.is_some_and(|(admits, _)| admits))
}

/// A staging row's base and claims.
fn stage_of(row: &[u8]) -> Result<Stage, Failed> {
    let mut input = Reader::new(row);
    let _: [u8; 16] = input.array().map_err(|_| "a staging row")?;
    Ok(Stage {
        base: input.u32().map_err(|_| "a staging row")?,
        claims: input.u32().map_err(|_| "a staging row")?,
    })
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

    fn rows(&self, of: Ref) -> Vec<Vec<u8>> {
        let one = |row: Option<Vec<u8>>| row.into_iter().collect::<Vec<_>>();
        let account = |root: Digest| self.accounts.get(&root);
        let node = |found: &dyn Fn(&NodeRow) -> bool| {
            one(self
                .nodes
                .values()
                .rev()
                .find(|node| found(node))
                .map(|node| node.row.clone()))
        };
        let tenure = |root: Digest, found: &dyn Fn(&Tenure) -> bool| {
            one(account(root)
                .into_iter()
                .flat_map(|held| held.tenures.values())
                .filter(|held| found(held))
                .max_by_key(|held| held.from)
                .map(|held| bytes(&|out| held.encode(out))))
        };
        let fell = |root: Digest, place: u32| {
            one(self
                .falls
                .range((root, place.saturating_add(1))..=(root, u32::MAX))
                .next()
                .map(|(_, row)| row.clone()))
        };
        let logged = |from: u32| self.entries.get(from as usize..).unwrap_or_default();
        let prefix = |length: u32| self.entries.get(..length as usize).unwrap_or_default();
        match of {
            Ref::Fold(Row::Member(account)) => one(self.standings.get(&account).cloned()),
            Ref::Fold(Row::Node(at)) | Ref::Prior(at) => {
                one(self.nodes.get(&at).map(|node| node.row.clone()))
            }
            Ref::Fold(Row::Signed(of, device, rests)) => {
                node(&|node| (node.account, node.device, node.rests) == (of, device, rests))
            }
            Ref::Fold(Row::SignedBy(of)) => node(&|node| node.account == of),
            Ref::Fold(Row::Invite(invite)) => one(self.invites.get(&invite).cloned()),
            Ref::Fold(Row::Id(id)) => one(self.ids.contains(&id).then(|| vec![1])),
            Ref::Fold(Row::Name(name)) => one(self.names.contains(&name).then(|| vec![1])),
            Ref::Entry(root, length) => one(account(root)
                .and_then(|held| held.entries.get((length as usize).checked_sub(1)?))
                .map(encoded)),
            Ref::Tenure(root, device, length) => tenure(root, &|held| {
                held.device == device && held.from < u64::from(length)
            }),
            Ref::Severed(root, after, before) => tenure(root, &|held| {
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
            Ref::Stage(id) => one(self.stagings.get(&id).cloned()),
            Ref::Claim(id, account) => one(self
                .claims
                .get(&(id, account))
                .map(|claim| bytes(&|out| claim.encode(out)))),
            Ref::Fell(root, place) => fell(root, place),
            Ref::Word(member, before) => one(prefix(before)
                .iter()
                .rev()
                .find(|entry| entry.member == Some(member))
                .map(|entry| entry.row.clone())),
            Ref::Past(account, from) => one(logged(from)
                .iter()
                .find(|entry| entry.account == account)
                .map(|entry| entry.bytes.clone())),
            Ref::Prefix(length) => one(prefix(length).last().map(|entry| entry.row.clone())),
        }
    }

    fn lend(&mut self, asks: Vec<Ref>, had: &mut BTreeSet<Ref>) -> Result<Rows, Failed> {
        if asks.iter().any(|of| !had.insert(*of)) {
            return Err("a row asked twice".into());
        }
        Ok(asks.into_iter().map(|of| (of, self.rows(of))).collect())
    }

    /// Makes `call` until the module asks no more, each round lending what the last one asked.
    fn call(&mut self, call: &Call) -> Result<Answer, Failed> {
        let mut input = request(Some(call), &Vec::new());
        let (mut had, mut rounds, mut lent) = (BTreeSet::new(), 1, 0);
        loop {
            match Answer::decode(&served(&input))? {
                Answer::Asks(asks) => {
                    let rows = self.lend(asks, &mut had)?;
                    lent += rows.iter().map(|(_, rows)| rows.len()).sum::<usize>();
                    input = request(None, &rows);
                    rounds += 1;
                }
                answer => {
                    self.asked = (rounds, had.len(), lent);
                    return Ok(answer);
                }
            }
        }
    }

    /// The claims a successor of the first `length` entries would make, read back, the succeeded
    /// log's nodes settled first where it asks.
    fn healed(&mut self, length: usize, claims: [&[Digest]; 3]) -> Result<bool, Failed> {
        let length = u32::try_from(length)?;
        let root = self.head.as_ref().ok_or("a head")?.root;
        let mut rows = Rows::new();
        let mut had = BTreeSet::new();
        loop {
            match healed(rows.clone(), (root, length), claims) {
                Ok(Ok(ordered)) => return Ok(ordered),
                Ok(Err(Refused::Unsettled { node, .. })) => {
                    self.settle(node)?;
                    (rows, had) = (Rows::new(), BTreeSet::new());
                }
                Ok(Err(refused)) => return Err(format!("refused {refused:?}").into()),
                Err(asks) => rows.extend(self.lend(asks, &mut had)?),
            }
        }
    }

    /// Files the claims of `node`'s chain, parent first, as a device whose call needs it does.
    fn settle(&mut self, node: u32) -> Result<(), Failed> {
        let mut chain: Vec<u32> =
            std::iter::successors(Some(node), |at| self.nodes.get(at).map(|node| node.rests))
                .filter(|at| *at != 0)
                .collect();
        chain.reverse();
        self.claimed.extend(&chain);
        let claims = chain.into_iter().map(Claim::Node).collect();
        let call = Call::Judge {
            head: self.head.clone(),
            entries: Vec::new(),
            staging: [0; 16],
            claims,
        };
        let Answer::Ordered { put, .. } = self.call(&call)? else {
            return Err("a call of claims".into());
        };
        self.write(put, None)
    }

    /// Makes `call`, settling what it answers unsettled and making it again.
    fn answered(&mut self, call: &Call) -> Result<Answer, Failed> {
        loop {
            match self.call(call)? {
                Answer::Unsettled { node, .. }
                | Answer::Refused(Refused::Unsettled { node, .. }) => {
                    self.settle(node)?;
                }
                answer => return Ok(answer),
            }
        }
    }

    /// Judges `entry` and files `claims` under `id`; writes what an ordered one changes.
    fn judge(
        &mut self,
        entry: Option<&Entry>,
        (id, claims): ([u8; 16], Vec<Claim>),
        write: bool,
    ) -> Result<Option<Refused>, Failed> {
        let call = Call::Judge {
            head: self.head.clone(),
            entries: entry.map(encoded).into_iter().collect(),
            staging: id,
            claims: claims.clone(),
        };
        match self.answered(&call)? {
            Answer::Ordered { head, put } if write => {
                self.head = Some(*head);
                self.put = put.len();
                for claim in claims {
                    if let Some(account) = claim.account() {
                        self.claims.insert((id, *account), claim);
                    }
                }
                self.wrote = put
                    .iter()
                    .filter_map(|row| match row {
                        Put::Node { at, .. } => Some(*at),
                        _ => None,
                    })
                    .collect();
                self.write(put, entry)?;
                Ok(None)
            }
            Answer::Ordered { .. } => Ok(None),
            Answer::Refused(refused @ (Refused::Invalid(_) | Refused::Unstaged)) => {
                Ok(Some(refused))
            }
            Answer::Refused(refused) => Err(format!("refused {refused:?}").into()),
            _ => Err("a judgement's answer".into()),
        }
    }

    fn write(&mut self, put: Vec<Put>, entry: Option<&Entry>) -> Result<(), Failed> {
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
                    row,
                } => {
                    let node = NodeRow {
                        account,
                        device,
                        rests,
                        row,
                    };
                    self.nodes.insert(at, node);
                }
                Put::Invite { entry, row } => {
                    self.invites.insert(entry, row);
                }
                Put::Stage { id, stage, keyed } => {
                    self.stagings.insert(id, staging(&id, stage, keyed));
                }
                Put::Fall {
                    account,
                    place,
                    row,
                } => {
                    self.falls.insert((account, place), row);
                }
                Put::Entry {
                    account,
                    member,
                    name,
                    row,
                    ..
                } => {
                    self.names.extend(name);
                    if let Some(member) = member {
                        if admits(&row)? {
                            self.admitted.insert(member);
                        } else {
                            self.admitted.remove(&member);
                        }
                    }
                    if let Some(Op::Key { id, .. }) = entry.map(|entry| &entry.body.op) {
                        self.ids.insert(*id);
                    }
                    self.entries.push(Logged {
                        account,
                        member,
                        row,
                        bytes: entry.map_or_default(encoded),
                    });
                }
            }
        }
        Ok(())
    }

    fn standing(&mut self, account: Digest) -> Result<Stood, Failed> {
        let head = self.head.clone().ok_or("a head")?;
        let asked = self.asked;
        let answer = self.answered(&Call::Stands { head, account })?;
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

    /// Whether a mark of `account` is taken: admitted by its last word, on a dead path.
    fn fallen(&mut self, account: Digest) -> Result<bool, Failed> {
        let asked = self.asked;
        let refused = self.judge(None, ([u8::MAX; 16], vec![Claim::Mark(account)]), false)?;
        self.asked = asked;
        Ok(refused.is_none())
    }

    /// Who stands as the marks alone answer it.
    fn marked(&mut self, account: Digest) -> Result<Value, Failed> {
        if !self.admitted.contains(&account) {
            return Ok(json!(false));
        }
        let head = self.head.clone().ok_or("a head")?;
        let asked = self.asked;
        let answer = self.call(&Call::Stands { head, account })?;
        self.asked = asked;
        match answer {
            Answer::Stands { now, .. } => Ok(json!(now == Some(Now::Member))),
            Answer::Unsettled { .. } => Ok(json!("unsettled")),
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
    let (put, depth) = (store.put, store.depth());
    json!({ "at": at, "op": kind, "rounds": rounds, "refs": refs, "rows": rows, "put": put, "depth": depth })
}

fn state(room: &Room, store: &mut Store, plain: bool) -> Result<Value, Failed> {
    let mut state = Vec::new();
    let mut fallen = Vec::new();
    for (number, account) in (0_usize..).zip(&room.accounts) {
        let of = *account.log.root();
        let (now, place, recipient) = store.standing(of)?;
        if store.fallen(of)? {
            fallen.push(number);
        }
        let now = now.map(|now| match now {
            Now::Dropped if !plain => "dropped",
            Now::Member | Now::Dropped => "member",
            Now::Gone => "gone",
        });
        let recipient = recipient.and_then(|recipient| room.generation(&of, &recipient));
        state.push(json!([now, place, recipient]));
    }
    let head = store.head.as_ref().ok_or("a head")?;
    state.push(json!(head.admitted));
    state.push(json!(head.shaken));
    state.push(json!(head.killed));
    state.push(json!(fallen));
    Ok(Value::Array(state))
}

/// Every invite the module holds is live where the whole fold says so. The nodes are settled in a
/// copy, so the entries after are judged on the marks the trace itself left.
fn invites(whole: &Audience, mut store: Store) -> Result<(), Failed> {
    let nodes: Vec<u32> = store.nodes.keys().copied().collect();
    for node in nodes {
        store.settle(node)?;
    }
    let kept: Vec<Digest> = store.invites.keys().copied().collect();
    for invite in kept {
        let head = store.head.clone().ok_or("a head")?;
        let live = whole.invite_at(&invite).is_some_and(|(_, live)| live);
        let answer = store.call(&Call::Live { head, invite })?;
        if !matches!(answer, Answer::Live(said) if said == live) {
            return Err("an invite the module holds live otherwise".into());
        }
    }
    Ok(())
}

/// As `fold`, through the module: a `Key`'s call carries a claim for every account admitted.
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
        let (mut id, mut claims) = ([0; 16], Vec::new());
        if let Op::Key { id: fresh, .. } = &entry.body.op
            && store.head.is_some()
        {
            id = *fresh;
            for account in &room.accounts {
                let of = *account.log.root();
                if store.fallen(of)? {
                    claims.push(Claim::Mark(of));
                } else if let (Some(Now::Member), _, Some(recipient)) = store.standing(of)? {
                    claims.push(Claim::Wrap(of, recipient));
                }
            }
        }
        let refused = store.judge(Some(&entry), (id, claims), true)?;
        if let Some(counts) = counts.as_deref_mut() {
            counts.push(counted(&store, &entry, room.entries.len()));
        }
        match refused {
            None => {
                if !room.order((entry, keyed), &mut |_| true)? {
                    return Err("an entry the whole fold refuses".into());
                }
                verdicts.push(json!("admitted"));
                if counts.is_none() {
                    states.push(state(&room, &mut store, plain)?);
                    invites(room.audience.as_ref().ok_or("a fold")?, store.clone())?;
                }
            }
            Some(Refused::Unstaged) => return Err("a key its claims did not complete".into()),
            Some(_) => verdicts.push(json!("refused")),
        }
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

    /// The next `Key` a standing member would sign, drawn and signed, where one stands.
    fn candidate(&mut self, store: &mut Store) -> Result<Option<Entry>, Failed> {
        for number in 0..self.accounts.len() {
            let account = self.account(number)?;
            let of = *account.log.root();
            let (Some(Now::Member), place, _) = store.standing(of)? else {
                continue;
            };
            let log = &self.account(number)?.log;
            let device = (0..3).find(|each| {
                super::device(number, *each)
                    .is_ok_and(|held| log.tenure(&held.key(), place).is_some())
            });
            let Some(device) = device else {
                continue;
            };
            let drawn = json!({ "account": number, "device": device, "len": place, "op": ["key"] });
            let ahead = self.ahead.clone();
            let entry = self.draw(&drawn)?.0;
            self.ahead = ahead;
            return Ok(Some(entry));
        }
        Ok(None)
    }
}

/// As `stage`, through the module: the staging's rows are its own.
pub(super) fn stage(
    sequence: &Value,
    plain: bool,
    lines: &mut Vec<Value>,
    mut counts: Option<&mut Vec<Value>>,
) -> Result<(), Failed> {
    let mut room = Room::open(sequence)?;
    let mut store = Store::open(&room)?;
    let mut id = room.ahead()?;
    let opened = |store: &mut Store, id: [u8; 16], length: usize| {
        let base = if plain {
            u32::MAX
        } else {
            u32::try_from(length)?
        };
        store
            .stagings
            .insert(id, staging(&id, Stage::opened(base), false));
        Ok::<_, Failed>(())
    };
    opened(&mut store, id, 0)?;
    for step in sequence
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("steps")?
    {
        let mut answer = serde_json::Map::new();
        let marks: BTreeMap<u32, Vec<u8>> = store
            .nodes
            .iter()
            .map(|(at, node)| (*at, node.row.clone()))
            .collect();
        (store.claimed, store.wrote) = Default::default();
        match Step::decode(step).transpose()? {
            Some(Step::Open) => {
                id = room.ahead()?;
                opened(&mut store, id, room.entries.len())?;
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
                let before = store.stagings.get(&id).cloned();
                let taken = store.judge(None, (id, vec![claim]), true)?.is_none();
                let moved = taken && store.stagings.get(&id).cloned() != before;
                answer.insert("filed".to_owned(), json!(moved));
            }
            Some(Step::Node(node)) => {
                let before = store.nodes.get(&node).map(|held| held.row.clone());
                store.judge(None, (id, vec![Claim::Node(node)]), true)?;
                let after = store.nodes.get(&node).map(|held| held.row.clone());
                answer.insert("claimed".to_owned(), json!(before != after));
                store.wrote.insert(node);
            }
            Some(Step::Key) => {
                let ordered = if let Some(entry) = room.candidate(&mut store)? {
                    store
                        .judge(Some(&entry), (id, Vec::new()), false)?
                        .is_none()
                } else {
                    let stage = stage_of(store.stagings.get(&id).ok_or("a staging")?)?;
                    let head = store.head.as_ref().ok_or("a head")?;
                    head.shaken <= stage.base && stage.claims == head.admitted
                };
                answer.insert("ordered".to_owned(), json!(ordered));
            }
            Some(Step::Heal(length, [carried, left, fell])) => {
                let ordered = store.healed(
                    length,
                    [
                        &room.roots(&carried)?,
                        &room.roots(&left)?,
                        &room.roots(&fell)?,
                    ],
                )?;
                answer.insert("ordered".to_owned(), json!(ordered));
            }
            None => {
                let (entry, keyed) = room.draw(step)?;
                let key = matches!(entry.body.op, Op::Key { .. });
                let refused = store.judge(Some(&entry), (id, Vec::new()), true)?;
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
                let verdict = if admitted { "admitted" } else { "refused" };
                answer.insert("verdict".to_owned(), json!(verdict));
                if key {
                    answer.insert("ordered".to_owned(), json!(ordered));
                }
            }
        }
        // The model files no claim a step does not name: what this port filed to judge is undone.
        for at in store.claimed.difference(&store.wrote) {
            if let (Some(node), Some(row)) = (store.nodes.get_mut(at), marks.get(at)) {
                node.row.clone_from(row);
            }
        }
        let stage = stage_of(store.stagings.get(&id).ok_or("a staging")?)?;
        let shaken = store.head.as_ref().map_or(0, |head| head.shaken);
        answer.insert(
            "stage".to_owned(),
            shown(shaken <= stage.base, stage.claims),
        );
        let mut stood = Vec::new();
        for number in 0..room.accounts.len() {
            stood.push(store.marked(*room.account(number)?.log.root())?);
        }
        answer.insert("stood".to_owned(), Value::Array(stood));
        lines.push(Value::Object(answer));
    }
    Ok(())
}
