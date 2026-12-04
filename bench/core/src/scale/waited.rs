//! `waited <pack> <socket> [dir] [return | spent | watched | unlanded]`: two members of one session over the
//! real kernel and driver and the bench application's deployment (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`), typing into the note's rich body, a field-log field:
//! the note's `plain` is a text, which the held store holds and no field-log row names
//! (docs/spec/fields/merge.yaml, Holds). Each device has the store's session open as member 1 (A)
//! or 2 (B) and no handle of it, as a device restarted out of a session stands; the links are
//! played over the stores (`Core::store_held`).
//!
//! - `return`: an own record standing on another member's row, pushed with no link machine
//!   running (docs/spec/sync/peers.yaml, Return). B writes the body once, so it lands the field's
//!   log as a writer of it (docs/spec/fields/log.yaml, Unlanded); A, offline, types `a` after B's
//!   letter; B places A's frame and types `k` letters after it, its every record's row naming A's
//!   row, which the deployment has not logged, so a push of one is refused
//!   (docs/spec/fields/log.yaml, Stated). Then A comes online, its push lands, and B hears it.
//!   Judged: A's frame carries its field row and B's first record stands on it; no push of B's
//!   refused, none sent before A's landed, every one after it, and the deployment's text B's
//!   letter, A's, then B's `k`; B's store operations and core turns from its first letter on,
//!   linear in `k`.
//! - `spent`: a placed row its author's verdict never reaches (docs/spec/fields/log.yaml, Spent).
//!   Both land the body; the members link through their link machines (`remote::link::Links`);
//!   the deployment flags the run, so it refuses each `fail` edit; B, offline, types `k` such
//!   letters, and A places their frames; the link ends and B comes online with no session, its
//!   every record refused. Judged: A showed B's letters, asked the log of each of B's rows at the
//!   end, and ends on the deployment's text, which holds none of them; A's store operations from
//!   the end on, linear in `k`.
//! - `watched`: a member that only watches the note places another member's frame
//!   (docs/spec/sync/peers.yaml, Effects, Placed). A writes the body; B watches it and never
//!   writes; A, offline, types `k` letters; B places A's frames. Judged: B shows A's letters before
//!   A returns, the placement's own core turn following the field, no transition handed it, and
//!   without writing the field itself; the deployment's text once A returns; B's store operations
//!   from placing on, linear in `k`.
//! - `unlanded`: as `watched`, but B types `k` letters on A's placed frames before the field lands
//!   (docs/spec/fields/log.yaml, Unlanded), each record carrying no row of the field until the
//!   landing makes its write one: a link machine over B's store holds each on the landing and
//!   judges it again there (docs/spec/sync/peers.yaml, Return). A's frames wait on the landing,
//!   so B wrote on the log's value, holding none of A's text, and its rows stand on no row of A's.
//!   Judged: the machine released none of B's records before the landing and every one after it,
//!   none refused `Stated`, and B's text the deployment's, holding A's letter and B's `k`.

use std::path::Path;
use std::process::ExitCode;

use std::collections::BTreeMap;

use bench_trace::linear;
use binding::{CallKind, CoreEffect, CoreInput};
use remote::link::{Effect, Links};
use storage::push::Frame;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const K: u64 = 4;
const WATCH: u32 = 1;
const A: u32 = 0;
const B: u32 = 1;
/// The one link between the members, as each end numbers it.
const LINK: u32 = 1;
/// The deployment's refusal of a row standing on one it never logged
/// (docs/spec/fields/log.yaml, Stated).
const STATED: &str = "a row's frontier names a row never logged";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn failed(said: &str) -> storage::StorageError {
    storage::StorageError::Unsatisfiable(said.to_owned())
}

