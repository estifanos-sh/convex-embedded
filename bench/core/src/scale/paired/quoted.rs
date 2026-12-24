//! `quoted <pack> <socket> [dir]`: `vaults:quoted`, whose handler throws an error quoting its
//! sealed pay, called on Bob's device over the bench application's deployment in process as
//! `paired.rs` plays it. It throws a `ConvexError` or a plain `Error`, and Bob's caller hears it
//! or his device relaunches while the call waits, so none is left (docs/spec/mutations/
//! revisions.yaml, Called). Each place the pay's text could reach is counted apart: the frames to
//! the deployment, the frames to Alice's device, the traces and spans of the core, the store's files as they lie
//! and the call's `rejected` revision, which with the core's trace carries the failure's code alone
//! (docs/spec/fields/sealed.yaml, Quoted). A caller left hears the error as the handler threw it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::parked::{Tab, booted, gated, pay, pushes, text};
use super::{World, base64, object, request};

/// The run the deployment flagged, which its refusal of a `vaults:repay` names.
const FLAGGED: &str = "quoted-flagged";
const ANY: &str = "vaults:quoted";
/// Bob's watch of the vault he joins.
const ROOM: u32 = 1;
/// The code in the data of the deployment's refusal of a flagged `vaults:repay`.
const REFUSED: &str = "REFUSED";
/// The code of the handler's own error.
const CODE: &str = "EMBEDDED_REJECTED";
/// The sealed pay's owner, which the handler's error quotes.
const SAID: &str = "sealed-words-the-error-quotes";

/// Where one run's device put the pay's text.
#[derive(Default)]
struct Quoted {
    deployment: usize,
    peers: u64,
    traces: usize,
    /// The core's traces and spans that carry the failure's code and nothing else of it.
    coded: usize,
    files: usize,
    revisions: usize,
    /// The call's `rejected` revisions, quoting or not.
    kept: usize,
    /// Those whose failure is its code alone.
    bare: usize,
    /// The call's pushes: one where the handler caught its error and so committed.
    pushed: usize,
    /// Those revisions as they read.
    shown: Vec<String>,
    /// The error its caller heard, its message and its data.
    heard: Option<String>,
}

fn holds(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(SAID),
        Value::Bytes(bytes) => within(bytes),
        Value::Array(items) => items.iter().any(holds),
        Value::Object(object) => object.iter().any(|(_, value)| holds(value)),
        _ => false,
    }
}

fn within(bytes: &[u8]) -> bool {
    bytes
        .windows(SAID.len())
        .any(|window| window == SAID.as_bytes())
}

/// Whether `frame` holds the text as itself or inside base64 at any of its three alignments.
fn sent(frame: &str) -> bool {
    frame.contains(SAID)
        || (0..3).any(|skip| {
            let inner = SAID.as_bytes().get(skip..).unwrap_or_default();
            let whole = inner.len() / 3 * 3;
            frame.contains(&base64(inner.get(..whole).unwrap_or_default()))
        })
}

/// The files under `dir` whose bytes hold the text.
fn files(dir: &Path) -> Result<usize, String> {
    let mut found = 0;
    for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        found += if path.is_dir() {
            files(&path)?
        } else {
            usize::from(within(
                &std::fs::read(&path).map_err(|error| error.to_string())?,
            ))
        };
    }
    Ok(found)
}

/// Alice's vault and its secret, whose pay is `pay`, by their deployment ids, once Bob is a member
/// of the vault and holds the secret, so their devices share its room.
pub(super) fn shared(world: &mut World, pay: &Value) -> Result<(Value, Value), String> {
    let vaults = super::audiences::vaults(world, pay, (1, 0), "quoted")?;
    let vault = vaults.first().ok_or("the deployment holds no vault")?;
    super::audiences::joined(world, 1, (vault, ROOM))?;
    let secrets = world.socket.rows("secrets")?;
    let secret = secrets
        .first()
        .and_then(|row| row["_id"].as_str())
        .map(text)
        .ok_or("the deployment holds no secret")?;
    world.call(
        1,
        CallKind::Query,
        "vaults:secret",
        &object(&[("secret", secret.clone())]),
    )?;
    world.settle()?;
    if world.links.is_empty() {
        return Err("the two devices hold no link".to_owned());
    }
    Ok((text(vault), secret))
}

