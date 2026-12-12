//! `decided <pack> [dir]` (docs/spec/runtime/kernel.yaml, Decided; docs/spec/mutations/online.yaml,
//! Offline): `n` replicated mutations, each throwing as it finds no row of its run, called offline
//! on a store whose pack seals before any identity answer, so `keys.state` loads
//! (docs/spec/sync/keys.yaml, Added) and its deployment is out of reach. Each waits unanswered for
//! the deployment and the core idles behind it; once replication stops, no deployment can answer,
//! each runs on the device again and settles as the device's own refusal, and the core owes no
//! turn: no turn after their settlement runs a store job.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

/// The turns each call, and the stop, is driven for: a core that idles does within a few; only one
/// that never idles reaches it, and each turn it ran counts.
const TURNS: u32 = 64;

#[derive(Default)]
struct Counted {
    /// Calls the device answered while its deployment was out of reach.
    answered: u64,
    /// Calls whose wait kept the core from its idle.
    spun: u64,
    /// Calls unsettled once replication stopped.
    unsettled: u64,
    /// Store jobs run on turns after every call settled.
    after: u64,
    /// Store jobs run from each call to the core's idle, at most [`TURNS`] turns.
    jobs: u64,
}

/// The store jobs of the turns heard since the last count.
fn jobs(driven: &mut Driven) -> u64 {
    driven
        .heard
        .iter_mut()
        .flat_map(std::mem::take)
        .map(|effect| match effect {
            CoreEffect::Tick { tick } => u64::from(tick.store_jobs),
            _ => 0,
        })
        .sum()
}

fn counted(pack: &str, dir: &Path, n: u32) -> Result<Counted, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("decided-{n}")))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    driven.heard = Some(Vec::new());
    let mut counted = Counted::default();
    let mut waiting = Vec::new();
    for at in 0..n {
        let call = driven.next_call();
        let mut args = Object::new();
        args.insert("run", Value::String(format!("absent {at}")));
        let mut inputs = vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "spreads:place", &Value::Object(args)),
        }];
        let mut busy = true;
        for _ in 0..TURNS {
            busy = driven.once(std::mem::take(&mut inputs))?;
            counted.jobs += jobs(&mut driven);
            if !busy {
                break;
            }
        }
        counted.spun += u64::from(busy);
        if driven.settled(call).is_some() {
            counted.answered += 1;
        } else {
            waiting.push(call);
        }
    }
    let stop = driven.next_call();
    let mut inputs = vec![CoreInput::Stop { call: stop }];
    for _ in 0..TURNS {
        let busy = driven.once(std::mem::take(&mut inputs))?;
        let ran = jobs(&mut driven);
        if waiting.is_empty() {
            counted.after += ran;
        }
        waiting.retain(|call| driven.settled(*call).is_none());
        if !busy {
            break;
        }
    }
    counted.unsettled = u64::try_from(waiting.len()).unwrap_or(u64::MAX);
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
        "decided: {n} and {} offline throwing mutations ran {} and {} store jobs to the core's idle",
        10 * n,
        small.jobs,
        large.jobs
    );
    let mut pass = true;
    for (unit, small, large) in [
        (
            "calls the device answered with its deployment out of reach",
            small.answered,
            large.answered,
        ),
        (
            "calls whose wait kept the core from its idle",
            small.spun,
            large.spun,
        ),
        (
            "calls left unsettled once replication stopped",
            small.unsettled,
            large.unsettled,
        ),
        (
            "store jobs on turns after the calls settled",
            small.after,
            large.after,
        ),
    ] {
        pass &= super::none(
            "Decided",
            "offline throwing mutations, keys.state loading",
            unit,
            u64::from(n),
            small,
            large,
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
