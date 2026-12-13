//! `checked <pack> <socket> [dir]` (docs/spec/mutations/online.yaml, Deployment, Offline, Unheld):
//! `n` and `10n` replicated mutations called offline over the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`), each behind a
//! check of its run's control row. The deployment holds that row; the device holds it only where
//! a held query returns it whole. The calls the device answers while it is offline though it
//! cannot run the check, or that end as anything but what the deployment's run of the handler
//! answers once it is reachable. A case a row: the check reads the control row by an index, which
//! finds nothing on the device; it reads it by an id the device knows and holds no row of; the
//! same indexed check between two writes that return, each of which must land; and a run with no
//! control row, which the deployment refuses too. As controls, the same check while a held query
//! returns the control row whole, whose run returns at once and replays, and a device started
//! against no deployment, whose throw is the only answer there is. Last, the indexed check's calls
//! still waiting when the host closes the store, each of which the close must answer
//! `EMBEDDED_CLOSED` (docs/spec/runtime/client.yaml, Closed; principles.NoLoss).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The runs one `titles:stand` call seeds.
const BATCH: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Indexed,
    Named,
    Ordered,
    Refused,
    Held,
    Alone,
    Closed,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Indexed => "indexed",
            Self::Named => "named",
            Self::Ordered => "ordered",
            Self::Refused => "refused",
            Self::Held => "held",
            Self::Alone => "alone",
            Self::Closed => "closed",
        }
    }

    const fn unit(self) -> &'static str {
        match self {
            Self::Indexed => {
                "offline mutations whose check reads an unheld row by an index answered by the device, or not the deployment's answer after"
            }
            Self::Named => {
                "offline mutations whose check reads an unheld row by its id answered by the device, or not the deployment's answer after"
            }
            Self::Ordered => {
                "offline mutations behind such a check, between two writes that return, answered by the device or any of the three not landed"
            }
            Self::Refused => {
                "offline mutations the deployment refuses too answered by the device, or not the deployment's refusal after"
            }
            Self::Held => {
                "offline mutations whose check reads a row a held query returns not answered at once, or not landed after"
            }
            Self::Alone => {
                "mutations of a device with no deployment not answered at once by their own throw"
            }
            Self::Closed => {
                "offline mutations waiting for the deployment answered by the device, or not rejected EMBEDDED_CLOSED by the store's close"
            }
        }
    }

    /// Whether the device answers the call itself, at once.
    const fn own(self) -> bool {
        matches!(self, Self::Held | Self::Alone)
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// One run: its first title and its control row, by the deployment's ids.
struct Stood {
    run: String,
    row: String,
    control: String,
}

impl Stood {
    fn window(run: &str) -> Value {
        object(&[
            ("run", text(run)),
            ("lo", Value::Float64(0.0)),
            ("hi", Value::Float64(200.0)),
        ])
    }

    fn call(&self, case: Case) -> (&'static str, Value) {
        match case {
            Case::Named => (
                "titles:noted",
                object(&[("id", text(&self.row)), ("control", text(&self.control))]),
            ),
            _ => (
                "titles:guarded",
                object(&[("run", text(&self.run)), ("title", text("mine"))]),
            ),
        }
    }

    fn annotate(&self, body: &str) -> Value {
        object(&[("id", text(&self.row)), ("body", text(body))])
    }
}

fn watch(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX).saturating_add(1)
}

fn said(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("threw"),
            failure.message
        ),
        _ => "another answer".to_owned(),
    }
}

/// The `n` runs of `case` under `run`: seeded as another client of the deployment writes them, or,
/// where the case has no control row, named alone.
fn stood(socket: &mut Socket, case: Case, run: &str, n: usize) -> Result<Vec<Stood>, String> {
    let mut stood = Vec::with_capacity(n);
    for from in (0..n).step_by(BATCH) {
        let runs = BATCH.min(n - from);
        let seeded = if matches!(case, Case::Refused | Case::Alone) {
            serde_json::Value::Null
        } else {
            socket.write(
                "titles:stand",
                &serde_json::json!({ "run": run, "from": from, "runs": runs }),
            )?
        };
        for at in 0..runs {
            let id = |name: &str| seeded[at][name].as_str().unwrap_or_default().to_owned();
            stood.push(Stood {
                run: format!("{run}:{}", from + at),
                row: id("row"),
                control: id("control"),
            });
        }
    }
    Ok(stood)
}

fn watching(case: Case, stood: &[Stood]) -> Vec<CoreInput<'static>> {
    let asked = |watch: u32, name: &str, args: &Value| CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: true,
    };
    let mut inputs = Vec::new();
    for (at, run) in stood.iter().enumerate() {
        inputs.push(if case == Case::Named {
            asked(
                watch(at),
                "titles:labeled",
                &object(&[("run", text(&run.run))]),
            )
        } else {
            asked(watch(at), "titles:window", &Stood::window(&run.run))
        });
    }
    if case == Case::Held {
        for (at, run) in stood.iter().enumerate() {
            inputs.push(asked(
                watch(stood.len() + at),
                "titles:window",
                &Stood::window(&format!("{}:ctl", run.run)),
            ));
        }
    }
    inputs
}