/// The secret of a vault Alice keeps to herself, by its deployment id, which Bob's device never read.
pub(super) fn unheld(world: &mut World) -> Result<Value, String> {
    let vaults = super::audiences::vaults(world, &pay(), (1, 0), "unheld")?;
    let vault = vaults.first().ok_or("the deployment holds no such vault")?;
    world
        .socket
        .rows("secrets")?
        .iter()
        .find(|row| row["vault"] == vault.as_str())
        .and_then(|row| row["_id"].as_str())
        .map(text)
        .ok_or_else(|| "the deployment holds no such secret".to_owned())
}

/// Bob's call of [`ANY`] waiting behind his `vaults:repay` with `ahead`, which waits on his keys:
/// his network dropping and returning asks them again and the deployment answers late
/// (docs/spec/runtime/kernel.yaml, Loaded).
fn waiting(world: &mut World, ahead: &Value, args: &Value) -> Result<u32, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    peer.driven.drive(vec![
        CoreInput::Network { online: false },
        CoreInput::Network { online: true },
    ])?;
    world.late = Some((1, "query", Vec::new()));
    while world.serve(1)? {}
    world.late = None;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    let mut call = 0;
    for (name, args) in [("vaults:repay", ahead), (ANY, args)] {
        call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand: stand.clone(),
                ..request(CallKind::Mutation, name, args)
            },
        }])?;
    }
    match peer.driven.settled(call) {
        None => Ok(call),
        Some(answer) => Err(format!("the call did not wait: {answer:?}")),
    }
}

/// The call `revisions` whose failure is its code alone.
fn bare(revisions: &[Value]) -> usize {
    let bare = object(&[("message", text(CODE))]);
    revisions
        .iter()
        .filter(|revision| {
            revision.get("code") == Some(&text(CODE))
                && revision.get("data").and_then(|data| data.get("failure")) == Some(&bare)
        })
        .count()
}

/// The places `world`'s records of the call put the text, once it settled.
fn recorded(world: &mut World, heard: Option<String>) -> Result<Quoted, String> {
    let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
    let revisions = called
        .get("page")
        .and_then(Value::as_array)
        .ok_or("vaults:called answered no page")?;
    let lying = std::cell::Cell::new(0);
    world.restart_between(1, true, &|path| {
        lying.set(files(path.parent().ok_or("a store in no directory")?)?);
        Ok(())
    })?;
    let deployment = world
        .socket
        .heard
        .iter()
        .flatten()
        .filter(|frame| sent(frame))
        .count();
    let pushed = pushes(world)
        .0
        .iter()
        .filter(|function| *function == ANY)
        .count();
    let traces = &world.peers.get(1).ok_or("no bob")?.traces;
    Ok(Quoted {
        deployment,
        peers: world.texts.get(SAID).copied().unwrap_or_default(),
        pushed,
        traces: traces.iter().filter(|trace| trace.contains(SAID)).count(),
        coded: traces.iter().filter(|trace| trace.contains(CODE)).count(),
        files: lying.get(),
        revisions: revisions.iter().filter(|revision| holds(revision)).count(),
        kept: revisions.len(),
        bare: bare(revisions),
        shown: revisions
            .iter()
            .map(|revision| format!("{revision:?}"))
            .collect(),
        heard,
    })
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    (coded, left, caught): (bool, bool, bool),
) -> Result<Quoted, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Quoted, String> {
        let (vault, secret) = shared(&mut world, &pay())?;
        world.socket.heard = Some(Vec::new());
        world.texts.insert(SAID, 0);
        world
            .peers
            .get_mut(1)
            .ok_or("no bob")?
            .driven
            .drive(vec![CoreInput::Observe {
                peers: false,
                keys: true,
                spans: true,
            }])?;
        let args = object(&[
            ("vault", vault.clone()),
            ("run", text("quoted")),
            ("coded", Value::Boolean(coded)),
            ("caught", Value::Boolean(caught)),
            (
                "pay",
                object(&[("owner", text(SAID)), ("salary", Value::Float64(1.0))]),
            ),
        ]);
        let call = if left {
            {
                let ahead = object(&[
                    ("secret", secret),
                    ("vault", vault),
                    ("run", text("quoted")),
                    ("pay", pay()),
                ]);
                waiting(&mut world, &ahead, &args)?
            }
        } else {
            let call = gated(&mut world, (1, Tab::Host), ANY, &args)?;
            super::laid::read(&mut world)?;
            call
        };
        let mut heard = None;
        if left {
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        world.settle()?;
        if !left {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            if let Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) =
                peer.driven.settled(call)
            {
                heard = Some(format!("{} {:?}", failure.message, failure.data));
            }
        }
        recorded(&mut world, heard)
    })();
    world.socket.close();
    ran
}

