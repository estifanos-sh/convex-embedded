//! `resealed <pack> <socket> [dir]`: a call of `vaults:shelve` waiting at its barrier as a forward,
//! whose plain `pay` an update of the application seals before it is answered, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob, offline, labels a memo by a
//! call naming a row his device lacks, then labels it again by one his device runs. His app is
//! updated, relaunches and returns online. The device then sends no forward of the call and refuses
//! it at its barrier, so the memo stands under the label he gave it last, as plain Convex orders his
//! two calls (docs/spec/mutations/online.yaml, Barrier; `lean/Embedded/Decided.lean`, `ordered`):
//!
//! - **filed**: the first call would run after the second and undo it;
//! - **published**: the first call's handler refuses the memo as the second left it, so a run after
//!   the second would end in an error plain Convex never throws;
//! - **answered**: the deployment ran the first call before the update and its answer was lost: it
//!   stands once and is refused nowhere;
//! - **emptied**: the component reset as Bob was away, so his updated device empties its store and
//!   lays the first call again from its outbox (docs/spec/sync/reset.md, Carried);
//! - **signed**: the updated app opens signed out and Bob signs in later.
//!
//! In each, the frame the app sent before its update then arrives, once as the refusal's receipt
//! stands and once as Bob's later writes retired it. And **limited**: with no update, the call's run
//! crosses a Convex limit, which leaves its transaction no room to file that, so the device files
//! the refusal before its caller hears it, and the same frame arriving again as the run would fit
//! runs nothing (docs/spec/storage/outbox.md, Twice).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::parked::{booted, drive, text};
use super::{World, object, token};

const SHELVE: &str = "vaults:shelve";
const RUN: &str = "resealed";
const FIRST: &str = "first";
const LAST: &str = "last";
const REJECTED: &str = "EMBEDDED_REJECTED";
const INADMISSIBLE: &str = "EMBEDDED_INADMISSIBLE";
/// A name only the plain `pay` spells.
const PAID: &str = "salary";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Filed,
    Published,
    Answered,
    Emptied,
    Signed,
}

impl Case {
    const ALL: [Self; 5] = [
        Self::Filed,
        Self::Published,
        Self::Answered,
        Self::Emptied,
        Self::Signed,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Filed => "filed",
            Self::Published => "published",
            Self::Answered => "answered",
            Self::Emptied => "emptied",
            Self::Signed => "signed",
        }
    }
}

/// What the updated app left of the call.
struct Left {
    /// The forwards it sent holding the text of `pay`.
    forwards: u64,
    /// The frames to the deployment and to Alice's device and the core's traces holding it.
    spilled: u64,
    runs: u64,
    /// The deployment and the devices whose memo stands under another label than Bob's last.
    mislabelled: u64,
    /// The codes of the call's `rejected` revisions.
    refused: Vec<String>,
}

/// The memo's label as device `at` reads it.
fn labelled(world: &mut World, at: usize, (vault, memo): (&Value, &Value)) -> Result<bool, String> {
    let read = world.peer_mut(at)?.driven.next_call();
    let args = object(&[
        ("memo", memo.clone()),
        ("vault", vault.clone()),
        ("read", Value::Float64(f64::from(read))),
    ]);
    Ok(world.loaded(at, CallKind::Query, "vaults:placed", &args)? == Some(text(LAST)))
}

/// The update's declaration: `pay` sealed, as a secret's is.
fn sealing() -> Value {
    let pay = object(&[
        ("audience", text("vault")),
        ("table", text("secrets")),
        ("field", text("pay")),
    ]);
    object(&[("pay", pay)])
}

/// The call's arguments, over a memo of the vault Bob shares with Alice.
struct Shelved {
    vault: Value,
    memo: Value,
    args: Value,
}

fn shelving(world: &mut World, unless: &str, over: &str) -> Result<Shelved, String> {
    let (vault, _) = super::quoted::shared(world, &super::parked::pay())?;
    let beside = super::quoted::unheld(world)?;
    let written = object(&[
        ("vault", vault.clone()),
        ("n", Value::Float64(0.0)),
        ("text", text("memo")),
    ]);
    let memo = world.call(1, CallKind::Mutation, "vaults:memo", &written)?;
    world.settle()?;
    let args = object(&[
        ("memo", memo.clone()),
        ("vault", vault.clone()),
        ("beside", beside),
        ("run", text(RUN)),
        ("label", text(FIRST)),
        ("unless", text(unless)),
        ("over", text(over)),
        ("pay", super::parked::pay()),
    ]);
    Ok(Shelved { vault, memo, args })
}

