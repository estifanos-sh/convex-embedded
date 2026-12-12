//! `unheld <pack> [dir]` (docs/spec/queries/watches.yaml, Unreturned): `n` and `10n` hosted
//! watches, each of a row the deployment's page returns whole, then one offline write of each
//! row: the watches refused, or showing anything but what their rule states. `watch:labeled` reads
//! the control row it withholds, as a query projecting its caller's name does, so it keeps the
//! deployment's answer until the deployment answers again; `watch:signed` reads the caller through
//! `getAuthUserId` (docs/spec/sync/auth/partitions.yaml, Principal), withholds nothing and shows
//! the write at once.

use std::path::Path;
use std::process::ExitCode;

use bench_driver::scale::driver::{signed_out, timestamp};
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::{Object, Value};

use super::device::{Driven, remote_options, request};
use super::store::convex_id;

const RUN: &str = "r";
const USER: &str = "u1";
/// Convex Auth's core under the deployment: its tokens' issuer (docs/spec/sync/auth/partitions.yaml, Principal).
const ISSUER: &str = "https://d.convex.cloud/components/auth";
const SESSION: &str = "session-u1";

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    Labeled,
    Signed,
}

impl Read {
    const fn name(self) -> &'static str {
        match self {
            Self::Labeled => "watch:labeled",
            Self::Signed => "watch:signed",
        }
    }
}

struct Played {
    read: Read,
    socket: u32,
    version: (u64, u64),
    identity: u64,
    authenticated: bool,
}

impl Played {
    fn fields(at: usize, body: &str) -> String {
        format!(r#"{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{body}"}}"#)
    }

    fn identity(&self) -> String {
        if !self.authenticated {
            return signed_out();
        }
        format!(
            r#"{{"contractId":"{}","identityKey":"ik_{USER}","identity":{{"tokenIdentifier":"{ISSUER}|{SESSION}","issuer":"{ISSUER}","subject":"{SESSION}"}},"userId":"{USER}","epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        )
    }

    /// The page the deployment answers row `at`'s watch with: the row whole, and for
    /// `watch:labeled` the control row it reads withheld (docs/spec/sync/pages.yaml, Unreturned).
    fn page(&self, at: usize) -> String {
        let id = convex_id(at);
        let whole = format!(
            r#"{{"table":"watch","rowId":"{id}","fields":{}}}"#,
            Self::fields(at, "old")
        );
        let (members, changes, result, withheld) = match self.read {
            Read::Labeled => {
                let control = convex_id(1_000_000);
                (
                    format!(
                        r#"{{"table":"watch","rowId":"{id}"}},{{"table":"watch","rowId":"{control}"}}"#
                    ),
                    format!(r#"{whole},"watch|{control}""#),
                    r#"{"row":null,"label":"ctl"}"#.to_owned(),
                    r#""withheld":true,"#,
                )
            }
            Read::Signed => (
                format!(r#"{{"table":"watch","rowId":"{id}"}}"#),
                whole,
                format!(r#"{{"row":null,"user":"{USER}"}}"#),
                "",
            ),
        };
        format!(
            r#"{{"pages":[{{"members":[[{members}]],"changes":[[{changes}]],"files":[],{withheld}"result":{result},"resultRows":[{{"path":"/row","table":"watch","rowId":"{id}"}}],"resultHash":"{at}:old"}}],"spans":[{{"at":0,"query":"{}"}}]}}"#,
            self.read.name()
        )
    }

    fn moved(&mut self, query_set: u64, identity: u64, updates: &[String]) -> String {
        let (set, ts) = self.version;
        let from = std::mem::replace(&mut self.identity, identity);
        self.version = (query_set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":{from},"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":{identity},"ts":"{}"}},"modifications":[{}]}}"#,
            timestamp(ts),
            timestamp(ts + 1),
            updates.join(",")
        )
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("identity") => self.identity(),
                        Some("open") if request["functionName"] == self.read.name() => {
                            let at = request["args"]["n"].as_f64().unwrap_or(-1.0);
                            #[expect(
                                clippy::cast_possible_truncation,
                                clippy::cast_sign_loss,
                                reason = "a row's place, a whole number the row names"
                            )]
                            self.page(at as usize)
                        }
                        _ => continue,
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let identity = self.identity;
                Ok(vec![self.moved(new, identity, &updates)])
            }
            Some("Authenticate") => {
                self.authenticated = frame["value"]
                    .as_str()
                    .is_some_and(|token| !token.is_empty());
                let identity = frame["baseVersion"].as_u64().unwrap_or(self.identity) + 1;
                let set = self.version.0;
                Ok(vec![self.moved(set, identity, &[])])
            }
            _ => Ok(Vec::new()),
        }
    }
}

/// A Convex Auth access token of the session, its subject the session (docs/spec/sync/auth/partitions.yaml, Principal).
fn token() -> String {
    let payload =
        super::driver::base64(format!(r#"{{"iss":"{ISSUER}","sub":"{SESSION}"}}"#).as_bytes())
            .replace('+', "-")
            .replace('/', "_");
    format!("e30.{}.c2ln", payload.trim_end_matches('='))
}

struct Device {
    driven: Driven,
    played: Played,
}

impl Device {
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
            for effect in self
                .driven
                .heard
                .as_mut()
                .map_or_else(Vec::new, std::mem::take)
            {
                match effect {
                    CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                        op,
                        token: (self.played.read == Read::Signed).then(token),
                        failure: None,
                    }),
                    CoreEffect::Close { socket } => inputs.push(CoreInput::Closed {
                        socket,
                        reason: String::new(),
                        code: None,
                    }),
                    _ => {}
                }
            }
            if inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }
}