/// Whether watch `at` shows what the deployment holds once every call of `case` landed.
fn landed(driven: &Driven, case: Case, at: usize) -> bool {
    let Some(shown) = driven
        .shown(watch(at))
        .and_then(|bytes| Value::decode(bytes).ok())
    else {
        return false;
    };
    let body = |row: &Value| row.get("body").and_then(Value::as_str).map(str::to_owned);
    let rows = shown.as_array().unwrap_or_default();
    let made = rows.iter().any(|row| {
        row.get("n") == Some(&Value::Float64(100.0)) && body(row).as_deref() == Some("m")
    });
    match case {
        Case::Indexed | Case::Held => made,
        Case::Ordered => made && rows.first().and_then(body).as_deref() == Some("last"),
        Case::Named => shown.get("row").and_then(body).as_deref() == Some("noted m"),
        Case::Refused => rows.is_empty(),
        Case::Alone | Case::Closed => true,
    }
}

/// The device of `case`: one opened against the deployment, or one with no deployment at all.
fn device(pack: &str, path: &Path, case: Case) -> Result<Driven, String> {
    if case != Case::Alone {
        return Driven::opened(pack, path, true, &|_| Ok(()));
    }
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.drive(vec![CoreInput::Jobs { local: false }])?;
    Ok(driven)
}

/// The device holding each run's page as the deployment answered it, then offline.
fn held(
    driven: &mut Driven,
    socket: &mut Socket,
    case: Case,
    stood: &[Stood],
) -> Result<(), String> {
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    driven.drive(watching(case, stood))?;
    socket.answer(driven)?;
    if let Some(at) = (0..stood.len()).find(|at| driven.shown(watch(*at)).is_none()) {
        return Err(format!(
            "watch {at} never answered the deployment's page online: {}",
            driven.refused(watch(at)).unwrap_or("loading")
        ));
    }
    driven.drive(vec![CoreInput::Network { online: false }])?;
    driven.wire.clear();
    Ok(())
}

