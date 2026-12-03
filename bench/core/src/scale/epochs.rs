//! `epochs <pack> <socket> [dir]`: the live `epochs` check's `failed` stage
//! (`packages/embedded/bench/epochs.ts`) in process, over the bench application's deployment behind
//! one sync socket (`heavy.rs`). A device writes a note the deployment then holds, so the state is
//! not empty (docs/spec/sync/reset.md, Current), and goes offline; an operator's import of
//! `contracts` begins a reset, which another client's `reset` revives and its slices end, so the
//! state is of another epoch (Epoch). The store's directory is made read-only, so the reopen
//! cannot empty it, and the device comes online, once writing nothing and once writing a note
//! before the deployment answers anything. The identity read stays subscribed (Identity), so its
//! answer on the reconnect names the moved epoch whether or not a push of the device's is refused
//! first: the core reports its end (`ended`) and every call after answers
//! `EMBEDDED_STORE_ENDED` (Carried). The push a writing run sends before that answer names the
//! epoch the store replicated, so the deployment refuses each batch `EMBEDDED_PROTOCOL_MISMATCH`
//! and its committed mutations write no byte from the reconnect on (Pushed).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The calls made after the reopen failed, each of which must answer `EMBEDDED_STORE_ENDED`.
const AFTER: usize = 2;

struct Epochs {
    written: bool,
    /// The core reported replication's end once the reconnect was answered.
    ended: bool,
    /// The pushes the device sent on the reconnect, and those the deployment refused.
    batches: u64,
    refused: u64,
    /// The bytes the deployment's committed mutations wrote from the reconnect on, which a push it
    /// refused wrote none of (docs/spec/sync/reset.md, Pushed).
    wrote: u64,
    /// The identity reads the reconnect asked for, as query-set adds.
    identities: u64,
    /// What each call made after the end answered: its failure's code, or `answered`.
    after: Vec<String>,
}

impl Epochs {
    fn pass(&self) -> bool {
        self.ended
            && (!self.written
                || (self.batches > 0 && self.refused == self.batches && self.wrote == 0))
            && self.after.len() == AFTER
            && self.after.iter().all(|code| code == "EMBEDDED_STORE_ENDED")
    }

    fn line(&self) -> serde_json::Value {
        serde_json::json!({
            "written": self.written,
            "ended": self.ended,
            "batches": self.batches,
            "refused": self.refused,
            "wrote": self.wrote,
            "identities": self.identities,
            "after": self.after,
            "pass": self.pass(),
        })
    }
}

fn answered(driven: &mut Driven) -> Result<String, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "notes:create",
            &Value::Object(Object::new()),
        ),
    }])?;
    Ok(match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "answered".to_owned(),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure
            .code
            .unwrap_or_else(|| format!("uncoded: {}", failure.message)),
        Some(_) => "unanswered".to_owned(),
        None => "unsettled".to_owned(),
    })
}

fn mode(path: &Path, mode: u32) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| format!("chmod {}: {error}", path.display()))
}

fn epochs(pack: &str, program: &str, dir: &Path, written: bool) -> Result<Epochs, String> {
    let contract = storage::CURRENT_WIRE_CONTRACT_ID;
    let reset = serde_json::json!({ "request": { "kind": "reset", "contract": contract } });
    let path = dir.join(format!("epochs-{written}"));
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Epochs, String> {
        let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.note()?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        socket.stamp(contract, true)?;
        socket.write("embedded:push", &reset)?;
        mode(&path, 0o555)?;
        socket.sent.clear();
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        let before = socket.written()?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        if written {
            driven.note()?;
        }
        socket.answer(&mut driven)?;
        let wrote = socket.written()?.saturating_sub(before);
        let ended = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .any(|effect| matches!(effect, CoreEffect::Ended { .. }));
        let sent = |key: &str| socket.sent.get(key).copied().unwrap_or(0);
        let (batches, identities) = (sent("push batch"), sent("pull identity"));
        let mut after = Vec::new();
        for _ in 0..AFTER {
            after.push(answered(&mut driven)?);
        }
        Ok(Epochs {
            written,
            ended,
            batches,
            refused: socket
                .heard
                .take()
                .into_iter()
                .flatten()
                .filter(|text| {
                    text.starts_with(r#"{"type":"MutationResponse""#)
                        && text.contains("EMBEDDED_PROTOCOL_MISMATCH")
                })
                .count() as u64,
            wrote,
            identities,
            after,
        })
    })();
    mode(&path, 0o755).ok();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale epochs <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/epochs"),
        std::path::PathBuf::from,
    );
    let ran = [false, true].map(|written| epochs(pack, program, &dir, written));
    std::fs::remove_dir_all(&dir).ok();
    let mut pass = true;
    let mut lines = Vec::new();
    for ran in &ran {
        match ran {
            Ok(epochs) => {
                pass &= epochs.pass();
                lines.push(epochs.line());
            }
            Err(error) => {
                pass = false;
                lines.push(serde_json::json!({ "error": error, "pass": false }));
            }
        }
    }
    let line = serde_json::json!({
        "gate": "a device that cannot empty its store for another epoch learns it from its identity read on the reconnect, written or not, the deployment refuses each batch it pushed first EMBEDDED_PROTOCOL_MISMATCH writing nothing, and every call after answers EMBEDDED_STORE_ENDED",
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
