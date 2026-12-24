//! What a device shows offline of its own writes where a query reads ranges by them
//! (docs/spec/queries/watches.yaml, Rebuilt). `reads:spaced` lists each parent with the children
//! under it: a parent the device makes offline shows with its children, the store closed and opened
//! again too. `reads:pointed` counts the children of parent 1 once parent 0 is `on`: under a parent
//! the device made and the deployment has not answered it counts the device's own, and under one the
//! deployment accepted, another client's child since then under it, the watch keeps its last answer.
//! `reads:labelled` names the newest child of each parent, which it never returns, and keeps its last
//! answer (docs/spec/queries/watches.yaml, Unreturned). `reads:matched` searches, which no range covers, and shows the device's own. The
//! store reads an offline insert in a list of 1,000 and 10,000 rows takes are counted,
//! the watch's two runs with it.

use std::path::Path;

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Outcome, Stand, TickEvent,
};
use value::Value;

use super::super::paired::token;
use super::{Driven, Severs, Socket, object, published, request};

const RUN: &str = "ranged";
const WATCH: u32 = 1;
const PUSH: &str = "embedded:push";
/// The store reads an insert takes beside its list's rows.
const BESIDE: u64 = 32;

struct Device {
    driven: Driven,
    socket: Socket,
    query: &'static str,
    shown: Vec<String>,
}

fn text(name: &str) -> Value {
    Value::String(name.to_owned())
}

/// A row by its body or title, or its number and status; any other object by its fields.
fn spelled(value: &Value) -> String {
    let named = |name| value.get(name).and_then(Value::as_str);
    match value {
        Value::Array(items) => items.iter().map(spelled).collect::<Vec<_>>().join(","),
        Value::Object(fields) => {
            match (named("body").or_else(|| named("title")), named("status")) {
                (Some(body), _) => body.to_owned(),
                (None, Some(status)) => {
                    format!(
                        "{}{status}",
                        value.get("n").map_or_else(String::new, spelled)
                    )
                }
                (None, None) => (fields.iter())
                    .map(|(_, field)| spelled(field))
                    .collect::<Vec<_>>()
                    .join(":"),
            }
        }
        Value::Float64(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => format!("{other:?}"),
    }
}

impl Device {
    fn open(pack: &str, program: &str, dir: &Path, query: &'static str) -> Result<Self, String> {
        let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
        let mut socket = Socket::open(program)?;
        socket.answer(&mut driven)?;
        Ok(Self {
            driven,
            socket,
            query,
            shown: Vec::new(),
        })
    }

    fn watch(&mut self, named: &[(&str, Value)]) -> Result<(), String> {
        self.driven.published = Some(Vec::new());
        let mut args = vec![("run", text(RUN))];
        args.extend_from_slice(named);
        self.driven.drive(vec![CoreInput::Watch {
            watch: WATCH,
            provider: 0,
            request: request(CallKind::Query, self.query, &object(&args)),
            hosted: true,
        }])
    }

    fn network(&mut self, online: bool) -> Result<(), String> {
        self.driven.drive(vec![CoreInput::Network { online }])?;
        self.answered()
    }

    fn answered(&mut self) -> Result<(), String> {
        self.socket.answer(&mut self.driven)?;
        Ok(())
    }

    fn restart(&mut self) -> Result<(), String> {
        self.restarted(&[])
    }

    fn restarted(&mut self, named: &[(&str, Value)]) -> Result<(), String> {
        self.driven.relaunch_between(true, &|_| Ok(()))?;
        self.driven.unlocked()?;
        self.driven
            .drive(vec![CoreInput::Network { online: false }])?;
        self.watch(named)
    }

    fn write(&mut self, name: &str, args: &[(&str, Value)]) -> Result<Value, String> {
        let mut named = vec![("run", text(RUN))];
        named.extend_from_slice(args);
        (self
            .driven
            .call(CallKind::Mutation, name, &object(&named))?)
        .ok_or_else(|| format!("{name} never settled"))
    }

    fn place(&mut self, n: f64) -> Result<Value, String> {
        self.placing("reads:place", n)
    }

    fn placing(&mut self, name: &str, n: f64) -> Result<Value, String> {
        self.write(
            name,
            &[
                ("n", Value::Float64(n)),
                ("status", text("off")),
                ("body", text("mine")),
            ],
        )
    }

    /// Another client's parent `n` and its child.
    fn placed(&mut self, n: u32) -> Result<String, String> {
        let id = self.socket.write(
            "reads:place",
            &serde_json::json!({ "run": RUN, "n": n, "status": "off", "body": "theirs" }),
        )?;
        id.as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("reads:place answered {id}"))
    }

    fn note(&mut self) {
        self.shown.push(match published(&self.driven, WATCH) {
            Some(Ok(value)) => spelled(&value),
            Some(Err(failure)) => failure,
            None => "nothing".to_owned(),
        });
    }

    fn end(mut self) -> Result<Vec<String>, String> {
        self.network(true)?;
        self.note();
        self.socket.close();
        Ok(self.shown)
    }
}

