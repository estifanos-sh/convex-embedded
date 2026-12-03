//! `lazy <pack> <socket> [dir]`: the `lazy` check (`packages/embedded/bench/lazy.ts`) in process,
//! over the real kernel and driver and the bench application's deployment (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The device holds a list of notes that reads each
//! note's plain text and never its rich body (`notes:titled`) on a hosted watch; another client
//! types into one body (`notes:type`), and the device pushes a write of another table
//! (`watch:seed`) after each keystroke, as the check's fence does. Counted, by the request's kind:
//! the runs of the device's subscriptions a commit wrote into what they read, the runs Convex makes
//! (docs/spec/fields/log.yaml, Rendered; docs/spec/fields/disclosure.yaml, Lazy). Gated at `n` and
//! `10n` listed notes: a keystroke and the device's push beside it run the list's page once, and the
//! push alone runs nothing. Then, the device connected and idle, the stamp is rotated: the reset
//! that clears every admission row, the device's own included, must reach the device through its
//! standing identity read (docs/spec/sync/reset.md, Identity), which reads the stamp, so it sends
//! `reset`, writes nothing of its own and meets the new epoch.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "lazy";
const KEYSTROKES: u32 = 4;
const ROWS: u64 = 8;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// What one list's rounds ran: the most invalidated runs of a push alone, and of a keystroke and
/// the push beside it, and every round's runs by kind.
struct Rounds {
    pushed: u64,
    typed: u64,
    kinds: BTreeMap<String, u64>,
    reset: Reset,
}

/// What the idle device did across a reset it never wrote toward: the identity read's runs the
/// reset made, the resets and records it pushed, the admission rows before and after, and whether a
/// status read `starting`: its store reopened in the new epoch and a fresh driver started over it.
#[derive(Clone, Copy)]
struct Reset {
    identities: u64,
    resets: u64,
    records: u64,
    admitted: u64,
    left: u64,
    reopened: bool,
}

impl Reset {
    const fn heard(self) -> bool {
        self.identities > 0
            && self.resets > 0
            && self.records == 0
            && self.admitted > 0
            && self.left == 0
            && self.reopened
    }

    fn line(self) -> serde_json::Value {
        serde_json::json!({
            "identities": self.identities,
            "resets": self.resets,
            "records": self.records,
            "admitted": self.admitted,
            "left": self.left,
            "reopened": self.reopened,
        })
    }
}

/// The stamp rotated under the connected, idle device, and every exchange it starts answered.
fn reset(driven: &mut Driven, socket: &mut Socket) -> Result<Reset, String> {
    let admitted = socket.documents("admissions")?;
    let before = socket.invalidated()?;
    socket.sent.clear();
    driven.heard = Some(Vec::new());
    socket.tell(&serde_json::json!({ "rotate": true }))?;
    socket.moved(driven)?;
    socket.answer(driven)?;
    let identities = socket.invalidated()?.get("identity").copied().unwrap_or(0)
        - before.get("identity").copied().unwrap_or(0);
    let sent = |key: &str| socket.sent.get(key).copied().unwrap_or(0);
    let (resets, records) = (sent("push reset"), sent("pushed records"));
    let reopened = driven
        .heard
        .take()
        .into_iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => Some(status.phase),
            _ => None,
        })
        .any(|phase| matches!(phase, ReplicationPhase::Starting));
    Ok(Reset {
        identities,
        resets,
        records,
        admitted,
        left: socket.documents("admissions")?,
        reopened,
    })
}

/// The invalidated runs since `before`, all and by kind, `kinds` taking them.
fn since(
    socket: &mut Socket,
    before: &BTreeMap<String, u64>,
    kinds: &mut BTreeMap<String, u64>,
) -> Result<u64, String> {
    let mut total = 0;
    for (kind, runs) in socket.invalidated()? {
        let ran = runs - before.get(&kind).copied().unwrap_or(0);
        total += ran;
        if ran > 0 {
            *kinds.entry(kind).or_default() += ran;
        }
    }
    Ok(total)
}

