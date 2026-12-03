//! `roomless <pack> <socket> [dir]`: a nested call that starts with no room for its module's
//! context is refused typed, never closes the socket (docs/spec/runtime/limits/transactions.yaml,
//! Guarded), over the bench application's deployment behind one sync socket (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`), whose transactions spend each call its module's
//! context as the build counted it, at every call, and lose the transaction where a start crosses
//! a limit, as Convex upgrades that error to a system one and closes the socket with 1011.
//! `ceilings:ends` calls the component's `rev` module, then `ceilings:write`, then reads `reads`
//! keys no row holds, then calls a module the run called again: `rev` (counted under a call's
//! load), or with `tail` `"write"` the `ceilings` transport, which the build counts past it, so a
//! guard holding a call's load alone lets it start and cross. Each port finds the most `reads` that
//! fit, the deployment run as another client runs it and the device's own run, then runs the
//! `WINDOW` counts past it. Judged, of each tail: no run closes a socket, and each run past the
//! most that fit is refused, and some of them `EMBEDDED_INADMISSIBLE` `limitExceeded`.

use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:roomless";
/// Each run's last call: `rev`'s, or the `ceilings` transport's.
const TAILS: [Option<&str>; 2] = [None, Some("write")];
/// The counts past the most that fit each port runs: wider than a call's load
/// (`callIndexRanges`), so the window reaches every start a later call could cross at.
const WINDOW: u32 = 24;
/// More reads than a transaction's index ranges.
const PAST: u32 = 4_096;

/// How one run of `ceilings:ends` ended.
enum Ended {
    Fits,
    Typed(String),
    Failed(String),
    Closed(String),
}

impl Ended {
    fn said(&self) -> String {
        match self {
            Self::Fits => "fits".to_owned(),
            Self::Typed(said) => format!("typed {said}"),
            Self::Failed(said) => format!("failed {}", said.chars().take(120).collect::<String>()),
            Self::Closed(said) => format!("closed {said}"),
        }
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The deployment's run, as another client of it runs `ceilings:ends`.
fn hosted(socket: &mut Socket, reads: u32, tail: Option<&str>) -> Ended {
    let mut args = serde_json::json!({ "run": RUN, "reads": reads, "dry": true });
    if let Some(tail) = tail {
        args["tail"] = serde_json::json!(tail);
    }
    match socket.respond("ceilings:ends", &args) {
        Err(said) => Ended::Closed(said),
        Ok(response) => {
            let data = &response["errorData"];
            let said = response["result"].as_str().unwrap_or("").to_owned();
            if data.as_str().is_some_and(|data| data.starts_with("fits")) {
                Ended::Fits
            } else if data["code"] == "EMBEDDED_INADMISSIBLE" {
                Ended::Typed(format!("{} {said}", data["refusal"].as_str().unwrap_or("")))
            } else {
                Ended::Failed(said)
            }
        }
    }
}

/// The device's own run of `ceilings:ends`, which a dry run's throw keeps from any push.
fn device(
    driven: &mut Driven,
    socket: &mut Socket,
    reads: u32,
    tail: Option<&str>,
) -> Result<Ended, String> {
    let call = driven.next_call();
    let mut entries = vec![
        ("run", Value::String(RUN.to_owned())),
        ("reads", Value::Float64(f64::from(reads))),
        ("dry", Value::Boolean(true)),
    ];
    if let Some(tail) = tail {
        entries.push(("tail", Value::String(tail.to_owned())));
    }
    let args = object(&entries);
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "ceilings:ends", &args),
    }])?;
    socket.answer(driven)?;
    Ok(match driven.settled(call) {
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            if failure.message.contains("fits") {
                Ended::Fits
            } else if failure.code.as_deref() == Some("EMBEDDED_INADMISSIBLE")
                || failure
                    .data
                    .as_ref()
                    .and_then(|data| data.get("code"))
                    .and_then(Value::as_str)
                    == Some("EMBEDDED_INADMISSIBLE")
                || failure
                    .message
                    .contains(r#""code":"EMBEDDED_INADMISSIBLE""#)
            {
                Ended::Typed(format!(
                    "{} {}",
                    failure.refusal.as_deref().unwrap_or(""),
                    failure.message
                ))
            } else {
                Ended::Failed(failure.message)
            }
        }
        other => Ended::Failed(format!("answered {other:?}")),
    })
}

