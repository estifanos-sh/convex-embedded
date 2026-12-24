//! `carried <pack> <socket> [dir]`: a call the deployment decides, carried across an emptying of
//! its device's store, over the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/storage/outbox.md, Crossed; docs/spec/fields/base.yaml, Restart). Bob's device shows
//! one collaborative field; he writes it whole with his addition through `kinds:put`, which names
//! a note his device was never handed, so the deployment decides the call, and another member adds
//! to the same field while it waits. The field is a text, a set, a list or a map; the set's call
//! also waits through each of the other ways an emptying and a send can meet ([`Way`]). He also
//! makes notes, whose declared titles stand for no value another member wrote.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use serde_json::{Value as Json, json};
use value::Value;

use super::belated::forwards;
use super::parked::{booted, drive};
use super::{Cut, Dies, Driven, Peer, Severs, World, request, token};
use crate::scale::driver::SIGNED_OUT;

const ITEM: &str = "core carried calls";
const RUN: &str = "carried";
const PUT: &str = "kinds:put";
const MARK: &str = "kinds:mark";
/// A plain mutation, which only the deployment runs and no outbox keeps.
const PLAIN: &str = "controls:seed";
const REFUSED: &str = "EMBEDDED_REJECTED";
const SHOWN: u32 = 1;

/// What happens to Bob's call between his making it and the deployment deciding it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Made offline, his store emptied as his app opens it again.
    Opened,
    /// The same, his app closed and opened once more before he is back.
    Relaunched,
    /// The same, his store emptied a second time.
    Twice,
    /// Made offline, his store emptied in place with his caller still waiting.
    Corrupt,
    /// Made offline behind a write of his own, his store emptied in place by the reset that write's
    /// push meets once he is back.
    Reset,
    /// Sent, its socket dead before the deployment had it, his store then emptied in place.
    Sent,
    /// Sent and run, its answer lost, his store then emptied in place: the other member adds after,
    /// to the field as his call left it.
    Ran,
    /// Sent and unanswered when the reset lands that empties his store in place.
    InFlight,
    /// Sent before a reset and run after it began, its answer heard before his device learns of the
    /// reset any other way.
    Late,
    /// Made offline, his app closed and opened with its store whole.
    Whole,
}

impl Way {
    /// Whether his store empties under his running app, whose callers still wait.
    const fn in_place(self) -> bool {
        matches!(
            self,
            Self::Corrupt | Self::Reset | Self::Sent | Self::Ran | Self::InFlight | Self::Late
        )
    }
}

/// The field a run writes, with its value before, as Bob writes it, as the other member does, over
/// that value and over his, and what each added.
struct Field {
    name: &'static str,
    base: Json,
    his: Json,
    hers: Json,
    both: Json,
    added: (Json, Json),
}

/// What a run found.
struct Found {
    his: bool,
    hers: bool,
    refused: Vec<String>,
    /// The code Bob's caller heard, empty where his call returned, none where none was left.
    heard: Option<String>,
}

fn fields(notes: &[Json; 3]) -> [Field; 4] {
    let [first, second, third] = notes;
    [
        Field {
            name: "text",
            base: json!("base"),
            his: json!("base his"),
            hers: json!("hers base"),
            both: json!("hers base his"),
            added: (json!("his"), json!("hers")),
        },
        Field {
            name: "set",
            base: json!([1]),
            his: json!([1, 2]),
            hers: json!([1, 3]),
            both: json!([1, 2, 3]),
            added: (json!(2), json!(3)),
        },
        Field {
            name: "order",
            base: json!([first]),
            his: json!([first, second]),
            hers: json!([first, third]),
            both: json!([first, second, third]),
            added: (second.clone(), third.clone()),
        },
        Field {
            name: "map",
            base: json!({ "a": 1 }),
            his: json!({ "a": 1, "b": 2 }),
            hers: json!({ "a": 1, "c": 3 }),
            both: json!({ "a": 1, "b": 2, "c": 3 }),
            added: (json!("b"), json!("c")),
        },
    ]
}

/// Whether `value` holds what `added` names: an item, a key or a word.
fn holds(value: &Json, added: &Json) -> bool {
    match value {
        Json::Array(items) => items
            .iter()
            .any(|item| item == added || item.as_f64().is_some_and(|n| Some(n) == added.as_f64())),
        Json::Object(entries) => added.as_str().is_some_and(|key| entries.contains_key(key)),
        Json::String(text) => added.as_str().is_some_and(|word| text.contains(word)),
        _ => false,
    }
}

fn put(id: &Json, by: &Json, field: &str, value: &Json) -> Json {
    json!({ "id": id, "by": by, field: value })
}