/// Device `seat` watches the note of `run` on its hosted watch, answered until quiet, its first
/// page pulled.
fn watch(driven: &mut Driven, socket: &mut Socket, seat: u32, run: &str) -> Result<(), String> {
    socket.seat(seat);
    driven.drive(vec![CoreInput::Watch {
        watch: WATCH,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:first",
            &object(&[("run", Value::String(run.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    // The first connection pulls no page for a watch added on it; the next one does.
    network(driven, socket, seat, false)?;
    network(driven, socket, seat, true)
}

/// The device's session handed the newest commit, then answered until quiet.
fn quiet(driven: &mut Driven, socket: &mut Socket, seat: u32) -> Result<(), String> {
    socket.seat(seat);
    socket.moved(driven)?;
    socket.answer(driven).map(drop)
}

/// The device's network goes down or comes back, answered until quiet.
fn network(
    driven: &mut Driven,
    socket: &mut Socket,
    seat: u32,
    online: bool,
) -> Result<(), String> {
    socket.seat(seat);
    driven.drive(vec![CoreInput::Network { online }])?;
    socket.answer(driven).map(drop)
}

/// A keystroke of `text` at `pos` into the rich body of the note of `run`, a field-log field, in
/// the edit's `mode` (`fail`: refused by the deployment once the run is flagged).
fn typed(
    driven: &mut Driven,
    (run, id): (&str, &str),
    pos: u64,
    text: &str,
    mode: Option<&str>,
) -> Result<(), String> {
    let pos = f64::from(u32::try_from(pos).map_err(|error| error.to_string())?);
    let mut args = vec![
        ("id", Value::String(id.to_owned())),
        ("run", Value::String(run.to_owned())),
        ("pos", Value::Float64(pos)),
        ("remove", Value::Float64(0.0)),
        ("text", Value::String(text.to_owned())),
        ("plain", Value::Boolean(false)),
    ];
    if let Some(mode) = mode {
        args.push(("mode", Value::String(mode.to_owned())));
    }
    let wrote = driven.call(CallKind::Mutation, "notes:edit", &object(&args))?;
    wrote
        .map(drop)
        .ok_or_else(|| format!("notes:edit of {text} at {pos} did not settle"))
}

/// The body's text of the note of `run` as the device's own run reads it.
fn shown(driven: &mut Driven, run: &str) -> Result<String, String> {
    let note = driven.call(
        CallKind::Query,
        "notes:first",
        &object(&[("run", Value::String(run.to_owned()))]),
    )?;
    let Some(Value::Object(note)) = note else {
        return Ok("null".to_owned());
    };
    match note.get("body") {
        Some(Value::Object(body)) => match body.get("text") {
            Some(Value::String(text)) => Ok(text.clone()),
            _ => Ok("null".to_owned()),
        },
        _ => Ok("null".to_owned()),
    }
}

/// How many mutation frames, each an `embedded:push`, the cores sent so far.
fn pushes(socket: &Socket) -> u64 {
    socket.sent.get("Mutation").copied().unwrap_or_default()
}

/// The body's text of the note of `run` as the deployment's own run reads it.
fn deployed(socket: &mut Socket, run: &str) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{
            "type": "Add",
            "queryId": 0,
            "udfPath": "notes:first",
            "args": [{ "run": run }],
        }],
    });
    let frames = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = frames
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    Ok(transition["modifications"][0]["value"]["body"]["text"]
        .as_str()
        .map_or_else(|| "null".to_owned(), str::to_owned))
}

/// Whether B's last status says it holds records unsent, and every failure it stated.
fn status(driven: &mut Driven) -> (Option<bool>, Vec<String>) {
    let mut queued = None;
    let mut failures = Vec::new();
    for effect in driven.heard.take().into_iter().flatten() {
        if let CoreEffect::Status { status } = effect {
            queued = Some(status.queued);
            failures.extend(status.failure.map(|failure| failure.message));
        }
    }
    driven.heard = Some(Vec::new());
    (queued, failures)
}

struct Waited {
    k: u64,
    /// The field rows A's frames carried, and those B placed.
    framed: usize,
    placed: usize,
    /// B's records the deployment refused, its failed pushes and its records refused `Stated`.
    refused: usize,
    /// Whether B's first record stood on A's row before A returned.
    stood: bool,
    /// The pushes B's core sent while A's record was offline, and after it landed.
    early: u64,
    late: u64,
    queued: Option<bool>,
    failures: Vec<String>,
    text: String,
    operations: u64,
    turns: u32,
}

impl Waited {
    fn pass(&self) -> bool {
        let letters = "b".repeat(usize::try_from(self.k).unwrap_or(0));
        self.framed > 0
            && self.placed > 0
            && self.refused == 0
            && self.stood
            && self.early == 0
            && self.late > 0
            && self.queued == Some(false)
            && self.failures.is_empty()
            && self.text == format!("xa{letters}")
    }
}

/// A's frames, stamped as its link machine stamps them, placed on B as B's would place them: the
/// field rows they carried, and those B placed.
fn linked(a: &Driven, b: &Driven) -> Result<(usize, usize), String> {
    let mut sent: Vec<Frame> = Vec::new();
    a.core
        .store_held(&mut |store| {
            let seed = seal::Seed::take(vec![1; 32]).ok_or_else(|| failed("a seed"))?;
            for (held, _) in store.session().frames(1, storage::Turn::default())? {
                if let Some(frame) = store
                    .session()
                    .send(held.turn(), &mut |bytes| seed.framed(bytes))?
                {
                    sent.push(frame);
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    let mut placed = 0;
    b.core
        .store_held(&mut |store| {
            placed = store.session().place(&sent, &[], &[])?.fields;
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok((sent.iter().map(|frame| frame.fields.len()).sum(), placed))
}

fn waited(pack: &str, program: &str, dir: &Path, k: u64) -> Result<Waited, String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Waited, String> {
        let mut a = Driven::apart(pack, &dir.join(format!("{k}-a")))?;
        let mut b = Driven::apart(pack, &dir.join(format!("{k}-b")))?;
        a.core
            .store_held(&mut |store| store.session().open(1))
            .map_err(|error| error.to_string())?;
        b.core
            .store_held(&mut |store| store.session().open(2))
            .map_err(|error| error.to_string())?;
        let run = format!("waited-{k}");
        socket.seat(A);
        let born = a.call(
            CallKind::Mutation,
            "notes:born",
            &object(&[
                ("run", Value::String(run.clone())),
                ("text", Value::String(String::new())),
                ("items", Value::Float64(0.0)),
            ]),
        )?;
        let Some(Value::String(id)) = born else {
            return Err(format!("notes:born returned {born:?}"));
        };
        let note = (run.as_str(), id.as_str());
        watch(&mut a, &mut socket, A, &run)?;
        watch(&mut b, &mut socket, B, &run)?;
        typed(&mut b, note, 0, "x", None)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        network(&mut a, &mut socket, A, false)?;
        typed(&mut a, note, 1, "a", None)?;
        let (framed, placed) = linked(&a, &b)?;
        socket.seat(B);
        let before = pushes(&socket);
        let refusals = socket.failed.len();
        socket.heard = Some(Vec::new());
        let operations = b.core.store_operations();
        let step = b.step;
        b.heard = Some(Vec::new());
        for at in 0..k {
            typed(&mut b, note, 2 + at, "b", None)?;
        }
        let mut stood = false;
        b.core
            .store_held(&mut |store| {
                if let Some(front) = store.remote().envelope().after(None)? {
                    stood = matches!(
                        store.fields().stands(&front.push)?,
                        Some(storage::Stands::Row(..))
                    );
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        quiet(&mut b, &mut socket, B)?;
        let early = pushes(&socket) - before;
        network(&mut a, &mut socket, A, true)?;
        quiet(&mut a, &mut socket, A)?;
        let landed = pushes(&socket);
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        let late = pushes(&socket) - landed;
        let (queued, failures) = status(&mut b);
        let operations = b.core.store_operations() - operations;
        let turns = b.step - step;
        let refused = socket.failed.len() - refusals
            + socket
                .heard
                .take()
                .into_iter()
                .flatten()
                .map(|text| text.matches(STATED).count())
                .sum::<usize>();
        let text = deployed(&mut socket, &run)?;
        Ok(Waited {
            k,
            framed,
            placed,
            refused,
            stood,
            early,
            late,
            queued,
            failures,
            text,
            operations,
            turns,
        })
    })();
    socket.close();
    ran
}

/// The seed member `me` signs its frames with.
fn seed(me: u32) -> Result<seal::Seed, storage::StorageError> {
    let mut bytes = vec![0_u8; 32];
    bytes[..4].copy_from_slice(&me.to_le_bytes());
    bytes[31] = 1;
    seal::Seed::take(bytes).ok_or_else(|| failed("a seed"))
}

/// A member's link machine over its core's store, its lane down: the kernel runs none while the
/// directory names no index, so the gate plays it as the kernel's session would.
struct Machine {
    links: Links,
    /// The last queued push the machine was offered.
    cursor: Option<(i64, String)>,
    me: u32,
    /// The own records the machine released to the deployment.
    released: u64,
}

impl Machine {
    fn open(driven: &Driven, me: u32, lane: bool) -> Result<Self, String> {
        let mut opened = None;
        driven
            .core
            .store_held(&mut |store| {
                let mut links = Links::open(store, me, seed(me)?, lane)?;
                links.listed(BTreeMap::from([(1, seed(1)?.key()), (2, seed(2)?.key())]));
                links.effects().for_each(drop);
                opened = Some(links);
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            links: opened.ok_or("no link machine")?,
            cursor: None,
            me,
            released: 0,
        })
    }

    /// Offers the machine each push queued since it was last offered one, as the session does.
    fn offer(&mut self, driven: &Driven) -> Result<(), String> {
        let Self { links, cursor, .. } = self;
        driven
            .core
            .store_held(&mut |store| {
                let queue = store.remote().envelope();
                while let Some(queued) =
                    queue.after(cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
                {
                    let push = queued.push;
                    let at = (push.commit_seq, push.mutation_id.clone());
                    let counter = store.session().framed(push.commit_seq, push.counter)?;
                    if !links.queued(store, counter, push)? {
                        break;
                    }
                    *cursor = Some(at);
                }
                links.answered(store)
            })
            .map_err(|error| error.to_string())
    }

    /// The bytes the machine sends, each with its link.
    fn sends(&mut self) -> Vec<(u32, Vec<u8>)> {
        let mut sends = Vec::new();
        for effect in self.links.effects() {
            match effect {
                Effect::Send { link, bytes } => sends.push((link, bytes)),
                Effect::Push { author, .. } if author == self.me => self.released += 1,
                _ => {}
            }
        }
        sends
    }

    fn received(&mut self, driven: &Driven, bytes: &[u8]) -> Result<(), String> {
        let links = &mut self.links;
        driven
            .core
            .store_held(&mut |store| links.received(store, LINK, bytes))
            .map_err(|error| error.to_string())
    }

    fn writable(&mut self, driven: &Driven) -> Result<(), String> {
        let links = &mut self.links;
        driven
            .core
            .store_held(&mut |store| links.writable(store, LINK))
            .map_err(|error| error.to_string())
    }

    fn opened(&mut self, driven: &Driven, peer: u32) -> Result<(), String> {
        let key = seed(peer).map_err(|error| error.to_string())?.key();
        let links = &mut self.links;
        driven
            .core
            .store_held(&mut |store| links.opened(store, LINK, key))
            .map_err(|error| error.to_string())
    }

    fn ended(&mut self, driven: &Driven) -> Result<(), String> {
        let links = &mut self.links;
        driven
            .core
            .store_held(&mut |store| links.ended(store, LINK))
            .map_err(|error| error.to_string())
    }
}

/// Carries every byte either machine sends to the other until neither sends more.
fn pump(a: (&Driven, &mut Machine), b: (&Driven, &mut Machine)) -> Result<(), String> {
    let ((a, at_a), (b, at_b)) = (a, b);
    loop {
        let from_a = at_a.sends();
        let from_b = at_b.sends();
        if from_a.is_empty() && from_b.is_empty() {
            return Ok(());
        }
        for (_, bytes) in from_a {
            at_b.received(b, &bytes)?;
            at_a.writable(a)?;
        }
        for (_, bytes) in from_b {
            at_a.received(a, &bytes)?;
            at_b.writable(b)?;
        }
    }
}

/// A turn of the core that its link's input would run, nothing handed its driver, answered until
/// quiet: the deployment moved nothing, so only what the turn itself starts reaches it.
fn heard(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    socket.seat(B);
    driven.drive(Vec::new())?;
    socket.answer(driven).map(drop)
}

/// A's frames, each stamped and signed as its link machine sends it, placed on B: the field rows
/// B placed, and those left waiting.
fn placed(a: &Driven, b: &Driven) -> Result<(usize, usize), String> {
    let mut sent: Vec<Frame> = Vec::new();
    a.core
        .store_held(&mut |store| {
            let seed = seed(1)?;
            for (held, _) in store.session().frames(1, storage::Turn::default())? {
                if let Some(frame) = store
                    .session()
                    .send(held.turn(), &mut |bytes| seed.framed(bytes))?
                {
                    sent.push(frame);
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    let mut into = (0, 0);
    b.core
        .store_held(&mut |store| {
            let placed = store.session().place(&sent, &[], &[])?;
            into = (placed.fields, placed.waits);
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(into)
}

/// The rows of other members the device asks the deployment's log of.
fn asked(driven: &Driven) -> Result<usize, String> {
    let mut asked = 0;
    driven
        .core
        .store_held(&mut |store| {
            asked = store.fields().asking(usize::MAX)?.len();
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(asked)
}

/// Two devices on one note of `run`, each with the store's session open, each watching it.
fn note(
    pack: &str,
    dir: &Path,
    socket: &mut Socket,
    run: &str,
) -> Result<(Driven, Driven, String), String> {
    let mut a = Driven::apart(pack, &dir.join(format!("{run}-a")))?;
    let mut b = Driven::apart(pack, &dir.join(format!("{run}-b")))?;
    a.core
        .store_held(&mut |store| store.session().open(1))
        .map_err(|error| error.to_string())?;
    b.core
        .store_held(&mut |store| store.session().open(2))
        .map_err(|error| error.to_string())?;
    socket.seat(A);
    let born = a.call(
        CallKind::Mutation,
        "notes:born",
        &object(&[
            ("run", Value::String(run.to_owned())),
            ("text", Value::String(String::new())),
            ("items", Value::Float64(0.0)),
        ]),
    )?;
    let Some(Value::String(id)) = born else {
        return Err(format!("notes:born returned {born:?}"));
    };
    watch(&mut a, socket, A, run)?;
    watch(&mut b, socket, B, run)?;
    Ok((a, b, id))
}

struct Spent {
    k: u64,
    /// What A showed with B's frames placed, the rows A asked the log of once the link ended,
    /// and what it showed at the end.
    placed: String,
    asked: usize,
    reasked: u64,
    shown: String,
    text: String,
    operations: u64,
}

impl Spent {
    fn pass(&self) -> bool {
        let letters = "b".repeat(usize::try_from(self.k).unwrap_or(0));
        self.placed == format!("xa{letters}")
            && u64::try_from(self.asked).is_ok_and(|asked| asked == self.k)
            && self.text == "xa"
            && self.shown == self.text
    }
}

fn spent(pack: &str, program: &str, dir: &Path, k: u64) -> Result<Spent, String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Spent, String> {
        let run = format!("spent-{k}");
        let (mut a, mut b, id) = note(pack, dir, &mut socket, &run)?;
        let note = (run.as_str(), id.as_str());
        typed(&mut b, note, 0, "x", None)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        typed(&mut a, note, 1, "a", None)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        let mut at_a = Machine::open(&a, 1, false)?;
        let mut at_b = Machine::open(&b, 2, false)?;
        at_a.opened(&a, 2)?;
        at_b.opened(&b, 1)?;
        pump((&a, &mut at_a), (&b, &mut at_b))?;
        socket.write("notes:flag", &serde_json::json!({ "run": run }))?;
        network(&mut b, &mut socket, B, false)?;
        for at in 0..k {
            typed(&mut b, note, 2 + at, "b", Some("fail"))?;
        }
        at_b.offer(&b)?;
        pump((&a, &mut at_a), (&b, &mut at_b))?;
        let placed = shown(&mut a, &run)?;
        let operations = a.core.store_operations();
        let reasked = at_a.links.counts.reask_visits;
        at_a.ended(&a)?;
        at_b.ended(&b)?;
        let reasked = at_a.links.counts.reask_visits - reasked;
        let asked = asked(&a)?;
        quiet(&mut a, &mut socket, A)?;
        network(&mut b, &mut socket, B, true)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        let shown = shown(&mut a, &run)?;
        let operations = a.core.store_operations() - operations;
        let text = deployed(&mut socket, &run)?;
        Ok(Spent {
            k,
            placed,
            asked,
            reasked,
            shown,
            text,
            operations,
        })
    })();
    socket.close();
    ran
}

struct Watched {
    k: u64,
    /// The field rows B placed and left waiting, what B showed before A returned, and after.
    placed: usize,
    waits: usize,
    before: String,
    after: String,
    text: String,
    operations: u64,
}

impl Watched {
    fn pass(&self) -> bool {
        let letters = "a".repeat(usize::try_from(self.k).unwrap_or(0));
        let whole = format!("x{letters}");
        self.before == whole && self.after == whole && self.text == whole
    }
}

fn watched(pack: &str, program: &str, dir: &Path, k: u64) -> Result<Watched, String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Watched, String> {
        let run = format!("watched-{k}");
        let (mut a, mut b, id) = note(pack, dir, &mut socket, &run)?;
        let note = (run.as_str(), id.as_str());
        typed(&mut a, note, 0, "x", None)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        network(&mut a, &mut socket, A, false)?;
        for at in 0..k {
            typed(&mut a, note, 1 + at, "a", None)?;
        }
        let operations = b.core.store_operations();
        let (placed, waits) = placed(&a, &b)?;
        heard(&mut b, &mut socket)?;
        let before = shown(&mut b, &run)?;
        let operations = b.core.store_operations() - operations;
        network(&mut a, &mut socket, A, true)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        let after = shown(&mut b, &run)?;
        let text = deployed(&mut socket, &run)?;
        Ok(Watched {
            k,
            placed,
            waits,
            before,
            after,
            text,
            operations,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!(
            "usage: bench-core scale waited <pack> <socket.mjs> [dir] [return | spent | watched | unlanded]"
        );
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/waited"),
        std::path::PathBuf::from,
    );
    let held = match args.get(3).map_or("return", String::as_str) {
        "return" => returned(pack, program, &dir),
        "spent" => spent_row(pack, program, &dir),
        "watched" => watched_row(pack, program, &dir),
        "unlanded" => unlanded_row(pack, program, &dir),
        case => Err(format!("no waited case {case}")),
    };
    std::fs::remove_dir_all(&dir).ok();
    match held {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("waited: {error}");
            ExitCode::FAILURE
        }
    }
}

fn returned(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let [small, large] = [K, 10 * K].map(|k| waited(pack, program, dir, k));
    let (small, large) = (small?, large?);
    for waited in [&small, &large] {
        println!(
            "waited {}",
            serde_json::json!({
                "k": waited.k,
                "framed": waited.framed,
                "placed": waited.placed,
                "refused": waited.refused,
                "stood": waited.stood,
                "early": waited.early,
                "late": waited.late,
                "queued": waited.queued,
                "failures": waited.failures,
                "text": waited.text,
                "operations": waited.operations,
                "turns": waited.turns,
            })
        );
    }
    let held = small.pass() && large.pass();
    let operations = linear(
        "core waited return",
        "store operations B's return spends over its records",
        "operations",
        K,
        small.operations,
        large.operations,
    );
    let turns = linear(
        "core waited turns",
        "core turns B's return takes over its records",
        "turns",
        K,
        u64::from(small.turns),
        u64::from(large.turns),
    );
    Ok(held && operations && turns)
}

fn spent_row(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let [small, large] = [K, 10 * K].map(|k| spent(pack, program, dir, k));
    let (small, large) = (small?, large?);
    for spent in [&small, &large] {
        println!(
            "spent {}",
            serde_json::json!({
                "k": spent.k,
                "placed": spent.placed,
                "asked": spent.asked,
                "reasked": spent.reasked,
                "shown": spent.shown,
                "text": spent.text,
                "operations": spent.operations,
                "pass": spent.pass(),
            })
        );
    }
    let operations = linear(
        "core waited spent",
        "store operations A spends from the link's end to the deployment's text",
        "operations",
        K,
        small.operations,
        large.operations,
    );
    Ok(small.pass() && large.pass() && operations)
}

fn watched_row(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let [small, large] = [K, 10 * K].map(|k| watched(pack, program, dir, k));
    let (small, large) = (small?, large?);
    for watched in [&small, &large] {
        println!(
            "watched {}",
            serde_json::json!({
                "k": watched.k,
                "placed": watched.placed,
                "waits": watched.waits,
                "before": watched.before,
                "after": watched.after,
                "text": watched.text,
                "operations": watched.operations,
                "pass": watched.pass(),
            })
        );
    }
    let operations = linear(
        "core waited watched",
        "store operations B spends placing A's frames and showing them",
        "operations",
        K,
        small.operations,
        large.operations,
    );
    Ok(small.pass() && large.pass() && operations)
}

struct Unlanded {
    k: u64,
    /// The field rows B left waiting on the field's landing, the records the deployment refused
    /// `Stated`, B's text and the deployment's.
    waits: usize,
    /// B's records a link machine over B's store released while the field had yet to land, none
    /// of which may go, and by the time the landing was judged, every one of which may: none
    /// stands on A's row (docs/spec/sync/peers.yaml, Return). B's pushes the deployment took
    /// before A returned.
    typing: u64,
    released: u64,
    early: u64,
    refused: usize,
    shown: String,
    text: String,
    operations: u64,
}

impl Unlanded {
    fn pass(&self) -> bool {
        let letters = usize::try_from(self.k).unwrap_or(0);
        self.waits > 0
            && self.typing == 0
            && self.released == self.k
            && self.refused == 0
            && self.text.chars().filter(|letter| *letter == 'b').count() == letters
            && self.text.contains('a')
            && self.shown == self.text
    }
}

/// `unlanded`: B, watching only, places A's offline frames, which wait on the field's landing,
/// and types `k` letters before it lands, each a write on the value the row showed
/// (docs/spec/fields/log.yaml, Unlanded), which holds none of A's text: each record waits on
/// the landing and is judged again there (docs/spec/sync/peers.yaml, Return).
fn unlanded(pack: &str, program: &str, dir: &Path, k: u64) -> Result<Unlanded, String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Unlanded, String> {
        let run = format!("unlanded-{k}");
        let (mut a, mut b, id) = note(pack, dir, &mut socket, &run)?;
        let note = (run.as_str(), id.as_str());
        typed(&mut a, note, 0, "x", None)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        network(&mut a, &mut socket, A, false)?;
        typed(&mut a, note, 1, "a", None)?;
        let operations = b.core.store_operations();
        let (_, waits) = placed(&a, &b)?;
        let mut machine = Machine::open(&b, 2, true)?;
        socket.seat(B);
        let refusals = socket.failed.len();
        let before = pushes(&socket);
        socket.heard = Some(Vec::new());
        for at in 0..k {
            typed(&mut b, note, 1 + at, "b", None)?;
            machine.offer(&b)?;
            machine.sends();
        }
        let typing = machine.released;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut b, &mut socket, B)?;
        machine.offer(&b)?;
        machine.sends();
        let released = machine.released;
        let early = pushes(&socket) - before;
        network(&mut a, &mut socket, A, true)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        let refused = socket.failed.len() - refusals
            + socket
                .heard
                .take()
                .into_iter()
                .flatten()
                .map(|text| text.matches(STATED).count())
                .sum::<usize>();
        let shown = shown(&mut b, &run)?;
        let operations = b.core.store_operations() - operations;
        let text = deployed(&mut socket, &run)?;
        Ok(Unlanded {
            k,
            waits,
            typing,
            released,
            early,
            refused,
            shown,
            text,
            operations,
        })
    })();
    socket.close();
    ran
}

fn unlanded_row(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let [small, large] = [K, 10 * K].map(|k| unlanded(pack, program, dir, k));
    let (small, large) = (small?, large?);
    for unlanded in [&small, &large] {
        println!(
            "unlanded {}",
            serde_json::json!({
                "k": unlanded.k,
                "waits": unlanded.waits,
                "typing": unlanded.typing,
                "released": unlanded.released,
                "early": unlanded.early,
                "refused": unlanded.refused,
                "shown": unlanded.shown,
                "text": unlanded.text,
                "operations": unlanded.operations,
                "pass": unlanded.pass(),
            })
        );
    }
    let operations = linear(
        "core waited unlanded",
        "store operations B spends from placing A's frames to the deployment's text",
        "operations",
        K,
        small.operations,
        large.operations,
    );
    Ok(small.pass() && large.pass() && operations)
}
