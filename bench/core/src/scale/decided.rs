//! `decided <pack> [dir]` (docs/spec/runtime/kernel.yaml, Decided): `n` replicated mutations, each
//! throwing as it finds no row of its run, called offline on a store whose pack seals before any
//! identity answer, so `keys.state` loads (docs/spec/sync/keys.yaml, Added) and no deployment is
//! reachable to answer them. Each settles as the device's own refusal, and once it has, the core
//! owes no turn: no turn after its settlement runs a store job.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

/// The turns each call is driven for: a call that settles idles the core within a few; only a core
/// that never idles reaches it, and each turn it ran counts.
const TURNS: u32 = 64;

#[derive(Default)]
struct Counted {
    unsettled: u64,
    /// Store jobs run on turns after the call's settlement.
    after: u64,
    /// Store jobs run from each call to the core's idle, at most [`TURNS`] turns.
    jobs: u64,
}

fn counted(pack: &str, dir: &Path, n: u32) -> Result<Counted, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("decided-{n}")))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    driven.heard = Some(Vec::new());
    let mut counted = Counted::default();
    for at in 0..n {
        let call = driven.next_call();
        let mut args = Object::new();
        args.insert("run", Value::String(format!("absent {at}")));
        let mut inputs = vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "spreads:place", &Value::Object(args)),
        }];
        let mut settled = false;
        for _ in 0..TURNS {
            let busy = driven.once(std::mem::take(&mut inputs))?;
            let jobs: u64 = driven
                .heard
                .iter_mut()
                .flat_map(std::mem::take)
                .map(|effect| match effect {
                    CoreEffect::Tick { tick } => u64::from(tick.store_jobs),
                    _ => 0,
                })
                .sum();
            counted.jobs += jobs;
            if settled {
                counted.after += jobs;
            }
            settled |= driven.settled(call).is_some();
            if !busy {
                break;
            }
        }
        counted.unsettled += u64::from(!settled);
    }
    Ok(counted)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale decided <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    let n = 2;
    let (small, large) = match (counted(pack, &dir, n), counted(pack, &dir, 10 * n)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("decided: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "decided: {n} and {} offline refusals ran {} and {} store jobs to the core's idle",
        10 * n,
        small.jobs,
        large.jobs
    );
    let item = "Decided";
    let mut pass = super::none(
        item,
        "offline refused mutations, keys.state loading",
        "calls left unsettled",
        u64::from(n),
        small.unsettled,
        large.unsettled,
    );
    pass &= super::none(
        item,
        "offline refused mutations, keys.state loading",
        "store jobs on turns after a call settled",
        u64::from(n),
        small.after,
        large.after,
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
