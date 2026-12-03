//! `foreign <pack> <socket> [dir]`: a store meets another epoch of the deployment's state
//! (docs/spec/sync/reset.md, Epoch), over two deployments of the bench application, each behind a
//! sync socket of its own (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`): the device
//! writes a note on `A`, whose push stamps A's first epoch, makes another offline, and its next
//! connection reaches `B`, whose state another client's write stamped with an epoch of its own. The
//! core keeps its outbox, empties the store and opens it afresh, its unsent write replayed on B.
//! Judged from every status the core reported from the reconnect on: none reads `closed`, since the
//! reopen stops nothing the host started (docs/spec/sync/status.yaml, States), and the last reads
//! `online` with nothing queued, the offline write settled on B, and some status reads `offline`
//! after one read `online`, which only the reopen does. A store the host stopped replication on,
//! its instance then ended, reads `closed` across the reopen and nothing else.

use std::path::Path;
use std::process::ExitCode;

use binding::{CoreEffect, CoreInput, ReplicationPhase};

use super::device::Driven;
use super::heavy::Socket;

struct Foreign {
    /// Each phase the core reported from the reconnect on, in order.
    phases: Vec<&'static str>,
    /// Whether the last status read `online` with nothing queued.
    idle: bool,
    /// The `embedded:push` calls B received.
    pushed: u64,
}

impl Foreign {
    fn pass(&self) -> bool {
        self.idle
            && self.pushed > 0
            && !self.phases.contains(&"closed")
            && self
                .phases
                .iter()
                .skip_while(|phase| **phase != "online")
                .any(|phase| *phase == "offline")
    }
}

const fn phase(phase: ReplicationPhase) -> &'static str {
    match phase {
        ReplicationPhase::Starting => "starting",
        ReplicationPhase::Online => "online",
        ReplicationPhase::Offline => "offline",
        ReplicationPhase::Error => "error",
        ReplicationPhase::Closed => "closed",
    }
}

fn foreign(pack: &str, program: &str, dir: &Path) -> Result<Foreign, String> {
    let mut driven = Driven::opened(pack, &dir.join("foreign"), true, &|_| Ok(()))?;
    let mut a = Socket::open(program)?;
    let mut b = Socket::open(program)?;
    let ran = (|| -> Result<Foreign, String> {
        a.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        a.answer(&mut driven)?;
        driven.note()?;
        a.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        driven.note()?;
        b.write(
            "reads:insert",
            &serde_json::json!({ "run": "r:foreign", "n": 0, "body": "b's own" }),
        )?;
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        b.answer(&mut driven)?;
        // The reopened store's driver starts on the reconnect backoff (sync/replication.yaml,
        // Terminal): its wake, past the longest backoff, connects it to B again.
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        b.answer(&mut driven)?;
        let statuses: Vec<_> = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => Some(status),
                _ => None,
            })
            .collect();
        Ok(Foreign {
            phases: statuses.iter().map(|status| phase(status.phase)).collect(),
            idle: statuses.last().is_some_and(|status| {
                matches!(status.phase, ReplicationPhase::Online) && !status.queued
            }),
            pushed: b.sent.get("Mutation").copied().unwrap_or(0),
        })
    })();
    a.close();
    b.close();
    ran
}

/// The phases the core reported once the host stopped replication and the instance ended under it.
fn stopped(pack: &str, dir: &Path) -> Result<Vec<&'static str>, String> {
    let mut driven = Driven::opened(pack, &dir.join("stopped"), true, &|_| Ok(()))?;
    let call = driven.next_call();
    driven.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Stop { call }])?;
    driven.core.crash();
    driven.drive(Vec::new())?;
    driven.step += 60_000;
    driven.drive(Vec::new())?;
    Ok(driven
        .heard
        .take()
        .into_iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => Some(phase(status.phase)),
            _ => None,
        })
        .collect())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale foreign <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/foreign"),
        std::path::PathBuf::from,
    );
    let foreign = foreign(pack, program, &dir);
    let stopped = stopped(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match (&foreign, &stopped) {
        (Ok(foreign), Ok(stopped)) => {
            let closed =
                stopped.last() == Some(&"closed") && stopped.iter().all(|phase| *phase == "closed");
            (
                foreign.pass() && closed,
                serde_json::json!({
                    "gate": "a store meeting another epoch reopens without reporting replication closed, and settles its unsent write on the new state",
                    "phases": foreign.phases,
                    "idle": foreign.idle,
                    "pushed": foreign.pushed,
                    "stopped": stopped,
                    "pass": foreign.pass() && closed,
                }),
            )
        }
        (Err(error), _) | (_, Err(error)) => (
            false,
            serde_json::json!({ "gate": "foreign", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