/// One port's most `reads` that fit, then each count of its window past it.
struct Searched {
    fits: u32,
    window: Vec<(u32, Ended)>,
}

impl Searched {
    fn search(ran: &mut dyn FnMut(u32) -> Result<Ended, String>) -> Result<Self, String> {
        let [mut fits, mut past] = [0, PAST];
        let none = ran(0)?;
        if !matches!(none, Ended::Fits) {
            return Err(format!("no read fits: {}", none.said()));
        }
        while past - fits > 1 {
            let middle = u32::midpoint(fits, past);
            if matches!(ran(middle)?, Ended::Fits) {
                fits = middle;
            } else {
                past = middle;
            }
        }
        let mut window = Vec::new();
        for reads in fits + 1..=fits + WINDOW {
            window.push((reads, ran(reads)?));
        }
        Ok(Self { fits, window })
    }

    fn closed(&self) -> usize {
        self.window
            .iter()
            .filter(|(_, ended)| matches!(ended, Ended::Closed(_)))
            .count()
    }

    fn typed(&self) -> usize {
        self.window
            .iter()
            .filter(|(_, ended)| matches!(ended, Ended::Typed(_)))
            .count()
    }

    fn pass(&self) -> bool {
        self.closed() == 0
            && self.typed() > 0
            && self
                .window
                .iter()
                .all(|(_, ended)| !matches!(ended, Ended::Fits))
    }

    fn report(&self, tail: Option<&str>) -> serde_json::Value {
        serde_json::json!({
            "tail": tail.unwrap_or("rev"),
            "fits": self.fits,
            "typed": self.typed(),
            "closed": self.closed(),
            "window": self.window.iter().map(|(reads, ended)| format!("{reads}: {}", ended.said())).collect::<Vec<_>>(),
        })
    }
}

/// Each tail's deployment and device searches, and the closes the socket answered.
type Searches = (Vec<(Option<&'static str>, Searched, Searched)>, usize);

fn roomless(pack: &str, program: &str, dir: &std::path::Path) -> Result<Searches, String> {
    let mut driven = Driven::opened(pack, &dir.join("roomless"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Searches, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "nests:seed",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("from", Value::Float64(0.0)),
                ("count", Value::Float64(1.0)),
                ("body", Value::String("a".to_owned())),
            ]),
        )?;
        socket.answer(&mut driven)?;
        let mut searched = Vec::new();
        for tail in TAILS {
            let deployment = Searched::search(&mut |reads| Ok(hosted(&mut socket, reads, tail)))?;
            let own = Searched::search(&mut |reads| device(&mut driven, &mut socket, reads, tail))?;
            searched.push((tail, deployment, own));
        }
        socket.answer(&mut driven)?;
        Ok((searched, socket.closes.len()))
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale roomless <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/roomless"),
        std::path::PathBuf::from,
    );
    let searched = roomless(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let pass = searched.as_ref().is_ok_and(|(tails, closes)| {
        *closes == 0
            && tails
                .iter()
                .all(|(_, deployment, own)| deployment.pass() && own.pass())
    });
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a later nested call starting with no room for its module's context is refused typed on both ports, never closing the socket",
            "deployment": searched.as_ref().ok().map(|(tails, _)| tails.iter().map(|(tail, deployment, _)| deployment.report(*tail)).collect::<Vec<_>>()),
            "device": searched.as_ref().ok().map(|(tails, _)| tails.iter().map(|(tail, _, own)| own.report(*tail)).collect::<Vec<_>>()),
            "closes": searched.as_ref().ok().map(|(_, closes)| closes),
            "error": searched.as_ref().err(),
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