fn args(at: usize, body: Option<&str>) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(RUN.to_owned()));
    object.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
    );
    if let Some(body) = body {
        object.insert("body", Value::String(body.to_owned()));
    }
    Value::Object(object)
}

fn watch(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX).saturating_add(1)
}

/// The watches of `n` that do not answer the device's offline write of its row, and the first.
fn unheld(pack: &str, dir: &Path, read: Read, n: usize) -> Result<(u64, Option<String>), String> {
    let path = dir.join(format!("unheld-{}-{n}", read.name().replace(':', "-")));
    let (mut driven, root) = Driven::prepared(pack, None, &path, true, &|_| Ok(()))?;
    driven.heard = Some(Vec::new());
    let options = remote_options(&root)?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let mut device = Device {
        driven,
        played: Played {
            read,
            socket: 0,
            version: (0, 0),
            identity: 0,
            authenticated: false,
        },
    };
    let start = device.driven.next_call();
    let arrive = device.driven.next_call();
    device.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Network { online: true },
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
    let auth = device.driven.next_call();
    device.drive(vec![CoreInput::Auth {
        call: auth,
        provider,
        source: true,
        fresh: true,
    }])?;
    let asked = |kind: CallKind, name: &str, args: &Value| {
        let mut asked = request(kind, name, args);
        asked.stand = Stand::Provider { provider };
        asked
    };
    device.drive(
        (0..n)
            .map(|at| CoreInput::Watch {
                watch: watch(at),
                provider,
                request: asked(CallKind::Query, read.name(), &args(at, None)),
                hosted: true,
            })
            .collect(),
    )?;
    if let Some(at) = (0..n).find(|at| device.driven.shown(watch(*at)).is_none()) {
        return Err(format!(
            "watch {at} never answered the deployment's page online: {}",
            device.driven.refused(watch(at)).unwrap_or("loading")
        ));
    }
    device.drive(vec![CoreInput::Network { online: false }])?;
    for at in 0..n {
        let call = device.driven.next_call();
        device.drive(vec![CoreInput::Call {
            call,
            request: asked(CallKind::Mutation, "watch:bump", &args(at, Some("mine"))),
        }])?;
    }
    let unanswered: Vec<String> = (0..n)
        .filter_map(|at| {
            if let Some(refused) = device.driven.refused(watch(at)) {
                return Some(refused.to_owned());
            }
            let shown = device
                .driven
                .shown(watch(at))
                .and_then(|bytes| Value::decode(bytes).ok());
            let body = shown
                .as_ref()
                .and_then(|value| value.get("row")?.get("body")?.as_str());
            let user = shown.as_ref().and_then(|value| value.get("user")?.as_str());
            // docs/spec/queries/watches.yaml, Unreturned, Upgraded
            let stands = match read {
                Read::Labeled => {
                    body == Some("old")
                        && shown
                            .as_ref()
                            .and_then(|value| value.get("label")?.as_str())
                            == Some("ctl")
                }
                Read::Signed => body == Some("mine") && user == Some(USER),
            };
            (!stands).then(|| format!("shown {body:?} for {user:?}"))
        })
        .collect();
    Ok((
        u64::try_from(unanswered.len()).unwrap_or(u64::MAX),
        unanswered.into_iter().next(),
    ))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale unheld <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("unheld-scale"),
        std::path::PathBuf::from,
    );
    let n = 10;
    let mut pass = true;
    for (read, unit) in [
        (
            Read::Labeled,
            "watches refused or moved by an offline write of the row they return, their query projecting another row",
        ),
        (
            Read::Signed,
            "watches not answering an offline write of the row they return, their query reading getAuthUserId",
        ),
    ] {
        let measured = (|| -> Result<bool, String> {
            let (small, first) = unheld(pack, &dir, read, n)?;
            let (large, _) = unheld(pack, &dir, read, 10 * n)?;
            if let Some(first) = first {
                println!("unheld {}: {first}", read.name());
            }
            Ok(super::none(
                "Unreturned",
                &format!("unheld {}", read.name()),
                unit,
                u64::try_from(n).unwrap_or(u64::MAX),
                small,
                large,
            ))
        })();
        match measured {
            Ok(held) => pass &= held,
            Err(error) => {
                eprintln!("unheld {}: {error}", read.name());
                pass = false;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
