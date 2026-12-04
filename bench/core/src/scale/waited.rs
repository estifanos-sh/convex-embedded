//! `waited <pack> <socket> [dir]`: an own record standing on another member's row, pushed with no
//! link machine running (docs/spec/sync/peers.yaml, Return), over the real kernel and driver and
//! the bench application's deployment (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Two devices hold one note, each with the store's session open as member 1 and 2 and no handle
//! of it, as a device restarted out of a session stands. B writes the note's rich body once, so
//! it lands the field's log as a writer of it (docs/spec/fields/log.yaml, Unlanded); A, offline,
//! types `a` after B's letter; B places A's frame and types `k` letters after it, its every
//! record's row naming A's row, which the deployment has not logged, so a push of one is refused
//! (docs/spec/fields/log.yaml, Stated). Then A comes online, its push lands, and B hears it.
//!
//! Judged at `k` and `10k`: A's frame carries its field row and B's first record stands on it; no
//! push of B's refused, none of B's records sent before A's landed, every one sent after it, and
//! the deployment's text B's letter, A's, then B's `k`; the store operations and core turns B
//! spends from its first letter on A's to the end, per record, linear in `k`.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::linear;
use binding::{CallKind, CoreEffect, CoreInput};
use storage::push::Frame;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const K: u64 = 4;
const WATCH: u32 = 1;
const A: u32 = 0;
const B: u32 = 1;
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

/// A keystroke of `text` at `pos` into the rich body of the note of `run`, a field-log field; the
/// note's `plain` is a text, which the held store holds and no field-log row names
/// (docs/spec/fields/merge.yaml, Holds).
fn typed(driven: &mut Driven, (run, id): (&str, &str), pos: u64, text: &str) -> Result<(), String> {
    let pos = f64::from(u32::try_from(pos).map_err(|error| error.to_string())?);
    let wrote = driven.call(
        CallKind::Mutation,
        "notes:edit",
        &object(&[
            ("id", Value::String(id.to_owned())),
            ("run", Value::String(run.to_owned())),
            ("pos", Value::Float64(pos)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String(text.to_owned())),
            ("plain", Value::Boolean(false)),
        ]),
    )?;
    wrote
        .map(drop)
        .ok_or_else(|| format!("notes:edit of {text} at {pos} did not settle"))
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
        typed(&mut b, note, 0, "x")?;
        quiet(&mut b, &mut socket, B)?;
        quiet(&mut a, &mut socket, A)?;
        quiet(&mut b, &mut socket, B)?;
        network(&mut a, &mut socket, A, false)?;
        typed(&mut a, note, 1, "a")?;
        let (framed, placed) = linked(&a, &b)?;
        socket.seat(B);
        let before = pushes(&socket);
        let refusals = socket.failed.len();
        socket.heard = Some(Vec::new());
        let operations = b.core.store_operations();
        let step = b.step;
        b.heard = Some(Vec::new());
        for at in 0..k {
            typed(&mut b, note, 2 + at, "b")?;
        }
        let mut stood = false;
        b.core
            .store_held(&mut |store| {
                if let Some(front) = store.remote().envelope().after(None)? {
                    stood = store.fields().needs(&front.push.fields)?.is_some();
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

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale waited <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/waited"),
        std::path::PathBuf::from,
    );
    let sizes = [K, 10 * K].map(|k| waited(pack, program, &dir, k));
    std::fs::remove_dir_all(&dir).ok();
    let [Ok(small), Ok(large)] = sizes else {
        for error in sizes.into_iter().filter_map(Result::err) {
            eprintln!("waited: {error}");
        }
        return ExitCode::FAILURE;
    };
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
    if held && operations && turns {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
