//! `signed <pack> <socket> [dir]`: the notes demo's first minutes after a fresh sign-in, in
//! process, over the real kernel and driver and the bench application's deployment (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`): a core that never held a session signs in (its
//! provider's `Auth`, answered with the user's token), creates a vault (`vaults:create`, as the
//! demo creates a space), holds it on a hosted watch (`vaults:vault`, as the space's screen holds
//! the space) and plants `NODES` nodes in its own tree (`vaults:plant`, as each new page writes the
//! space's `pages`). Two cases:
//!
//! - `at once`: every plant called before the deployment answered anything of the create;
//! - `answered`: the create's push answered and the watch's page handed first, the plants after.
//!
//! Judged: the driver never ends, no status names a failure, the queue empties, the deployment's
//! vault holds every node in order (principles.NoLoss), and the device's watch, online the
//! deployment's copy (principles.Deterministic), shows them all.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "signed";
const USER: &str = "robel";
const NODES: usize = 3;
const AUDIENCE: u32 = 1;
/// The rounds of socket answers and token reads the world takes before it calls the core stalled.
const ROUNDS: usize = 64;

#[derive(Clone, Copy)]
enum Case {
    AtOnce,
    Answered,
}

impl Case {
    const ALL: [Self; 2] = [Self::AtOnce, Self::Answered];

    const fn name(self) -> &'static str {
        match self {
            Self::AtOnce => "at once",
            Self::Answered => "answered",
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
struct Signed {
    ended: Vec<String>,
    failures: Vec<String>,
    queued: Option<bool>,
    /// The nodes the device's watch shows once the world quieted.
    shown: usize,
    /// The nodes the deployment's vault holds, in order.
    landed: Vec<u64>,
}

impl Signed {
    fn pass(&self) -> bool {
        let planted: Vec<u64> = (1..=NODES as u64).collect();
        self.ended.is_empty()
            && self.failures.is_empty()
            && self.queued == Some(false)
            && self.shown == NODES
            && self.landed == planted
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

    /// The deployment and the provider answer the core until it asks neither for anything.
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

/// The nodes of the vault the device's watch shows.
fn nodes(driven: &Driven) -> Result<usize, String> {
    let Some(bytes) = driven.shown(AUDIENCE) else {
        return Ok(0);
    };
    match Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned())? {
        Value::Object(vault) => Ok(match vault.get("pages") {
            Some(Value::Array(pages)) => pages.len(),
            _ => 0,
        }),
        Value::Null => Ok(0),
        other => Err(format!("vaults:vault answered {other:?}")),
    }
}

fn signed(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Signed, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(case.name().replace(' ', "-")),
        true,
        &|_| Ok(()),
    )?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Signed, String> {
        let mut signed = Signed::default();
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
        signed.settle(&mut driven, &mut socket)?;
        let vault = driven
            .call(
                CallKind::Mutation,
                "vaults:create",
                &object(&[("run", Value::String(RUN.to_owned()))]),
            )?
            .ok_or("vaults:create did not settle")?;
        driven.drive(vec![CoreInput::Watch {
            watch: AUDIENCE,
            provider,
            request: request(
                CallKind::Query,
                "vaults:vault",
                &object(&[("vault", vault.clone())]),
            ),
            hosted: true,
        }])?;
        if matches!(case, Case::Answered) {
            signed.settle(&mut driven, &mut socket)?;
        }
        for n in 1..=NODES {
            driven.call(
                CallKind::Mutation,
                "vaults:plant",
                &object(&[
                    ("vault", vault.clone()),
                    (
                        "n",
                        Value::Float64(f64::from(u32::try_from(n).unwrap_or(0))),
                    ),
                ]),
            )?;
        }
        signed.settle(&mut driven, &mut socket)?;
        signed.shown = nodes(&driven)?;
        signed.landed = socket
            .rows("vaults")?
            .iter()
            .find(|row| row["run"] == RUN)
            .and_then(|row| row["pages"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|node| node["n"].as_u64())
            .collect();
        Ok(signed)
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale signed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/signed"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for case in Case::ALL {
        let line = match signed(pack, program, &dir, case) {
            Ok(signed) => {
                pass &= signed.pass();
                serde_json::json!({
                    "case": case.name(),
                    "ended": signed.ended,
                    "failures": signed.failures.iter().take(3).collect::<Vec<_>>(),
                    "queued": signed.queued,
                    "shown": signed.shown,
                    "landed": signed.landed,
                    "pass": signed.pass(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "case": case.name(), "error": error })
            }
        };
        println!("signed {line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a fresh sign-in's vault and the nodes planted in it reach the deployment and show",
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