/// Bob's store emptied in place, as bytes a checksum refuses end it.
fn corrupted(world: &mut World) -> Result<(), String> {
    let peer = world.peer_mut(1)?;
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    world.settle()?;
    if world.peer(1)?.driven.ended {
        return Err("bob's store ended and did not open again".to_owned());
    }
    Ok(())
}

/// Bob's store made unreadable and opened again, which empties it, still offline.
fn emptied(world: &mut World) -> Result<(), String> {
    world.peer(1)?.driven.unlaid()?;
    world.restart_between(1, false, &|_| Ok(()))
}

/// Bob's call sent over a socket that dies at it as `dies` says, then his network gone.
fn severed(world: &mut World, (name, args): (&str, &Value), dies: Dies) -> Result<u32, String> {
    world.socket.cut = Cut::Armed {
        severs: Severs::Forward,
        dies,
    };
    let call = drive(world, CallKind::Mutation, name, args)?;
    world.settle()?;
    if world.socket.cut != Cut::Died {
        return Err("bob's device never sent his call as a forward".to_owned());
    }
    world.socket.cut = Cut::Whole;
    world.network(1, false)?;
    Ok(call)
}

/// Bob's call sent and kept from the deployment, which has yet to answer it.
fn flying(world: &mut World, (name, args): (&str, &Value)) -> Result<u32, String> {
    world.socket.withhold("embedded:push");
    let call = drive(world, CallKind::Mutation, name, args)?;
    world.settle()?;
    match world.socket.unread() {
        1 => Ok(call),
        sent => Err(format!("bob's device sent {sent} pushes, not his one call")),
    }
}

/// A reset begun, then Bob's call of `name` kept from the deployment until now run and answered: his
/// device sends it again under its mutation id, naming the epoch it then holds.
fn late(world: &mut World, name: &str) -> Result<(), String> {
    world.socket.rotate()?;
    world.socket.heard = Some(Vec::new());
    let World { socket, peers, .. } = world;
    let bob = peers.get_mut(1).ok_or("no such device")?;
    socket.seat(bob.session);
    socket.unwithhold(&mut bob.driven)?;
    world.settle()?;
    let sent = forwards(world, name);
    let named = |frame: &str| {
        let frame: Json = serde_json::from_str(frame).map_err(|error| error.to_string())?;
        Ok::<_, String>(frame["args"][0]["request"]["epoch"].clone())
    };
    let [(first, call), (again, resent)] = sent.as_slice() else {
        return Err(format!(
            "bob's call was sent {} times, not twice",
            sent.len()
        ));
    };
    if call != resent || named(first)? == named(again)? {
        return Err(format!(
            "bob's call was sent again as {again}, first as {first}"
        ));
    }
    Ok(())
}

/// Bob's calls of `name` made in order and carried as `way` says, the first sent where the way
/// sends one, while the other member writes `theirs`.
fn carried(
    world: &mut World,
    way: Way,
    (name, args): (&str, &[Value]),
    theirs: Option<&Json>,
) -> Result<Vec<u32>, String> {
    let mut calls = Vec::with_capacity(args.len());
    let mut left = args.iter();
    let mut sent = || left.next().map(|args| (name, args)).ok_or("no call");
    match way {
        Way::Sent => calls.push(severed(world, sent()?, Dies::Unsent)?),
        Way::Ran => calls.push(severed(world, sent()?, Dies::Ran { first: None })?),
        Way::InFlight => calls.push(flying(world, sent()?)?),
        Way::Late => {
            // Alone, so no other device's identity read begins the reset for it.
            world.network(0, false)?;
            world.socket.withhold("embedded:push");
            let (name, args) = sent()?;
            calls.push(drive(world, CallKind::Mutation, name, args)?);
            world.settle()?;
        }
        _ => {
            world.network(1, false)?;
            if way == Way::Reset {
                let first = Value::parse(&json!({ "run": RUN, "n": 1 }).to_string())?;
                drive(world, CallKind::Mutation, "spreads:seed", &first)?;
                world.settle()?;
            }
        }
    }
    for args in left {
        calls.push(drive(world, CallKind::Mutation, name, args)?);
        world.settle()?;
    }
    for call in &calls {
        if let Some(answer) = world.peer_mut(1)?.driven.settled(*call) {
            return Err(format!(
                "bob's call was decided before he was back: {answer:?}"
            ));
        }
    }
    // The reset reaches a device still online, its call unanswered on the socket that brings it.
    let online = matches!(way, Way::InFlight | Way::Late);
    if online && let Some(theirs) = theirs {
        world.socket.write(PUT, theirs)?;
    }
    match way {
        Way::Opened => emptied(world)?,
        Way::Relaunched => {
            emptied(world)?;
            world.restart_between(1, false, &|_| Ok(()))?;
        }
        Way::Twice => {
            emptied(world)?;
            emptied(world)?;
        }
        Way::Corrupt | Way::Sent | Way::Ran => corrupted(world)?,
        Way::Reset | Way::InFlight => world.socket.rotate()?,
        Way::Late => late(world, name)?,
        Way::Whole => world.restart_between(1, false, &|_| Ok(()))?,
    }
    if !online && let Some(theirs) = theirs {
        world.socket.write(PUT, theirs)?;
    }
    if !online {
        world.network(1, true)?;
    }
    world.settle()?;
    let empties = world.peer(1)?.driven.core.empties();
    if way.in_place() != (empties > 0) {
        return Err(format!("bob's store emptied {empties} times in place"));
    }
    Ok(calls)
}