/// A call settled past the cases above.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Later {
    /// No sealed argument: a device action whose nested mutation opens the pay a row holds and
    /// throws an error quoting it.
    Opened,
    /// No sealed argument: a device action whose nested query answers it the row, its pay opened,
    /// and which throws an error quoting it.
    Answered,
    /// [`Later::Opened`]'s action as a scheduled run, whose outcome is its job's.
    Scheduled,
    /// A scheduled run answered the row, its pay opened, and then past Convex's limit of index
    /// ranges.
    Overspent,
    /// A sealed argument, committed on the device and then refused by the deployment.
    Refused,
    /// A sealed argument, its run past Convex's limit of index ranges.
    Limited,
    /// An argument no declaration seals when the device calls, offline over a secret it does not
    /// hold, so the call is forwarded (docs/spec/mutations/online.yaml, Unheld), and an update seals
    /// before the relaunch that sends it: a call sealed as it was made is never forwarded
    /// (docs/spec/fields/sealed.yaml, Unkeyed).
    Forwarded,
}

impl Later {
    const ALL: [Self; 7] = [
        Self::Opened,
        Self::Answered,
        Self::Scheduled,
        Self::Overspent,
        Self::Refused,
        Self::Limited,
        Self::Forwarded,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Opened => "sealed row opened",
            Self::Answered => "sealed row answered to an action",
            Self::Scheduled => "sealed row opened by a scheduled run",
            Self::Overspent => "sealed row answered to a scheduled run past a limit",
            Self::Refused => "refused by the deployment",
            Self::Limited => "refused past a limit",
            Self::Forwarded => "forwarded before a relaunch",
        }
    }

    /// The words of the failure's own message.
    const fn words(self) -> &'static str {
        match self {
            Self::Opened | Self::Answered | Self::Scheduled => SAID,
            Self::Refused => "Server Error",
            Self::Forwarded => "encrypts an argument",
            Self::Overspent | Self::Limited => "Too many reads",
        }
    }

    /// The failure as the call's one record of it holds it.
    const fn bare(self) -> &'static str {
        match self {
            Self::Opened | Self::Answered | Self::Refused => {
                r#"Failure { code: Some("EMBEDDED_REJECTED"), refusal: None, message: "EMBEDDED_REJECTED", name: None, data: None, path: None }"#
            }
            Self::Scheduled => "Uncaught Error: EMBEDDED_REJECTED",
            Self::Forwarded => "store.reopen: EMBEDDED_REJECTED",
            Self::Overspent => "Uncaught Error: EMBEDDED_INADMISSIBLE limitExceeded",
            Self::Limited => {
                r#"Failure { code: Some("EMBEDDED_INADMISSIBLE"), refusal: Some("limitExceeded"), message: "EMBEDDED_INADMISSIBLE", name: None, data: None, path: None }"#
            }
        }
    }

    fn call(self, vault: Value, secret: Value) -> (CallKind, &'static str, Value) {
        match self {
            Self::Opened => (
                CallKind::Action,
                "local/spreads:divulge",
                object(&[("secret", secret)]),
            ),
            Self::Answered => (
                CallKind::Action,
                "local/spreads:recite",
                object(&[("secret", secret)]),
            ),
            Self::Scheduled => (
                CallKind::Mutation,
                "local/spreads:divulgeLater",
                object(&[("secret", secret)]),
            ),
            Self::Overspent => (
                CallKind::Mutation,
                "local/spreads:overspendLater",
                object(&[("secret", secret), ("vault", vault)]),
            ),
            Self::Refused | Self::Forwarded => (
                CallKind::Mutation,
                "vaults:repay",
                object(&[
                    ("secret", secret),
                    ("vault", vault),
                    ("run", text(FLAGGED)),
                    ("pay", paid()),
                ]),
            ),
            Self::Limited => (
                CallKind::Mutation,
                "vaults:seat",
                object(&[
                    ("vault", vault),
                    ("seats", Value::Float64(0.0)),
                    ("count", Value::Float64(5_000.0)),
                    ("pay", paid()),
                ]),
            ),
        }
    }
}

