//! `chunk held trace <file> [plain]`: the held domain's Rust port (`lean/Oracle/Held.lean`). It
//! drives a session's real held containers (`storage::held::Field`), one field a member per
//! field of the trace, over the trace's writes, placements and landings, with
//! [`super::heldsession`]'s members, frames and landing, and prints the oracle's line for each op:
//! the views of the members the op changed, a list's, set's or tree's the standing items as
//! `[item, parent]` sorted by item, a count's its sum, a map's its keys' values
//! (docs/spec/sync/peers.yaml, Placed, Released, Waited). A field named with a mix but `plain`
//! holds a list's items as objects, so they move and change. Member `m` writes as the `m`-th
//! writer in writer order, so a rank's writer orders as the model's author does. A put or a move
//! lands its item right after the sibling the trace names, or first among its siblings; a list's
//! move takes its item two places or more, to the front or the end, so the write's diff moves it
//! and no other item. `plain`, the control, pushes every own
//! record without asking whether it waits, so its lines part from the oracle's; it differs from
//! the port in nothing else, and every error is an error in both, but one: once a landing has
//! pushed a record the port would wait on, the views are no longer the oracle's and the trace's
//! later writes name items the control lost, so the first write or delivery it cannot take ends
//! its lines there.

use std::collections::BTreeSet;

use sequence::{Kind, Writer};
use serde_json::{Map, Value as Json, json};
use storage::held::{Field, Mutation, Phase, reindexed};
use value::{Object, Value};

use super::heldkinds::Hosted;
use super::heldsession::{
    Member, PRINCIPAL, Pushed, Sent, held, kind_of, land, shaped, without, written_as,
};
use super::world::{Out, writer};

/// One field's session: its kind, whether its items move, each member and its writer, the
/// deployment, every author's frames and the members the deployment has indexed.
struct Session {
    name: String,
    kind: String,
    moves: bool,
    members: Vec<Member>,
    writers: Vec<Writer>,
    hosted: Hosted,
    sent: Vec<Vec<Sent>>,
    indexed: BTreeSet<u32>,
    landed: BTreeSet<(u32, usize)>,
}

fn count(json: &Json, what: &str) -> Out<usize> {
    json.as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("{what}: no count in {json}"))
}

fn item(json: &Json) -> Out<i64> {
    json.as_i64()
        .ok_or_else(|| format!("an item: no integer in {json}"))
}

/// The item a value of a list, set or tree holds.
fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Int64(item) => Some(*item),
        Value::Object(fields) => match fields.get("v") {
            Some(Value::Int64(item)) => Some(*item),
            _ => None,
        },
        Value::String(member) => member.get(1..).and_then(|n| n.parse().ok()),
        _ => None,
    }
}

/// The children of tree node `parent`, at any depth.
fn children(values: &mut [Value], parent: i64) -> Option<&mut Vec<Value>> {
    values.iter_mut().find_map(|node| match node {
        Value::Object(fields) => {
            let here = fields.get("v") == Some(&Value::Int64(parent));
            match fields.get_mut("children") {
                Some(Value::Array(children)) if here => Some(children),
                Some(Value::Array(children)) => self::children(children, parent),
                _ => None,
            }
        }
        _ => None,
    })
}

/// Takes item `taken` out of `values` at any depth, with what hangs under it.
fn taken(values: &mut Vec<Value>, taken: i64) -> Option<Value> {
    if let Some(at) = values.iter().position(|value| number(value) == Some(taken)) {
        return Some(values.remove(at));
    }
    values.iter_mut().find_map(|value| match value {
        Value::Object(fields) => match fields.get_mut("children") {
            Some(Value::Array(children)) => self::taken(children, taken),
            _ => None,
        },
        _ => None,
    })
}

/// The siblings an op puts its item among: the roots, or `parent`'s children.
fn under<'a>(values: &'a mut Vec<Value>, parent: &Json, me: usize) -> Out<&'a mut Vec<Value>> {
    if parent.is_null() {
        return Ok(values);
    }
    let parent = item(parent)?;
    children(values, parent).ok_or_else(|| format!("no node {parent} in member {me}'s view"))
}

/// The place right after sibling `after` among `siblings`, or the first.
fn after(siblings: &[Value], after: &Json, me: usize) -> Out<usize> {
    if after.is_null() {
        return Ok(0);
    }
    let after = item(after)?;
    siblings
        .iter()
        .position(|value| number(value) == Some(after))
        .map(|at| at + 1)
        .ok_or_else(|| format!("no sibling {after} in member {me}'s view"))
}

