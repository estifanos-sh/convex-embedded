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
//! most that fit is refused, and some of them `EMBEDDED_INADMISSIBLE` `limitExceeded`. Then
//! `ceilings:spends`, a record its push replays (reads, then the run's first row written: its plain
//! column, or its text): the device finds the most `reads` its dry runs fit, runs that count, and
//! pushes the record, whose replay, its handler's metrics leaving its log
//! (docs/spec/runtime/limits/transactions.yaml, Replay), must apply it, never refusing a record the
//! device's own meter let run, and, for the plain write, the device's metrics must never show its
//! handler more room than the deployment's do; where it is rejected, the most a push the
//! deployment applies holds is searched below it and reported. Then `ceilings:saves`, a record
//! that calls `nests:save` `calls` times over the `ROWS` held text rows of `CALLED`: each `CALLS`
//! count, then the most its dry runs fit, run offline and pushed; judged, each applies, and the
//! growth per call of each port's handler metrics (the spend before its last call) is reported
//! side by side, so a per-call term one port holds and the other does not shows as their gap.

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
/// How far below the device's most a rejected push's search looks for the most the deployment
/// applies: wider than the first record's log (`Meter.log`).
const SEARCHED: u32 = 128;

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

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Float64(number) => Some(*number),
        _ => None,
    }
}

/// The `reads` and `tail` of a dry run of `ceilings:ends`.
fn ends(reads: u32, tail: Option<&str>) -> Value {
    let mut entries = vec![
        ("run", Value::String(RUN.to_owned())),
        ("reads", Value::Float64(f64::from(reads))),
        ("dry", Value::Boolean(true)),
    ];
    if let Some(tail) = tail {
        entries.push(("tail", Value::String(tail.to_owned())));
    }
    object(&entries)
}

/// The device's own run of `name`, which a dry run's throw keeps from any push.
fn device(
    driven: &mut Driven,
    socket: &mut Socket,
    name: &str,
    args: &Value,
) -> Result<Ended, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, name, args),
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

/// What the deployment answered the push of one `ceilings:spends` record the device ran: applied,
/// or rejected with its words.
enum Answered {
    Applied,
    Rejected(String),
    Unanswered(String),
}

/// One push of `ceilings:spends`: the `reads` its run made, the index ranges the device's and the
/// deployment's metrics left the handler after them, and the deployment's answer.
struct Push {
    reads: u32,
    own: Option<f64>,
    hosted: Option<f64>,
    answered: Answered,
}

/// A record its push replays (`ceilings:spends`, writing its row's text where `text`, else its
/// plain column): the most `reads` the device's own dry runs fit, the most its runs that return
/// fit, the deployment's answer to the push of a run at that count, and, where it is rejected, the
/// most a push the deployment applies holds, searched below it.
struct Pushed {
    text: bool,
    dry: u32,
    edge: Push,
    applies: Option<u32>,
}

impl Pushed {
    fn args(reads: u32, dry: bool, text: bool) -> Value {
        object(&[
            ("run", Value::String(RUN.to_owned())),
            ("reads", Value::Float64(f64::from(reads))),
            ("dry", Value::Boolean(dry)),
            ("text", Value::Boolean(text)),
        ])
    }