/// The device's write of another table, pushed and answered.
fn push(driven: &mut Driven, socket: &mut Socket, from: u32) -> Result<(), String> {
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(&[
            ("run", Value::String(format!("{RUN}:fence"))),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(1.0)),
            ("from", Value::Float64(f64::from(from))),
        ]),
    )?;
    socket.answer(driven).map(drop)
}

fn lazy(pack: &str, program: &str, dir: &Path, rows: u64) -> Result<Rounds, String> {
    let mut driven = Driven::opened(pack, &dir.join(rows.to_string()), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Rounds, String> {
        socket.answer(&mut driven)?;
        let seeded = socket.write(
            "notes:seed",
            &serde_json::json!({ "run": RUN, "count": rows }),
        )?;
        let target = seeded
            .as_array()
            .and_then(|ids| ids.first())
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("notes:seed answered {seeded}"))?
            .to_owned();
        let numbered = u32::try_from(rows).map_err(|_| "rows past u32")?;
        let args = object(&[
            ("run", Value::String(RUN.to_owned())),
            (
                "paginationOpts",
                object(&[
                    ("numItems", Value::Float64(f64::from(numbered))),
                    ("cursor", Value::Null),
                ]),
            ),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "notes:titled", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let listed = match driven.shown(1).map(Value::decode) {
            Some(Ok(Value::Object(page))) => match page.get("page") {
                Some(Value::Array(items)) => items.len(),
                _ => 0,
            },
            _ => 0,
        };
        if u64::try_from(listed).ok() != Some(rows) {
            return Err(format!("the list shows {listed} of {rows} notes"));
        }
        let mut kinds = BTreeMap::new();
        let mut from = 0;
        let before = socket.invalidated()?;
        push(&mut driven, &mut socket, from)?;
        let mut pushed = since(&mut socket, &before, &mut kinds)?;
        let mut typed = 0;
        for _ in 0..KEYSTROKES {
            from += 1;
            let before = socket.invalidated()?;
            socket.write(
                "notes:type",
                &serde_json::json!({ "id": target, "text": "x" }),
            )?;
            socket.moved(&mut driven)?;
            socket.answer(&mut driven)?;
            push(&mut driven, &mut socket, from)?;
            typed = typed.max(since(&mut socket, &before, &mut kinds)?);
            from += 1;
            let before = socket.invalidated()?;
            push(&mut driven, &mut socket, from)?;
            pushed = pushed.max(since(&mut socket, &before, &mut kinds)?);
        }
        let reset = reset(&mut driven, &mut socket)?;
        Ok(Rounds {
            pushed,
            typed,
            kinds,
            reset,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale lazy <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/lazy"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let small = lazy(pack, program, &dir, ROWS)?;
        let large = lazy(pack, program, &dir, 10 * ROWS)?;
        for (rows, rounds) in [(ROWS, &small), (10 * ROWS, &large)] {
            println!(
                "lazy {}",
                serde_json::json!({
                    "rows": rows,
                    "keystrokes": KEYSTROKES,
                    "pushed": rounds.pushed,
                    "typed": rounds.typed,
                    "kinds": rounds.kinds,
                    "reset": rounds.reset.line(),
                })
            );
        }
        let mut pass = bench_trace::within(
            "core",
            "lazy keystroke",
            "subscription runs a keystroke into an unread body and a push beside it make",
            ROWS,
            1,
            small.typed,
            large.typed,
        );
        pass &= bench_trace::none(
            "core",
            "lazy push",
            "subscription runs a push of another table makes",
            ROWS,
            small.pushed,
            large.pushed,
        );
        pass &= bench_trace::one(
            "core",
            "lazy idle reset",
            "resets an idle device hears whose admission row the reset removes",
            ROWS,
            u64::from(small.reset.heard()),
            u64::from(large.reset.heard()),
        );
        Ok(pass)
    })();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("lazy: {error}");
            ExitCode::FAILURE
        }
    }
}