/// What Bob's caller of `call` heard: a code, empty where the call returned, none where nothing.
fn heard(world: &mut World, call: u32) -> Result<Option<String>, String> {
    let answer = world.peer_mut(1)?.driven.settled(call);
    Ok(answer.map(|answer| match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => {
            let data = failure.data.as_ref().and_then(|data| data.get("code"));
            data.and_then(Value::as_str)
                .map_or(failure.message, str::to_owned)
        }
        _ => String::new(),
    }))
}

/// Bob's device shows the run's one row, and the notes the calls name.
fn shown(world: &mut World) -> Result<(Json, [Json; 3]), String> {
    let made = world.socket.write("kinds:own", &json!({ "run": RUN }))?;
    let other = world
        .socket
        .write("kinds:own", &json!({ "run": "other" }))?;
    let notes = [&made["first"], &made["second"], &other["first"]].map(Clone::clone);
    let shown = Value::parse(&json!({ "run": RUN }).to_string())?;
    let provider = world.peer(1)?.provider;
    world.peer_mut(1)?.driven.drive(vec![CoreInput::Watch {
        watch: SHOWN,
        provider,
        request: request(CallKind::Query, "kinds:get", &shown),
        hosted: true,
    }])?;
    Ok((json!({ "row": made["row"], "by": other["second"] }), notes))
}

/// The run's row at the deployment.
fn stored(world: &mut World, id: &Json) -> Result<Json, String> {
    let rows = world.socket.rows("kinds")?;
    let row = rows.into_iter().find(|row| row["_id"] == *id);
    row.ok_or_else(|| "the row is gone".to_owned())
}

/// The request number of each frame the deployment read of Bob's [`MARK`] calls, in order.
fn numbered(world: &mut World) -> Result<Vec<Json>, String> {
    forwards(world, MARK)
        .into_iter()
        .map(|(frame, _)| {
            let frame: Json = serde_json::from_str(&frame).map_err(|error| error.to_string())?;
            Ok(frame["requestId"].clone())
        })
        .collect()
}

/// Bob's device signed in as `user` from here on.
fn signed(world: &mut World, user: &str) -> Result<(), String> {
    let peer = world.peer_mut(1)?;
    peer.token = token(user);
    let (call, provider) = (peer.driven.next_call(), peer.provider);
    peer.driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source: true,
        fresh: true,
    }])?;
    world.settle()
}

/// The faults of Bob's call sent before a corrupt end that never reached the deployment, his device
/// then signed in to Carol's account and back to his: a caller not told his account left, a frame
/// of it while hers stood, and, once he is back, the call sent other than once, uncrossed, or run
/// other than once (docs/spec/sync/auth/partitions.yaml, Unpushed; docs/spec/sync/reset.md,
/// Carried).
fn switched(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let (named, _) = shown(&mut world)?;
        world.settle()?;
        let args = json!({ "id": named["row"], "by": named["by"], "mark": "a" });
        let args = Value::parse(&args.to_string())?;
        let call = severed(&mut world, (MARK, &args), Dies::Unsent)?;
        corrupted(&mut world)?;
        world.socket.heard = Some(Vec::new());
        signed(&mut world, "carol")?;
        world.network(1, true)?;
        let answer = world.peer_mut(1)?.driven.settled(call);
        let left = matches!(answer, Some(CoreAnswer::Left));
        let hers = forwards(&mut world, MARK).len();
        let under = stored(&mut world, &named["row"])?;
        world.socket.heard = Some(Vec::new());
        signed(&mut world, "bob")?;
        let his = forwards(&mut world, MARK);
        let crossed = his
            .iter()
            .filter_map(|(frame, _)| serde_json::from_str::<Json>(frame).ok())
            .filter(|frame| frame["args"][0]["request"]["crossed"] == true)
            .count();
        let row = stored(&mut world, &named["row"])?;
        let again = world.peer_mut(1)?.driven.settled(call);
        eprintln!(
            "{}",
            json!({ "switched": row["derived"], "heard": format!("{answer:?}"), "again": again.is_some(), "under": under["derived"], "hers": hers, "his": his.len(), "crossed": crossed })
        );
        Ok(u64::from(!left)
            + u64::from(again.is_some())
            + hers as u64
            + u64::from(!under["derived"].is_null())
            + u64::from(his.len() != 1 || crossed != 1)
            + u64::from(row["derived"] != "a"))
    })();
    world.socket.close();
    ran
}