/// `spaced`: a parent made offline, opened again, one more child under it, and online.
fn spaced(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    let parent = on.place(1.0)?;
    on.note();
    on.restart()?;
    on.note();
    on.write("reads:put", &[("parent", parent), ("body", text("more"))])?;
    on.note();
    on.end()
}

/// `pointed` under a parent the deployment never answered: made offline, then pointed at.
fn unanswered(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.place(1.0)?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    on.restart()?;
    on.note();
    on.end()
}

/// `pointed` under a parent made offline and accepted since, another client's child under it.
fn accepted(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.watch(&[])?;
    on.network(false)?;
    on.place(1.0)?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    let parent = (on.socket.rows("parents")?.iter())
        .find(|row| row["run"] == RUN && row["n"] == 1.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the parent was not accepted")?;
    on.socket.write(
        "reads:put",
        &serde_json::json!({ "run": RUN, "parent": parent, "body": "theirs" }),
    )?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    on.end()
}

/// `pointed` whose range the device walked before another client turned the query from it: another
/// client's child under the parent since, which no answer tells the device of, then its own write
/// turns the query back.
fn stale(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    let parent = on.placed(1)?;
    let turned = |on: &mut Device, status: &str| {
        on.socket.write(
            "reads:turn",
            &serde_json::json!({ "run": RUN, "n": 0, "status": status }),
        )?;
        on.socket.moved(&mut on.driven)?;
        on.answered()
    };
    turned(&mut on, "on")?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    let point = object(&[
        ("run", text(RUN)),
        ("n", Value::Float64(0.0)),
        ("status", text("on")),
    ]);
    // Online it settles once the deployment answers it.
    on.driven.call(CallKind::Mutation, "reads:turn", &point)?;
    on.answered()?;
    turned(&mut on, "off")?;
    on.note();
    on.socket.write(
        "reads:put",
        &serde_json::json!({ "run": RUN, "parent": parent, "body": "theirs" }),
    )?;
    on.network(false)?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    on.end()
}

/// A page made offline and watched, online while the deployment has not run its push, then offline
/// again: what the watch showed made, online and offline.
fn waiting(on: &mut Device, place: &str) -> Result<Value, String> {
    on.network(false)?;
    let parent = on.placing(place, 1.0)?;
    let named = if on.query == "reads:found" {
        ("n", Value::Float64(1.0))
    } else {
        ("parent", parent.clone())
    };
    on.watch(&[named])?;
    on.note();
    on.socket.withhold(PUSH);
    on.network(true)?;
    if on.socket.withholds() == 0 {
        return Err("the parent's push was never sent".to_owned());
    }
    on.note();
    on.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    on.note();
    Ok(parent)
}

/// `waiting`, then one more child written offline.
fn unpushed(mut on: Device) -> Result<Vec<String>, String> {
    let parent = waiting(&mut on, "reads:place")?;
    on.write("reads:put", &[("parent", parent), ("body", text("more"))])?;
    on.note();
    on.socket.unwithhold(&mut on.driven)?;
    on.end()
}

/// `waiting`, then the page deleted by another client once its push ran, its answer lost.
fn unmade(mut on: Device) -> Result<Vec<String>, String> {
    waiting(&mut on, "reads:place")?;
    on.socket.unwithhold(&mut on.driven)?;
    on.driven.drive(vec![CoreInput::Network { online: true }])?;
    if !on.socket.severed(&mut on.driven, Severs::Carried)? {
        return Err("the parent's push was never sent".to_owned());
    }
    on.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    on.socket
        .write("reads:unplace", &serde_json::json!({ "run": RUN, "n": 1 }))?;
    on.end()
}

/// `waiting`, its push refused for another client's page the device never read.
fn refused(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    waiting(&mut on, "reads:lone")?;
    on.socket.unwithhold(&mut on.driven)?;
    on.end()
}

/// `waiting`, then the store closed and opened again.
fn reopened(mut on: Device) -> Result<Vec<String>, String> {
    waiting(&mut on, "reads:place")?;
    on.socket.unwithhold(&mut on.driven)?;
    on.restarted(&[("n", Value::Float64(1.0))])?;
    on.note();
    on.end()
}

/// `nested` of a parent made offline, its push run and its answer lost, then one more child offline.
fn unheard(mut on: Device) -> Result<Vec<String>, String> {
    on.network(false)?;
    let parent = on.place(1.0)?;
    on.watch(&[("parent", parent.clone())])?;
    on.note();
    on.driven.drive(vec![CoreInput::Network { online: true }])?;
    if !on.socket.severed(&mut on.driven, Severs::Carried)? {
        return Err("the parent's push was never sent".to_owned());
    }
    on.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    on.write("reads:put", &[("parent", parent), ("body", text("more"))])?;
    on.note();
    on.end()
}

/// Rows 0 to 3 of another client, `bodies` theirs.
fn seeded(on: &mut Device, bodies: &[&str]) -> Result<(), String> {
    for (n, body) in bodies.iter().enumerate() {
        on.socket.write(
            "reads:insert",
            &serde_json::json!({ "run": RUN, "n": n, "body": body }),
        )?;
    }
    Ok(())
}

/// Another client's write, heard.
fn theirs(on: &mut Device, name: &str, args: &serde_json::Value) -> Result<(), String> {
    on.socket.write(name, args)?;
    on.socket.moved(&mut on.driven)?;
    on.answered()
}

/// `topped` beside 500 queued titles: a row the device deleted, then two answers.
fn queued(mut on: Device) -> Result<Vec<String>, String> {
    seeded(&mut on, &["a", "b", "c"])?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    for n in 0..500 {
        on.write(
            "titles:seed",
            &[("n", Value::Float64(f64::from(n))), ("title", text("t"))],
        )?;
    }
    on.socket.withhold(PUSH);
    on.network(true)?;
    on.write("reads:remove", &[("n", Value::Float64(0.0))]).ok();
    for body in ["b1", "b2"] {
        let args = serde_json::json!({ "run": RUN, "n": 1, "body": body });
        theirs(&mut on, "reads:bump", &args)?;
        on.note();
    }
    on.socket.unwithhold(&mut on.driven)?;
    on.end()
}

/// `streamed`: the device opens the done row its stream ended at.
fn streamed(mut on: Device) -> Result<Vec<String>, String> {
    seeded(&mut on, &["a", "done", "c", "d"])?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.write(
        "reads:bump",
        &[("n", Value::Float64(1.0)), ("body", text("open"))],
    )?;
    on.note();
    on.end()
}

/// `opened` kept over an earlier write and a later one the deployment refuses: the settlement the
/// caller hears, the watch and the device's list of the refused while the earlier is unreleased,
/// then the watch.
fn shut(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    let parent = on.placed(1)?;
    on.socket.write(
        "titles:seed",
        &serde_json::json!({ "run": RUN, "n": 0, "title": "shut" }),
    )?;
    let turned = |status: &str| serde_json::json!({ "run": RUN, "n": 0, "status": status });
    on.socket.write("reads:turn", &turned("on"))?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    let args = [("parent", text(&parent)), ("body", text("mine"))];
    let row = on.write("reads:shut", &args)?;
    on.note();
    on.driven.drive(vec![CoreInput::Watch {
        watch: WATCH + 1,
        provider: 0,
        request: request(CallKind::Query, "reads:refusals", &object(&[("row", row)])),
        hosted: true,
    }])?;
    on.socket.withhold(PUSH);
    on.network(true)?;
    theirs(&mut on, "reads:turn", &turned("off"))?;
    on.note();
    // No transition carries the earlier write's release while the pushes are answered.
    on.socket.stalled.insert(0);
    on.driven.heard = Some(Vec::new());
    on.socket.unwithhold(&mut on.driven)?;
    let ticked = on
        .driven
        .heard
        .iter()
        .flatten()
        .flat_map(|effect| match effect {
            CoreEffect::Tick { tick } => tick.events.as_slice(),
            _ => &[],
        });
    on.shown.extend(ticked.filter_map(|event| match event {
        TickEvent::Settlement { settlement } if settlement.outcome == Outcome::Rejected => {
            Some(format!("{} refused", settlement.function_name))
        }
        _ => None,
    }));
    on.note();
    on.network(false)?;
    on.note();
    on.shown.push(match published(&on.driven, WATCH + 1) {
        Some(Ok(value)) => spelled(&value),
        other => format!("{other:?}"),
    });
    on.socket.stalled.clear();
    on.end()
}

/// `saved` over a savepoint the deployment accepted and has not landed, kept by a write whose push it
/// has not run: before the savepoint lands, then once it lands with another client's write.
fn saved(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.placed(1)?;
    let row = (on.socket.rows("children")?.iter())
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("no child was placed")?;
    let named = [("row", text(&row))];
    on.watch(&named)?;
    on.network(true)?;
    on.note();
    // No transition lands the savepoint its push is answered for.
    on.socket.stalled.insert(0);
    let args = object(&[("run", text(RUN)), ("row", text(&row))]);
    on.driven.call(CallKind::Mutation, "reads:save", &args)?;
    on.answered()?;
    on.note();
    on.socket.withhold(PUSH);
    let point = object(&[
        ("run", text(RUN)),
        ("n", Value::Float64(0.0)),
        ("status", text("on")),
    ]);
    on.driven.call(CallKind::Mutation, "reads:turn", &point)?;
    on.answered()?;
    on.note();
    let turned = serde_json::json!({ "run": RUN, "n": 1, "status": "on" });
    on.socket.write("reads:turn", &turned)?;
    on.network(false)?;
    on.note();
    on.network(true)?;
    if on.socket.withholds() == 0 {
        return Err("the turn's push was never sent".to_owned());
    }
    on.note();
    on.socket.unwithhold(&mut on.driven)?;
    on.end()
}

/// `pointed` at a parent made offline whose push ran and whose answer was lost, another client's
/// child under it since.
fn unseen(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.watch(&[])?;
    on.network(true)?;
    on.network(false)?;
    on.place(1.0)?;
    on.driven.drive(vec![CoreInput::Network { online: true }])?;
    if !on.socket.severed(&mut on.driven, Severs::Carried)? {
        return Err("the parent's push was never sent".to_owned());
    }
    on.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    let parent = (on.socket.rows("parents")?.iter())
        .find(|row| row["run"] == RUN && row["n"] == 1.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the parent's push never ran")?;
    on.socket.write(
        "reads:put",
        &serde_json::json!({ "run": RUN, "parent": parent, "body": "theirs" }),
    )?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    on.end()
}

/// `agreed`: the device rewrites the row and turns the query from it, to a range the deployment's
/// answer never read, another client's child in it.
fn agreed(mut on: Device) -> Result<Vec<String>, String> {
    on.placed(0)?;
    on.placed(1)?;
    let row = on.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": RUN, "n": 0, "body": "a" }),
    )?;
    let row = row.as_str().ok_or("the insert answered no id")?;
    on.watch(&[("row", text(row))])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.write(
        "reads:bump",
        &[("n", Value::Float64(0.0)), ("body", text("mine"))],
    )?;
    on.note();
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    on.end()
}

/// Answers each token read the core asked with `user`'s token; how many it asked.
fn vouched(on: &mut Device, user: &str) -> Result<usize, String> {
    let asked = on.driven.heard.replace(Vec::new()).unwrap_or_default();
    let answers: Vec<_> = (asked.into_iter())
        .filter_map(|effect| match effect {
            CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                op,
                token: Some(token(user)),
                failure: None,
            }),
            _ => None,
        })
        .collect();
    let count = answers.len();
    if count > 0 {
        on.driven.drive(answers)?;
    }
    Ok(count)
}

