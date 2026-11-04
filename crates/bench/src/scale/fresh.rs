//! `fresh <pack> [dir]`: a host's first open of a store nothing laid out, installed through
//! `CoreInput::Install` as the host gives it, once the pack is placed (docs/spec/storage/migration.md,
//! Install), after each input a host can hand the core before the install arrives
//! (docs/spec/storage/migration.md, Setup):
//!
//! - `at once`: the install is the core's first input;
//! - `after a reachability turn`, and offline: the platform's reachability reaches the core first,
//!   as Android's network callback does while the pack is still being placed;
//! - `after jobs`: the host says whether jobs run here, and the core idles to its next wake;
//! - `after an auth`: a provider's auth state reaches the partition;
//! - `after a start`: replication starts and its socket connects, its client reading the store's
//!   remote state and dispatching under the store's replica;
//! - `after a fence`, `a reset`, `a flush`: the store's own calls a leader or the host asks;
//! - `after a watch`, `a call`: a query watched and a mutation called before any handler;
//! - `after a stage`, `an open`: file storage asked before the install;
//! - `after a turn of each`: all of them in one turn.
//!
//! Each installs, its store standing bootstrapped, and a mutation of the pack runs; and nothing
//! the core answered before the install was a refusal the store's setup owed (a layout every
//! setup refuses, `EMBEDDED_STORE_INCOMPATIBLE`, or a write the unset store refused,
//! `EMBEDDED_INVARIANT`) but a leader fence's: a fence is the store's own write, which every host
//! asks only once its install has set the store up (`packages/embedded/src/node/thread.ts`,
//! `packages/embedded/src/browser/coordinator/runtime.ts`).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput, RemoteOptions};
use value::{Object, Value};

use super::device::{request, Driven};
use super::gate;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale fresh <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("fresh-scale"),
        std::path::PathBuf::from,
    );
    let ran = cases(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("fresh: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The first call a case's inputs name, past every call the harness mints.
const ASKED: u32 = 1_000_000;

const CASES: [&str; 14] = [
    "at once",
    "after a reachability turn",
    "after an offline turn",
    "after jobs",
    "after an auth",
    "after a start",
    "after a fence",
    "after a reset",
    "after a flush",
    "after a watch",
    "after a call",
    "after a stage",
    "after an open",
    "after a turn of each",
];

/// The inputs `case` hands the core before the install, its call numbered `call`.
fn first(case: &str, call: u32, options: &RemoteOptions) -> Vec<CoreInput<'static>> {
    let empty = || Value::Object(Object::new());
    match case {
        "after a reachability turn" => vec![CoreInput::Network { online: true }],
        "after an offline turn" => vec![CoreInput::Network { online: false }],
        "after jobs" => vec![CoreInput::Jobs { local: true }],
        "after an auth" => vec![CoreInput::Auth {
            call,
            provider: 1,
            source: true,
            fresh: true,
        }],
        "after a start" => vec![
            CoreInput::Start {
                call,
                options: options.clone(),
            },
            CoreInput::Network { online: true },
        ],
        "after a fence" => vec![CoreInput::Fence {
            call,
            floor: None,
            leader: "leader".to_owned(),
        }],
        "after a reset" => vec![CoreInput::Reset { call }],
        "after a flush" => vec![CoreInput::Flush { call }],
        "after a watch" => vec![CoreInput::Watch {
            watch: call,
            provider: 0,
            request: request(CallKind::Query, "notes:list", &empty()),
            hosted: false,
        }],
        "after a call" => vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "notes:create", &empty()),
        }],
        "after a stage" => vec![CoreInput::Stage { call, url: None }],
        "after an open" => vec![CoreInput::Open {
            call,
            sha256: "0".repeat(64),
        }],
        "after a turn of each" => (ASKED..)
            .zip(CASES)
            .filter(|(_, case)| *case != "after a turn of each")
            .flat_map(|(call, case)| first(case, call, options))
            .collect(),
        _ => Vec::new(),
    }
}