/// How Bob's store ends once a reset emptied it and before his account is read again, his calls held
/// for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// A sync fails, and the store opens again.
    Failed,
    /// The same twice, the second before his account is read.
    Twice,
    /// The same, his device signed in to Carol's account before his is read, and back to his.
    Switched,
    /// His app closes the store, and opens again.
    Closed,
    /// A sync fails and his app closes the store before it opens again.
    FailedClosed,
}

/// Bob's calls of [`MARK`] with `args`, the first sent and unanswered and the rest waiting behind a
/// write of his, and then one of [`PLAIN`], held by a store a reset emptied whose account no token
/// read has named yet.
fn held(world: &mut World, args: &[Value]) -> Result<(Vec<u32>, u32), String> {
    let (first, rest) = args.split_first().ok_or("no call")?;
    let mut calls = vec![flying(world, (MARK, first))?];
    let write = Value::parse(&json!({ "run": RUN, "n": 1 }).to_string())?;
    drive(world, CallKind::Mutation, "spreads:seed", &write)?;
    for args in rest {
        calls.push(drive(world, CallKind::Mutation, MARK, args)?);
    }
    let plain = Value::parse(&json!({ "run": RUN, "count": 1 }).to_string())?;
    let plain = drive(world, CallKind::Mutation, PLAIN, &plain)?;
    world.settle()?;
    world.socket.rotate()?;
    let mut resting = vec![false; world.peers.len()];
    while world.peer(1)?.driven.core.empties() == 0 {
        if !world.round(&mut resting)? {
            return Err("the reset never emptied bob's store".to_owned());
        }
    }
    if world.peer(1)?.driven.core.store_partition() != SIGNED_OUT {
        return Err("bob's account was read before his store could end".to_owned());
    }
    for call in calls.iter().chain([&plain]) {
        if let Some(answer) = world.peer_mut(1)?.driven.settled(*call) {
            return Err(format!(
                "bob's call was decided before his store could end: {answer:?}"
            ));
        }
    }
    Ok((calls, plain))
}

/// Every answer Bob's caller of `call` heard.
fn answers(world: &mut World, call: u32) -> Result<Vec<CoreAnswer>, String> {
    let driven = &mut world.peer_mut(1)?.driven;
    Ok(std::iter::from_fn(|| driven.settled(call)).collect())
}

/// Runs Bob's device until it idles, and refuses the case unless his store opened again holding
/// `calls`, his account still unread.
fn opened_again(world: &mut World, calls: &[u32]) -> Result<(), String> {
    let driven = &mut world.peer_mut(1)?.driven;
    driven.drive(Vec::new())?;
    if driven.core.store_partition() != SIGNED_OUT {
        return Err("bob's account was read before his store ended again".to_owned());
    }
    // An ended store refuses the read; its outbox still answers from memory.
    if let Err(error) = driven.core.refused_all() {
        return Err(format!("bob's store had not opened again: {error}"));
    }
    for call in calls {
        let id = driven.core.durable_of(*call).ok_or("a call of no record")?;
        if !matches!(driven.core.outbox_call(id), Ok(Some(_))) {
            return Err("bob's store opened again without his call".to_owned());
        }
    }
    Ok(())
}

