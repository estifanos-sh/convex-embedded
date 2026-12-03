//! `keysload <pack> [dir]`: a browser's first session (docs/spec/sync/keys.yaml, Held, Recovery,
//! Unlocked), the core over the bench application's pack, whose schema seals fields, against a
//! played deployment, with one client whose provider the host sets.
//!
//! - `signed out`: the provider's token names no one, so the session's identity read answers no
//!   user: no keys can load, and `keys.state` refuses `EMBEDDED_PENDING` (reported `pending`)
//!   once that read answered, rather than loading until a sign-in.
//! - `signed in`: the same device then signs in. The session authenticates in place, its identity
//!   read answers the user's partition, which moves the store and ends that session, and the next
//!   attaches with the token. The user holds no account yet, so `_embedded/keyrings:find` answers
//!   `[]`, and the keys, loaded once the user partition's device slot answered, root the account:
//!   they ask the recovery slot for the code that roots it (`Wanted::Mint`).
//!
//! Held: signed out, the keys end `pending`; once signed in, they reach the recovery slot and never
//! report `pending` on the way.
//!
//! Counted: the sessions, the `find` reads the deployment answered, the slots the core asked and
//! whether one was asked after the first `find` answer (the recovery slot), and each state the
//! keys reported.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CoreAnswer, CoreEffect, CoreInput};
use serde_json::Value as Json;

use super::device::{Driven, remote_options};
use super::driver::timestamp;

const USER: &str = "u1";
/// A JWT whose payload claims `iss` `https://i` and `sub` `u1|s1`, as the device reads a token's
/// subject; only the played deployment would verify it.
const TOKEN: &str = "e30.eyJpc3MiOiJodHRwczovL2kiLCJzdWIiOiJ1MXxzMSJ9.c2ln";

#[derive(Default)]
struct Played {
    /// The current socket sent a token, which its identity reads answer the user for.
    authenticated: bool,
    socket: u32,
    version: (u64, u64),
    identity: u64,
    finds: u64,
    sessions: u64,
}

impl Played {
    fn identity(&self) -> String {
        if !self.authenticated {
            return super::driver::signed_out();
        }
        format!(
            r#"{{"contractId":"{}","identityKey":"ik_{USER}","identity":{{"tokenIdentifier":"https://i|{USER}|s1","issuer":"https://i","subject":"{USER}|s1"}},"userId":"{USER}","epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        )
    }

    fn transition(&mut self, query_set: u64, updates: &[(u64, String)]) -> String {
        self.moved(query_set, self.identity, updates)
    }

    fn moved(&mut self, query_set: u64, identity: u64, updates: &[(u64, String)]) -> String {
        let (set, ts) = self.version;
        let from = self.identity;
        self.identity = identity;
        let modifications = updates
            .iter()
            .map(|(query, value)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        self.version = (query_set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":{from},"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":{identity},"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(ts + 1)
        )
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: Json = serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    if change["type"] != "Add" {
                        continue;
                    }
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["udfPath"] == "_embedded/keyrings:find" {
                        self.finds += 1;
                        updates.push((query, "[]".to_owned()));
                    } else if change["args"][0]["request"]["kind"] == "identity" {
                        updates.push((query, self.identity()));
                    }
                }
                Ok(vec![self.transition(new, &updates)])
            }
            Some("Authenticate") => {
                self.authenticated = frame["value"]
                    .as_str()
                    .is_some_and(|token| !token.is_empty());
                let set = self.version.0;
                let identity = frame["baseVersion"].as_u64().unwrap_or(self.identity) + 1;
                Ok(vec![self.moved(set, identity, &[])])
            }
            _ => Ok(Vec::new()),
        }
    }
}

struct Counted {
    finds: u64,
    sessions: u64,
    slots: usize,
    minted: bool,
    /// Each state the keys reported, in order, a repeat folded: signed out, then once the
    /// provider signed in.
    before: Vec<String>,
    states: Vec<String>,
}

/// The core, the played deployment, and what the host saw: the slots asked, and those asked
/// before the first `find` answer.
struct Device {
    driven: Driven,
    played: Played,
    token: Option<String>,
    asked: Vec<String>,
    before: Option<BTreeSet<String>>,
    minted: bool,
    states: Vec<String>,
}