/// The sealed pay every case's error could quote.
fn paid() -> Value {
    object(&[("owner", text(SAID)), ("salary", Value::Float64(1.0))])
}

/// What Bob's device leaves of a [`Later`] call.
struct Left {
    /// The call's `rejected` revisions whose failure is its code alone.
    coded: u64,
    /// Its traces and its scheduled runs' outcomes.
    records: Vec<String>,
    answer: Option<CoreAnswer>,
    /// The row's `rejected` revisions whose data is the deployment's own.
    told: u64,
    /// The frames to Alice's device quoting that data.
    peers: u64,
}

fn later(pack: &str, program: &str, dir: &Path, case: Later) -> Result<Left, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let (vault, secret) = shared(&mut world, &paid())?;
        let named = if case == Later::Forwarded {
            unheld(&mut world)?
        } else {
            secret.clone()
        };
        let (kind, name, args) = case.call(vault, named);
        world
            .socket
            .write("notes:flag", &serde_json::json!({ "run": FLAGGED }))?;
        world.settle()?;
        world.texts.insert(REFUSED, 0);
        let before = world.transmitted;
        let sealing = std::cell::RefCell::new(Vec::new());
        if case == Later::Forwarded {
            world.restart_between(1, true, &|path| {
                *sealing.borrow_mut() = super::laid::updated(path, "vaults:repay", None)?;
                Ok(())
            })?;
            world.network(1, false)?;
        }
        world.peer_mut(1)?.driven.drive(vec![CoreInput::Observe {
            peers: false,
            keys: true,
            spans: true,
        }])?;
        let peer = world.peer_mut(1)?;
        let stand = Stand::Provider {
            provider: peer.provider,
        };
        let call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(kind, name, &args)
            },
        }])?;
        world.settle()?;
        let answer = world.peer_mut(1)?.driven.settled(call);
        if case == Later::Forwarded {
            if answer.is_some() {
                return Err(format!("the call did not wait: {answer:?}"));
            }
            world.restart_between(1, true, &|path| {
                let dir = path.parent().ok_or("a store in no directory")?;
                std::fs::write(dir.join("pack").join("manifest"), &*sealing.borrow())
                    .map_err(|error| error.to_string())
            })?;
            let mut receipts = world.socket.rows("receipts")?.into_iter();
            if !receipts.any(|receipt| receipt["refusal"].is_string()) {
                return Err("the deployment filed no refusal of the call".to_owned());
            }
        }
        let outcomes = world.call(1, CallKind::Query, "local/spreads:outcomes", &object(&[]))?;
        let mut records = std::mem::take(&mut world.peer_mut(1)?.traces);
        records.append(&mut world.peer_mut(1)?.unpushed);
        for outcome in outcomes.as_array().into_iter().flatten() {
            let Value::String(outcome) = outcome else {
                return Err("an outcome is no text".to_owned());
            };
            records.push(outcome.clone());
        }
        let peers = world.texts.get(REFUSED).copied().unwrap_or_default();
        if case == Later::Refused && world.transmitted == before {
            return Err("the refused write reached no peer".to_owned());
        }
        let secret = object(&[("secret", secret)]);
        let history = world.call(1, CallKind::Query, "vaults:history", &secret)?;
        let data = object(&[("code", text(REFUSED)), ("run", text(FLAGGED))]);
        let told = history
            .get("page")
            .and_then(Value::as_array)
            .ok_or("vaults:history answered no page")?
            .iter()
            .filter(|revision| {
                revision.get("origin") == Some(&text("rejected"))
                    && revision.get("code") == Some(&text(CODE))
                    && revision.get("data") == Some(&data)
            })
            .count() as u64;
        let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
        let called = called
            .get("page")
            .and_then(Value::as_array)
            .ok_or("vaults:called answered no page")?;
        Ok(Left {
            coded: bare(called) as u64,
            records,
            answer,
            told,
            peers,
        })
    })();
    world.socket.close();
    ran
}