/// The faults of Bob's sent call and his waiting one, held as `end` ends his store: a close that
/// answers other than done, or the failure that ended its store; a caller who hears other than one
/// answer, or another than the end leaves him (its return, that his account left, or that its
/// outcome is not known); a frame of either while
/// Carol's account stood; the two run other than once each, in order and as him, once his is back;
/// and a plain mutation held with them, which nothing keeps, run or told other than once that it
/// ended unsent
/// (docs/spec/storage/end.md, Reopen; docs/spec/sync/auth/partitions.yaml, Unpushed).
fn ended(pack: &str, program: &str, dir: &Path, end: End) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let (named, _) = shown(&mut world)?;
        world.settle()?;
        let args = ["a", "b"]
            .map(|mark| json!({ "id": named["row"], "by": named["by"], "mark": mark }).to_string())
            .iter()
            .map(|args| Value::parse(args))
            .collect::<Result<Vec<_>, _>>()?;
        let (calls, plain) = held(&mut world, &args)?;
        world.socket.heard = Some(Vec::new());
        if end == End::Twice {
            world.peer_mut(1)?.driven.unsynced();
            opened_again(&mut world, &calls)?;
        }
        let driven = &mut world.peer_mut(1)?.driven;
        if end != End::Closed {
            driven.unsynced();
        }
        let mut faults = 0;
        let mut hers = 0;
        match end {
            End::Failed | End::Twice => world.settle()?,
            End::Switched => {
                signed(&mut world, "carol")?;
                hers = forwards(&mut world, MARK).len() as u64;
                let row = stored(&mut world, &named["row"])?;
                faults += u64::from(!row["derived"].is_null());
            }
            End::Closed | End::FailedClosed => {
                let close = driven.next_call();
                driven.drive(vec![CoreInput::Close { call: close }])?;
                // docs/spec/storage/close.md, Settled
                faults += u64::from(!match driven.settled(close) {
                    Some(CoreAnswer::Done) => end == End::Closed,
                    Some(CoreAnswer::Failed { failure }) => {
                        end == End::FailedClosed
                            && failure.code.as_deref() == Some("EMBEDDED_STORE_ENDED")
                    }
                    _ => false,
                });
            }
        }
        let mut told = Vec::with_capacity(calls.len());
        for call in &calls {
            told.push(answers(&mut world, *call)?);
        }
        let plain = answers(&mut world, plain)?;
        match end {
            End::Failed | End::Twice => {}
            End::Switched => signed(&mut world, "bob")?,
            End::Closed | End::FailedClosed => world.restart_between(1, true, &|_| Ok(()))?,
        }
        for (call, told) in calls.iter().zip(&mut told) {
            if matches!(end, End::Failed | End::Twice | End::Switched) {
                told.extend(answers(&mut world, *call)?);
            }
            faults += u64::from(!match (end, told.as_slice()) {
                (End::Failed | End::Twice, [CoreAnswer::Returned { .. }])
                | (End::Switched, [CoreAnswer::Left]) => true,
                (End::Closed | End::FailedClosed, [CoreAnswer::Failed { failure }]) => {
                    failure.code.as_deref() == Some("EMBEDDED_HOSTED_INDETERMINATE")
                }
                _ => false,
            });
        }
        let rows = world.socket.rows("controlRows")?;
        let ran = rows.iter().filter(|row| row["run"] == RUN).count();
        // docs/spec/sync/reset.md, Carried; docs/spec/storage/close.md, Drained
        let refused = match plain.as_slice() {
            [CoreAnswer::Failed { failure }] => failure.code.as_deref(),
            _ => None,
        };
        let ends = match end {
            End::Failed | End::Twice | End::Switched => "EMBEDDED_STORE_ENDED",
            End::Closed | End::FailedClosed => "EMBEDDED_CLOSED",
        };
        faults += u64::from(refused != Some(ends)) + ran as u64;
        let subjects: Vec<Json> = world
            .socket
            .applied()?
            .into_iter()
            .filter(|run| run["path"] == MARK)
            .map(|run| run["subject"].clone())
            .collect();
        faults += u64::from(subjects != ["session-bob", "session-bob"]);
        let row = stored(&mut world, &named["row"])?;
        eprintln!(
            "{}",
            json!({ "ended": format!("{end:?}"), "row": row["derived"], "heard": format!("{told:?}"), "plain": refused, "subjects": subjects, "hers": hers, "faults": faults })
        );
        Ok(faults + hers + u64::from(row["derived"] != "ab"))
    })();
    world.socket.close();
    ran
}

