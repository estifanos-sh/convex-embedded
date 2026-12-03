//! `standing <pack> <socket> [dir]`: the live `reset` check's standing device
//! (`packages/embedded/bench/reset.ts`) in process, over the bench application's deployment behind
//! one sync socket (`heavy.rs`). The state the check's held stage leaves comes first: an operator's
//! import of `contracts` begins a reset, which another client's `reset` revives and its slices end.
//! A device then opens and idles, a second import begins a reset under it, and it writes. Its push
//! is refused while the reset runs (docs/spec/sync/reset.md, Refused); the refusal reaches the
//! core either before the slices run or, as Convex sends a failed mutation's answer apart from the
//! transitions, after the one ending the reset (Late). Either way the write must settle and the
//! store, open across a reset, must meet another epoch (Epoch): the last status reads `online`
//! with nothing queued, a status reads `offline` after one read `online` (the reopen), and the
//! device read its identity once, on opening, the reset begun under it reaching it as that read's
//! next answer (Identity), and sent one reset.

use std::path::Path;
use std::process::ExitCode;

use binding::{CoreEffect, CoreInput, ReplicationPhase};

use super::device::Driven;
use super::heavy::Socket;

/// The wakes past the longest reconnect backoff the device is given to settle its write.
const WAKES: usize = 3;

struct Standing {
    late: bool,
    /// The last status read `online` with nothing queued.
    idle: bool,
    /// A status read `offline` after one read `online`: the store met another epoch and reopened.
    reopened: bool,
    /// The identity reads and resets the device sent before any wake: what the live check counts.
    identities: u64,
    resets: u64,
    batches: u64,
}

impl Standing {
    const fn pass(&self) -> bool {
        self.idle && self.reopened && self.identities == 1 && self.resets == 1
    }

    fn line(&self) -> serde_json::Value {
        serde_json::json!({
            "late": self.late,
            "idle": self.idle,
            "reopened": self.reopened,
            "identities": self.identities,
            "resets": self.resets,
            "batches": self.batches,
            "pass": self.pass(),
        })
    }
}

fn standing(pack: &str, program: &str, dir: &Path, late: bool) -> Result<Standing, String> {
    let contract = storage::CURRENT_WIRE_CONTRACT_ID;
    let reset = serde_json::json!({ "request": { "kind": "reset", "contract": contract } });
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Standing, String> {
        socket.write("embedded:push", &reset)?;
        socket.stamp(contract, true)?;
        socket.write("embedded:push", &reset)?;
        let mut driven =
            Driven::opened(pack, &dir.join(format!("standing-{late}")), true, &|_| {
                Ok(())
            })?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.sent.clear();
        driven.heard = Some(Vec::new());
        socket.hold()?;
        let stamped = socket.stamp(contract, true)?;
        driven.drive(stamped)?;
        driven.note()?;
        let kept = if late {
            socket.answering_late(&mut driven, &|kind| kind == "batch")?
        } else {
            socket.answer(&mut driven)?;
            Vec::new()
        };
        socket.release(&mut driven)?;
        driven.drive(kept)?;
        socket.answer(&mut driven)?;
        let sent = |socket: &Socket, key: &str| socket.sent.get(key).copied().unwrap_or(0);
        let identities = 1 + sent(&socket, "pull identity");
        let resets = sent(&socket, "push reset");
        let reopened = statuses(&mut driven)
            .iter()
            .skip_while(|status| !matches!(status.phase, ReplicationPhase::Online))
            .any(|status| matches!(status.phase, ReplicationPhase::Offline));
        // A reopened store's driver starts on the reconnect backoff (sync/replication.yaml,
        // Terminal), and a silent socket closes after Convex's inactivity close: each wake, past
        // the longest backoff, connects the core again. A stalled push stays queued across them.
        let mut idle = false;
        for _ in 0..WAKES {
            driven.step += 60_000;
            driven.drive(Vec::new())?;
            socket.answer(&mut driven)?;
            idle = statuses(&mut driven).last().is_some_and(|status| {
                matches!(status.phase, ReplicationPhase::Online) && !status.queued
            });
            if idle {
                break;
            }
        }
        Ok(Standing {
            late,
            idle,
            reopened,
            identities,
            resets,
            batches: sent(&socket, "push batch"),
        })
    })();
    socket.close();
    ran
}

/// The statuses the core reported since the last read, in order.
fn statuses(driven: &mut Driven) -> Vec<binding::Status> {
    driven
        .heard
        .replace(Vec::new())
        .into_iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => Some(status),
            _ => None,
        })
        .collect()
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale standing <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/standing"),
        std::path::PathBuf::from,
    );
    let ran = [false, true].map(|late| standing(pack, program, &dir, late));
    std::fs::remove_dir_all(&dir).ok();
    let mut pass = true;
    let mut lines = Vec::new();
    for ran in &ran {
        match ran {
            Ok(standing) => {
                pass &= standing.pass();
                lines.push(standing.line());
            }
            Err(error) => {
                pass = false;
                lines.push(serde_json::json!({ "error": error, "pass": false }));
            }
        }
    }
    let line = serde_json::json!({
        "gate": "a device standing open across a reset begun under it settles the write it made during the reset, whenever the refusal arrives, and meets another epoch",
        "runs": lines,
        "pass": pass,
    });
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
