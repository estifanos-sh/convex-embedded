//! `chunk held trace <file> [plain]`: the held domain's Rust port (`lean/Oracle/Held.lean`). It
//! drives a session's real held containers (`storage::held::Field`), one field a member per
//! field of the trace, over the trace's writes, placements and landings, with
//! [`super::heldsession`]'s members, frames and landing, and prints the oracle's line for each op:
//! the views of the members the op changed, each the standing items as `[item, parent]` sorted
//! by item (docs/spec/sync/peers.yaml, Placed, Released, Waited). `plain`, the control, pushes
//! every own record without asking whether it waits, so its lines part from the oracle's; a write
//! its view can no longer take (an item it lost) writes nothing there, a frame never sent is not
//! placed, and the line still prints.

use std::collections::BTreeSet;

use serde_json::{Map, Value as Json, json};
use storage::held::{Field, Mutation, Phase, reindexed};
use value::{Object, Value};

use super::heldkinds::Hosted;
use super::heldsession::{
    Member, PRINCIPAL, Pushed, Sent, held, kind_of, land, shaped, without, written_as,
};
use super::world::{Out, writer};

/// One field's session: its kind, each member, the deployment, every author's frames and the
/// members the deployment has indexed.
struct Session {
    kind: String,
    members: Vec<Member>,
    hosted: Hosted,
    sent: Vec<Vec<Sent>>,
    indexed: BTreeSet<u32>,
}

impl Session {
    fn open(kind: &str, members: usize) -> Out<Self> {
        let mut peers = Vec::with_capacity(members);
        for me in 0..members {
            let mut field = Field::seed(&kind_of(kind), None).map_err(held)?;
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
            kind: kind.to_owned(),
            members: peers,
            hosted,
            sent: (0..members).map(|_| Vec::new()).collect(),
            indexed: BTreeSet::new(),
        })
    }

    fn write(&mut self, me: usize, ops: &[Json]) -> Out<()> {
        let tree = self.kind == "tree";
        let member = self.members.get_mut(me).ok_or("a member")?;
        let Value::Array(mut values) = shaped(&self.kind, &member.field.read().map_err(held)?)
        else {
            return Err("a view that is no list".to_owned());
        };
        for op in ops {
            let item = op[1].as_i64().ok_or("an item")?;
            match op[0].as_str() {
                Some("put") => {
                    let at = usize::try_from(op[3].as_u64().unwrap_or(0)).unwrap_or(0);
                    let value = if tree {
                        let mut node = Object::with_capacity(2);
                        node.insert("children", Value::Array(Vec::new()));
                        node.insert("v", Value::Int64(item));
                        Value::Object(node)
                    } else {
                        Value::Int64(item)
                    };
                    let siblings = match op[2].as_i64() {
                        None => &mut values,
                        Some(parent) => values
                            .iter_mut()
                            .find_map(|root| match root {
                                Value::Object(fields)
                                    if fields.get("v") == Some(&Value::Int64(parent)) =>
                                {
                                    match fields.get_mut("children") {
                                        Some(Value::Array(children)) => Some(children),
                                        _ => None,
                                    }
                                }
                                _ => None,
                            })
                            .ok_or_else(|| format!("no root {parent} in member {me}'s view"))?,
                    };
                    siblings.insert(at.min(siblings.len()), value);
                }
                Some("drop") => {
                    let taken = u32::try_from(item).map_err(|_| "an item")?;
                    if !without(&mut values, taken, &mut Vec::new()) {
                        return Err(format!("no item {item} in member {me}'s view"));
                    }
                }
                _ => return Err(format!("no tree op {op}")),
            }
        }
        let stamp = member.stamp + 1;
        member.field.frame_as(PRINCIPAL, Some(writer(me)), stamp);
        let version = member.field.sequence();
        let counter = member
            .field
            .write(
                &written_as(&self.kind, Value::Array(values)),
                version,
                0,
                Mutation::default(),
            )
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
        let member = self.members.get_mut(me).ok_or("a member")?;
        let seq = *member.placed.get(author).ok_or("an author")?;
        let frame = self
            .sent
            .get(author)
            .and_then(|frames| frames.get(seq))
            .ok_or("no frame to place")?;
        let place = u32::try_from(author).map_err(|_| "member")?;
        member
            .field
            .place(
                (place, writer(author)),
                frame.counter,
                frame.stamp,
                u64::try_from(seq + 1).unwrap_or(0),
                &frame.rows,
                PRINCIPAL,
            )
            .map_err(held)?;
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
        plain: bool,
    ) -> Out<()> {
        let members = u32::try_from(self.members.len()).map_err(|_| "members")?;
        let mut batch = Vec::new();
        for &me in order.iter().filter(|me| !skip.contains(me)) {
            let member = self.members.get_mut(me).ok_or("a member")?;
            member
                .field
                .mint(usize::MAX, writer(me), storage::held::Pair::default())
                .map_err(held)?;
            let unsent: Vec<i64> = member
                .containers()?
                .records
                .iter()
                .filter(|(_, record)| record.phase != Phase::Sent)
                .map(|(counter, _)| *counter)
                .collect();
            let mut take = 0;
            for counter in unsent {
                if !plain && member.field.rests(counter).map_err(held)? {
                    break;
                }
                take += 1;
            }
            let pushed = member.containers()?.send(take);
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
                batch.push(Pushed {
                    author: place,
                    counter,
                    seq,
                    stamp: frames.get(seq).map_or_default(|frame| frame.stamp),
                    edits,
                });
            }
        }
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
            false,
        )?;
        Ok(())
    }

    /// Member `me`'s standing items, each beside its parent, sorted by item.
    fn view(&mut self, me: usize) -> Out<Json> {
        let member = self.members.get_mut(me).ok_or("a member")?;
        let view = shaped(&self.kind, &member.field.read().map_err(held)?);
        let mut items = Vec::new();
        if let Value::Array(values) = &view {
            standing(values, None, &mut items);
        }
        items.sort_unstable();
        Ok(Json::Array(
            items
                .into_iter()
                .map(|(item, parent)| json!([item, parent]))
                .collect(),
        ))
    }
}