/// The faults of `marks` appended by Bob's calls in order, carried as `way` says, his app signed in
/// once at its start or never given a provider: the row as anything but each mark once in order,
/// and each caller that did not hear his call return.
fn marked(
    pack: &str,
    program: &str,
    dir: &Path,
    (way, signed, marks): (Way, bool, &[&str]),
) -> Result<u64, String> {
    let mut world = if signed {
        booted(pack, program, dir)?
    } else {
        unprovided(pack, program, dir)?
    };
    let ran = (|| -> Result<u64, String> {
        let (named, _) = shown(&mut world)?;
        world.settle()?;
        let args = marks
            .iter()
            .map(|mark| {
                let args = json!({ "id": named["row"], "by": named["by"], "mark": mark });
                Value::parse(&args.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        world.socket.heard = Some(Vec::new());
        let calls = carried(&mut world, way, (MARK, &args), None)?;
        let numbers = numbered(&mut world)?;
        if way == Way::Ran && numbers.len() != 2 {
            return Err(format!("bob's call was not sent twice: {numbers:?}"));
        }
        let row = stored(&mut world, &named["row"])?;
        let answers = calls
            .into_iter()
            .map(|call| heard(&mut world, call))
            .collect::<Result<Vec<_>, _>>()?;
        eprintln!(
            "{}",
            json!({ "marked": format!("{way:?}"), "signed": signed, "row": row["derived"], "heard": answers, "numbers": numbers })
        );
        let unheard = answers.iter().filter(|heard| heard.as_deref() != Some(""));
        // docs/spec/sync/reset.md, Carried
        let renumbered = way == Way::Ran && numbers.first() != numbers.last();
        Ok(u64::from(row["derived"] != marks.concat())
            + unheard.count() as u64
            + u64::from(renumbered))
    })();
    world.socket.close();
    ran
}

/// [`booted`] with Bob's app never handing its core a token provider's source, as one with no auth
/// does not.
pub(super) fn unprovided(pack: &str, program: &str, dir: &Path) -> Result<World, String> {
    let mut world = World::open(program)?;
    for (user, name) in [(1, "alice"), (2, "bob")] {
        let mut peer = Peer::new(name, user, Driven::apart(pack, &dir.join(name))?);
        if name == "bob" {
            peer.arrive()?;
        } else {
            peer.token = token(name);
            peer.boot()?;
        }
        world.peers.push(peer);
    }
    world.settle()?;
    Ok(world)
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    (at, way): (usize, Way),
) -> Result<Found, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Found, String> {
        let (named, notes) = shown(&mut world)?;
        let (id, by) = (&named["row"], &named["by"]);
        let field = fields(&notes).into_iter().nth(at).ok_or("no such field")?;
        let args = |value: &Json| put(id, by, field.name, value);
        world.socket.write(PUT, &args(&field.base))?;
        world.settle()?;
        let his = Value::parse(&args(&field.his).to_string())?;
        let theirs = if way == Way::Ran {
            &field.both
        } else {
            &field.hers
        };
        let calls = carried(&mut world, way, (PUT, &[his]), Some(&args(theirs)))?;
        let row = stored(&mut world, id)?;
        let value = &row[field.name];
        let heard = match calls.first() {
            Some(call) => heard(&mut world, *call)?,
            None => None,
        };
        let refused = world
            .peer(1)?
            .driven
            .core
            .refused_all()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|revision| revision.get("path").and_then(Value::as_str) == Some(PUT))
            .filter_map(super::oracle::rejected)
            .collect();
        eprintln!(
            "{}",
            json!({ "carried": format!("{way:?}"), "field": field.name, "value": value, "heard": heard, "refused": refused, "failed": world.socket.refused()? })
        );
        Ok(Found {
            his: holds(value, &field.added.0),
            hers: holds(value, &field.added.1),
            refused,
            heard,
        })
    })();
    world.socket.close();
    ran
}

/// The faults of a run: the other member's addition stands, and Bob's stands where the deployment
/// had it before the emptying or none came, and is otherwise refused once, to him or to a revision
/// his device keeps. The caller of a call a store emptied in place still waits, so he hears it.
fn faults(way: Way, found: &Found) -> u64 {
    let waits = way.in_place();
    let unheard = u64::from(waits && found.heard.is_none());
    let told: Vec<&str> = found
        .refused
        .iter()
        .chain(found.heard.iter().filter(|code| !code.is_empty()))
        .map(String::as_str)
        .collect();
    match way {
        // docs/spec/fields/base.yaml, Restart: a forward no emptying crossed is diffed at head.
        Way::Whole => u64::from(!found.his) + told.len() as u64,
        Way::Ran => u64::from(!found.his) + u64::from(!found.hers) + told.len() as u64 + unheard,
        _ => u64::from(!found.hers) + u64::from(told != [REFUSED]) + unheard,
    }
}

/// The rows of a field written whole while another member adds to it.
fn fielded(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for (field, way, name) in [
        (
            0,
            Way::Opened,
            "text: a waiting call his emptied store carried leaves another member's words and is refused once",
        ),
        (
            1,
            Way::Opened,
            "set: a waiting call his emptied store carried leaves another member's item and is refused once",
        ),
        (
            2,
            Way::Opened,
            "list: a waiting call his emptied store carried leaves another member's item and is refused once",
        ),
        (
            3,
            Way::Opened,
            "map: a waiting call his emptied store carried leaves another member's entry and is refused once",
        ),
        (
            1,
            Way::Relaunched,
            "relaunched: the same once his app opened again after the emptying",
        ),
        (
            1,
            Way::Twice,
            "twice: the same once his store emptied a second time",
        ),
        (
            1,
            Way::Corrupt,
            "corrupt: the same of a store emptied in place, his caller hearing the refusal",
        ),
        (
            1,
            Way::Reset,
            "reset: the same of a store a deployment's reset emptied in place, his caller hearing the refusal",
        ),
        (
            1,
            Way::Sent,
            "sent: the same of a call sent before the emptying that never reached the deployment",
        ),
        (
            1,
            Way::Ran,
            "ran: a call the deployment ran before the emptying answers from its receipt, both additions kept and nothing refused",
        ),
        (
            1,
            Way::InFlight,
            "flying: the same of a call sent and unanswered when a deployment's reset emptied its store",
        ),
        (
            1,
            Way::Late,
            "late: the same of a call sent before a reset and run after it began, told it moved and sent again once, no other device there to begin the reset",
        ),
        (
            1,
            Way::Whole,
            "whole: a call no emptying crossed lands, refused nothing",
        ),
    ] {
        let at = dir.join(format!("{field}-{way:?}"));
        let measured = measured(pack, program, &at, (field, way));
        std::fs::remove_dir_all(&at).ok();
        let count = measured.map_or_else(
            |error| {
                eprintln!("carried: {name}: {error}");
                u64::MAX
            },
            |found| faults(way, &found),
        );
        pass &= bench_trace::exact(ITEM, name, "faults", count, 0);
    }
    pass
}