/// The calls of `n` that fail the case, and what the first did.
fn checked(
    pack: &str,
    program: &str,
    dir: &Path,
    case: Case,
    n: usize,
) -> Result<(u64, Option<String>), String> {
    let run = format!("c:{}:{n}", case.name());
    let path = dir.join(format!("checked-{}-{n}", case.name()));
    let mut driven = device(pack, &path, case)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Vec<Option<String>>, String> {
        let stood = stood(&mut socket, case, &run, n)?;
        if case != Case::Alone {
            held(&mut driven, &mut socket, case, &stood)?;
        }
        let mut failed: Vec<Option<String>> = vec![None; n];
        let mut fail = |at: usize, stage: &str, what: String| {
            if failed[at].is_none() {
                failed[at] = Some(format!("{stage}: {what}"));
            }
        };
        let mut calls = Vec::with_capacity(n);
        for (at, stood) in stood.iter().enumerate() {
            if case == Case::Ordered {
                driven.call(
                    CallKind::Mutation,
                    "titles:annotate",
                    &stood.annotate("first"),
                )?;
            }
            let (name, args) = stood.call(case);
            let call = driven.next_call();
            driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, name, &args),
            }])?;
            calls.push(call);
            let answered = driven.settled(call);
            match (&answered, case.own()) {
                (Some(answer), false) => fail(at, "offline", format!("answered {}", said(answer))),
                (None, true) => fail(at, "offline", "not answered".to_owned()),
                (Some(answer), true) => {
                    let threw = !matches!(answer, CoreAnswer::Returned { .. });
                    if threw != (case == Case::Alone) {
                        fail(at, "offline", format!("answered {}", said(answer)));
                    }
                }
                (None, false) => {}
            }
            if case == Case::Ordered {
                driven.call(
                    CallKind::Mutation,
                    "titles:annotate",
                    &stood.annotate("last"),
                )?;
            }
        }
        if case == Case::Alone {
            return Ok(failed);
        }
        if case == Case::Closed {
            let close = driven.next_call();
            driven.drive(vec![CoreInput::Close { call: close }])?;
            for (at, call) in calls.into_iter().enumerate() {
                match driven.settled(call) {
                    Some(CoreAnswer::Failed { failure })
                        if failure.code.as_deref() == Some("EMBEDDED_CLOSED") => {}
                    Some(answer) => fail(at, "closed", said(&answer)),
                    None => fail(at, "closed", "never answered".to_owned()),
                }
            }
            return Ok(failed);
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        for (at, call) in calls.into_iter().enumerate() {
            if !case.own() {
                match driven.settled(call) {
                    None => fail(at, "answered", "never answered".to_owned()),
                    Some(answer) => {
                        let threw = !matches!(answer, CoreAnswer::Returned { .. });
                        let refusal = said(&answer).contains("no control");
                        if threw != (case == Case::Refused) || threw != refusal {
                            fail(at, "answered", said(&answer));
                        }
                    }
                }
            }
            if !landed(&driven, case, at) {
                fail(
                    at,
                    "landed",
                    "the watch does not show the deployment's rows".to_owned(),
                );
            }
        }
        Ok(failed)
    })();
    socket.close();
    let failed = ran?;
    Ok((
        u64::try_from(failed.iter().flatten().count()).unwrap_or(u64::MAX),
        failed.into_iter().flatten().next(),
    ))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale checked <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("checked-scale"),
        std::path::PathBuf::from,
    );
    let n = 10;
    let mut pass = true;
    for case in [
        Case::Indexed,
        Case::Named,
        Case::Ordered,
        Case::Refused,
        Case::Held,
        Case::Alone,
        Case::Closed,
    ] {
        let measured = (|| -> Result<bool, String> {
            let (small, first) = checked(pack, program, &dir, case, n)?;
            let (large, _) = checked(pack, program, &dir, case, 10 * n)?;
            if let Some(first) = first {
                println!("checked {}: {first}", case.name());
            }
            Ok(super::none(
                "Offline",
                &format!("checked {}", case.name()),
                case.unit(),
                u64::try_from(n).unwrap_or(u64::MAX),
                small,
                large,
            ))
        })();
        match measured {
            Ok(held) => pass &= held,
            Err(error) => {
                eprintln!("checked {}: {error}", case.name());
                pass = false;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// What one device's deferred call came to, a transaction of its turn failed once.
struct Spanned {
    began: u64,
    taken: bool,
    /// The deferred call's answer, its code where it failed.
    answer: Option<String>,
    /// The answers the call was given past its first, the close's included.
    again: usize,
    /// Whether the host's close, asked once the call is answered, is answered.
    closed: bool,
}

/// One `indexed` call deferred offline behind its barrier, the transaction `armed` skips to failed
/// once in the turn that defers it, then the reconnect that sends it.
fn spanned(pack: &str, program: &str, dir: &Path, armed: Option<u64>) -> Result<Spanned, String> {
    let case = Case::Indexed;
    let mut driven = device(pack, &dir.join("spanned"), case)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Spanned, String> {
        let stood = stood(&mut socket, case, "c:spanned", 1)?;
        held(&mut driven, &mut socket, case, &stood)?;
        let (name, args) = stood.first().ok_or("no run stood")?.call(case);
        let call = driven.next_call();
        let before = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed);
        arm(armed.map(|skip| (skip, 1)));
        let deferred = driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, &args),
        }]);
        let began = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) - before;
        let taken = arm(None).is_none();
        deferred?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let said = |answer: CoreAnswer| match answer {
            CoreAnswer::Returned { .. } => "returned".to_owned(),
            CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure } => {
                failure.code.unwrap_or_else(|| "uncoded".to_owned())
            }
            _ => "answered".to_owned(),
        };
        let answer = driven.settled(call).map(said);
        let close = driven.next_call();
        driven.drive(vec![CoreInput::Close { call: close }])?;
        let mut again = 0;
        while driven.settled(call).is_some() {
            again += 1;
        }
        Ok(Spanned {
            began,
            taken,
            answer,
            again,
            closed: driven.settled(close).is_some(),
        })
    })();
    socket.close();
    ran
}

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

/// `checked-span <pack> <socket> [dir]` (docs/spec/runtime/kernel.yaml, Barred): an offline call
/// deferred behind its barrier, each transaction of the turn that defers it failed once, a fresh
/// device a transaction, then the reconnect that sends it and the host's close: wherever the call
/// is answered, it is answered once and the close is answered, so a read failed while the
/// barrier's span was read leaves nothing of the call it answers waiting to be answered again.
pub(crate) fn span_run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale checked-span <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("checked-span"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let clean = spanned(pack, program, &dir, None)?;
        if clean.answer.as_deref() != Some("returned") || clean.again > 0 || !clean.closed {
            return Err(
                "the call no failure touched did not land once, its close answered".to_owned(),
            );
        }
        let (mut answered, mut held) = (0u64, 0u64);
        for skip in 0..clean.began {
            let one = match spanned(pack, program, &dir, Some(skip)) {
                Ok(one) => one,
                Err(error) => {
                    println!(
                        "checked-span: transaction {skip} of {}: {error}",
                        clean.began
                    );
                    continue;
                }
            };
            let wrong = one.answer.is_some() && (one.again > 0 || !one.closed);
            println!(
                "checked-span: transaction {skip} of {} of the call's turn failed once: taken {}, answered {}, again {}, closed {}, held past its answer {wrong}",
                clean.began,
                one.taken,
                one.answer.as_deref().unwrap_or("not"),
                one.again,
                one.closed
            );
            answered += u64::from(one.taken && one.answer.is_some());
            held += u64::from(wrong);
        }
        println!(
            "{}",
            super::gate(
                "checked-span: a deferred call's turn, a transaction failed".to_owned(),
                "held past its answer",
                "devices",
                (answered, answered),
                (held, held),
                "= 0",
                held == 0
            )
        );
        Ok(held == 0)
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("checked-span: {error}");
            ExitCode::FAILURE
        }
    }
}