impl Session {
    fn open(name: &str, members: usize) -> Out<Self> {
        let mut words = name.split(' ');
        let kind = words.next().unwrap_or_default().to_owned();
        let moves = words.next().is_some_and(|mix| mix != "plain");
        let field_kind = if kind == "list" && moves {
            Kind::List(Box::new(Kind::Map(Vec::new())))
        } else {
            kind_of(&kind)
        };
        let mut writers: Vec<Writer> = (0..members).map(writer).collect();
        writers.sort_unstable();
        let mut peers = Vec::with_capacity(members);
        for me in 0..members {
            let mut field = Field::seed(&field_kind, None).map_err(held)?;
            field.name(Some(u32::try_from(me).map_err(|_| "member")?));
            peers.push(Member {
                field,
                stamp: 0,
                placed: vec![0; members],
                inbox: Vec::new(),
                answered: vec![false; members],
            });
        }
        let hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
        Ok(Self {
            name: name.to_owned(),
            kind,
            moves,
            members: peers,
            writers,
            hosted,
            sent: (0..members).map(|_| Vec::new()).collect(),
            indexed: BTreeSet::new(),
            landed: BTreeSet::new(),
        })
    }

    fn writer(&self, me: usize) -> Out<Writer> {
        self.writers
            .get(me)
            .copied()
            .ok_or_else(|| "a writer".to_owned())
    }

    /// The item a put adds: a tree's node, a set's member, a list's value or, where items move,
    /// object.
    fn added(&self, item: i64) -> Value {
        match self.kind.as_str() {
            "tree" => {
                let mut node = Object::with_capacity(2);
                node.insert("children", Value::Array(Vec::new()));
                node.insert("v", Value::Int64(item));
                Value::Object(node)
            }
            "set" => Value::String(format!("m{item}")),
            _ if self.moves => {
                let mut object = Object::with_capacity(1);
                object.insert("v", Value::Int64(item));
                Value::Object(object)
            }
            _ => Value::Int64(item),
        }
    }

    /// Member `me`'s view with the write's ops applied as its author wrote them.
    fn written(&self, view: Value, ops: &[Json], me: usize) -> Out<Value> {
        match (self.kind.as_str(), view) {
            ("count", view) => {
                let mut sum = match view {
                    Value::Float64(sum) => sum,
                    _ => 0.0,
                };
                for op in ops {
                    let delta = u32::try_from(count(&op[1], "a sum")?).map_err(|_| "a sum")?;
                    sum += f64::from(delta);
                }
                Ok(Value::Float64(sum))
            }
            ("map", view) => {
                let mut object = match view {
                    Value::Object(object) => object,
                    _ => Object::new(),
                };
                for op in ops {
                    let key = format!("k{}", count(&op[1], "a key")?);
                    object.insert(key.as_str(), Value::Int64(item(&op[2])?));
                }
                Ok(Value::Object(object))
            }
            (_, Value::Array(mut values)) => {
                for op in ops {
                    self.apply(&mut values, op, me)?;
                }
                Ok(Value::Array(values))
            }
            _ => Err("a view that is no list".to_owned()),
        }
    }

    fn apply(&self, values: &mut Vec<Value>, op: &Json, me: usize) -> Out<()> {
        let item = item(&op[1])?;
        let missing = || format!("no item {item} in member {me}'s view");
        match op[0].as_str() {
            Some("put") => {
                let added = self.added(item);
                let siblings = under(values, &op[2], me)?;
                let at = after(siblings, &op[3], me)?;
                siblings.insert(at, added);
            }
            Some("drop") => {
                let taken = u32::try_from(item).map_err(|_| "an item")?;
                if !without(values, taken, &mut Vec::new()) {
                    return Err(missing());
                }
            }
            Some("move") if self.kind == "list" => {
                let was = values
                    .iter()
                    .position(|value| number(value) == Some(item))
                    .ok_or_else(missing)?;
                let moved = values.remove(was);
                let at = if was >= 2 { 0 } else { values.len() };
                values.insert(at, moved);
            }
            Some("move") => {
                let node = taken(values, item).ok_or_else(missing)?;
                let siblings = under(values, &op[2], me)?;
                let at = after(siblings, &op[3], me)?;
                siblings.insert(at, node);
            }
            Some("mark") => {
                let changed = values
                    .iter_mut()
                    .find(|value| number(value) == Some(item))
                    .ok_or_else(missing)?;
                let Value::Object(fields) = changed else {
                    return Err(format!("item {item} is no object"));
                };
                fields.insert("w", Value::Int64(self::item(&op[2])?));
            }
            _ => return Err(format!("no op {op} over a {}", self.kind)),
        }
        Ok(())
    }