/// `Device::network`, the token reads it starts answered as `user`.
fn reached(on: &mut Device, online: bool, user: &str) -> Result<(), String> {
    on.network(online)?;
    while vouched(on, user)? > 0 {
        on.answered()?;
    }
    Ok(())
}

/// `provider`'s source set to `user`'s.
fn signed(on: &mut Device, provider: u32, user: &str) -> Result<(), String> {
    on.driven.heard = Some(Vec::new());
    let call = on.driven.next_call();
    on.driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source: true,
        fresh: true,
    }])?;
    if vouched(on, user)? == 0 {
        return Err(format!("{user}'s token was never read"));
    }
    Ok(())
}

/// Every answer the watch published since the list was emptied, in order.
fn since(on: &Device) -> String {
    (on.driven.published.iter().flatten())
        .filter(|publication| publication.watch == WATCH)
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .map_or_else(|error| format!("{error:?}"), |value| spelled(&value)),
            Some(other) => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

/// `opened` on a device two accounts share, its watch made as the provider that signs them in, or as
/// none: Bob turns the query to a range his copy never read, then Alice signs in and writes a child,
/// then Bob signs in again over her answer, his write's push unanswered: all the watch published
/// from there until his copy landed.
fn switched(mut on: Device, made: bool) -> Result<Vec<String>, String> {
    on.placed(0)?;
    let parent = on.placed(1)?;
    let arrive = on.driven.next_call();
    on.driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = on.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    signed(&mut on, provider, "bob")?;
    reached(&mut on, true, "bob")?;
    on.driven.published = Some(Vec::new());
    let asked = request(CallKind::Query, on.query, &object(&[("run", text(RUN))]));
    on.driven.drive(vec![CoreInput::Watch {
        watch: WATCH,
        provider: if made { provider } else { 0 },
        request: CallRequest {
            stand: if made {
                Stand::Provider { provider }
            } else {
                Stand::Any
            },
            ..asked
        },
        hosted: true,
    }])?;
    on.answered()?;
    on.note();
    reached(&mut on, false, "bob")?;
    on.write(
        "reads:turn",
        &[("n", Value::Float64(0.0)), ("status", text("on"))],
    )?;
    on.note();
    signed(&mut on, provider, "alice")?;
    let turned = |status: &str| serde_json::json!({ "run": RUN, "n": 0, "status": status });
    on.socket.write("reads:turn", &turned("on"))?;
    reached(&mut on, true, "alice")?;
    on.note();
    reached(&mut on, false, "alice")?;
    on.write(
        "reads:put",
        &[("parent", text(&parent)), ("body", text("alice's"))],
    )?;
    on.note();
    on.socket.write("reads:turn", &turned("off"))?;
    let alices = on.driven.core.standing();
    on.driven.published = Some(Vec::new());
    signed(&mut on, provider, "bob")?;
    on.socket.withhold(PUSH);
    reached(&mut on, true, "bob")?;
    if on.driven.core.standing() == alices {
        return Err("bob's partition was never entered".to_owned());
    }
    if on.socket.withholds() == 0 {
        return Err("bob's push was never sent".to_owned());
    }
    on.shown.push(since(&on));
    on.socket.unwithhold(&mut on.driven)?;
    reached(&mut on, true, "bob")?;
    on.note();
    on.socket.close();
    Ok(on.shown)
}

/// The runs without the device's writes `topped` takes: over inserts after an answer, once an
/// answer lands over a waiting one, over four writes after that, and opened again, its count anew.
fn based(mut on: Device) -> Result<Vec<String>, String> {
    seeded(&mut on, &["a", "b", "c"])?;
    on.watch(&[])?;
    on.network(true)?;
    on.network(false)?;
    let runs = |on: &Device| on.driven.core.based_runs().to_string();
    let insert = |on: &mut Device, n: f64| {
        on.write(
            "reads:insert",
            &[("n", Value::Float64(n)), ("body", text("mine"))],
        )
        .map(drop)
    };
    insert(&mut on, -1.0)?;
    insert(&mut on, -2.0)?;
    on.shown.push(runs(&on));
    on.socket.withhold(PUSH);
    on.network(true)?;
    let args = serde_json::json!({ "run": RUN, "n": 0, "body": "a1" });
    theirs(&mut on, "reads:bump", &args)?;
    on.shown.push(runs(&on));
    on.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    for n in 3..7 {
        insert(&mut on, -f64::from(n))?;
    }
    on.shown.push(runs(&on));
    on.restart()?;
    insert(&mut on, -8.0)?;
    on.shown.push(runs(&on));
    on.socket.close();
    Ok(on.shown)
}

/// The store reads one offline insert takes in a watched list of `n` rows, and one beside it, in
/// another range of the list's table.
fn walked(pack: &str, program: &str, dir: &Path, n: u32) -> Result<[u64; 2], String> {
    let mut on = Device::open(
        pack,
        program,
        &dir.join(format!("walked-{n}")),
        "reads:wide",
    )?;
    for from in (0..n).step_by(1_000) {
        on.socket.write(
            "reads:bulk",
            &serde_json::json!({ "run": RUN, "from": from, "count": 1_000 }),
        )?;
    }
    on.watch(&[])?;
    on.network(true)?;
    on.network(false)?;
    let [listed, beside] = [RUN, "beside"].map(|run| {
        let args = object(&[
            ("run", text(run)),
            ("n", Value::Float64(-1.0)),
            ("body", text("mine")),
        ]);
        let mut wrote = Ok(None);
        let touched = storage::operated(&mut || {
            wrote = (on.driven).call(CallKind::Mutation, "reads:insert", &args);
            Ok(())
        })
        .map_err(|error| error.to_string())?;
        wrote?.ok_or("reads:insert never settled")?;
        Ok::<u64, String>(
            touched
                .values()
                .map(|[reads, _, scans]| reads + scans)
                .sum(),
        )
    });
    let shown = match published(&on.driven, WATCH) {
        Some(Ok(Value::Array(thousands))) => (thousands.iter())
            .map(|rows| match rows {
                Value::Array(rows) => rows.len(),
                _ => 0,
            })
            .sum::<usize>(),
        other => return Err(format!("reads:wide showed {other:?}")),
    };
    on.socket.close();
    if shown != n as usize + 1 {
        return Err(format!(
            "reads:wide showed {shown} rows of {n} and one more"
        ));
    }
    Ok([listed?, beside?])
}

/// `labelled`: the device writes under the first of another client's two parents.
fn labelled(mut on: Device) -> Result<Vec<String>, String> {
    let first = on.placed(0)?;
    on.placed(1)?;
    on.watch(&[])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.write(
        "reads:put",
        &[("parent", text(&first)), ("body", text("mine"))],
    )?;
    on.note();
    on.end()
}

/// `matched`: the device writes one more title the search on screen matches.
fn matched(mut on: Device) -> Result<Vec<String>, String> {
    on.socket.write(
        "titles:seed",
        &serde_json::json!({ "run": RUN, "n": 0, "title": "alpha theirs" }),
    )?;
    on.watch(&[("query", text("alpha"))])?;
    on.network(true)?;
    on.note();
    on.network(false)?;
    on.write(
        "titles:seed",
        &[("n", Value::Float64(1.0)), ("title", text("alpha mine"))],
    )?;
    on.note();
    on.end()
}

type Row = (
    &'static str,
    &'static str,
    fn(Device) -> Result<Vec<String>, String>,
    &'static [&'static str],
);