    /// The device's run at the most `reads` from `from` down that returns, not dry, run offline,
    /// its row held by a watch, where a throw records nothing and goes nowhere (a dry run's throw comes before what its
    /// replay spends past its handler), then the deployment's answer to its record's push.
    fn push(
        driven: &mut Driven,
        socket: &mut Socket,
        from: u32,
        text: bool,
    ) -> Result<Push, String> {
        driven.drive(vec![CoreInput::Network { online: false }])?;
        let mut reads = from;
        let own = loop {
            match driven.call(
                CallKind::Mutation,
                "ceilings:spends",
                &Self::args(reads, false, text),
            ) {
                Ok(returned) => break returned.as_ref().and_then(number),
                Err(said) if from - reads >= SEARCHED => {
                    return Err(format!(
                        "no run from {from} down to {reads} returned offline: {said}"
                    ));
                }
                Err(_) => reads -= 1,
            }
        };
        socket.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(driven)?;
        let heard = socket.heard.take().unwrap_or_default();
        let rejected = heard.iter().find_map(|frame| {
            let at = frame.find(r#""outcome":"rejected""#)?;
            Some(frame[at..].chars().take(240).collect::<String>())
        });
        let answered = match rejected {
            Some(said) => Answered::Rejected(said),
            None if heard
                .iter()
                .any(|frame| frame.contains(r#""answers":[{"outcome":"#)) =>
            {
                Answered::Applied
            }
            None => Answered::Unanswered(
                heard
                    .iter()
                    .find(|frame| frame.contains("MutationResponse"))
                    .map_or_else(String::new, |frame| frame.chars().take(240).collect()),
            ),
        };
        let hosted = driven
            .shown(1)
            .and_then(|bytes| Value::decode(bytes).ok())
            .and_then(|rows| {
                rows.as_array()?
                    .iter()
                    .find(|row| row.get("n").and_then(number) == Some(0.0))?
                    .get("spent")?
                    .get("remaining")
                    .and_then(number)
            });
        Ok(Push {
            reads,
            own,
            hosted,
            answered,
        })
    }

    fn run(driven: &mut Driven, socket: &mut Socket, text: bool) -> Result<Self, String> {
        let own = Searched::search(&mut |reads| {
            device(
                driven,
                socket,
                "ceilings:spends",
                &Self::args(reads, true, text),
            )
        })?;
        let edge = Self::push(driven, socket, own.fits, text)?;
        let mut applies = None;
        if !matches!(edge.answered, Answered::Applied) {
            let [mut low, mut high] = [edge.reads.saturating_sub(SEARCHED), edge.reads];
            if matches!(
                Self::push(driven, socket, low, text)?.answered,
                Answered::Applied
            ) {
                while high - low > 1 {
                    let middle = u32::midpoint(low, high);
                    if matches!(
                        Self::push(driven, socket, middle, text)?.answered,
                        Answered::Applied
                    ) {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                applies = Some(low);
            }
        }
        Ok(Self {
            text,
            dry: own.fits,
            edge,
            applies,
        })
    }

    /// Applied, and, for a plain write, the device's metrics never showed the handler more than
    /// the deployment's. A text's hold the device charges as the record writes it, the deployment
    /// before its handler runs, so before its write the two show the handler different room.
    fn pass(&self) -> bool {
        matches!(self.edge.answered, Answered::Applied)
            && (self.text
                || matches!(
                    (self.edge.own, self.edge.hosted),
                    (Some(own), Some(hosted)) if own <= hosted
                ))
    }

    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "write": if self.text { "text" } else { "plain" },
            "device dry fits": self.dry,
            "device fits": self.edge.reads,
            "device left": self.edge.own,
            "deployment left": self.edge.hosted,
            "pushed": match &self.edge.answered {
                Answered::Applied => "applied".to_owned(),
                Answered::Rejected(said) => format!("rejected {said}"),
                Answered::Unanswered(said) => format!("unanswered {said}"),
            },
            "deployment applies": self.applies,
        })
    }
}

/// The run whose rows `ceilings:saves` writes, one nested call each.
const CALLED: &str = "r:called";
/// The calls `ceilings:saves` makes: what each port's spend grows by per call is the difference.
const CALLS: [u32; 2] = [1, 16];
/// The rows `ceilings:saves` may write: more than a transaction's index ranges let one record's
/// nested calls reach.
const ROWS: u32 = 160;

/// One `ceilings:saves` record of `calls` calls, each writing a held text, run offline and pushed:
/// what the device's run and the deployment's replay each had spent once its calls returned,
/// `queries` and `predicted` added, as each wrote it to the run's first row, and the deployment's
/// answer (docs/spec/runtime/limits/transactions.yaml, Replay).
struct Saved {
    calls: u32,
    own: Option<f64>,
    hosted: Option<f64>,
    /// Each port's `queries` and `predicted` apart: what its handler's metrics show spent, and
    /// what was held back past them.
    parts: [Option<[f64; 2]>; 2],
    answered: Answered,
}

impl Saved {
    fn args(calls: u32, dry: bool) -> Value {
        object(&[
            ("run", Value::String(CALLED.to_owned())),
            ("calls", Value::Float64(f64::from(calls))),
            ("checkpoints", Value::Boolean(false)),
            ("dry", Value::Boolean(dry)),
        ])
    }

    fn parts(value: Option<&Value>) -> Option<[f64; 2]> {
        let value = value?;
        Some([
            number(value.get("queries")?)?,
            number(value.get("predicted")?)?,
        ])
    }

    fn run(driven: &mut Driven, socket: &mut Socket, calls: u32) -> Result<Self, String> {
        driven.drive(vec![CoreInput::Network { online: false }])?;
        let returned = driven.call(
            CallKind::Mutation,
            "ceilings:saves",
            &Self::args(calls, false),
        )?;
        socket.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(driven)?;
        let heard = socket.heard.take().unwrap_or_default();
        let answered = match heard.iter().find_map(|frame| {
            let at = frame.find(r#""outcome":"rejected""#)?;
            Some(frame[at..].chars().take(240).collect::<String>())
        }) {
            Some(said) => Answered::Rejected(said),
            None if heard
                .iter()
                .any(|frame| frame.contains(r#""answers":[{"outcome":"#)) =>
            {
                Answered::Applied
            }
            None => Answered::Unanswered(
                heard
                    .iter()
                    .find(|frame| frame.contains("MutationResponse"))
                    .map_or_else(String::new, |frame| frame.chars().take(240).collect()),
            ),
        };
        let hosted = driven
            .shown(2)
            .and_then(|bytes| Value::decode(bytes).ok())
            .and_then(|rows| {
                Self::parts(
                    rows.as_array()?
                        .iter()
                        .find(|row| row.get("n").and_then(number) == Some(0.0))?
                        .get("spent"),
                )
            });
        let own = Self::parts(returned.as_ref());
        Ok(Self {
            calls,
            own: own.map(|[queries, predicted]| queries + predicted),
            hosted: hosted.map(|[queries, predicted]| queries + predicted),
            parts: [own, hosted],
            answered,
        })
    }

    /// The most calls the device's own dry runs fit, then its run at that count pushed.
    fn edge(driven: &mut Driven, socket: &mut Socket) -> Result<Self, String> {
        let [mut fits, mut past] = [1, ROWS + 1];
        while past - fits > 1 {
            let middle = u32::midpoint(fits, past);
            if matches!(
                device(driven, socket, "ceilings:saves", &Self::args(middle, true))?,
                Ended::Fits
            ) {
                fits = middle;
            } else {
                past = middle;
            }
        }
        if fits == ROWS {
            return Err(format!("the device fit all {ROWS} calls"));
        }
        Self::run(driven, socket, fits)
    }

    /// What each port's spend grew by from `first`'s calls to these, per call.
    fn grown(&self, first: &Self) -> (Option<f64>, Option<f64>) {
        let calls = f64::from(self.calls - first.calls);
        let per = |a: Option<f64>, b: Option<f64>| Some((a? - b?) / calls);
        (per(self.own, first.own), per(self.hosted, first.hosted))
    }

    fn applied(&self) -> bool {
        matches!(self.answered, Answered::Applied)
    }

    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "calls": self.calls,
            "device": self.own,
            "deployment": self.hosted,
            "queries and predicted": self.parts,
            "pushed": match &self.answered {
                Answered::Applied => "applied".to_owned(),
                Answered::Rejected(said) => format!("rejected {said}"),
                Answered::Unanswered(said) => format!("unanswered {said}"),
            },
        })
    }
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

/// Each tail's deployment and device searches, each write's push at the device's most, each
/// `ceilings:saves` record's spends, and the closes the socket answered.
type Searches = (
    Vec<(Option<&'static str>, Searched, Searched)>,
    Vec<Pushed>,
    Vec<Saved>,
    usize,
);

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
            let own = Searched::search(&mut |reads| {
                device(
                    &mut driven,
                    &mut socket,
                    "ceilings:ends",
                    &ends(reads, tail),
                )
            })?;
            searched.push((tail, deployment, own));
        }
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "nests:list",
                &object(&[("run", Value::String(RUN.to_owned()))]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut pushed = Vec::new();
        for text in [false, true] {
            pushed.push(Pushed::run(&mut driven, &mut socket, text)?);
        }
        driven.call(
            CallKind::Mutation,
            "nests:seed",
            &object(&[
                ("run", Value::String(CALLED.to_owned())),
                ("from", Value::Float64(0.0)),
                ("count", Value::Float64(f64::from(ROWS))),
                ("body", Value::String("a".to_owned())),
            ]),
        )?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Watch {
            watch: 2,
            provider: 0,
            request: request(
                CallKind::Query,
                "nests:list",
                &object(&[("run", Value::String(CALLED.to_owned()))]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut saved = Vec::new();
        for calls in CALLS {
            saved.push(Saved::run(&mut driven, &mut socket, calls)?);
        }
        saved.push(Saved::edge(&mut driven, &mut socket)?);
        socket.answer(&mut driven)?;
        Ok((searched, pushed, saved, socket.closes.len()))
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
    let pass = searched
        .as_ref()
        .is_ok_and(|(tails, pushed, saved, closes)| {
            *closes == 0
                && tails
                    .iter()
                    .all(|(_, deployment, own)| deployment.pass() && own.pass())
                && pushed.iter().all(Pushed::pass)
                && saved.iter().all(Saved::applied)
        });
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a later nested call starting with no room for its module's context is refused typed on both ports, never closing the socket; the device's most that fit, pushed, applies",
            "deployment": searched.as_ref().ok().map(|(tails, _, _, _)| tails.iter().map(|(tail, deployment, _)| deployment.report(*tail)).collect::<Vec<_>>()),
            "device": searched.as_ref().ok().map(|(tails, _, _, _)| tails.iter().map(|(tail, _, own)| own.report(*tail)).collect::<Vec<_>>()),
            "pushed": searched.as_ref().ok().map(|(_, pushed, _, _)| pushed.iter().map(Pushed::report).collect::<Vec<_>>()),
            "saved": searched.as_ref().ok().map(|(_, _, saved, _)| saved.iter().map(Saved::report).collect::<Vec<_>>()),
            "per call": searched.as_ref().ok().and_then(|(_, _, saved, _)| {
                let (first, last) = (saved.first()?, saved.get(1)?);
                let (device, deployment) = last.grown(first);
                Some(serde_json::json!({ "device": device, "deployment": deployment }))
            }),
            "closes": searched.as_ref().ok().map(|(_, _, _, closes)| closes),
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