/// Where Bob's store empties among the calls titling a note he made offline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Empties {
    /// Never: his app closes and opens with its store whole.
    Never,
    /// Once he made them all.
    After,
    /// After the note and its first title.
    Between,
}

/// Bob's call of `name`, made as his app's provider makes it.
fn asked(world: &mut World, name: &str, args: &Json) -> Result<(), String> {
    let args = Value::parse(&args.to_string())?;
    let peer = world.peer_mut(1)?;
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, &args)
        },
    }])?;
    world.settle()
}

/// The faults of a note Bob makes offline and titles three times, each title its argument's
/// declared whole value, by calls his device runs or, `sent`, ones the deployment decides: the note
/// other than once at the deployment, a last title it lacks, and each call refused
/// (docs/spec/fields/base.yaml, Restart).
fn titled(
    pack: &str,
    program: &str,
    dir: &Path,
    (empties, sent): (Empties, bool),
) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let (named, _) = shown(&mut world)?;
        world.settle()?;
        let before = world.socket.rows("notes")?;
        world.network(1, false)?;
        let none = Value::parse("{}")?;
        let made = world
            .peer_mut(1)?
            .driven
            .call(CallKind::Mutation, "notes:create", &none)?;
        let id = made.ok_or("bob's device did not make his note")?;
        let id = id.as_str().ok_or("bob's note has no id")?.to_owned();
        for title in ["a", "ab", "abc"] {
            if sent {
                let args = json!({ "id": id, "title": title, "other": named["by"] });
                asked(&mut world, "notes:retitleWith", &args)?;
            } else {
                let args = json!({ "id": id, "title": title });
                asked(&mut world, "notes:retitle", &args)?;
            }
            if title == "a" && empties == Empties::Between {
                emptied(&mut world)?;
            }
        }
        match empties {
            Empties::Never => world.restart_between(1, false, &|_| Ok(()))?,
            Empties::After => emptied(&mut world)?,
            Empties::Between => {}
        }
        world.network(1, true)?;
        world.settle()?;
        let mut rows = world.socket.rows("notes")?;
        rows.retain(|row| before.iter().all(|old| old["_id"] != row["_id"]));
        let titles: Vec<&Json> = rows.iter().map(|row| &row["plain"]).collect();
        let core = &world.peer(1)?.driven.core;
        let kept = core.refused_all().map_err(|error| error.to_string())?;
        let refused: Vec<_> = kept.iter().filter_map(super::oracle::rejected).collect();
        eprintln!(
            "{}",
            json!({ "titled": format!("{empties:?}"), "sent": sent, "titles": titles, "refused": refused })
        );
        Ok(u64::from(titles != ["abc"]) + refused.len() as u64)
    })();
    world.socket.close();
    ran
}

/// The faults of a note born with a declared title by a call the deployment decides, Bob's store
/// emptied in place while the call waited: the note other than once, and a caller who did not hear
/// it return (docs/spec/fields/base.yaml, Restart).
fn born(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let (named, _) = shown(&mut world)?;
        world.settle()?;
        let args = json!({ "title": "his", "other": named["by"] });
        let args = Value::parse(&args.to_string())?;
        let call = ("notes:createWith", &[args][..]);
        let calls = carried(&mut world, Way::Corrupt, call, None)?;
        let rows = world.socket.rows("notes")?;
        let made = rows.iter().filter(|row| row["plain"] == "his").count();
        let heard = heard(&mut world, *calls.first().ok_or("no call")?)?;
        eprintln!("{}", json!({ "born": made, "heard": heard }));
        Ok(u64::from(made != 1) + u64::from(heard.as_deref() != Some("")))
    })();
    world.socket.close();
    ran
}

