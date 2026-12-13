//! `born <pack> <socket> [dir]`: a row this device inserted is held on it from the moment of that
//! insertion, online and offline alike (docs/spec/sync/pages.yaml, Release;
//! docs/spec/fields/sealed.yaml, Unkeyed). Over the real kernel and driver and the bench
//! application's deployment (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`), a signed-in
//! device creates a vault (`vaults:create`, inserting `vaults` and `vaultMembers`) online with no
//! watch listing either row, then runs the local-only sealed mutation `vaults:write` with
//! `checked: true`, which reads both rows and throws `NOT_FOUND` if either left the device (as
//! `spaces:seal` reads the rows `spaces:create` inserted). Two cases:
//!
//! - `at once`: `vaults:write` is called right after `vaults:create`, while the create's push and
//!   keyring root settle;
//! - `settled`: `vaults:create` settles and a deployment transition advances past its commit (so
//!   `settled_release` runs) before `vaults:write` is called.
//!
//! Judged: neither case throws `NOT_FOUND` or ends the driver, the queue empties, and the
//! deployment holds the sealed row for each case.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const USER: &str = "robel";
const ROUNDS: usize = 64;

#[derive(Clone, Copy)]
enum Case {
    AtOnce,
    Settled,
}

impl Case {
    const ALL: [Self; 2] = [Self::AtOnce, Self::Settled];

    const fn name(self) -> &'static str {
        match self {
            Self::AtOnce => "at once",
            Self::Settled => "settled",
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

#[derive(Default)]
struct Born {
    ended: Vec<String>,
    failures: Vec<String>,
    queued: Option<bool>,
    seal: Option<String>,
    landed: usize,
}

impl Born {
    fn pass(&self) -> bool {
        self.ended.is_empty()
            && self.failures.is_empty()
            && self.queued == Some(false)
            && self.seal.is_none()
            && self.landed == 1
    }

    fn heard(&mut self, driven: &mut Driven, tokens: &mut Vec<CoreInput<'static>>) {
        for effect in driven.heard.replace(Vec::new()).into_iter().flatten() {
            match effect {
                CoreEffect::Ended { failure } => self.ended.push(failure.message),
                CoreEffect::Status { status } => {
                    self.queued = Some(status.queued);
                    self.failures
                        .extend(status.failure.map(|failure| failure.message));
                }
                CoreEffect::Auth { op, .. } => tokens.push(CoreInput::Token {
                    op,
                    token: Some(super::paired::token(USER)),
                    failure: None,
                }),
                _ => {}
            }
        }
    }

    fn settle(&mut self, driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
        for _ in 0..ROUNDS {
            socket.answer(driven)?;
            let mut tokens = Vec::new();
            self.heard(driven, &mut tokens);
            if tokens.is_empty() {
                return Ok(());
            }
            driven.drive(tokens)?;
        }
        Err(format!("the world never quieted in {ROUNDS} rounds"))
    }
}

fn born(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Born, String> {
    let run = format!("born-{}", case.name().replace(' ', "-"));
    let mut driven = Driven::opened(pack, &dir.join(&run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Born, String> {
        let mut out = Born::default();
        driven.heard = Some(Vec::new());
        socket.answer(&mut driven)?;
        let arrive = driven.next_call();
        driven.drive(vec![CoreInput::Arrive {
            call: arrive,
            hosted: true,
        }])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
            return Err("arrive numbered no provider".to_owned());
        };
        let auth = driven.next_call();
        driven.drive(vec![CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        }])?;
        out.settle(&mut driven, &mut socket)?;
        let vault = driven
            .call(
                CallKind::Mutation,
                "vaults:create",
                &object(&[("run", Value::String(run.clone()))]),
            )?
            .ok_or("vaults:create did not settle")?;
        if matches!(case, Case::Settled) {
            out.settle(&mut driven, &mut socket)?;
        }
        let seal_call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call: seal_call,
            request: request(
                CallKind::Mutation,
                "vaults:write",
                &object(&[
                    ("vault", vault),
                    ("n", Value::Float64(1.0)),
                    (
                        "pay",
                        object(&[
                            ("owner", Value::String(USER.to_owned())),
                            ("salary", Value::Float64(42.0)),
                        ]),
                    ),
                    ("checked", Value::Boolean(true)),
                ]),
            ),
        }])?;
        out.settle(&mut driven, &mut socket)?;
        out.seal = match driven.settled(seal_call) {
            Some(CoreAnswer::Returned { .. }) => None,
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Some(failure.message)
            }
            Some(other) => Some(format!("unexpected answer {other:?}")),
            None => Some("vaults:write did not settle".to_owned()),
        };
        let vault_id = socket
            .rows("vaults")?
            .into_iter()
            .find(|row| row["run"].as_str() == Some(run.as_str()))
            .and_then(|row| row["_id"].as_str().map(str::to_owned));
        out.landed = match vault_id {
            Some(id) => socket
                .rows("secrets")?
                .into_iter()
                .filter(|row| row["vault"].as_str() == Some(id.as_str()))
                .count(),
            None => 0,
        };
        Ok(out)
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale born <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/born"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for case in Case::ALL {
        let line = match born(pack, program, &dir, case) {
            Ok(out) => {
                pass &= out.pass();
                serde_json::json!({
                    "case": case.name(),
                    "ended": out.ended,
                    "failures": out.failures.iter().take(3).collect::<Vec<_>>(),
                    "queued": out.queued,
                    "seal": out.seal,
                    "landed": out.landed,
                    "pass": out.pass(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "case": case.name(), "error": error })
            }
        };
        println!("born {line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a row inserted online stays held for a local-only sealed call without a watch listing it",
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