const ROWS: [Row; 21] = [
    (
        "an answer another account's unsent write is in leaves a watch made as no provider once this account is admitted online, whose own waiting write no run can show",
        "reads:opened",
        |on| switched(on, false),
        &[
            "0off:1off:",
            "0off:1off:",
            "0on:1off:theirs",
            "0on:1off:theirs,alice's",
            "0off:1off:",
            "0on:1off:theirs",
        ],
    ),
    (
        "once another account was signed in between and this one is admitted again online, its unsent write turning the query to a range its copy never covered, the watch keeps the deployment's answer until the write's push is answered",
        "reads:opened",
        |on| switched(on, true),
        &[
            "0off:1off:",
            "0off:1off:",
            "0on:1off:theirs",
            "0on:1off:theirs,alice's",
            "loading > 0off:1off:",
            "0on:1off:theirs",
        ],
    ),
    (
        "a savepoint the deployment accepted stays in a kept answer until it lands, and the answer then ends though a later write is unsent",
        "reads:saved",
        saved,
        &[
            "theirs:0off:1off::",
            "theirs:0off:1off:retained:",
            "theirs:0off:1off:retained:",
            "theirs:0off:1off:retained:",
            "theirs:0off:1on:retained:",
            "theirs:0on:1on:retained:theirs",
        ],
    ),
    (
        "beside 500 edits queued to another table, a list the device cannot rebuild shows each of the deployment's answers as it lands",
        "reads:topped",
        queued,
        &["a,b", "a,b1", "a,b2", "b2,c"],
    ),
    (
        "a stream the handler leaves at a done row the device then opened shows the deployment's answer until the next lands, rows it was never told of standing past it",
        "reads:streamed",
        streamed,
        &["a,done", "a,done", "a,open,c,d"],
    ),
    (
        "a write in a kept answer refused while an earlier one is unreleased reaches its caller and the device's list at once, and what it showed leaves once the earlier is released",
        "reads:opened",
        shut,
        &[
            "0on:1off:theirs",
            "0on:1off:theirs,mine",
            "0on:1off:theirs,mine",
            "reads:shut refused",
            "0on:1off:theirs,mine",
            "0on:1off:theirs,mine",
            "rejected",
            "0on:1off:theirs",
        ],
    ),
    (
        "under a parent whose push ran unheard a count leaves out another client's child until the writes in that answer are released",
        "reads:pointed",
        unseen,
        &["0on:1off:1", "0on:1off:2"],
    ),
    (
        "without the device's writes a list and a get of one row it wrote hold the same version, so the range a handler reads where they differ stays unread",
        "reads:agreed",
        agreed,
        &[
            "0off:a:a:1off",
            "0off:mine:mine:1off",
            "0off:mine:mine:1off",
            "0on:1off:theirs",
        ],
    ),
    (
        "a list that ends in take runs without the device's writes at most once an answer landed or watch opened",
        "reads:topped",
        based,
        &["0", "1", "1", "1"],
    ),
    (
        "a parent this device made offline shows with the children under it, opened again offline too",
        "reads:spaced",
        spaced,
        &[
            "0off:theirs",
            "0off:theirs,1off:mine",
            "0off:theirs,1off:mine",
            "0off:theirs,1off:mine,more",
            "0off:theirs,1off:mine,more",
        ],
    ),
    (
        "a write that turns a query to the range under a parent this device made and the deployment never answered shows, no other client's row being there",
        "reads:pointed",
        unanswered,
        &["0off:Null:0", "0on:1off:1", "0on:1off:1", "0on:1off:1"],
    ),
    (
        "a write that turns a query to the range under a parent this device made and the deployment accepted, where another client's row the device lacks stands, keeps the last answer until the next lands",
        "reads:pointed",
        accepted,
        &["0off:1off:0", "0off:1off:0", "0on:1off:2"],
    ),
    (
        "a write that turns a query back to a range the device walked before another client turned it away, where a row that client wrote since stands, keeps the last answer until the next lands",
        "reads:pointed",
        stale,
        &["0on:1off:1", "0off:1off:0", "0off:1off:0", "0on:1off:2"],
    ),
    (
        "a page made offline whose push ran and whose answer was lost shows what the device writes in it offline",
        "reads:nested",
        unheard,
        &["1off:mine", "1off:mine,more", "1off:mine,more"],
    ),
    (
        "a page made offline and named by its id shows what the device writes in it, online before its push ran and offline after",
        "reads:nested",
        unpushed,
        &[
            "1off:mine",
            "1off:mine",
            "1off:mine",
            "1off:mine,more",
            "1off:mine,more",
        ],
    ),
    (
        "a page made offline and found by another field stays on screen over the deployment's null answered before its push ran, offline again too, until the push settles",
        "reads:found",
        unpushed,
        &[
            "1off:mine",
            "1off:mine",
            "1off:mine",
            "1off:mine,more",
            "1off:mine,more",
        ],
    ),
    (
        "a page made offline and found by another field, answered null before its push ran, leaves the screen once another client deleted it after the push",
        "reads:found",
        unmade,
        &["1off:mine", "1off:mine", "1off:mine", "Null"],
    ),
    (
        "a page made offline and found by another field, answered null before its push ran, leaves the screen once the push is refused",
        "reads:found",
        refused,
        &["1off:mine", "1off:mine", "1off:mine", "Null"],
    ),
    (
        "a page made offline and found by another field, answered null before its push ran, stays on screen opened again offline, the store closed between",
        "reads:found",
        reopened,
        &[
            "1off:mine",
            "1off:mine",
            "1off:mine",
            "1off:mine",
            "1off:mine",
        ],
    ),
    (
        "a list naming each row's newest child, which it never returns, keeps its last answer over the device's own newer one until the next lands: the child it withheld stands in that range",
        "reads:labelled",
        labelled,
        &[
            "0off:theirs,1off:theirs",
            "0off:theirs,1off:theirs",
            "0off:mine,1off:theirs",
        ],
    ),
    (
        "a search shows a title the device wrote offline that it matches: no condition is set on a search, whose answer the device may rank otherwise than the deployment",
        "reads:matched",
        matched,
        &[
            "alpha theirs",
            "alpha mine,alpha theirs",
            "alpha mine,alpha theirs",
        ],
    ),
];