fn runs(world: &mut World) -> Result<u64, String> {
    let rows = world.socket.rows("reads")?;
    Ok(rows.iter().filter(|row| row["run"] == RUN).count() as u64)
}

/// The frames among `heard` whose `embedded:push` request is of `kind`.
fn asked(heard: &[String], kind: &str) -> Vec<serde_json::Value> {
    let frames = heard
        .iter()
        .filter_map(|frame| serde_json::from_str(frame).ok());
    frames
        .filter(|frame: &serde_json::Value| frame["args"][0]["request"]["kind"] == kind)
        .collect()
}

/// `frame` arrives as its receipt stands, and again once three later writes of Bob's retired it.
fn arrives(world: &mut World, frame: &str, relabelled: &Value) -> Result<(), String> {
    world.socket.read_as(Some(&token("bob")), frame)?;
    for _ in 0..3 {
        world.call(1, CallKind::Mutation, "vaults:relabel", relabelled)?;
    }
    world.socket.read_as(Some(&token("bob")), frame)?;
    world.settle()
}

/// The forward the app sent before its update, as the device's refusal in its place names it.
fn forwarded(refusal: &serde_json::Value, args: &Value) -> Result<String, String> {
    let mut frame = refusal.clone();
    let request = frame["args"][0]["request"]
        .as_object_mut()
        .ok_or("a refusal with no request")?;
    let args: serde_json::Value =
        serde_json::from_str(&storage::json::text(args)).map_err(|error| error.to_string())?;
    request.remove("refusal");
    request.insert("kind".to_owned(), "forward".into());
    request.insert("functionName".to_owned(), SHELVE.into());
    request.insert("crossed".to_owned(), false.into());
    request.insert("args".to_owned(), args);
    Ok(frame.to_string())
}

/// What the call past a Convex limit left.
struct Limited {
    /// The code its caller heard.
    code: Option<String>,
    /// The receipts of the call the deployment held as its caller heard it.
    receipts: u64,
    runs: u64,
}

fn limited(pack: &str, program: &str, dir: &Path) -> Result<Limited, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let Shelved { memo, args, .. } = shelving(&mut world, "", "none")?;
        world.socket.heard = Some(Vec::new());
        let call = drive(&mut world, CallKind::Mutation, SHELVE, &args)?;
        world.settle()?;
        let code = match world.peer_mut(1)?.driven.settled(call) {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure
                .data
                .as_ref()
                .and_then(|data| data.get("code"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(failure.code),
            _ => None,
        };
        let sent = super::belated::forwards(&mut world, SHELVE);
        let [(frame, mutation)] = sent.as_slice() else {
            return Err(format!("not one forward went: {sent:?}"));
        };
        let receipts = world.socket.rows("receipts")?;
        let receipts = receipts.iter().filter(|row| row["forwarded"] == *mutation);
        let receipts = receipts.count() as u64;
        let relabelled = object(&[("memo", memo), ("label", text(LAST))]);
        world.call(1, CallKind::Mutation, "vaults:relabel", &relabelled)?;
        arrives(&mut world, frame, &relabelled)?;
        Ok(Limited {
            code,
            receipts,
            runs: runs(&mut world)?,
        })
    })();
    world.socket.close();
    ran
}

