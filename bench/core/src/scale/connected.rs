//! `connected <pack> [dir]`: a session `unopened` is connected though its first attempt failed
//! (docs/spec/queries/watches.yaml, Connected; docs/spec/sync/status.yaml, States). The host starts
//! replication with its network up, the client's first `failed` opens failed as a client that
//! could not start fails (`kernel::UNOPENED`), and its next attempt waits on the reconnect clock.
//! Judged: one failed open reads `unopened` and its watches read the deployment's copy; a second
//! in a row reads `error` and they do not, as one ladder decides the status and the reachability.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CoreEffect, CoreInput, ReplicationPhase};

use super::device::{Driven, remote_options};

/// What a start whose first `failed` opens failed came to.
struct Started {
    unopened: bool,
    errored: bool,
    connected: bool,
}

fn started(pack: &str, dir: &Path, failed: u32) -> Result<Started, String> {
    let (mut driven, root) =
        Driven::prepared(pack, None, &dir.join("connected"), false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.drive(vec![CoreInput::Jobs { local: true }])?;
    let options = remote_options(&root)?;
    let call = driven.next_call();
    driven.heard = Some(Vec::new());
    kernel::UNOPENED.store(failed, Ordering::Relaxed);
    driven.drive(vec![
        CoreInput::Network { online: true },
        CoreInput::Start { call, options },
    ])?;
    for _ in 1..failed {
        // The next attempt waits on the reconnect clock: past its longest backoff.
        driven.step += 60_000;
        driven.drive(Vec::new())?;
    }
    let left = kernel::UNOPENED.swap(0, Ordering::Relaxed);
    if left != 0 {
        return Err(format!("{left} of {failed} opens were not attempted"));
    }
    let phase = (driven.heard.iter().flatten())
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => Some(status.phase),
            _ => None,
        })
        .next_back();
    Ok(Started {
        unopened: phase == Some(ReplicationPhase::Unopened),
        errored: phase == Some(ReplicationPhase::Error),
        connected: driven.core.connected(),
    })
}

fn connected(pack: &str, dir: &Path) -> Result<bool, String> {
    let clean = started(pack, dir, 0)?;
    let once = started(pack, dir, 1)?;
    let twice = started(pack, dir, 2)?;
    for (name, one) in [("none", &clean), ("one", &once), ("two", &twice)] {
        println!(
            "connected: {name} failed open(s): unopened {}, error {}, connected {}",
            one.unopened, one.errored, one.connected
        );
    }
    if !clean.unopened || !clean.connected || !twice.errored || twice.connected {
        return Err(
            "the controls did not read unopened and connected, then error and not".to_owned(),
        );
    }
    let wrong = u64::from(!once.unopened || !once.connected);
    println!(
        "{}",
        super::gate(
            "connected: a session unopened after its first failed open".to_owned(),
            "not unopened and connected",
            "devices",
            (1, 1),
            (wrong, wrong),
            "= 0",
            wrong == 0
        )
    );
    Ok(wrong == 0)
}

/// `connected <pack> [dir]`.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale connected <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("connected-scale"),
        std::path::PathBuf::from,
    );
    let measured = connected(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("connected: {error}");
            ExitCode::FAILURE
        }
    }
}
