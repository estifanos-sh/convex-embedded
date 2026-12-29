//! `switching <linear pack> <deployment socket> <dir>`: the `switching` gate
//! (docs/spec/sync/auth/switch.yaml, Paused). A device of the bench application asks actions and
//! mutations while its provider reads a token, and the `Authenticate`s and asked requests its
//! core sends are read in order. A token read is answered newest first, so the driver's, asked
//! after the kernel's admission of the same source, hears its provider before the kernel does.
//! One `gate` line.

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Sourced, Stand};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const ACTION: &str = "actions:echo";
const MUTATION: &str = "raw:owns";

const TOLD: &str = "Authenticate User";
const TOLD_NOBODY: &str = "Authenticate None";
const ECHO: &str = "Action actions:echo";
const OWNS: &str = "Mutation raw:owns";

/// What a provider answers a token read with.
#[derive(Clone, Copy)]
enum Read {
    User,
    Nobody,
    Failed,
}

struct Device {
    driven: Driven,
    socket: Socket,
    provider: u32,
}

impl Device {
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let mut socket = Socket::serving(program, "bench", 1)?;
        socket.heard = Some(Vec::new());
        let mut driven = Driven::apart(pack, dir)?;
        driven.heard = Some(Vec::new());
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Observe {
            peers: false,
            keys: true,
            spans: false,
        }])?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Arrive { call, hosted: true }])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(call) else {
            return Err("no provider arrived".to_owned());
        };
        Ok(Self {
            driven,
            socket,
            provider,
        })
    }

    fn auth(&mut self, source: Sourced) -> Result<(), String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Auth {
            call,
            provider: self.provider,
            source,
            fresh: true,
        }])
    }

    /// Signs in and quiets, then asks for a new identity, its token not yet read.
    fn switch(&mut self) -> Result<(), String> {
        self.auth(Sourced::Opening)?;
        self.read(Read::User)?;
        self.sent();
        self.auth(Sourced::Again)
    }

    fn ask(&mut self, kind: CallKind, name: &str, stand: Stand) -> Result<(), String> {
        let text = Value::String("x".to_owned());
        let args = Value::Object(if name == MUTATION {
            Object::from([("run", text), ("n", Value::Float64(1.0))])
        } else {
            Object::from([("text", text)])
        });
        let call = self.driven.next_call();
        let request = binding::CallRequest {
            stand,
            ..request(kind, name, &args)
        };
        self.driven.drive(vec![CoreInput::Call { call, request }])
    }

    fn action(&mut self) -> Result<(), String> {
        self.ask(CallKind::Action, ACTION, Stand::Any)
    }

    fn mutation(&mut self) -> Result<(), String> {
        self.ask(CallKind::Mutation, MUTATION, Stand::Any)
    }

    /// Answers the deployment's socket and every token read until neither is asked more.
    fn read(&mut self, read: Read) -> Result<(), String> {
        let mut asked = Vec::new();
        loop {
            self.socket.answer(&mut self.driven)?;
            let heard = std::mem::take(self.driven.heard.get_or_insert_default());
            asked.extend(heard.into_iter().filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(op),
                _ => None,
            }));
            let Some(op) = asked.pop() else {
                return Ok(());
            };
            self.driven.drive(vec![CoreInput::Token {
                op,
                token: matches!(read, Read::User).then(|| super::paired::token("ada")),
                failure: matches!(read, Read::Failed).then(|| binding::HostFailure {
                    kind: binding::HostFailureKind::Provider,
                    message: "the provider failed".to_owned(),
                }),
            }])?;
        }
    }

    /// Moves the device's clock to the wake its core asked for, and runs it.
    fn wake(&mut self) -> Result<(), String> {
        let at = self.driven.wake.ok_or("the core asks no wake")?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a wake is a whole millisecond past one this clock handed the core"
        )]
        let step = at.ceil() as u32;
        self.driven.step = self.driven.step.max(step);
        self.driven.drive(Vec::new())
    }

    /// The `Authenticate`s and asked requests the core sent since the last call of this.
    fn sent(&mut self) -> Vec<String> {
        std::mem::take(self.socket.heard.get_or_insert_default())
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .filter_map(|frame| match frame["type"].as_str()? {
                kind @ "Authenticate" => Some(format!("{kind} {}", frame["tokenType"].as_str()?)),
                kind @ ("Action" | "Mutation") => frame["udfPath"]
                    .as_str()
                    .filter(|path| [ACTION, MUTATION].contains(path))
                    .map(|path| format!("{kind} {path}")),
                _ => None,
            })
            .collect()
    }
}

type Steps = fn(&mut Device) -> Result<(), String>;

/// Each case's steps, and the frames it sends up to its last request.
const CASES: &[(&str, Steps, &[&str])] = &[
    (
        "action",
        |device| {
            device.switch()?;
            device.action()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "mutation",
        |device| {
            device.switch()?;
            device.mutation()?;
            device.read(Read::User)
        },
        &[TOLD, OWNS],
    ),
    (
        "provider",
        |device| {
            device.switch()?;
            let provider = device.provider;
            device.ask(CallKind::Action, ACTION, Stand::Provider { provider })?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "first",
        |device| {
            device.auth(Sourced::Opening)?;
            device.action()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO],
    ),
    (
        "nobody",
        |device| {
            device.switch()?;
            device.action()?;
            device.read(Read::Nobody)
        },
        &[TOLD_NOBODY, ECHO],
    ),
    (
        "order",
        |device| {
            device.switch()?;
            device.action()?;
            device.mutation()?;
            device.read(Read::User)
        },
        &[TOLD, ECHO, OWNS],
    ),
    // The kernel ends the session its provider failed, which answers an unsent action and keeps
    // an unsent mutation for the next session.
    (
        "failed",
        |device| {
            device.switch()?;
            device.action()?;
            device.mutation()?;
            device.read(Read::Failed)?;
            let early = device.sent();
            if !early.is_empty() {
                return Err(format!("sent under a failed read: {early:?}"));
            }
            device.wake()?;
            device.read(Read::User)
        },
        &[TOLD, OWNS],
    ),
];

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale switching <linear pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let mut pass = true;
    let mut cases = serde_json::Map::new();
    for (name, steps, expected) in CASES {
        let outcome =
            Device::open(pack, program, &Path::new(dir).join(name)).and_then(|mut device| {
                steps(&mut device)?;
                Ok(device.sent())
            });
        pass &= outcome.as_ref().is_ok_and(|sent| {
            let asked = sent
                .iter()
                .rposition(|frame| !frame.starts_with("Authenticate"));
            asked.is_some_and(|last| sent[..=last] == **expected)
        });
        cases.insert((*name).to_owned(), format!("{outcome:?}").into());
    }
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "switching: a request asked while a token is owed goes after the new Authenticate",
            "pass": pass,
            "cases": cases,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