    fn write(&mut self, me: usize, ops: &[Json]) -> Out<()> {
        let writer = self.writer(me)?;
        let view = {
            let member = self.members.get_mut(me).ok_or("a member")?;
            shaped(&self.kind, &member.field.read().map_err(held)?)
        };
        let written = written_as(&self.kind, self.written(view, ops, me)?);
        let member = self.members.get_mut(me).ok_or("a member")?;
        let stamp = member.stamp + 1;
        member.field.frame_as(PRINCIPAL, Some(writer), stamp);
        let version = member.field.sequence();
        let counter = member
            .field
            .write(&written, version, 0, Mutation::default())
            .map_err(held)?
            .ok_or("a write that wrote no record")?;
        member.stamp = stamp;
        let place = u32::try_from(me).map_err(|_| "member")?;
        let rows = member
            .field
            .framed(counter, place)
            .map_err(held)?
            .ok_or("a written record is not keyed")?;
        let seen = member.placed.clone();
        if let Some(placed) = member.placed.get_mut(me) {
            *placed += 1;
        }
        self.sent.get_mut(me).ok_or("a member")?.push(Sent {
            stamp,
            counter,
            rows,
            seen,
        });
        Ok(())
    }

    fn deliver(&mut self, me: usize, author: usize) -> Out<()> {
        let writer = self.writer(author)?;
        let member = self.members.get_mut(me).ok_or("a member")?;
        let seq = *member.placed.get(author).ok_or("an author")?;
        let frame = self
            .sent
            .get(author)
            .and_then(|frames| frames.get(seq))
            .ok_or("no frame to place")?;
        let place = u32::try_from(author).map_err(|_| "member")?;
        if !self.landed.contains(&(place, seq)) {
            member
                .field
                .place(
                    (place, writer),
                    frame.counter,
                    frame.stamp,
                    u64::try_from(seq + 1).map_err(|_| "a frame number")?,
                    &frame.rows,
                    PRINCIPAL,
                )
                .map_err(held)?;
        }
        if let Some(answered) = member.answered.get_mut(author)
            && !*answered
        {
            member.field.decide(place, None).map_err(held)?;
            *answered = true;
        }
        member.stamp = member.stamp.max(frame.stamp);
        if let Some(at) = member.placed.get_mut(author) {
            *at += 1;
        }
        Ok(())
    }

    fn land(
        &mut self,
        order: &[usize],
        skip: &[usize],
        refuse: &BTreeSet<(u32, usize)>,
        cap: usize,
        plain: bool,
    ) -> Out<bool> {
        let members = u32::try_from(self.members.len()).map_err(|_| "members")?;
        let mut batch = Vec::new();
        let mut parts = false;
        for &me in order.iter().filter(|me| !skip.contains(me)) {
            let writer = self.writer(me)?;
            let member = self.members.get_mut(me).ok_or("a member")?;
            member
                .field
                .mint(usize::MAX, writer, storage::held::Pair::default())
                .map_err(held)?;
            let unsent: Vec<i64> = member
                .containers()?
                .records
                .iter()
                .filter(|(_, record)| record.phase != Phase::Sent)
                .map(|(counter, _)| *counter)
                .collect();
            let mut waiting = 0;
            for &counter in &unsent {
                if member.field.rests(counter).map_err(held)? {
                    break;
                }
                waiting += 1;
            }
            parts |= plain && waiting < unsent.len();
            let take = if plain { unsent.len() } else { waiting };
            let pushed = member.containers()?.send(take.min(cap));
            let place = u32::try_from(me).map_err(|_| "member")?;
            let frames = self.sent.get(me).ok_or("a member")?;
            for (counter, mut edits) in pushed {
                let seq = frames
                    .iter()
                    .position(|frame| frame.counter == counter)
                    .ok_or("a framed record")?;
                for other in 0..members {
                    reindexed(&mut edits, other, other);
                }
                let stamp = frames.get(seq).ok_or("a framed record")?.stamp;
                batch.push(Pushed {
                    author: place,
                    counter,
                    seq,
                    framed: Some((stamp, writer)),
                    edits,
                });
            }
        }
        self.landed
            .extend(batch.iter().map(|pushed| (pushed.author, pushed.seq)));
        let (refusing, folding): (Vec<Pushed>, Vec<Pushed>) = batch
            .into_iter()
            .partition(|pushed| refuse.contains(&(pushed.author, pushed.seq)));
        self.indexed
            .extend(folding.iter().map(|pushed| pushed.author));
        let folding: Vec<&Pushed> = folding.iter().collect();
        let refusing: Vec<&Pushed> = refusing.iter().collect();
        land(
            &mut self.members,
            &mut self.hosted,
            &folding,
            &self.indexed,
            &refusing,
            false,
        )?;
        Ok(parts)
    }