/// The rows of a note Bob makes, which no other member can have written.
fn made(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for (runs, sent, name) in [
        (
            &[Empties::Never][..],
            true,
            "titled: a note he made offline keeps the last of three titles by calls the deployment decides",
        ),
        (
            &[Empties::After, Empties::Between],
            false,
            "titled, emptied: the same of titles his device ran before his store emptied, or some after",
        ),
        (
            &[Empties::After, Empties::Between],
            true,
            "titled, sent, emptied: the same of titles waiting for the deployment as his store emptied",
        ),
    ] {
        let count = runs
            .iter()
            .map(|empties| {
                let at = dir.join(format!("titled-{empties:?}-{sent}"));
                let count = titled(pack, program, &at, (*empties, sent));
                std::fs::remove_dir_all(&at).ok();
                count
            })
            .sum::<Result<u64, String>>()
            .unwrap_or_else(|error| {
                eprintln!("carried: {name}: {error}");
                u64::MAX
            });
        pass &= bench_trace::exact(ITEM, name, "faults", count, 0);
    }
    let name = "born: a note only the deployment can make is made once with its declared title, his store emptied as the call waited";
    let at = dir.join("born");
    let count = born(pack, program, &at).unwrap_or_else(|error| {
        eprintln!("carried: {name}: {error}");
        u64::MAX
    });
    std::fs::remove_dir_all(&at).ok();
    pass & bench_trace::exact(ITEM, name, "faults", count, 0)
}

/// The rows of calls that append to a plain text, each to run once.
fn plain(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for (way, signed, marks, name) in [
        (
            Way::Corrupt,
            false,
            &["a"][..],
            "no provider: a waiting call of an app that hands its core no auth is sent and runs once",
        ),
        (
            Way::Corrupt,
            true,
            &["a"],
            "auth set once: a waiting call of a signed-in app that never sets its auth again is sent and runs once",
        ),
        (
            Way::Sent,
            true,
            &["a"],
            "sent, plain: a call sent before the emptying that never reached the deployment runs once",
        ),
        (
            Way::Ran,
            true,
            &["a"],
            "ran, plain: a call the deployment ran before the emptying runs once, sent again under its request number",
        ),
        (
            Way::InFlight,
            true,
            &["a"],
            "flying, plain: a call unanswered when a reset emptied its store runs once",
        ),
        (
            Way::Sent,
            true,
            &["a", "b", "c"],
            "several: a sent call and two waiting ones run once each, in the order he made them",
        ),
        (
            Way::Reset,
            false,
            &["a", "b"],
            "no provider, reset: two waiting calls run once each, in the order he made them",
        ),
    ] {
        let at = dir.join(format!("{way:?}-{signed}-{}", marks.len()));
        let count = marked(pack, program, &at, (way, signed, marks)).unwrap_or_else(|error| {
            eprintln!("carried: {name}: {error}");
            u64::MAX
        });
        std::fs::remove_dir_all(&at).ok();
        pass &= bench_trace::exact(ITEM, name, "faults", count, 0);
    }
    let name = "switched: a call sent before the emptying waits out another account's sign-in and runs once when his is back";
    let at = dir.join("switched");
    let count = switched(pack, program, &at).unwrap_or_else(|error| {
        eprintln!("carried: {name}: {error}");
        u64::MAX
    });
    std::fs::remove_dir_all(&at).ok();
    pass &= bench_trace::exact(ITEM, name, "faults", count, 0);
    for (end, name) in [
        (
            End::Failed,
            "ended: a sent call and a waiting one, held since a reset emptied their store, run once each and answer once though a sync fails before their account is read",
        ),
        (
            End::Twice,
            "ended twice: the same two run once each, as him, and answer once though two syncs fail before his account is read",
        ),
        (
            End::Switched,
            "ended, switched: the same two are sent under no other account that signs in first, and run once each, as him, when his is back",
        ),
        (
            End::Closed,
            "closed: the store holding the same two closes, each caller told once, and they run once each when his app opens again",
        ),
        (
            End::FailedClosed,
            "ended, closed: the same of a store whose sync failed first",
        ),
    ] {
        let at = dir.join(format!("{end:?}"));
        let count = ended(pack, program, &at, end).unwrap_or_else(|error| {
            eprintln!("carried: {name}: {error}");
            u64::MAX
        });
        std::fs::remove_dir_all(&at).ok();
        pass &= bench_trace::exact(ITEM, name, "faults", count, 0);
    }
    pass
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale carried <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("carried"),
        PathBuf::from,
    );
    let fielded = fielded(pack, program, &dir);
    let plain = plain(pack, program, &dir);
    let made = made(pack, program, &dir);
    if fielded && plain && made {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