fn standing(values: &[Value], parent: Option<i64>, out: &mut Vec<(i64, Option<i64>)>) {
    for value in values {
        match value {
            Value::Int64(item) => out.push((*item, parent)),
            Value::Object(fields) => {
                let Some(Value::Int64(item)) = fields.get("v") else {
                    continue;
                };
                out.push((*item, parent));
                if let Some(Value::Array(children)) = fields.get("children") {
                    standing(children, Some(*item), out);
                }
            }
            _ => {}
        }
    }
}

fn numbers(json: &Json) -> Vec<usize> {
    json.as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| usize::try_from(n.as_u64()?).ok())
        .collect()
}

pub(super) fn run(path: &str, plain: bool) -> Out<()> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let trace: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let members =
        usize::try_from(trace["members"].as_u64().ok_or("members")?).map_err(|_| "members")?;
    let mut sessions = Vec::new();
    for kind in trace["fields"].as_array().ok_or("fields")? {
        sessions.push(Session::open(kind.as_str().ok_or("a field")?, members)?);
    }
    for (step, op) in trace["ops"].as_array().ok_or("ops")?.iter().enumerate() {
        let field = op[1].as_str().ok_or("a field")?;
        let session = sessions
            .iter_mut()
            .find(|session| session.kind == field)
            .ok_or("a field the trace does not declare")?;
        let at = |k: usize| usize::try_from(op[k].as_u64().unwrap_or(0)).unwrap_or(0);
        let changed: Vec<usize> = match op[0].as_str() {
            Some("write") => {
                let written = session.write(at(2), op[3].as_array().ok_or("a write's ops")?);
                match written {
                    Err(error) if !plain => return Err(format!("op {step}: {error}")),
                    _ => vec![at(2)],
                }
            }
            Some("deliver") => match session.deliver(at(2), at(3)) {
                Err(error) if !plain => return Err(format!("op {step}: {error}")),
                _ => vec![at(2)],
            },
            Some("land") => {
                let refuse: BTreeSet<(u32, usize)> = op[4]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|pair| {
                        Some((
                            u32::try_from(pair[0].as_u64()?).ok()?,
                            usize::try_from(pair[1].as_u64()?).ok()?,
                        ))
                    })
                    .collect();
                session
                    .land(&numbers(&op[2]), &numbers(&op[3]), &refuse, plain)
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