    /// Member `me`'s view as the oracle's line shows it.
    fn view(&mut self, me: usize) -> Out<Json> {
        let member = self.members.get_mut(me).ok_or("a member")?;
        let view = shaped(&self.kind, &member.field.read().map_err(held)?);
        Ok(match (self.kind.as_str(), view) {
            ("count", Value::Float64(sum)) => json!(sum),
            ("count", _) => json!(0),
            ("map", Value::Object(object)) => Json::Object(
                object
                    .iter()
                    .filter_map(|(key, value)| match value {
                        Value::Int64(v) => Some((key.to_owned(), json!(v))),
                        _ => None,
                    })
                    .collect(),
            ),
            ("map", _) => json!({}),
            (_, view) => {
                let mut items = Vec::new();
                if let Value::Array(values) = &view {
                    standing(values, None, &mut items);
                }
                items.sort_unstable();
                Json::Array(
                    items
                        .into_iter()
                        .map(|(item, parent)| json!([item, parent]))
                        .collect(),
                )
            }
        })
    }
}

fn standing(values: &[Value], parent: Option<i64>, out: &mut Vec<(i64, Option<i64>)>) {
    for value in values {
        let Some(item) = number(value) else {
            continue;
        };
        out.push((item, parent));
        if let Value::Object(fields) = value
            && let Some(Value::Array(children)) = fields.get("children")
        {
            standing(children, Some(item), out);
        }
    }
}

fn numbers(json: &Json, what: &str) -> Out<Vec<usize>> {
    json.as_array()
        .ok_or_else(|| format!("{what}: no list in {json}"))?
        .iter()
        .map(|entry| count(entry, what))
        .collect()
}

pub(super) fn run(path: &str, plain: bool) -> Out<()> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let trace: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let members = count(&trace["members"], "members")?;
    let mut sessions = Vec::new();
    for name in trace["fields"].as_array().ok_or("fields")? {
        sessions.push(Session::open(name.as_str().ok_or("a field")?, members)?);
    }
    let mut diverged = false;
    for (step, op) in trace["ops"].as_array().ok_or("ops")?.iter().enumerate() {
        let field = op[1].as_str().ok_or("a field")?;
        let session = sessions
            .iter_mut()
            .find(|session| session.name == field)
            .ok_or("a field the trace does not declare")?;
        let at = |k: usize| count(&op[k], "a member");
        let changed: Vec<usize> = match op[0].as_str() {
            Some("write") => {
                let me = at(2)?;
                match session.write(me, op[3].as_array().ok_or("a write's ops")?) {
                    Err(_) if plain && diverged => return Ok(()),
                    taken => taken.map_err(|error| format!("op {step}: {error}"))?,
                }
                vec![me]
            }
            Some("deliver") => {
                let me = at(2)?;
                match session.deliver(me, at(3)?) {
                    Err(_) if plain && diverged => return Ok(()),
                    taken => taken.map_err(|error| format!("op {step}: {error}"))?,
                }
                vec![me]
            }
            Some("land") => {
                let refuse = op[4]
                    .as_array()
                    .ok_or("a land's refusals")?
                    .iter()
                    .map(|pair| {
                        Ok((
                            u32::try_from(count(&pair[0], "a refused author")?)
                                .map_err(|_| "a refused author")?,
                            count(&pair[1], "a refused frame")?,
                        ))
                    })
                    .collect::<Out<BTreeSet<(u32, usize)>>>()?;
                let cap = if op[5].is_null() {
                    usize::MAX
                } else {
                    count(&op[5], "a land's cap")?
                };
                diverged |= session
                    .land(
                        &numbers(&op[2], "a land's order")?,
                        &numbers(&op[3], "a land's skips")?,
                        &refuse,
                        cap,
                        plain,
                    )
                    .map_err(|error| format!("op {step}: {error}"))?;
                (0..members).collect()
            }
            _ => return Err(format!("op {step}: no op {op}")),
        };
        let mut views = Map::new();
        for me in changed {
            views.insert(me.to_string(), session.view(me)?);
        }
        println!(
            "{}",
            json!({"step": step, "field": field, "views": Json::Object(views)})
        );
    }
    Ok(())
}