impl Device {
    /// `inputs`, then every frame, slot read, token read and close the core's effects ask for,
    /// until it asks for none or asked the recovery slot.
    fn drive(&mut self, mut inputs: Vec<CoreInput<'static>>) -> Result<(), String> {
        for _ in 0..1_000 {
            self.driven.drive(std::mem::take(&mut inputs))?;
            for effect in std::mem::take(&mut self.driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.played.socket = socket;
                        self.played.authenticated = false;
                        self.played.version = (0, 0);
                        self.played.identity = 0;
                        self.played.sessions += 1;
                        inputs.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { socket, message } if socket == self.played.socket => {
                        for text in self.played.reply(&message)? {
                            inputs.push(CoreInput::Frame {
                                socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if self.played.finds > 0 && self.before.is_none() {
                self.before = Some(self.asked.iter().cloned().collect());
            }
            let peered = self
                .driven
                .peered
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in peered {
                if let CoreEffect::Slot { op, name } = effect {
                    let recovery = self
                        .before
                        .as_ref()
                        .is_some_and(|held| !held.contains(&name));
                    self.minted |= recovery;
                    self.asked.push(name);
                    inputs.push(CoreInput::Slotted {
                        op,
                        secret: (!recovery).then(|| vec![5; 32]),
                        failure: None,
                    });
                }
            }
            let heard = self
                .driven
                .heard
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in heard {
                match effect {
                    CoreEffect::Close { socket } => {
                        inputs.push(CoreInput::Closed {
                            socket,
                            reason: "the core closed it".to_owned(),
                            code: None,
                        });
                    }
                    CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                        op,
                        token: self.token.clone(),
                        failure: None,
                    }),
                    CoreEffect::Keys { report } if self.states.last() != Some(&report.state) => {
                        self.states.push(report.state);
                    }
                    _ => {}
                }
            }
            if self.minted || inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    /// The client's provider sets its source, its token read answered with `token`.
    fn set(&mut self, provider: u32, token: Option<&str>) -> Result<(), String> {
        self.token = token.map(str::to_owned);
        let call = self.driven.next_call();
        self.drive(vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }])
    }
}

fn first_session(pack: &str, dir: &Path, signed_in: bool) -> Result<Counted, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    driven.peered = Some(Vec::new());
    driven.heard = Some(Vec::new());
    let options = remote_options(&root)?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let mut device = Device {
        driven,
        played: Played::default(),
        token: None,
        asked: Vec::new(),
        before: None,
        minted: false,
        states: Vec::new(),
    };
    let start = device.driven.next_call();
    let arrive = device.driven.next_call();
    device.drive(vec![
        CoreInput::Network { online: true },
        CoreInput::Observe {
            peers: false,
            keys: true,
        },
        CoreInput::Start {
            call: start,
            options,
        },
        CoreInput::Arrive {
            call: arrive,
            hosted: true,
        },
    ])?;
    let Some(CoreAnswer::Provider { provider }) = device.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    device.set(provider, None)?;
    let before = std::mem::take(&mut device.states);
    if signed_in {
        device.set(provider, Some(TOKEN))?;
    }
    Ok(Counted {
        finds: device.played.finds,
        sessions: device.played.sessions,
        slots: device.asked.len(),
        minted: device.minted,
        before,
        states: device.states,
    })
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale keysload <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    let counted = first_session(pack, &dir.join("keysload-in"), true).and_then(|signed_in| {
        Ok((
            signed_in,
            first_session(pack, &dir.join("keysload-out"), false)?,
        ))
    });
    match counted {
        Ok((signed_in, signed_out)) => {
            for (case, counted) in [("signed in", &signed_in), ("signed out", &signed_out)] {
                println!(
                    "keysload {case}: sessions {}, find answered {}, slots asked {}, recovery slot asked {}, keys reported {} signed out, then {}",
                    counted.sessions,
                    counted.finds,
                    counted.slots,
                    counted.minted,
                    counted.before.join(" > "),
                    counted.states.join(" > ")
                );
            }
            let pending = |counted: &Counted| counted.states.iter().any(|state| state == "pending");
            if signed_in.minted
                && !pending(&signed_in)
                && signed_out
                    .before
                    .last()
                    .is_some_and(|state| state == "pending")
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("keysload: {error}");
            ExitCode::FAILURE
        }
    }
}