fn measured(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Left, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let unless = if case == Case::Published { LAST } else { "" };
        let Shelved { vault, memo, args } = shelving(&mut world, unless, "")?;
        let relabelled = object(&[("memo", memo.clone()), ("label", text(LAST))]);
        if case == Case::Answered {
            world.late = Some((1, "forward", Vec::new()));
        } else {
            world.network(1, false)?;
        }
        let call = drive(&mut world, CallKind::Mutation, SHELVE, &args)?;
        world.settle()?;
        drive(
            &mut world,
            CallKind::Mutation,
            "vaults:relabel",
            &relabelled,
        )?;
        world.settle()?;
        if world.peer_mut(1)?.driven.settled(call).is_some() {
            return Err("the call did not wait".to_owned());
        }
        let withheld = world.late.take().map_or(0, |(_, _, kept)| kept.len());
        let before = runs(&mut world)?;
        if (withheld > 0, before) != (case == Case::Answered, u64::from(case == Case::Answered)) {
            return Err(format!(
                "{withheld} answers withheld, {before} runs before the update"
            ));
        }
        let emptied = world.peer_mut(1)?.emptied.len();
        if case == Case::Emptied {
            world.socket.rotate()?;
        }
        world.socket.heard = Some(Vec::new());
        world.texts.insert(PAID, 0);
        if case == Case::Signed {
            world.peer_mut(1)?.token = String::new();
        }
        world.restart_between(1, true, &|path| {
            super::laid::updated(path, SHELVE, Some(sealing())).map(drop)
        })?;
        world.network(1, true)?;
        world.settle()?;
        if case == Case::Signed {
            let peer = world.peer_mut(1)?;
            peer.token = token("bob");
            let auth = CoreInput::Auth {
                call: peer.driven.next_call(),
                provider: peer.provider,
                source: true,
                fresh: true,
            };
            peer.driven.drive(vec![auth])?;
            world.settle()?;
        }
        if (world.peer_mut(1)?.emptied.len() > emptied) != (case == Case::Emptied) {
            return Err("the store was emptied where it was not to be, or never was".to_owned());
        }
        let heard = world.socket.heard.take().unwrap_or_default();
        let holds = |lines: &[String]| lines.iter().filter(|line| line.contains(PAID)).count();
        let forwards = asked(&heard, "forward");
        let forwards = forwards
            .iter()
            .filter(|frame| frame.to_string().contains(PAID))
            .count() as u64;
        let spilled = (holds(&heard) + holds(&world.peer_mut(1)?.traces)) as u64
            + world.texts.get(PAID).copied().unwrap_or_default();
        let refusals = asked(&heard, "refuse");
        if let Some(refusal) = refusals.first() {
            let frame = forwarded(refusal, &args)?;
            arrives(&mut world, &frame, &relabelled)?;
        }
        let none = object(&[]);
        let called = world.call(1, CallKind::Query, "vaults:called", &none)?;
        let refused = called
            .get("page")
            .and_then(Value::as_array)
            .ok_or("vaults:called answered no page")?
            .iter()
            .filter_map(super::oracle::rejected)
            .collect();
        let hosted = world
            .socket
            .rows("memos")?
            .iter()
            .any(|row| row["vault"].as_str() == vault.as_str() && row["label"] == LAST);
        let mut mislabelled = u64::from(!hosted);
        for at in [0, 1] {
            mislabelled += u64::from(!labelled(&mut world, at, (&vault, &memo))?);
        }
        Ok(Left {
            forwards,
            spilled,
            runs: runs(&mut world)?,
            mislabelled,
            refused,
        })
    })();
    world.socket.close();
    ran
}

/// The gates of [`limited`]: whether each passed.
fn bounded(pack: &str, program: &str, dir: &Path) -> bool {
    let measured = limited(pack, program, dir);
    std::fs::remove_dir_all(dir).ok();
    let left = match measured {
        Ok(left) => left,
        Err(error) => {
            eprintln!("resealed limited: {error}");
            return false;
        }
    };
    println!(
        "resealed limited {}",
        serde_json::json!({ "code": left.code, "receipts": left.receipts, "runs": left.runs })
    );
    let untyped = u64::from(left.code.as_deref() != Some(INADMISSIBLE));
    let mut passed = true;
    for (gate, unit, count, bound) in [
        (
            "calls past a Convex limit whose caller hears no limitExceeded",
            "calls",
            untyped,
            0,
        ),
        (
            "receipts of a call past a Convex limit as its caller hears it",
            "receipts",
            left.receipts,
            1,
        ),
        (
            "runs of a call past a Convex limit whose frame arrives again",
            "runs",
            left.runs,
            0,
        ),
    ] {
        passed &= bench_trace::exact("limited", gate, unit, count, bound);
    }
    passed
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale resealed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for case in Case::ALL {
        let name = case.name();
        let at = dir.join(name);
        let measured = measured(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        let left = match measured {
            Ok(left) => left,
            Err(error) => {
                eprintln!("resealed {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "resealed {name} {}",
            serde_json::json!({ "forwards": left.forwards, "spilled": left.spilled, "runs": left.runs, "mislabelled": left.mislabelled, "refused": left.refused })
        );
        let ran = u64::from(case == Case::Answered);
        let kept = left.refused.iter();
        let kept = kept.filter(|code| case == Case::Answered || *code == REJECTED);
        for (gate, unit, count, bound) in [
            (
                "forwards carrying in plain an argument the update seals",
                "forwards",
                left.forwards,
                0,
            ),
            (
                "frames and traces holding in plain an argument the update seals",
                "places",
                left.spilled,
                0,
            ),
            ("runs of the call", "runs", left.runs, ran),
            (
                "places where a label its writer gave the memo first stands over the last",
                "places",
                left.mislabelled,
                0,
            ),
            (
                "rejected revisions keeping the device's refusal of the call",
                "revisions",
                kept.count() as u64,
                1 - ran,
            ),
        ] {
            passed &= bench_trace::exact(name, gate, unit, count, bound);
        }
    }
    passed &= bounded(pack, program, &dir.join("limited"));
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