/// The message of `answer` when it is a refusal the store's setup owed.
fn unset(answer: &CoreAnswer) -> Option<&str> {
    let (CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) = answer else {
        return None;
    };
    let owed = match failure.code.as_deref() {
        Some("EMBEDDED_STORE_INCOMPATIBLE") => true,
        // A call before the install is refused as no handler is installed: not the store's.
        Some("EMBEDDED_INVARIANT") => failure.message.contains("laid out"),
        _ => false,
    };
    owed.then_some(failure.message.as_str())
}

fn skew(pack: &str, dir: &Path) -> Result<bool, String> {
    let definition = |answer: Option<binding::Failure>| {
        answer.is_some_and(|failure| failure.code.as_deref() == Some("EMBEDDED_DEFINITION"))
    };
    let other = |root: &str| -> Result<RemoteOptions, String> {
        let mut options = crate::scale::device::remote_options(root)?;
        options.module_graph_hash = "0".repeat(64);
        Ok(options)
    };
    let started =
        |driven: &mut Driven, options: RemoteOptions| -> Result<Option<CoreAnswer>, String> {
            let call = driven.next_call();
            driven.drive(vec![CoreInput::Start { call, options }])?;
            Ok(driven.settled(call))
        };
    let failed = |answer: Option<CoreAnswer>| match answer {
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => Some(failure),
        _ => None,
    };
    let (mut before, root) = Driven::fresh(pack, &dir.join("skew-before"))?;
    let wrong = other(&root)?;
    started(&mut before, wrong)?;
    let refused_install = definition(before.install(root, None, Vec::new())?);
    let (mut after, root) = Driven::fresh(pack, &dir.join("skew-after"))?;
    let (wrong, right) = (other(&root)?, crate::scale::device::remote_options(&root)?);
    let installed = after.install(root, None, Vec::new())?;
    let refused_start = installed.is_none() && definition(failed(started(&mut after, wrong)?));
    let taken = failed(started(&mut after, right)?).is_none();
    let mut pass = true;
    for (name, held) in [
        (
            "an install under another build's options is refused",
            refused_install,
        ),
        (
            "a start under another build's options is refused",
            refused_start,
        ),
        ("a start under the pack's own hashes is taken", taken),
    ] {
        let count = u64::from(held);
        println!(
            "{}",
            gate("skew", name, "answers", (1, 1), (count, count), "= 1", held)
        );
        pass &= held;
    }
    Ok(pass)
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut held = skew(pack, dir)?;
    for (call, case) in (ASKED..).zip(CASES) {
        let (mut driven, root) = Driven::fresh(pack, &dir.join(case.replace(' ', "-")))?;
        let options = crate::scale::device::remote_options(&root)?;
        let inputs = first(case, call, &options);
        let mut refusals = Vec::new();
        if !inputs.is_empty() {
            if let Err(error) = driven.drive(inputs).and_then(|()| driven.connect()) {
                refusals.push(error);
            }
        }
        for asked in ASKED..=call {
            if let Some(refused) = driven.settled(asked).as_ref().and_then(unset) {
                refusals.push(refused.to_owned());
            }
        }
        let refused = driven.install(root, None, Vec::new())?;
        let ran = refused.is_none()
            && driven
                .call(
                    CallKind::Mutation,
                    "notes:create",
                    &Value::Object(Object::new()),
                )?
                .is_some();
        let count = u64::from(ran);
        println!(
            "{}",
            gate(
                "fresh store",
                &format!("{case} installs and runs"),
                "installs",
                (1, 1),
                (count, count),
                "= 1",
                ran
            )
        );
        let owed = u64::try_from(refusals.len()).unwrap_or(u64::MAX);
        let fences = u64::from(matches!(case, "after a fence" | "after a turn of each"));
        println!(
            "{}",
            gate(
                "fresh store",
                &format!("{case} refuses only a fence before the setup"),
                "refusals",
                (1, 1),
                (owed, owed),
                &format!("= {fences}"),
                owed == fences
            )
        );
        held &= ran && owed == fences;
        if let Some(failure) = refused {
            eprintln!("{case}: install refused: {}", failure.message);
        }
        if owed != fences {
            for refusal in refusals {
                eprintln!("{case}: refused before the install: {refusal}");
            }
        }
    }
    Ok(held)
}
