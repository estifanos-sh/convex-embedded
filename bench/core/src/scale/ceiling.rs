//! `ceiling <pack> <socket> [dir]`: the `ceiling` product check's nested stage on one device
//! (`packages/embedded/bench/ceiling.ts`, `nested device`) against the bench application's
//! deployment behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`):
//! `ceilings:saves` dry over `calls` of the run's rows, each written by a nested call, with and
//! without its checkpoints, the rows held by the device's watch of them, as a released row leaves
//! the device (docs/spec/sync/pages.yaml, Held). A dry run throws on the device, so the deployment
//! decides it as a hosted run (docs/spec/mutations/online.yaml, Deployment), and a call the device
//! admits must reach it. Past what the deployment's replay reads, the device refuses the call
//! itself (docs/spec/runtime/limits/transactions.yaml, Predicted): a cloud deployment's replay read
//! 65 index ranges before its first nested write and 28 a write after (2026-12-01), each call's
//! transport applying its module's context again, so it refused the 145th write.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::device::{Driven, request};
use super::heavy::Socket;
use super::scheduled::args;

const SEEDED: u32 = 20;
/// The bytes of a `nests` row the nested stage writes, as the live deployment read it (101 a row).
const ROW: usize = 101;
/// What the cloud deployment's replay of `ceilings:saves` read before its first nested write, and
/// each write after (2026-12-01, `audit1201/ceiling.log`).
const DEPLOYED: (u64, u64) = (65, 28);

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

fn deployed(calls: u32) -> u64 {
    DEPLOYED.0 + u64::from(calls) * DEPLOYED.1
}

/// The index ranges the reused context of `ceilings:write`'s module adds to each call, as the
/// application's build counted them into `pack` (docs/spec/runtime/limits/transactions.yaml,
/// Guarded).
fn context(pack: &str, dir: &Path) -> Result<usize, String> {
    let placed = super::device::place(pack, &dir.join("context"))?;
    let (folder, file) = pack::Folder::of(&placed.root).map_err(|error| error.to_string())?;
    let mut pack = pack::Installed::open(std::rc::Rc::new(folder), &file, &runtime::ENGINE)
        .map_err(|error| error.to_string())?;
    let described = runtime::functions(&mut pack).map_err(|error| error.to_string())?;
    let Value::Array(items) = Value::decode(&described).map_err(|error| error.to_string())? else {
        return Err("the pack's functions are no list".to_owned());
    };
    items
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some("ceilings:write"))
        .and_then(|item| match item.get("context") {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the packer counts a context's index ranges as a whole number"
            )]
            Some(Value::Float64(count)) => Some(*count as usize),
            _ => None,
        })
        .ok_or_else(|| "the pack counts no context for ceilings:write".to_owned())
}

/// The device's meter against the deployment's replay at each of `calls`, each call's module's
/// context adding `context`: whether it refuses exactly the calls the deployment reads past
/// Convex's limit.
fn metered(calls: &[u32], context: usize) -> bool {
    println!(
        "ceiling nested: the build counts {context} index ranges a call's module's context adds"
    );
    let mut held = true;
    for &count in calls {
        let meter = kernel::meter_nested(count as usize, ROW, context);
        let admits = deployed(count) <= value::Limits::INDEX_RANGES as u64;
        println!(
            "ceiling nested {count} calls: the deployment's replay reads {} index ranges, the device's meter holds {}",
            deployed(count),
            meter
                .as_ref()
                .map_or_else(Clone::clone, ToString::to_string),
        );
        held &= meter.is_ok() == admits;
    }
    let device = (1..=200)
        .take_while(|&count| kernel::meter_nested(count, ROW, context).is_ok())
        .last()
        .unwrap_or(0);
    let deployment = (1..=200u32)
        .take_while(|&count| deployed(count) <= value::Limits::INDEX_RANGES as u64)
        .last()
        .unwrap_or(0);
    println!(
        "ceiling nested: the device's meter admits {device} calls, the deployment's replay reads {deployment} within Convex's limit"
    );
    held
}

/// Answers every frame the core sent until it idles: the forwards among them, as the deployment
/// counted them.
fn forwards(socket: &mut Socket, driven: &mut Driven) -> Result<u64, String> {
    socket.answer(driven)?;
    Ok(socket.sent.get("push forward").copied().unwrap_or(0))
}

/// `ceilings:saves` dry at each of `calls` over `rows` rows the device holds by its watch of them,
/// as the product check's device does: a run the device admits throws, so the deployment runs it
/// as a hosted run and answers the throw its run makes; one past the deployment's replay the
/// device refuses itself, sending nothing.
fn dry(pack: &str, program: &str, dir: &Path, rows: u32, calls: &[u32]) -> Result<bool, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("ceiling-{rows}")),
        true,
        &|_| Ok(()),
    )?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<bool, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let run = "held";
        for from in (0..rows).step_by(SEEDED as usize) {
            for name in ["nests:seed", "ceilings:own"] {
                let mut fields = vec![
                    ("run", text(run)),
                    ("from", number(from)),
                    ("count", number(SEEDED)),
                ];
                if name == "nests:seed" {
                    fields.push(("body", text("a")));
                }
                driven.call(CallKind::Mutation, name, &args(&fields))?;
                socket.answer(&mut driven)?;
            }
        }
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "nests:list", &args(&[("run", text(run))])),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut held = true;
        for &count in calls {
            let admits = deployed(count) <= value::Limits::INDEX_RANGES as u64;
            for checkpoints in [false, true] {
                let before = forwards(&mut socket, &mut driven)?;
                let call = driven.next_call();
                driven.drive(vec![CoreInput::Call {
                    call,
                    request: request(
                        CallKind::Mutation,
                        "ceilings:saves",
                        &args(&[
                            ("run", text(run)),
                            ("calls", number(count)),
                            ("checkpoints", Value::Boolean(checkpoints)),
                            ("dry", Value::Boolean(true)),
                        ]),
                    ),
                }])?;
                let sent = forwards(&mut socket, &mut driven)? - before;
                let answered = match driven.settled(call) {
                    Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                        failure.message
                    }
                    Some(_) => "answered".to_owned(),
                    None => "unanswered".to_owned(),
                };
                let refused = answered.contains("Too many reads");
                held &= match (admits, checkpoints) {
                    (true, false) => sent == 1,
                    (true, true) => sent == 1 || refused,
                    (false, _) => sent == 0 && refused,
                };
                println!(
                    "ceiling dry {count} calls over {rows} rows, checkpoints {checkpoints}: forwarded {sent}, the call {}",
                    answered.chars().take(120).collect::<String>(),
                );
            }
        }
        Ok(held)
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale ceiling <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/ceiling"),
        std::path::PathBuf::from,
    );
    let calls = [10, 160];
    let met = match context(pack, &dir) {
        Ok(context) => metered(&calls, context),
        Err(error) => {
            eprintln!("ceiling: {error}");
            return ExitCode::FAILURE;
        }
    };
    let dried = dry(pack, program, &dir, 160, &calls);
    let pass = met && matches!(dried, Ok(true));
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a nested call's ceiling: the device's meter and its dry run refuse exactly the calls the deployment's replay reads past Convex's index ranges",
            "metered": met,
            "dry": dried.as_ref().map_err(String::as_str),
            "pass": pass,
        })
    );
    if let Err(error) = &dried {
        eprintln!("ceiling: {error}");
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