/// Prints each row's gate and answers whether every one holds.
pub(super) fn run(pack: &str, program: &str, dir: &Path) -> bool {
    let mut held = true;
    for (at, (gate, query, row, expected)) in ROWS.into_iter().enumerate() {
        let shown = Device::open(pack, program, &dir.join(format!("ranged-{at}")), query)
            .and_then(row)
            .unwrap_or_else(|error| vec![error]);
        let pass = shown == expected;
        held &= pass;
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("{query}: {gate} (docs/spec/queries/watches.yaml, Rebuilt, Stood, Unseen)"),
                "pass": pass,
                "facts": { "shown": shown, "expected": expected },
            })
        );
    }
    match walked(pack, program, dir, 1_000)
        .and_then(|small| Ok((small, walked(pack, program, dir, 10_000)?)))
    {
        Ok((small, large)) => {
            // Each row is read once: a second run over the list reads each again.
            let rows = [
                (
                    "store reads of an own insert in a watched list of n rows, each read once",
                    "<= n + 32",
                    [1_000 + BESIDE, 10_000 + BESIDE],
                ),
                (
                    "store reads of an own insert beside a watched list of n rows, in another range of its table",
                    "<= 32",
                    [BESIDE, BESIDE],
                ),
                (
                    "store reads of an own insert in a watched list ten times as long, whose handler runs over the whole list again",
                    "<= 2x",
                    [u64::MAX, 2 * small[0]],
                ),
            ];
            let mut pass = true;
            for (at, (gate, bound, [least, most])) in rows.into_iter().enumerate() {
                let at = at % 2;
                let within = small[at] <= least && large[at] <= most;
                pass &= within;
                println!(
                    "{}",
                    bench_trace::gate(
                        "withheld",
                        gate,
                        "reads",
                        (1_000, 10_000),
                        (small[at], large[at]),
                        bound,
                        within,
                    )
                );
            }
            held & pass
        }
        Err(error) => {
            eprintln!("withheld walked: {error}");
            false
        }
    }
}