/// The gates of each [`Later`] call.
fn settled_later(pack: &str, program: &str, dir: &Path) -> bool {
    let mut passed = true;
    for case in Later::ALL {
        let name = case.name();
        let at = dir.join(name.replace(' ', "-"));
        let ran = later(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        let Left {
            coded,
            records,
            answer,
            told,
            peers,
        } = match ran {
            Ok(ran) => ran,
            Err(error) => {
                eprintln!("quoted {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "quoted {}",
            serde_json::json!({ "run": name, "records": records, "answer": format!("{answer:?}") })
        );
        let heard = match (case, answer) {
            (
                Later::Opened | Later::Answered | Later::Limited,
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }),
            ) => failure.message.contains(case.words()),
            (
                Later::Scheduled | Later::Overspent | Later::Refused,
                Some(CoreAnswer::Returned { .. }),
            )
            | (Later::Forwarded, None) => true,
            _ => false,
        };
        let count = |text: &str| {
            records
                .iter()
                .filter(|record| record.contains(text))
                .count() as u64
        };
        for (gate, count, bound) in [
            (
                "records quoting the failure's message",
                count(case.words()),
                0,
            ),
            (
                "records holding the failure's code and typed reason alone",
                count(case.bare()),
                1,
            ),
            (
                "callers answered as the device's run ended",
                u64::from(heard),
                1,
            ),
            (
                "records quoting the deployment's refusal",
                count(REFUSED),
                0,
            ),
            (
                "frames to a peer quoting the deployment's refusal",
                peers,
                0,
            ),
            (
                "rejected revisions of the row keeping the deployment's refusal",
                told,
                u64::from(case == Later::Refused),
            ),
            (
                "rejected revisions of the call keeping the failure's code alone",
                coded,
                u64::from(case == Later::Forwarded),
            ),
        ] {
            passed &= bench_trace::exact(name, gate, "count", count, bound);
        }
    }
    passed
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale quoted <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("quoted"),
        PathBuf::from,
    );
    let mut passed = settled_later(pack, program, &dir);
    for (name, coded, left, caught) in [
        ("ConvexError heard", true, false, false),
        ("Error heard", false, false, false),
        ("ConvexError unheard", true, true, false),
        ("Error unheard", false, true, false),
        ("ConvexError caught", true, false, true),
        ("Error caught", false, false, true),
    ] {
        let at = dir.join(name.replace(' ', "-"));
        let measured = measured(pack, program, &at, (coded, left, caught));
        std::fs::remove_dir_all(&at).ok();
        let quoted = match measured {
            Ok(quoted) => quoted,
            Err(error) => {
                eprintln!("quoted {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "quoted {}",
            serde_json::json!({ "run": name, "kept": quoted.shown, "heard": quoted.heard })
        );
        let gates = [
            (
                "frames to the deployment quoting a sealed argument",
                quoted.deployment as u64,
                0,
            ),
            (
                "frames to a peer quoting a sealed argument",
                quoted.peers,
                0,
            ),
            (
                "traces and spans quoting a sealed argument",
                quoted.traces as u64,
                0,
            ),
            (
                "store files holding a sealed argument's text",
                quoted.files as u64,
                0,
            ),
            (
                "rejected revisions quoting a sealed argument",
                quoted.revisions as u64,
                0,
            ),
            (
                "traces and spans carrying the failure's code",
                quoted.coded as u64,
                u64::from(!caught),
            ),
            (
                "rejected revisions keeping the failure's code alone",
                quoted.bare as u64,
                u64::from(left),
            ),
            (
                "rejected revisions of the call",
                quoted.kept as u64,
                u64::from(left),
            ),
            (
                "pushes of the call",
                quoted.pushed as u64,
                u64::from(caught),
            ),
            (
                "callers who heard the handler's own error",
                u64::from(quoted.heard.is_some_and(|heard| heard.contains(SAID))),
                u64::from(!left && !caught),
            ),
        ];
        for (gate, count, bound) in gates {
            passed &= bench_trace::exact(name, gate, "count", count, bound);
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
